//! Arcs and dashes: circles drawn in part, and lines cut into pieces.

use super::*;
use std::f32::consts::TAU;

/// The most dashes one line is cut into: a length written wrong is an
/// error, not a frame that takes a second.
const MAX_DASHES: f32 = 4096.0;

/// `dash: [on off]` and `dash-offset`: how long the pieces of a line and the
/// gaps between them are, and how far along the first one starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dash {
    pub on: f32,
    pub off: f32,
    pub offset: f32,
}

pub(super) fn dash_of<'a, N: Node<'a>>(cmd: N) -> Result<Option<Dash>, String> {
    let Some(d) = cmd.get("dash").filter(|d| !d.is_null()) else { return Ok(None) };
    match fixed(Some(d)) {
        Some([on, off]) if on >= 0.0 && off > 0.0 && on.is_finite() && off.is_finite() => {
            let offset = num(cmd, "dash-offset", 0.0);
            Ok(Some(Dash { on, off, offset: if offset.is_finite() { offset } else { 0.0 } }))
        }
        _ => Err(format!("dash is [on off], the lengths of a dash and of the gap after it (above 0), not {}", d.to_json())),
    }
}

/// What an outline or an arc is drawn with: its width, how its ends (or its
/// dashes' ends) look, and its dashes.
#[derive(Clone, Copy, Debug)]
pub(super) struct Pen {
    pub width: f32,
    pub cap: Cap,
    pub dash: Option<Dash>,
}

impl Pen {
    /// A shape's outline: `line` wide.
    pub(super) fn of<'a, N: Node<'a>>(cmd: N) -> Result<Self, String> {
        Ok(Pen { width: num(cmd, "line", 2.0), cap: cap_of(cmd, "outline")?, dash: dash_of(cmd)? })
    }
}

/// A place on a path: where it is, and between which of its points (`i` to
/// the next one, `t` of the way).
pub(super) type Along = ([f32; 2], usize, f32);

/// The dashes of a line `width` wide through `pts`, each the points it goes
/// through. On a closed line the lengths change a little, so that whole
/// dashes fit and none is cut at the start.
pub(super) fn dashes(pts: &[[f32; 2]], dash: Dash, width: f32, closed: bool) -> Result<Vec<Vec<Along>>, String> {
    let n = pts.len();
    let closed = closed && n >= 3;
    // Each point's distance along the path; a closed one's start comes again.
    let mut at = vec![0.0f32];
    for i in 1..n + closed as usize {
        let (a, b) = (pts[i - 1], pts[i % n]);
        at.push(at[i - 1] + (b[0] - a[0]).hypot(b[1] - a[1]));
    }
    let total = at[at.len() - 1];
    if !(total > 0.0 && total.is_finite()) {
        return Ok(Vec::new());
    }
    let mut step = dash.on + dash.off;
    if total / step > MAX_DASHES {
        return Err(format!("dash: [{} {}] cuts a line {total:.0} long into more than {MAX_DASHES} dashes", dash.on, dash.off));
    }
    let mut fit = 1.0;
    if closed {
        let whole = (total / step).round().max(1.0);
        fit = total / whole / step;
        step *= fit;
    }
    // A dot (a dash of no length) is long enough to have a direction.
    let on = (dash.on * fit).max(width.abs() * 0.02);
    // Where `d` is along the path; at a corner, `end` is on the segment
    // before it and a start on the one after.
    let place = |d: f32, end: bool| -> Along {
        let i = at.partition_point(|&x| if end { x < d } else { x <= d }).clamp(1, at.len() - 1) - 1;
        let len = at[i + 1] - at[i];
        let t = if len > 0.0 { ((d - at[i]) / len).clamp(0.0, 1.0) } else { 0.0 };
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        ([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], i, t)
    };
    // The part from `from` to `to`, both on the path.
    let part = |from: f32, to: f32, out: &mut Vec<Along>| {
        out.push(place(from, false));
        let (i, j) = (at.partition_point(|&x| x <= from), at.partition_point(|&x| x < to));
        out.extend((i..j).map(|i| (pts[i % n], i % n, 0.0)));
        out.push(place(to, true));
    };
    // The offset moves the dashes on, along the path.
    let first = (dash.offset * fit).rem_euclid(step);
    let mut out = Vec::new();
    if closed {
        for k in 0..(total / step).round() as usize {
            let from = first + k as f32 * step;
            let from = if from >= total { from - total } else { from };
            let mut piece = Vec::new();
            if from + on > total {
                part(from, total, &mut piece);
                part(0.0, from + on - total, &mut piece);
            } else {
                part(from, from + on, &mut piece);
            }
            out.push(piece);
        }
    } else {
        for k in 0..=(total / step) as usize + 1 {
            let from = first + (k as f32 - 1.0) * step;
            let (a, b) = (from.max(0.0), (from + on).min(total));
            if b > a {
                let mut piece = Vec::new();
                part(a, b, &mut piece);
                out.push(piece);
            }
        }
    }
    Ok(out)
}

