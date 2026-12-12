//! Media viewer zoom and panning, ported from `Media::View::OverlayWidget`
//! (`zoomIn`, `zoomOut`, `zoomReset`, `setZoomLevel`, `snapXY`, and
//! `resizeContentByScreenSize`).
//!
//! Zoom levels are integers: level `z >= 0` scales by `z + 1` and `z < 0` by
//! `1 / (1 - z)`, up to `kMaxZoomLevel` (x8) either way. [`ZOOM_TO_SCREEN`] is
//! the fractional level that fits the content into the available area.

/// `kZoomToScreenLevel` and `kMaxZoomLevel`.
pub(crate) const ZOOM_TO_SCREEN: i32 = 1024;
const MAX_ZOOM: i32 = 7;
/// Lines GPUI reports for one wheel notch (`SPI_GETWHEELSCROLLLINES`, 3 by default).
pub(crate) fn wheel_lines_per_notch() -> f32 {
    static LINES: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *LINES.get_or_init(|| {
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                SPI_GETWHEELSCROLLLINES, SystemParametersInfoW,
            };
            let mut lines = 0u32;
            // SAFETY: SPI_GETWHEELSCROLLLINES writes one u32 into `lines`.
            let ok = unsafe {
                SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, (&raw mut lines).cast(), 0)
            } != 0;
            if ok && lines > 0 && lines != u32::MAX {
                return lines as f32;
            }
        }
        3.
    })
}

/// `mediaviewDeltaFromLastAction`: a press that moves less is still a click.
const DRAG_THRESHOLD: f32 = 5.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub(crate) fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

#[derive(Clone, Copy, Debug)]
struct Drag {
    start: (f32, f32),
    origin: (f32, f32),
    moved: bool,
}

/// The zoom, position, and drag state of the content shown in the viewer.
#[derive(Debug, Default)]
pub(crate) struct ViewerZoom {
    key: Option<u64>,
    natural: (f32, f32),
    /// The area the content fits into at [`ZOOM_TO_SCREEN`].
    available: Rect,
    /// The whole viewer, which bounds panning.
    outer: Rect,
    zoom: i32,
    full: f32,
    /// Top-left of the content.
    x: f32,
    y: f32,
    drag: Option<Drag>,
    wheel: f32,
}

/// Scale factor of a zoom level.
fn scale_of(level: f32) -> f32 {
    if level >= 0. {
        level + 1.
    } else {
        1. / (1. - level)
    }
}

/// `countZoomFor`: the level that fits `natural` into the outer size.
fn fit_level(natural: (f32, f32), outer_w: f32, outer_h: f32) -> f32 {
    let mut result = outer_w / natural.0;
    if natural.1 * result > outer_h {
        result = outer_h / natural.1;
    }
    if result >= 1. {
        result - 1.
    } else {
        1. - 1. / result
    }
}

impl ViewerZoom {
    fn level(&self) -> f32 {
        if self.zoom == ZOOM_TO_SCREEN {
            self.full
        } else {
            self.zoom as f32
        }
    }

    fn size(&self) -> (f32, f32) {
        let scale = scale_of(self.level());
        (
            (self.natural.0 * scale).round(),
            (self.natural.1 * scale).round(),
        )
    }

    /// Lays out `natural`-sized content identified by `key` and returns its rect.
    /// New content starts at its own size, or fitted when it is larger than the
    /// available area (`resizeContentByScreenSize`).
    pub(crate) fn layout(
        &mut self,
        key: u64,
        natural: (f32, f32),
        available: Rect,
        outer: Rect,
    ) -> Rect {
        if natural.0 <= 0. || natural.1 <= 0. || available.w <= 0. || available.h <= 0. {
            return Rect::default();
        }
        let changed = self.key != Some(key) || self.natural != natural;
        let resized = self.available != available || self.outer != outer;
        self.available = available;
        self.outer = outer;
        self.full = fit_level(natural, available.w, available.h);
        if changed {
            self.key = Some(key);
            self.natural = natural;
            self.drag = None;
            self.wheel = 0.;
            self.zoom = if natural.0 > available.w || natural.1 > available.h {
                ZOOM_TO_SCREEN
            } else {
                0
            };
        }
        if changed || resized {
            let (w, h) = self.size();
            self.x = available.x + (available.w - w) / 2.;
            self.y = available.y + (available.h - h) / 2.;
        }
        self.snap();
        self.rect()
    }

    pub(crate) fn rect(&self) -> Rect {
        let (w, h) = self.size();
        Rect {
            x: self.x.round(),
            y: self.y.round(),
            w,
            h,
        }
    }

