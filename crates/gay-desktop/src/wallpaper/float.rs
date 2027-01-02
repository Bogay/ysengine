//! Where a floating window is (`window: {floating: true}`): a small layer surface above the
//! others, placed by its distance from the corner of its screen, which a window of its own can't be on
//! Wayland. Everything is in logical pixels; places are in the whole desktop's.

use smithay_client_toolkit as sctk;
use sctk::output::OutputInfo;
use sctk::shell::wlr_layer::LayerSurface;
use std::borrow::Cow;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::monitor::{MonitorHandleProvider, VideoMode};

/// The screen it is on.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Area {
    pub xy: (f64, f64),
    pub size: (f64, f64),
}

impl Area {
    pub fn of(o: &OutputInfo) -> Area {
        let pair = |(a, b): (i32, i32)| (f64::from(a), f64::from(b));
        let mode = o.modes.iter().find(|m| m.current).map(|m| (m.dimensions.0 / o.scale_factor.max(1), m.dimensions.1 / o.scale_factor.max(1)));
        Area { xy: pair(o.logical_position.unwrap_or(o.location)), size: pair(o.logical_size.or(mode).unwrap_or((0, 0))) }
    }
}

/// What the game asks of its floating window, and where that is now.
#[derive(Debug, Clone, Default)]
pub(super) struct Spot {
    /// Where its top left corner is; None until its screen is known.
    pub xy: Option<(f64, f64)>,
    pub size: (u32, u32),
    pub area: Area,
    pub click_through: bool,
    /// The part that gets the mouse, `[x y w h]` from its corner; all of it without.
    pub mouse_area: Option<[f64; 4]>,
    /// The game asked that the mouse takes hold of it.
    pub grab: bool,
    /// The mouse holds it here, from its corner.
    pub held: Option<(f64, f64)>,
    /// Asked for and not with the compositor yet.
    pub changed: bool,
}

impl Spot {
    pub fn new(size: (u32, u32)) -> Spot {
        Spot { size, ..Spot::default() }
    }

    /// On a screen: where it was, or in the middle when that is on another one.
    pub fn on(&mut self, area: Area) {
        (self.area, self.changed) = (area, true);
        if area.size == (0.0, 0.0) {
            // A screen that was just plugged in tells its size a little later.
            return;
        }
        let seen = self.xy.is_some_and(|(x, y)| {
            let (dx, dy) = (x - area.xy.0, y - area.xy.1);
            dx < area.size.0 && dy < area.size.1 && dx > -f64::from(self.size.0) && dy > -f64::from(self.size.1)
        });
        if !seen {
            let mid = |at: f64, whole: f64, own: u32| (at + (whole - f64::from(own)) / 2.0).round();
            self.xy = Some((mid(area.xy.0, area.size.0, self.size.0), mid(area.xy.1, area.size.1, self.size.1)));
        }
    }

    pub fn place(&mut self, xy: (f64, f64)) {
        // A drag wins: the game goes on placing it from where it thought it was.
        if self.held.is_none() && self.xy != Some(xy) {
            (self.xy, self.changed) = (Some(xy), true);
        }
    }

    /// The rectangles that get the mouse; None for all of it.
    pub fn touchable(&self) -> Option<Vec<[i32; 4]>> {
        if self.click_through { Some(vec![]) } else { self.mouse_area.map(|a| vec![a.map(|n| n.round() as i32)]) }
    }

    pub fn resize(&mut self, size: (u32, u32)) {
        let size = (size.0.max(1), size.1.max(1));
        self.changed |= self.size != size;
        self.size = size;
    }

    /// The mouse is at `at` from its corner and moved by `by`: while it is held, it follows, no
    /// further than the mouse can go.
    pub fn follow(&mut self, at: (f64, f64), by: (f64, f64)) {
        if std::mem::take(&mut self.grab) {
            self.held = Some(at);
        }
        if let (Some(h), Some(xy)) = (self.held, self.xy) && by != (0.0, 0.0) {
            let to = |xy: f64, h: f64, by: f64, at: f64, whole: f64| (xy + h + by).clamp(at, at + whole.max(0.0)) - h;
            let (a, size) = (self.area.xy, self.area.size);
            (self.xy, self.changed) = (Some((to(xy.0, h.0, by.0, a.0, size.0), to(xy.1, h.1, by.1, a.1, size.1))), true);
        }
    }

