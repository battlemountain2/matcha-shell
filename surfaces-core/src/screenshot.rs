//! Screenshot capture model: modes, destination, delay, region
//! geometry, toolbar layout. Pure state; shell-ui runs grim/slurp/
//! wl-copy. Geometry is symmetric (16px pads, centered toolbar) and
//! shared between scene builder and hit-testing so they cannot drift.

use crate::geometry::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureMode {
    FullScreen,
    Region,
    Window,
}
impl CaptureMode {
    pub const ALL: [CaptureMode; 3] = [Self::FullScreen, Self::Region, Self::Window];
    pub fn label(self) -> &'static str {
        match self {
            Self::FullScreen => "Full Screen",
            Self::Region => "Region",
            Self::Window => "Window",
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Self::FullScreen => "cc-screenshot.svg",
            Self::Region => "cc-overview.svg",
            Self::Window => "launcher-window.svg",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureDestination {
    Copy,
    Save,
    CopyAndSave,
}
impl CaptureDestination {
    pub const ALL: [CaptureDestination; 3] = [Self::Copy, Self::Save, Self::CopyAndSave];
    pub fn label(self) -> &'static str {
        match self {
            Self::Copy => "Copy",
            Self::Save => "Save",
            Self::CopyAndSave => "Copy + Save",
        }
    }
    pub fn copies(self) -> bool {
        matches!(self, Self::Copy | Self::CopyAndSave)
    }
    pub fn saves(self) -> bool {
        matches!(self, Self::Save | Self::CopyAndSave)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureOptions {
    pub mode: CaptureMode,
    pub destination: CaptureDestination,
    pub delay_secs: u32,
    /// Include the pointer (grim -c).
    pub include_cursor: bool,
}
impl Default for CaptureOptions {
    fn default() -> Self {
        Self {
            mode: CaptureMode::Region,
            destination: CaptureDestination::CopyAndSave,
            delay_secs: 0,
            include_cursor: false,
        }
    }
}
impl CaptureOptions {
    pub fn cycle_delay(&mut self) {
        self.delay_secs = match self.delay_secs {
            0 => 3,
            3 => 5,
            _ => 0,
        };
    }
    pub fn delay_label(&self) -> String {
        if self.delay_secs == 0 {
            "No delay".into()
        } else {
            format!("{}s delay", self.delay_secs)
        }
    }
}

/// A selected region in logical px (grim geometry string form).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Region {
    /// Normalize a drag between two points; None below 4x4 (a click,
    /// not a selection).
    pub fn from_drag(x0: f32, y0: f32, x1: f32, y1: f32) -> Option<Region> {
        let r = Region {
            x: x0.min(x1),
            y: y0.min(y1),
            w: (x1 - x0).abs(),
            h: (y1 - y0).abs(),
        };
        (r.w >= 4.0 && r.h >= 4.0).then_some(r)
    }
    pub fn clamp_to(&self, surf_w: f32, surf_h: f32) -> Region {
        let x = self.x.clamp(0.0, surf_w);
        let y = self.y.clamp(0.0, surf_h);
        Region {
            x,
            y,
            w: self.w.min(surf_w - x).max(0.0),
            h: self.h.min(surf_h - y).max(0.0),
        }
    }
    /// grim/slurp geometry: "x,y wxh" in logical coordinates.
    pub fn geometry(&self) -> String {
        format!(
            "{},{} {}x{}",
            self.x.round() as i32,
            self.y.round() as i32,
            self.w.round() as i32,
            self.h.round() as i32
        )
    }
    pub fn size_label(&self) -> String {
        format!("{} × {}", self.w.round() as i32, self.h.round() as i32)
    }
    pub fn rect(&self) -> Rect {
        Rect::new(self.x, self.y, self.w, self.h)
    }
    /// Eight resize handles centered on edges/corners, 10px squares.
    pub fn handles(&self) -> [Rect; 8] {
        let (cx, cy) = (self.x + self.w / 2.0, self.y + self.h / 2.0);
        let pts = [
            (self.x, self.y),
            (cx, self.y),
            (self.x + self.w, self.y),
            (self.x + self.w, cy),
            (self.x + self.w, self.y + self.h),
            (cx, self.y + self.h),
            (self.x, self.y + self.h),
            (self.x, cy),
        ];
        pts.map(|(px, py)| Rect::new(px - 5.0, py - 5.0, 10.0, 10.0))
    }
}

/// Toolbar geometry: one centered glass bar, mode segments left,
/// destination + delay + capture right. Symmetric 16px inner pads.
pub const TOOLBAR_W: f32 = 800.0;
pub const TOOLBAR_H: f32 = 76.0;
pub const TOOLBAR_BOTTOM: f32 = 36.0;

pub fn toolbar_rect(surf_w: f32, surf_h: f32) -> Rect {
    let w = TOOLBAR_W.min(surf_w - 32.0).max(320.0);
    Rect::new(
        (surf_w - w) / 2.0,
        surf_h - TOOLBAR_BOTTOM - TOOLBAR_H,
        w,
        TOOLBAR_H,
    )
}

/// Segment rects inside the toolbar (relative to toolbar origin):
/// [Full, Region, Window] then [Copy, Save, Copy+Save] then delay,
/// then the Capture pill. Hit-testing uses these exact rects.
pub fn toolbar_segments(bar: Rect) -> Vec<(&'static str, Rect)> {
    let y = bar.y + 16.0;
    let h = 44.0;
    let mut out = Vec::new();
    let mut x = bar.x + 16.0;
    for (label, w) in [
        ("Full Screen", 104.0),
        ("Region", 76.0),
        ("Window", 84.0),
    ] {
        out.push((label, Rect::new(x, y, w, h)));
        x += w + 6.0;
    }
    x += 14.0; // group gap
    for (label, w) in [("Copy", 64.0), ("Save", 64.0), ("Copy + Save", 104.0)] {
        out.push((label, Rect::new(x, y, w, h)));
        x += w + 6.0;
    }
    // Capture pill pinned to the right 16px pad; delay sits before it.
    let capture = Rect::new(bar.right() - 16.0 - 108.0, y, 108.0, h);
    let delay = Rect::new(capture.x - 8.0 - 76.0, y, 76.0, h);
    out.push(("Delay", delay));
    out.push(("Capture", capture));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_drag_normalizes_and_rejects_clicks() {
        let r = Region::from_drag(300.0, 200.0, 100.0, 50.0).unwrap();
        assert_eq!((r.x, r.y, r.w, r.h), (100.0, 50.0, 200.0, 150.0));
        assert_eq!(r.geometry(), "100,50 200x150");
        assert!(Region::from_drag(10.0, 10.0, 12.0, 40.0).is_none());
        let c = Region { x: -20.0, y: 0.0, w: 5000.0, h: 100.0 }.clamp_to(1920.0, 1080.0);
        assert_eq!((c.x, c.w), (0.0, 1920.0));
    }

    #[test]
    fn toolbar_centered_symmetric_no_overlap() {
        let bar = toolbar_rect(1920.0, 1080.0);
        assert!((bar.center_x() - 960.0).abs() < 0.01, "toolbar optically centered");
        let segs = toolbar_segments(bar);
        assert_eq!(segs.len(), 8);
        assert_eq!(segs[0].1.x, bar.x + 16.0, "left pad 16");
        assert_eq!(segs.last().unwrap().1.right(), bar.right() - 16.0, "right pad 16");
        for pair in segs.windows(2) {
            assert!(pair[0].1.right() <= pair[1].1.x + 0.01, "overlap {pair:?}");
        }
        for (_, r) in &segs {
            assert_eq!(r.y, bar.y + 16.0);
            assert_eq!(r.bottom(), bar.bottom() - 16.0);
        }
    }

    #[test]
    fn options_cycle_and_destination_truth() {
        let mut o = CaptureOptions::default();
        assert!(o.destination.copies() && o.destination.saves());
        o.cycle_delay();
        assert_eq!(o.delay_secs, 3);
        o.cycle_delay();
        assert_eq!(o.delay_secs, 5);
        o.cycle_delay();
        assert_eq!(o.delay_secs, 0);
        assert!(!CaptureDestination::Save.copies());
        assert!(!CaptureDestination::Copy.saves());
    }
}