    /// Whether the content is larger than the viewer.
    #[cfg(test)]
    fn zoomed(&self) -> bool {
        let (w, h) = self.size();
        w > self.outer.w || h > self.outer.h
    }

    /// `snapXY`: content that fits the available area stays centered in it;
    /// larger content moves freely inside the viewer, and content larger than
    /// the viewer always covers it edge to edge (no strip left under a video
    /// when it is panned to the bottom).
    fn snap(&mut self) {
        fn axis(position: f32, size: f32, available: (f32, f32), outer: (f32, f32)) -> f32 {
            let (start, length) = outer;
            if size <= available.1 {
                available.0 + (available.1 - size) / 2.
            } else if size <= length {
                position.clamp(start, start + length - size)
            } else {
                position.clamp(start + length - size, start)
            }
        }
        let (w, h) = self.size();
        let (available, outer) = (self.available, self.outer);
        self.x = axis(self.x, w, (available.x, available.w), (outer.x, outer.w));
        self.y = axis(self.y, h, (available.y, available.h), (outer.y, outer.h));
    }

    /// `setZoomLevel`: keeps the content point under `anchor` in place.
    fn set_level(&mut self, level: i32, anchor: Option<(f32, f32)>) {
        if self.key.is_none() || level == self.zoom {
            return;
        }
        let anchor = anchor.unwrap_or((
            self.outer.x + self.outer.w / 2.,
            self.available.y + self.available.h / 2.,
        ));
        let old = scale_of(self.level());
        self.zoom = level;
        let ratio = scale_of(self.level()) / old;
        self.x = anchor.0 + (self.x - anchor.0) * ratio;
        self.y = anchor.1 + (self.y - anchor.1) * ratio;
        self.snap();
    }

    /// `zoomUpdate`: never shrink the content below one pixel per side.
    fn update_level(&mut self, mut level: i32, anchor: Option<(f32, f32)>) {
        if level != ZOOM_TO_SCREEN {
            while level < 0 && (1 - level) as f32 > self.natural.0.min(self.natural.1) {
                level += 1;
            }
        }
        self.set_level(level, anchor);
    }

    pub(crate) fn zoom_in(&mut self, anchor: Option<(f32, f32)>) {
        let full = self.full;
        let mut level = self.zoom;
        if level == ZOOM_TO_SCREEN {
            if full.ceil() as i32 <= MAX_ZOOM {
                level = full.ceil() as i32;
            }
        } else if (level as f32) < full
            && ((level + 1) as f32 > full || (full > MAX_ZOOM as f32 && level == MAX_ZOOM))
        {
            level = ZOOM_TO_SCREEN;
        } else if level < MAX_ZOOM {
            level += 1;
        }
        self.update_level(level, anchor);
    }

    pub(crate) fn zoom_out(&mut self, anchor: Option<(f32, f32)>) {
        let full = self.full;
        let mut level = self.zoom;
        if level == ZOOM_TO_SCREEN {
            if full.floor() as i32 >= -MAX_ZOOM {
                level = full.floor() as i32;
            }
        } else if (level as f32) > full
            && (((level - 1) as f32) < full || (full < -MAX_ZOOM as f32 && level == -MAX_ZOOM))
        {
            level = ZOOM_TO_SCREEN;
        } else if level > -MAX_ZOOM {
            level -= 1;
        }
        self.update_level(level, anchor);
    }

    /// `zoomReset`: toggles between the actual size and the fitted size.
    pub(crate) fn zoom_reset(&mut self) {
        let full = self.full;
        let level = if self.zoom == 0 {
            if full.floor() == full.ceil() && (full.round() as i32).abs() <= MAX_ZOOM {
                full.round() as i32
            } else {
                ZOOM_TO_SCREEN
            }
        } else {
            0
        };
        self.update_level(level, None);
    }

    /// Accumulates wheel steps (`QWheelEvent::DefaultDeltasPerStep`, one notch
    /// per line) and returns whole notches, positive when scrolling up.
    pub(crate) fn wheel_steps(&mut self, lines: f32) -> i32 {
        self.wheel += lines;
        let steps = self.wheel.trunc();
        self.wheel -= steps;
        steps as i32
    }

    pub(crate) fn press(&mut self, x: f32, y: f32) {
        self.drag = Some(Drag {
            start: (x, y),
            origin: (self.x, self.y),
            moved: false,
        });
    }

    /// Pans zoomed content while the button is held. Returns whether it moved.
    pub(crate) fn drag_to(&mut self, x: f32, y: f32) -> bool {
        let Some(drag) = self.drag.as_mut() else {
            return false;
        };
        let (dx, dy) = (x - drag.start.0, y - drag.start.1);
        if !drag.moved && dx.abs() + dy.abs() < DRAG_THRESHOLD {
            return false;
        }
        drag.moved = true;
        let origin = drag.origin;
        self.x = origin.0 + dx;
        self.y = origin.1 + dy;
        self.snap();
        true
    }

