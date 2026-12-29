//! The builder's basics: output, triangles and quads, lines and polygons, text, tilemaps.

use super::*;

impl<'a> Builder<'a> {
    pub fn new(textures: &'a mut dyn Textures) -> Self {
        Builder {
            batches: Vec::new(),
            spare: Vec::new(),
            kept: KeptLists::default(),
            scratch: Vec::new(),
            textures,
            shader: 0,
            params: [0.0; MAX_PARAMS],
            bbox: None,
            xf: IDENTITY,
            xf3: None,
            scale: 1.0,
            posts: Vec::new(),
            scene: Scene3d::default(),
            clipped: Vec::new(),
            clip: None,
            rect: None,
            pass: None,
            cut: false,
            stage: 0,
            ids: None,
            extra: Vec::new(),
            id_meshes: Vec::new(),
            hosted: Hosted::new(),
            scope: String::new(),
            no_ids: false,
            own_frame: false,
            with: Vec::new(),
            linear: false,
            blend: Blend::Alpha,
            lights: Vec::new(),
            lit: None,
            light_set: None,
            normal: None,
            batch3d: 0,
            fog: true,
            no_sky: false,
            layers: Vec::new(),
            targets: HashMap::new(),
            shader_imgs: HashMap::new(),
            logical: None,
        }
    }

    /// Record where commands with an `id` are drawn (see `take_ids`).
    pub fn record_ids(&mut self) {
        self.ids = Some(Vec::new());
    }

