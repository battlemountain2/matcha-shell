//! Layout geometry. All units are logical px. Renderers scale by DPI.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn right(&self) -> f32 { self.x + self.w }
    pub fn bottom(&self) -> f32 { self.y + self.h }
    pub fn center_x(&self) -> f32 { self.x + self.w / 2.0 }
    pub fn center_y(&self) -> f32 { self.y + self.h / 2.0 }
    /// Shrink symmetrically on both axes (keeps the rect centered).
    pub fn inset(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w - 2.0 * dx, self.h - 2.0 * dy)
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }
    pub fn overlaps(&self, other: &Rect) -> bool {
        self.x < other.right() && other.x < self.right()
            && self.y < other.bottom() && other.y < self.bottom()
    }
}

/// A square of `size` centered horizontally in `parent`, top at `y`.
/// Icon optical boxes are placed through this so centering is structural,
/// not eyeballed per tile.
pub fn centered_square(parent: Rect, size: f32, y: f32) -> Rect {
    Rect::new(parent.center_x() - size / 2.0, y, size, size)
}

/// Split `inner` into `n` equal columns separated by `gap`.
/// First column starts at inner.x, last ends exactly at inner.right().
pub fn columns(inner: Rect, n: usize, gap: f32) -> Vec<Rect> {
    assert!(n >= 1);
    let w = (inner.w - gap * (n as f32 - 1.0)) / n as f32;
    (0..n)
        .map(|i| Rect::new(inner.x + i as f32 * (w + gap), inner.y, w, inner.h))
        .collect()
}

pub fn clamp01(v: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_fill_inner_exactly() {
        let inner = Rect::new(16.0, 16.0, 388.0, 82.0);
        for n in 1..=4 {
            let cols = columns(inner, n, 12.0);
            assert_eq!(cols[0].x, inner.x);
            assert!((cols[n - 1].right() - inner.right()).abs() < 0.001);
            for pair in cols.windows(2) {
                assert!((pair[1].x - pair[0].right() - 12.0).abs() < 0.001);
                assert!(!pair[0].overlaps(&pair[1]));
            }
        }
    }

    #[test]
    fn centered_square_is_optically_centered() {
        let parent = Rect::new(16.0, 0.0, 121.333, 82.0);
        let icon = centered_square(parent, 38.0, 12.0);
        assert!((icon.center_x() - parent.center_x()).abs() < 0.001);
    }

    #[test]
    fn inset_stays_centered() {
        let r = Rect::new(0.0, 0.0, 380.0, 76.0);
        let i = r.inset(8.0, 0.0);
        assert!((i.center_x() - r.center_x()).abs() < 0.001);
    }

    #[test]
    fn clamp01_handles_nan_and_overflow() {
        assert_eq!(clamp01(f32::NAN), 0.0);
        assert_eq!(clamp01(1.7), 1.0);
        assert_eq!(clamp01(-0.2), 0.0);
    }
}