    /// Ends a press. Returns `true` when it was a click rather than a drag.
    pub(crate) fn release(&mut self) -> bool {
        self.drag.take().is_none_or(|drag| !drag.moved)
    }

    /// Forgets the content so the next layout starts fresh.
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::{Rect, ViewerZoom, ZOOM_TO_SCREEN, fit_level, scale_of};

    const OUTER: Rect = Rect {
        x: 0.,
        y: 0.,
        w: 1000.,
        h: 800.,
    };

    #[test]
    fn levels_scale_like_overlay_widget() {
        assert_eq!(scale_of(0.), 1.);
        assert_eq!(scale_of(1.), 2.);
        assert_eq!(scale_of(-1.), 0.5);
        assert_eq!(fit_level((500., 400.), 1000., 800.), 1.);
        assert_eq!(fit_level((2000., 1600.), 1000., 800.), -1.);
    }

    #[test]
    fn small_content_starts_at_actual_size_and_large_content_fits() {
        let mut zoom = ViewerZoom::default();
        let small = zoom.layout(1, (400., 300.), OUTER, OUTER);
        assert_eq!(
            small,
            Rect {
                x: 300.,
                y: 250.,
                w: 400.,
                h: 300.
            }
        );
        assert!(!zoom.zoomed());
        let large = zoom.layout(2, (4000., 2000.), OUTER, OUTER);
        assert_eq!((large.w, large.h), (1000., 500.));
        assert_eq!(zoom.zoom, ZOOM_TO_SCREEN);
    }

    #[test]
    fn zooming_keeps_the_anchor_and_reset_toggles_actual_size() {
        let mut zoom = ViewerZoom::default();
        zoom.layout(1, (400., 300.), OUTER, OUTER);
        zoom.zoom_in(Some((500., 400.)));
        assert_eq!(
            zoom.rect(),
            Rect {
                x: 100.,
                y: 100.,
                w: 800.,
                h: 600.
            }
        );
        // Full fit is 1000/400 - 1 = 1.5, so the next step fits the screen.
        zoom.zoom_in(None);
        assert_eq!(zoom.zoom, ZOOM_TO_SCREEN);
        zoom.zoom_in(None);
        assert_eq!(zoom.zoom, 2);
        assert!(zoom.zoomed());
        zoom.zoom_reset();
        assert_eq!(zoom.zoom, 0);
        zoom.zoom_out(None);
        assert_eq!(zoom.rect().w, 200.);
    }

    #[test]
    fn panning_needs_a_drag_and_stays_inside_the_viewer() {
        let mut zoom = ViewerZoom::default();
        zoom.layout(1, (400., 300.), OUTER, OUTER);
        zoom.press(10., 10.);
        assert!(!zoom.drag_to(12., 11.));
        assert!(zoom.release());
        for _ in 0..3 {
            zoom.zoom_in(None);
        }
        let before = zoom.rect();
        zoom.press(500., 400.);
        assert!(zoom.drag_to(5000., 5000.));
        assert!(!zoom.release());
        let after = zoom.rect();
        assert_eq!((after.x, after.y), (0., 0.));
        assert!(after.x > before.x);
    }

    #[test]
    fn zoomed_video_reaches_the_bottom_edge_above_the_controller_area() {
        let mut zoom = ViewerZoom::default();
        let available = Rect {
            x: 0.,
            y: 11.,
            w: 1000.,
            h: 705.,
        };
        zoom.layout(1, (800., 600.), available, OUTER);
        assert_eq!(zoom.rect().y, (11. + (705. - 600.) / 2.0_f32).round());
        // Fit to the available area, then x2: taller than the whole viewer.
        zoom.zoom_in(None);
        assert_eq!(zoom.rect().y + zoom.rect().h, 11. + 705.);
        zoom.zoom_in(None);
        zoom.press(500., 400.);
        zoom.drag_to(500., -5000.);
        zoom.release();
        let rect = zoom.rect();
        assert_eq!(rect.y + rect.h, OUTER.h);
        zoom.press(500., 400.);
        zoom.drag_to(500., 5000.);
        assert_eq!(zoom.rect().y, 0.);
    }

    #[test]
    fn wheel_notches_accumulate() {
        let mut zoom = ViewerZoom::default();
        assert_eq!(zoom.wheel_steps(0.5), 0);
        assert_eq!(zoom.wheel_steps(0.6), 1);
        assert_eq!(zoom.wheel_steps(-2.), -1);
    }
}