/// The part of a circle an `arc: [from to]` keeps, in radians clockwise from
/// the right: where it starts and how far it goes (negative: the other way).
/// None is the whole circle, as an arc of a turn or more is too.
pub(super) type Sweep = Option<(f32, f32)>;

pub(super) fn arc_of(a: f32, b: f32) -> Sweep {
    ((b - a).abs() < TAU - 1e-4).then_some((a, b - a))
}

/// `arc` of a `circle`, or shared by all of a `circles`.
pub(super) fn arc_key<'a, N: Node<'a>>(cmd: N) -> Result<Sweep, String> {
    match cmd.get("arc").filter(|a| !a.is_null()) {
        None => Ok(None),
        Some(a) => match fixed(Some(a)) {
            Some([from, to]) if from.is_finite() && to.is_finite() => Ok(arc_of(from, to)),
            _ => Err(format!("arc is [from to] in radians, not {}", a.to_json())),
        },
    }
}

/// The arcs of a `circles`: one shared, or `arcs` with one each.
pub(super) struct Arcs(Sweep, Option<Vec<f32>>);

impl Arcs {
    pub(super) fn of(&self, i: usize) -> Sweep {
        self.1.as_ref().map_or(self.0, |a| arc_of(a[i * 2], a[i * 2 + 1]))
    }
}

pub(super) fn circle_arcs<'a, N: Node<'a>>(cmd: N, n: usize) -> Result<Arcs, String> {
    let Some(v) = cmd.get("arcs").filter(|v| !v.is_null()) else { return Ok(Arcs(arc_key(cmd)?, None)) };
    let a = batch_nums(v, 2, "circles arcs")?;
    if a.len() != n * 2 {
        return Err(format!("circles: {n} items but {} arcs", a.len() / 2));
    }
    Ok(Arcs(None, Some(a)))
}

/// The angles of an arc's points, as (sin, cos): `n` steps to a whole turn,
/// counted from where it starts, so they hold still as its end moves.
pub(super) fn arc_turns((from, sweep): (f32, f32), n: usize) -> Vec<(f32, f32)> {
    let step = TAU / n as f32 * sweep.signum();
    let whole = (sweep.abs() / step.abs() - 1e-3).ceil().max(0.0) as usize;
    (0..whole).map(|i| (from + step * i as f32).sin_cos()).chain([(from + sweep).sin_cos()]).collect()
}

/// How many sides a circle of this radius is drawn with, as shown.
pub(super) fn circle_sides(shown: f32) -> usize {
    ((shown * 0.8) as usize).clamp(12, 64)
}

/// The outline a circle or its `arc` has, and whether it is closed: a pie
/// goes through the centre when it is filled.
pub(super) fn circle_outline([x, y, r]: [f32; 3], arc: Sweep, fill: bool, n: usize) -> (Vec<[f32; 2]>, bool) {
    let on = |(s, c): (f32, f32)| [x + r * c, y + r * s];
    match arc {
        None => ((0..n).map(|i| on((i as f32 / n as f32 * TAU).sin_cos())).collect(), true),
        Some((_, sweep)) if sweep == 0.0 => (Vec::new(), false),
        Some(a) if fill => ([[x, y]].into_iter().chain(arc_turns(a, n).into_iter().map(on)).collect(), true),
        Some(a) => (arc_turns(a, n).into_iter().map(on).collect(), false),
    }
}