    /// The shapes of the ids drawn so far, bottom first: 2D drawn before the
    /// first 3D command, then meshes far to near, then the 2D drawn after.
    /// `logical` is the canvas size, for projecting meshes.
    pub fn take_ids(&mut self, logical: (u32, u32)) -> Vec<IdShape> {
        let Some(mut recs) = self.ids.take() else { return Vec::new() };
        let (w, h) = (logical.0.max(1) as f32, logical.1.max(1) as f32);
        for (i, mesh, model, pass) in std::mem::take(&mut self.id_meshes) {
            let Some((lo, hi)) = self.textures.mesh_bounds(mesh) else { continue };
            let scene = pass.map_or(&self.scene, |k| &self.clipped[k]);
            if let Some(cut) = scene.cut_y
                && world_min_y(&model, lo, hi) > cut
            {
                continue;
            }
            if scene.camera.clip.is_some_and(|c| crate::mesh::behind_clip(&model, lo, hi, c)) {
                continue;
            }
            let m = crate::mesh::mul(&scene.view_proj(logical), &model);
            let clip = |p: [f32; 3]| {
                let c = |r: usize| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r];
                let cw = c(3);
                // Corners behind the camera are left out.
                (cw > 1e-6).then(|| [(c(0) / cw + 1.0) / 2.0 * w, (1.0 - c(1) / cw) / 2.0 * h, c(2) / cw])
            };
            let mut pts = Vec::new();
            for k in 0..8 {
                let p = [
                    if k & 1 == 0 { lo[0] } else { hi[0] },
                    if k & 2 == 0 { lo[1] } else { hi[1] },
                    if k & 4 == 0 { lo[2] } else { hi[2] },
                ];
                if let Some(q) = clip(p) {
                    pts.push([q[0], q[1]]);
                }
            }
            let mid = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
            recs[i].depth = clip(mid).map_or(f32::MAX, |q| q[2]);
            recs[i].shape.hull = clip_hull(convex_hull(pts), scene.clip);
        }
        // Stable: 2D keeps its draw order.
        recs.sort_by(|a, b| {
            a.layer.cmp(&b.layer).then(if a.layer % 2 == 1 { b.depth.total_cmp(&a.depth) } else { std::cmp::Ordering::Equal })
        });
        recs.into_iter().map(|r| r.shape).filter(|s| !s.hull.is_empty()).collect()
    }

    /// Where the vertex stream is now, for `points_since`.
    pub(super) fn mark(&self) -> (usize, usize, usize) {
        (self.batches.len(), self.batches.last().map_or(0, |b| b.verts.len()), self.extra.len())
    }

    /// The vertices drawn since `mark`, in order.
    pub(super) fn verts_since(&self, (nb, nv, _): (usize, usize, usize)) -> Vec<[f32; 2]> {
        let mut pts = Vec::new();
        for (i, b) in self.batches.iter().enumerate().skip(nb.saturating_sub(1)) {
            let from = if nb > 0 && i == nb - 1 { nv } else { 0 };
            pts.extend(b.verts[from..].iter().map(|v| v.pos));
        }
        pts
    }

    /// Every point drawn since `mark` (vertices and measured boxes).
    pub(super) fn points_since(&self, (nb, nv, ne): (usize, usize, usize)) -> Vec<[f32; 2]> {
        let mut pts: Vec<[f32; 2]> = self.extra[ne..].to_vec();
        for (i, b) in self.batches.iter().enumerate().skip(nb.saturating_sub(1)) {
            let from = if nb > 0 && i == nb - 1 { nv } else { 0 };
            pts.extend(b.verts[from..].iter().map(|v| v.pos));
        }
        pts
    }

    /// The triangles a `poly` or `polyline` drew since `mark` (an outlined
    /// poly's inside too), for picking; empty for anything else.
    pub(super) fn pick_tris<'v, N: Node<'v>>(&self, cmd: N, (nb, nv, _): (usize, usize, usize)) -> Vec<[[f32; 2]; 3]> {
        // The same test as `shape`'s: the first of these keys a command has.
        let first = ["group", "viewport", "camera3d", "light3d", "mesh", "post", "rect", "circle", "rects", "circles", "sprites", "riders", "line", "poly", "polyline", "polylines"]
            .into_iter()
            .find(|&k| cmd.get(k).is_some_and(|v| k != "line" || v.is_list()));
        if !matches!(first, Some("poly" | "polyline" | "polylines")) {
            return Vec::new();
        }
        let poly = cmd.get("poly").filter(|_| first == Some("poly"));
        let mut tris = Vec::new();
        for (i, b) in self.batches.iter().enumerate().skip(nb.saturating_sub(1)) {
            let from = if nb > 0 && i == nb - 1 { nv } else { 0 };
            tris.extend(b.verts[from..].as_chunks::<3>().0.iter().map(|t| [t[0].pos, t[1].pos, t[2].pos]));
        }
        if let Some(Ok(pts)) = poly.filter(|p| p.is_list()).map(poly_points)
            && !cmd.get("fill").and_then(N::as_bool).unwrap_or(true)
        {
            let pts: Vec<[f32; 2]> = pts.into_iter().map(|q| apply(self.xf, q)).collect();
            tris.extend(triangulate(&pts).into_iter().map(|[a, b, c]| [pts[a], pts[b], pts[c]]));
        }
        tris
    }

    /// Note a measured box (x y w h, before the group transform) for ids.
    pub(super) fn measured(&mut self, [x, y, w, h]: [f32; 4]) {
        if self.ids.is_some() {
            let xf = self.xf;
            self.extra.extend([[x, y], [x + w, y], [x + w, y + h], [x, y + h]].map(|p| apply(xf, p)));
        }
    }

    pub(super) fn out(&mut self, texture: u32) -> &mut Vec<Vertex> {
        self.out_filtered(texture, false)
    }

    /// The batch to add vertices to, sampling `texture` smoothly or not.
    pub(super) fn out_filtered(&mut self, texture: u32, linear: bool) -> &mut Vec<Vertex> {
        // Only lit batches shade by a normal map.
        let normal = self.normal.filter(|_| self.lit.is_some());
        let images = self.shader_images();
        let key = (texture, self.shader, self.params, self.clip, linear, self.blend, self.lit, normal, images);
        // 2D after a 3D scene starts a new batch: it draws on top.
        if std::mem::take(&mut self.cut)
            || self.batches.last().filter(|b| b.particles.is_none()).map(|b| (b.texture, b.shader, b.params, b.clip, b.linear, b.blend, b.lit, b.normal, b.images)) != Some(key)
        {
            let (shader, params, clip, blend, lit) = (self.shader, self.params, self.clip, self.blend, self.lit);
            let verts = self.spare.pop().unwrap_or_default();
            self.batches.push(Batch { texture, shader, params, verts, clip, linear, blend, particles: None, lit, normal, images });
        }
        &mut self.batches.last_mut().unwrap().verts
    }

    pub(super) fn tri(&mut self, p: [[f32; 2]; 3], color: [f32; 4]) {
        let (custom, bbox, xf) = (self.shader != 0, self.bbox, self.xf);
        let v = self.out(if custom { WHITE_TEXTURE } else { 0 });
        for pos in p {
            let uv = match (custom, bbox) {
                (true, Some(b)) => bbox_uv(pos, b),
                (true, None) => [0.0, 0.0],
                (false, _) => WHITE_UV,
            };
            v.push(Vertex { pos: apply(xf, pos), uv, color });
        }
    }

    pub(super) fn quad(&mut self, tex: u32, p: [[f32; 2]; 4], uv: [[f32; 2]; 4], color: [f32; 4]) {
        self.quad_filtered(tex, p, uv, color, false);
    }

    pub(super) fn quad_filtered(&mut self, tex: u32, p: [[f32; 2]; 4], uv: [[f32; 2]; 4], color: [f32; 4], linear: bool) {
        let xf = self.xf;
        let v = self.out_filtered(tex, linear);
        push_quad(v, xf, p, uv, color);
    }

    /// Under a custom shader, `uv` runs 0..1 across the quad's corners, or
    /// across the enclosing shape when one is being drawn.
    pub(super) fn solid_quad(&mut self, p: [[f32; 2]; 4], color: [f32; 4]) {
        if self.shader == 0 {
            return self.quad(0, p, [WHITE_UV; 4], color);
        }
        let uv = match self.bbox {
            Some(b) => p.map(|q| bbox_uv(q, b)),
            None => [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        };
        self.quad(WHITE_TEXTURE, p, uv, color);
    }

    /// How much the groups around it scale a shape up.
    pub(super) fn zoom(&self) -> f32 {
        (self.xf[0] * self.xf[3] - self.xf[1] * self.xf[2]).abs().sqrt()
    }

    /// The width and colour to draw a line with. One thinner than a pixel of
    /// the window would miss most pixel centres and break into dots, so it
    /// is drawn a pixel wide and as much fainter.
    pub(super) fn line_look(&self, width: f32, color: [f32; 4]) -> (f32, [f32; 4]) {
        let px = width.abs() * self.zoom() * self.scale;
        if px > 0.0 && px < 1.0 { (width / px, [color[0], color[1], color[2], color[3] * px]) } else { (width, color) }
    }

    pub fn line(&mut self, a: [f32; 2], b: [f32; 2], width: f32, color: [f32; 4]) {
        let (width, color) = self.line_look(width, color);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        let (nx, ny) = (-dy / len * width / 2.0, dx / len * width / 2.0);
        self.solid_quad(
            [[a[0] + nx, a[1] + ny], [b[0] + nx, b[1] + ny], [b[0] - nx, b[1] - ny], [a[0] - nx, a[1] - ny]],
            color,
        );
    }

    pub(super) fn polygon(&mut self, pts: &[[f32; 2]], fill: bool, width: f32, color: [f32; 4]) {
        if pts.len() < 2 {
            return;
        }
        let bbox = bbox_of(pts.iter().copied());
        if fill && pts.len() >= 3 {
            self.bbox = Some(bbox);
            for [a, b, c] in triangulate(pts) {
                self.tri([pts[a], pts[b], pts[c]], color);
            }
            self.bbox = None;
        } else {
            self.stroke(pts, |_| color, width, (Joint::Miter, Cap::Butt, true), Some(bbox));
        }
    }

    /// A thick line through `pts` (see `polyline_pieces`), each corner in
    /// its point's color.
    pub(super) fn polyline(&mut self, pts: &[[f32; 2]], colors: &[[f32; 4]], width: f32, style: LineStyle) {
        self.stroke(pts, |i| colors[i], width, style, None);
    }

    /// The pieces of a thick line, `color` by the point a corner belongs to.
    /// A custom shader's uv runs over `bbox`, or over what is drawn.
    fn stroke(&mut self, pts: &[[f32; 2]], color: impl Fn(usize) -> [f32; 4], width: f32, (joint, cap, closed): LineStyle, bbox: Option<[f32; 4]>) {
        let (width, [.., faint]) = self.line_look(width, [1.0; 4]);
        let color = |i| {
            let [r, g, b, a] = color(i);
            [r, g, b, a * faint]
        };
        let k = self.zoom();
        let pieces = polyline_pieces(pts, width, joint, cap, closed, k);
        let bbox = bbox.unwrap_or_else(|| bbox_of(pieces.iter().flatten().map(|(p, _)| *p)));
        let (custom, xf) = (self.shader != 0, self.xf);
        let v = self.out(if custom { WHITE_TEXTURE } else { 0 });
        for piece in &pieces {
            for i in 1..piece.len().saturating_sub(1) {
                for (pos, c) in [piece[0], piece[i], piece[i + 1]] {
                    let uv = if custom { bbox_uv(pos, bbox) } else { WHITE_UV };
                    v.push(Vertex { pos: apply(xf, pos), uv, color: color(c) });
                }
            }
        }
    }

    pub fn text(&mut self, s: &str, x: f32, y: f32, size: f32, color: [f32; 4]) {
        self.styled_text(s, x, y, size, color, false, false);
    }

    /// Bitmap-font text, faux bold (each glyph again one font pixel to the
    /// right) and/or faux italic (slanted by ITALIC_SLANT about the cell's
    /// bottom).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn styled_text(&mut self, s: &str, x: f32, y: f32, size: f32, color: [f32; 4], bold: bool, italic: bool) {
        let g = 8.0 * size;
        let k = if italic { ITALIC_SLANT * g } else { 0.0 };
        let copies: &[f32] = if bold { &[0.0, 1.0] } else { &[0.0] };
        let (mut cx, mut cy) = (x, y);
        for ch in s.chars() {
            if ch == '\n' {
                cx = x;
                cy += g * 1.25;
                continue;
            }
            let c = if (ch as u32) < 128 { ch as u32 } else { '?' as u32 };
            if c != b' ' as u32 {
                let (u0, v0) = ((c % 16) as f32 * 8.0 / ATLAS_W as f32, (c / 16) as f32 * 8.0 / ATLAS_H as f32);
                let (u1, v1) = (u0 + 8.0 / ATLAS_W as f32, v0 + 8.0 / ATLAS_H as f32);
                for &b in copies {
                    let bx = cx + b * size;
                    self.quad(
                        0,
                        [[bx + k, cy], [bx + g + k, cy], [bx + g, cy + g], [bx, cy + g]],
                        [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
                        color,
                    );
                }
            }
            cx += g;
        }
    }

    /// Text in a TTF font. `size` is the em size in logical pixels; `y` is the
    /// top of the first line, and lines are the font's line height apart.
    /// Like the bitmap font, the block is aligned by its widest line.
    /// With `fx`, the whole text's shadow is drawn first, then its outline,
    /// then the text, so no glyph's outline covers its neighbour.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn font_text(&mut self, s: &str, font: &str, x: f32, y: f32, size: f32, align: Option<&str>, color: [f32; 4], fx: TextFx, features: &[harfrust::Feature]) -> Result<(), String> {
        let scoped = self.sc(font);
        let Some((ascent, line_h)) = self.textures.font(&scoped) else {
            return Err(format!("no font assets/{font}.ttf"));
        };
        // Rasterize at the size the text ends up on screen: the window scale
        // times the scale of any enclosing groups.
        let xf = self.xf;
        let zoom = (xf[0] * xf[3] - xf[1] * xf[2]).abs().sqrt().max(1e-3);
        let (scale, rs) = (self.scale.max(0.01), self.scale.max(0.01) * zoom);
        // Quarter-pixel steps keep the glyph cache small when sizes animate.
        let em_px = ((size * rs * 4.0).round() / 4.0).max(1.0);
        // Each line as its glyphs (key, pen x, y, plain image), and its width.
        // A shaped line (kerning, ligatures, scripts) places glyphs where
        // text-width counts them; a font that can't be shaped is laid out a
        // character at a time.
        let mut lines: Vec<(Vec<PlacedChar>, f32)> = Vec::new();
        for l in s.split('\n') {
            if let Some(sh) = self.textures.shape(&scoped, l, features) {
                let chars = sh.glyphs.iter().map(|g| (g.key, (g.x * size as f64) as f32, (g.y * size as f64) as f32, self.textures.shaped_glyph_or_char(&scoped, g.key, em_px, 0.0))).collect();
                lines.push((chars, (sh.width * size as f64) as f32));
                continue;
            }
            let mut pen = 0.0;
            let mut chars = Vec::new();
            for c in l.chars() {
                if let Some(g) = self.textures.glyph(&scoped, c, em_px, 0.0) {
                    chars.push((GlyphKey::Char(c), pen, 0.0, g.image));
                    pen += g.advance * size;
                }
            }
            lines.push((chars, pen));
        }
        let width = lines.iter().map(|l| l.1).fold(0.0, f32::max);
        let x = match align {
            Some("center") => x - width / 2.0,
            Some("right") => x - width,
            _ => x,
        };
        self.measured([x, y, width, lines.len() as f32 * line_h * size]);
        // Snap pen positions and baselines to physical pixels, unless a group
        // rotates, skews or mirrors the text.
        let snap = xf[1] == 0.0 && xf[2] == 0.0 && xf[0] > 0.0 && xf[3] > 0.0;
        let snap_axis = |v: f32, a: f32, e: f32| if snap { (((a * v + e) * scale).round() / scale - e) / a } else { v };
        // Passes: (offset, outline in physical pixels, colour). A shadow
        // has the outline's shape when there is one.
        let grow = fx.outline.map_or(0.0, |(w, _)| (w * rs).clamp(0.0, crate::fonts::MAX_OUTLINE_PX));
        let mut passes = Vec::with_capacity(3);
        if let Some((d, c)) = fx.shadow {
            passes.push((d, grow, c));
        }
        if let Some((_, c)) = fx.outline.filter(|_| grow > 0.0) {
            passes.push(([0.0, 0.0], grow, c));
        }
        passes.push(([0.0, 0.0], 0.0, color));
        let slant = if fx.italic { ITALIC_SLANT } else { 0.0 };
        let bold = [0.0, bold_offset(size)];
        let copies: &[f32] = if fx.bold { &bold } else { &bold[..1] };
        for ([dx, dy], outline, c) in passes {
            for (row, (chars, _)) in lines.iter().enumerate() {
                let base = snap_axis(y + dy + ascent * size + row as f32 * line_h * size, xf[3], xf[5]);
                for &(key, pen, down, plain) in chars {
                    let im = if outline > 0.0 { self.textures.shaped_glyph_or_char(&scoped, key, em_px, outline) } else { plain };
                    let Some(im) = im else { continue };
                    let gx = snap_axis(x + dx + pen, xf[0], xf[4]) + im.offset[0] / rs;
                    let gy = base + down + im.offset[1] / rs;
                    let (w, h) = (im.size[0] / rs, im.size[1] / rs);
                    let [u0, v0, u1, v1] = im.uv;
                    // Italic slants about the baseline: x moves right by
                    // ITALIC_SLANT per pixel above it.
                    let (kt, kb) = (slant * (base - gy), slant * (base - gy - h));
                    for &b in copies {
                        let bx = gx + b;
                        self.quad(
                            im.texture,
                            [[bx + kt, gy], [bx + w + kt, gy], [bx + w + kb, gy + h], [bx + kb, gy + h]],
                            [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
                            c,
                        );
                    }
                }
            }
        }
        Ok(())
    }

    /// A grid of tiles from one sheet, drawn as quads into a single batch.
    /// A cell is an index into the sheet (read in rows of `tile`-sized
    /// cells, left to right, top to bottom), the name of an atlas region,
    /// or nil / a negative number / "" for an empty cell. `[col row flip]`
    /// and `{region: name, flip: n}` mirror the cell: bit 1 in X, bit 2 in Y
    /// (LDtk's `f` bits). `shape: isometric` lays the cells out as diamonds
    /// (cell (c, r)'s box at x + (c - r) * w / 2, y + (c + r) * h / 2) and
    /// `shape: staggered` as diamonds in rows, odd rows half a cell to the
    /// right (x + c * w + w / 2 on odd rows, y + r * h / 2). Their tiles keep
    /// the image's aspect at the cell's width, bottoms on the cell's bottom,
    /// so a tile taller than the diamond (a wall, a block) stands up out of
    /// it; reading order draws back to front.
    pub(super) fn tilemap<'v, N: Node<'v>>(&mut self, cmd: N, grid: N, color: [f32; 4]) -> Result<(), String> {
        let (Some(nrows), Some(rows)) = (grid.len(), grid.items()) else { return Err("tilemap needs a list of rows".into()) };
        let Some(name) = cmd.get("sheet").and_then(N::as_str) else {
            return Err("tilemap needs a sheet".into());
        };
        let linear = self.filter(cmd, "tilemap")?;
        let sheet = self.sc(name);
        let Some((tex, sw, sh)) = self.image(&sheet) else {
            return Err(format!("no sprite {}", asset_file(name, "png")));
        };
        let pair = |k: &str| match cmd.get(k) {
            Some(v) if v.is_list() => match fixed(Some(v)) {
                Some([w, h]) => Ok(Some([w, h])),
                _ => Err(format!("tilemap {k} needs a number or [w h]")),
            },
            Some(v) => v.as_f64().map(|n| Some([n as f32; 2])).ok_or(format!("tilemap {k} needs a number or [w h]")),
            None => Ok(None),
        };
        let tile = pair("tile")?;
        let [cw, ch] = pair("size")?.or(tile).ok_or("tilemap needs tile: [w h] or size: [w h]")?;
        let cols = tile.map(|[tw, _]| (sw / tw).floor().max(1.0) as i64);
        let (x0, y0) = (num(cmd, "x", 0.0), num(cmd, "y", 0.0));
        let shape = TileShape::of(cmd)?;
        // Its id covers the whole grid, empty cells too.
        let cols_drawn = grid.items().into_iter().flatten().filter_map(N::len).max().unwrap_or(0);
        self.measured(shape.bounds([x0, y0], [cw, ch], cols_drawn, nrows));
        let mut problem = Ok(());
        for (r, row) in rows.enumerate() {
            let Some(row) = row.items() else {
                problem = problem.and(Err(format!("tilemap row {r} is not a list")));
                continue;
            };
            for (c, cell) in row.enumerate() {
                let mut flip = 0;
                let cr_len = cell.len();
                let src = if cell.is_null() {
                    None
                } else if let Some(s) = cell.as_str() {
                    if s.is_empty() {
                        None
                    } else {
                        match self.textures.region(&sheet, s) {
                            Ok(reg) => Some(reg.rect),
                            Err(e) => {
                                problem = problem.and(Err(format!("tilemap {name}: {e}")));
                                None
                            }
                        }
                    }
                } else if let Some(n) = cell.as_f64() {
                    match (Some(n as i64), tile, cols) {
                        (Some(i), _, _) if i < 0 => None,
                        (Some(i), Some([tw, th]), Some(cols)) => {
                            Some([(i % cols) as f32 * tw, (i / cols) as f32 * th, tw, th])
                        }
                        _ => {
                            problem = problem.and(Err("tilemap: index cells need tile: [w h]".into()));
                            None
                        }
                    }
                } else if cr_len == Some(2) || cr_len == Some(3) {
                    let cr = |i: usize| cell.at(i);
                    match (cr(0).and_then(N::as_f64), cr(1).and_then(N::as_f64), tile) {
                        (Some(c), Some(r), Some([tw, th])) if cr_len == Some(2) || cr(2).and_then(N::as_u64).is_some() => {
                            flip = cr(2).and_then(N::as_u64).unwrap_or(0);
                            Some([c.floor() as f32 * tw, r.floor() as f32 * th, tw, th])
                        }
                        (Some(_), Some(_), None) => {
                            problem = problem.and(Err("tilemap: [col row] cells need tile: [w h]".into()));
                            None
                        }
                        _ => {
                            problem = problem.and(Err(format!("tilemap: bad cell {}", cell.to_json())));
                            None
                        }
                    }
                } else if cell.is_map() {
                    match (cell.get("region").and_then(N::as_str), cell.get("flip").map(N::as_u64)) {
                        (Some(""), _) => None,
                        (Some(s), None | Some(Some(_))) => {
                            flip = cell.get("flip").and_then(N::as_u64).unwrap_or(0);
                            match self.textures.region(&sheet, s) {
                                Ok(reg) => Some(reg.rect),
                                Err(e) => {
                                    problem = problem.and(Err(format!("tilemap {name}: {e}")));
                                    None
                                }
                            }
                        }
                        _ => {
                            problem = problem.and(Err(format!("tilemap: bad cell {}", cell.to_json())));
                            None
                        }
                    }
                } else {
                    problem = problem.and(Err(format!("tilemap: bad cell {}", cell.to_json())));
                    None
                };
                let Some([rx, ry, rw, rh]) = src else { continue };
                let ([x, y], qh) = match shape {
                    TileShape::Square => ([x0 + c as f32 * cw, y0 + r as f32 * ch], ch),
                    _ => {
                        let [x, y] = shape.cell([x0, y0], [cw, ch], c, r);
                        let qh = if rw > 0.0 { rh * cw / rw } else { ch };
                        ([x, y + ch - qh], qh)
                    }
                };
                let (mut u0, mut v0, mut u1, mut v1) = (rx / sw, ry / sh, (rx + rw) / sw, (ry + rh) / sh);
                if flip & 1 != 0 {
                    (u0, u1) = (u1, u0);
                }
                if flip & 2 != 0 {
                    (v0, v1) = (v1, v0);
                }
                self.quad_filtered(
                    tex,
                    [[x, y], [x + cw, y], [x + cw, y + qh], [x, y + qh]],
                    [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
                    color,
                    linear,
                );
            }
        }
        problem
    }
}

/// How a tilemap lays out its cells: `shape:` square (the default),
/// isometric or staggered.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum TileShape {
    Square,
    Isometric,
    Staggered,
}