    /// Tell the compositor; it takes effect with the next frame.
    pub fn apply(&mut self, layer: &LayerSurface) {
        let xy = self.xy.unwrap_or(self.area.xy);
        layer.set_size(self.size.0, self.size.1);
        layer.set_margin((xy.1 - self.area.xy.1).round() as i32, 0, 0, (xy.0 - self.area.xy.0).round() as i32);
        self.changed = false;
    }
}

/// The screen of a floating window, as winit tells of one.
#[derive(Debug)]
pub(super) struct Screen {
    pub area: Area,
    pub factor: f64,
}

impl MonitorHandleProvider for Screen {
    fn id(&self) -> u128 { 0 }
    fn native_id(&self) -> u64 { 0 }
    fn name(&self) -> Option<Cow<'_, str>> { None }
    fn position(&self) -> Option<PhysicalPosition<i32>> {
        Some(PhysicalPosition::new((self.area.xy.0 * self.factor).round() as i32, (self.area.xy.1 * self.factor).round() as i32))
    }
    fn scale_factor(&self) -> f64 { self.factor }
    fn current_video_mode(&self) -> Option<VideoMode> {
        let size = PhysicalSize::new((self.area.size.0 * self.factor).round() as u32, (self.area.size.1 * self.factor).round() as u32);
        Some(VideoMode::new(size, None, None))
    }
    fn video_modes(&self) -> Box<dyn Iterator<Item = VideoMode>> { Box::new(self.current_video_mode().into_iter()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: Area = Area { xy: (0.0, 0.0), size: (1920.0, 1080.0) };
    const RIGHT: Area = Area { xy: (1920.0, 0.0), size: (1280.0, 720.0) };

    #[test]
    fn it_opens_in_the_middle_and_stays_where_it_is_while_its_screen_has_that_place() {
        let mut s = Spot::new((160, 160));
        s.on(Area::default());
        assert_eq!(s.xy, None);
        s.on(LEFT);
        assert_eq!(s.xy, Some((880.0, 460.0)));
        s.place((-100.0, 1000.0));
        s.on(LEFT);
        assert_eq!(s.xy, Some((-100.0, 1000.0)), "partly over the edge is still there");
        s.on(RIGHT);
        assert_eq!(s.xy, Some((2480.0, 280.0)));
    }

    #[test]
    fn the_mouse_reaches_the_part_the_game_says() {
        let mut s = Spot::new((280, 190));
        assert_eq!(s.touchable(), None);
        s.mouse_area = Some([90.0, 101.6, 100.0, 88.0]);
        assert_eq!(s.touchable(), Some(vec![[90, 102, 100, 88]]));
        s.click_through = true;
        assert_eq!(s.touchable(), Some(vec![]));
    }

    #[test]
    fn the_mouse_moves_it_while_it_holds_it_and_the_game_does_not() {
        let mut s = Spot::new((160, 160));
        s.on(LEFT);
        s.place((100.0, 100.0));
        s.follow((50.0, 50.0), (9.0, 9.0));
        assert_eq!(s.xy, Some((100.0, 100.0)), "nobody holds it");
        s.grab = true;
        s.follow((80.0, 80.0), (4.0, 0.0));
        s.follow((80.0, 80.0), (6.0, -5.0));
        s.place((0.0, 0.0));
        assert_eq!(s.xy, Some((110.0, 95.0)));
        s.follow((80.0, 80.0), (9000.0, 0.0));
        s.follow((80.0, 80.0), (-10.0, 0.0));
        assert_eq!(s.xy, Some((1830.0, 95.0)), "the mouse stops at the screen's edge");
        s.held = None;
        s.changed = false;
        s.place((1830.0, 95.0));
        assert!(!s.changed, "the same place again is no news");
    }
}