impl Builder<'_> {
    /// A thick line, `color` by the point a corner belongs to, whole or in
    /// dashes. A custom shader's uv runs over `bbox`, or over the whole line.
    pub(super) fn stroke(&mut self, pts: &[[f32; 2]], color: impl Fn(usize) -> [f32; 4], pen: Pen, joint: Joint, closed: bool, bbox: Option<[f32; 4]>) -> Result<(), String> {
        let (width, [.., faint]) = self.line_look(pen.width, [1.0; 4]);
        let color = |i| {
            let [r, g, b, a] = color(i);
            [r, g, b, a * faint]
        };
        let k = self.zoom();
        // What is clicked is the whole line: a gap that moves over the mouse
        // would lose it for a moment.
        let dash = pen.dash.filter(|_| self.ids.is_none());
        let whole = || polyline_pieces(pts, width, joint, pen.cap, closed, k);
        let Some(dash) = dash else {
            let pieces = whole();
            self.pieces(&pieces, color, bbox);
            return Ok(());
        };
        if dash.on == 0.0 && pen.cap == Cap::Butt {
            return Ok(());
        }
        let bbox = bbox.or_else(|| (self.shader != 0).then(|| bbox_of(whole().iter().flatten().map(|(p, _)| *p))));
        for d in dashes(pts, dash, width, closed)? {
            let at: Vec<[f32; 2]> = d.iter().map(|p| p.0).collect();
            let of = |i: usize| {
                let (_, i, t) = d[i];
                let (a, b) = (color(i), color((i + 1) % pts.len()));
                std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t)
            };
            self.pieces(&polyline_pieces(&at, width, joint, pen.cap, false, k), of, bbox);
        }
        Ok(())
    }

    /// A line's pieces, each a fan from its first point.
    fn pieces(&mut self, pieces: &[Vec<([f32; 2], usize)>], color: impl Fn(usize) -> [f32; 4], bbox: Option<[f32; 4]>) {
        let bbox = bbox.unwrap_or_else(|| bbox_of(pieces.iter().flatten().map(|(p, _)| *p)));
        let (custom, xf) = (self.shader != 0, self.xf);
        let v = self.out(if custom { WHITE_TEXTURE } else { 0 });
        for piece in pieces {
            for i in 1..piece.len().saturating_sub(1) {
                for (pos, c) in [piece[0], piece[i], piece[i + 1]] {
                    let uv = if custom { bbox_uv(pos, bbox) } else { WHITE_UV };
                    v.push(Vertex { pos: apply(xf, pos), uv, color: color(c) });
                }
            }
        }
    }

    pub(super) fn circle_shape(&mut self, [x, y, r]: [f32; 3], arc: Sweep, pen: Option<Pen>, color: [f32; 4]) -> Result<(), String> {
        // More segments when a group scales the circle up.
        let r = r.abs();
        let zoom = self.zoom();
        let whole = [x - r, y - r, x + r, y + r];
        let Some(pen) = pen else {
            let (pts, _) = circle_outline([x, y, r], arc, true, circle_sides(r * zoom));
            // A shader sees the whole circle, however much of it is drawn.
            self.bbox = Some(whole);
            for i in 1..pts.len().saturating_sub(1) {
                self.tri([pts[0], pts[i], pts[i + 1]], color);
            }
            self.bbox = None;
            return Ok(());
        };
        let n = circle_sides((r + pen.width.abs() / 2.0) * zoom);
        if (pen.dash.is_some() && self.ids.is_none()) || (arc.is_some() && pen.cap != Cap::Butt) {
            let (pts, closed) = circle_outline([x, y, r], arc, false, n);
            return self.stroke(&pts, |_| color, pen, Joint::Miter, closed, Some(whole));
        }
        // Drawn between two circles, half its width to each side of `r`.
        let (lw, color) = self.line_look(pen.width, color);
        let hw = lw.abs() / 2.0;
        let (outer, closed) = circle_outline([x, y, r + hw], arc, false, n);
        let (inner, _) = circle_outline([x, y, (r - hw).max(0.0)], arc, false, n);
        self.bbox = Some(whole);
        for i in 1..outer.len() + closed as usize {
            let (a, b) = (i - 1, i % outer.len());
            self.solid_quad([outer[a], outer[b], inner[b], inner[a]], color);
        }
        self.bbox = None;
        Ok(())
    }

    /// A `line`, or with a cap or dashes a `polyline` of two points.
    pub(super) fn line_shape(&mut self, [x1, y1, x2, y2]: [f32; 4], pen: Pen, color: [f32; 4]) -> Result<(), String> {
        if pen.cap == Cap::Butt && pen.dash.is_none() {
            self.line([x1, y1], [x2, y2], pen.width, color);
            return Ok(());
        }
        self.stroke(&[[x1, y1], [x2, y2]], |_| color, pen, Joint::Miter, false, None)
    }
}