impl TileShape {
    pub(super) fn of<'v, N: Node<'v>>(cmd: N) -> Result<Self, String> {
        match cmd.get("shape").filter(|v| !v.is_null()) {
            None => Ok(Self::Square),
            Some(v) => match v.as_str() {
                Some("square") => Ok(Self::Square),
                Some("isometric") => Ok(Self::Isometric),
                Some("staggered") => Ok(Self::Staggered),
                _ => Err(format!("tilemap shape: {} is not square, isometric or staggered", v.to_json())),
            },
        }
    }

    /// The top-left corner of cell (c, r)'s box.
    pub(super) fn cell(self, [x0, y0]: [f32; 2], [w, h]: [f32; 2], c: usize, r: usize) -> [f32; 2] {
        let (c, r) = (c as f32, r as f32);
        match self {
            Self::Square => [x0 + c * w, y0 + r * h],
            Self::Isometric => [x0 + (c - r) * w / 2.0, y0 + (c + r) * h / 2.0],
            Self::Staggered => [x0 + c * w + if r as usize % 2 == 1 { w / 2.0 } else { 0.0 }, y0 + r * h / 2.0],
        }
    }

    /// The box [x y w h] that cols x rows cells cover.
    pub(super) fn bounds(self, [x0, y0]: [f32; 2], [w, h]: [f32; 2], cols: usize, rows: usize) -> [f32; 4] {
        let (c, r) = (cols as f32, rows as f32);
        match self {
            Self::Square => [x0, y0, c * w, r * h],
            _ if cols == 0 || rows == 0 => [x0, y0, 0.0, 0.0],
            Self::Isometric => [x0 - (r - 1.0) * w / 2.0, y0, (c + r) * w / 2.0, (c + r) * h / 2.0],
            Self::Staggered => [x0, y0, c * w + if rows > 1 { w / 2.0 } else { 0.0 }, (r + 1.0) * h / 2.0],
        }
    }
}
