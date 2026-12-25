//! Frame-callback-paced launcher presentation animations.
//!
//! Pure timing/interpolation state machine (zero Wayland/GPU dependency) so
//! curve endpoints, reduced-motion snapping, and dirty-only idle settle are
//! unit-testable. Applied to `matcha_render::Surface` in `shell-ui` before
//! presenting; never allocates or redraws once settled.
//!
//! Spec (Raycast/macOS feel):
//! - Panel open:  160 ms spring ease-out, alpha 0->1, scale 0.965->1.0, rise +12px->0
//! - Panel close: 120 ms cubic ease-out,  alpha 1->0, scale 1.0->0.975, drop 0->+8px
//! - Mod+K open:  130 ms spring ease-out, alpha 0->1, scale 0.97->1.0,  slide +10px->0
//! - Selection:    95 ms cubic ease-out,  y glides to target row rect (snaps <0.25px)
//! - Page switch: 140 ms cubic ease-out,  alpha 0.25->1, x nudge ±10px->0
//! - Reduced motion (`MATCHA_REDUCED_MOTION=1` or flag): instant endpoint snap, zero active frames.

use matcha_render::{QuadKind, Surface};
use std::time::{Duration, Instant};

pub const OPEN_DURATION: Duration = Duration::from_millis(160);
pub const CLOSE_DURATION: Duration = Duration::from_millis(120);
pub const MODK_DURATION: Duration = Duration::from_millis(130);
pub const SELECTION_DURATION: Duration = Duration::from_millis(95);
pub const PAGE_DURATION: Duration = Duration::from_millis(140);

pub const OPEN_SCALE_FROM: f32 = 0.965;
pub const OPEN_RISE_PX: f32 = 12.0;
pub const CLOSE_SCALE_TO: f32 = 0.975;
pub const CLOSE_DROP_PX: f32 = 8.0;
pub const MODK_SCALE_FROM: f32 = 0.97;
pub const MODK_SLIDE_PX: f32 = 10.0;
pub const PAGE_NUDGE_PX: f32 = 10.0;

/// Smooth cubic ease-out: `0 -> 0`, `1 -> 1`, monotonic.
pub fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

/// Critically-slightly-underdamped spring ease-out: `0 -> 0`, `1 -> 1`
/// with a gentle ~0.8% Raycast settle around `t = 0.72` (never bouncy).
pub fn ease_out_spring(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 { return 0.0; }
    if t >= 1.0 { return 1.0; }
    // Normalize damped exponential cosine so f(0)=0, f(1)=1.
    let raw = |x: f32| 1.0 - (-7.0 * x).exp() * (3.6 * x).cos();
    let end = raw(1.0);
    raw(t) / end
}

/// Computed visual transform for a panel frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelTransform {
    pub alpha: f32,
    pub scale: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

impl PanelTransform {
    pub const IDENTITY: Self = Self { alpha: 1.0, scale: 1.0, offset_x: 0.0, offset_y: 0.0 };
    pub fn is_identity(self) -> bool {
        (self.alpha - 1.0).abs() < 1e-3
            && (self.scale - 1.0).abs() < 1e-3
            && self.offset_x.abs() < 0.1
            && self.offset_y.abs() < 0.1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelPhase {
    Idle,
    Opening(Instant),
    Closing(Instant),
}

#[derive(Clone, Copy, Debug)]
struct SelectionAnim {
    from_y: f32,
    to_y: f32,
    start: Instant,
}

#[derive(Clone, Copy, Debug)]
struct PageAnim {
    dir: f32, // +1.0 forward (enter subpage), -1.0 back
    start: Instant,
}

/// Tracks active launcher / Mod+K / selection / page transitions.
#[derive(Clone, Debug)]
pub struct LauncherMotion {
    pub reduced_motion: bool,
    panel: PanelPhase,
    modk_start: Option<Instant>,
    selection: Option<SelectionAnim>,
    last_sel_y: Option<f32>,
    page: Option<PageAnim>,
}

impl Default for LauncherMotion {
    fn default() -> Self {
        Self::new(env_reduced_motion())
    }
}

/// Read `MATCHA_REDUCED_MOTION` (honoring `1`/`true`/`yes`).
pub fn env_reduced_motion() -> bool {
    std::env::var("MATCHA_REDUCED_MOTION")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
}

impl LauncherMotion {
    pub fn new(reduced_motion: bool) -> Self {
        Self {
            reduced_motion,
            panel: PanelPhase::Idle,
            modk_start: None,
            selection: None,
            last_sel_y: None,
            page: None,
        }
    }

    pub fn trigger_open(&mut self, now: Instant) {
        self.last_sel_y = None;
        self.selection = None;
        self.page = None;
        if self.reduced_motion {
            self.panel = PanelPhase::Idle;
        } else {
            self.panel = PanelPhase::Opening(now);
        }
    }

    pub fn trigger_close(&mut self, now: Instant) {
        self.modk_start = None;
        if self.reduced_motion {
            self.panel = PanelPhase::Idle;
        } else {
            self.panel = PanelPhase::Closing(now);
        }
    }

    pub fn trigger_modk_open(&mut self, now: Instant) {
        self.modk_start = if self.reduced_motion { None } else { Some(now) };
    }

    pub fn trigger_modk_close(&mut self) {
        self.modk_start = None;
    }

    pub fn trigger_page(&mut self, forward: bool, now: Instant) {
        self.last_sel_y = None;
        self.selection = None;
        self.page = if self.reduced_motion {
            None
        } else {
            Some(PageAnim { dir: if forward { 1.0 } else { -1.0 }, start: now })
        };
    }

    /// Observe the current target selection row Y; if it moved, start a glide.
    pub fn update_selection_target(&mut self, target_y: Option<f32>, now: Instant) {
        let Some(to_y) = target_y else {
            self.last_sel_y = None;
            self.selection = None;
            return;
        };
        if self.reduced_motion {
            self.last_sel_y = Some(to_y);
            self.selection = None;
            return;
        }
        match self.last_sel_y {
            None => {
                self.last_sel_y = Some(to_y);
                self.selection = None;
            }
            Some(prev) if (prev - to_y).abs() > 0.5 => {
                let from_y = if self.selection.is_some() {
                    self.selection_y(prev, now)
                } else {
                    prev
                };
                self.last_sel_y = Some(to_y);
                self.selection = Some(SelectionAnim { from_y, to_y, start: now });
            }
            Some(_) => {}
        }
    }

    pub fn panel_transform(&self, now: Instant) -> PanelTransform {
        let mut tr = match self.panel {
            PanelPhase::Idle => PanelTransform::IDENTITY,
            PanelPhase::Opening(start) => {
                let t = (now.saturating_duration_since(start).as_secs_f32()
                    / OPEN_DURATION.as_secs_f32()).clamp(0.0, 1.0);
                let e = ease_out_spring(t);
                PanelTransform {
                    alpha: ease_out_cubic(t),
                    scale: OPEN_SCALE_FROM + (1.0 - OPEN_SCALE_FROM) * e,
                    offset_x: 0.0,
                    offset_y: OPEN_RISE_PX * (1.0 - e),
                }
            }
            PanelPhase::Closing(start) => {
                let t = (now.saturating_duration_since(start).as_secs_f32()
                    / CLOSE_DURATION.as_secs_f32()).clamp(0.0, 1.0);
                let e = ease_out_cubic(t);
                PanelTransform {
                    alpha: 1.0 - e,
                    scale: 1.0 + (CLOSE_SCALE_TO - 1.0) * e,
                    offset_x: 0.0,
                    offset_y: CLOSE_DROP_PX * e,
                }
            }
        };
        if let Some(pa) = self.page {
            let t = (now.saturating_duration_since(pa.start).as_secs_f32()
                / PAGE_DURATION.as_secs_f32()).clamp(0.0, 1.0);
            let e = ease_out_cubic(t);
            tr.alpha *= 0.25 + 0.75 * e;
            tr.offset_x += pa.dir * PAGE_NUDGE_PX * (1.0 - e);
        }
        tr
    }

    pub fn modk_transform(&self, now: Instant) -> PanelTransform {
        let Some(start) = self.modk_start else {
            return PanelTransform::IDENTITY;
        };
        let t = (now.saturating_duration_since(start).as_secs_f32()
            / MODK_DURATION.as_secs_f32()).clamp(0.0, 1.0);
        let e = ease_out_spring(t);
        PanelTransform {
            alpha: ease_out_cubic(t),
            scale: MODK_SCALE_FROM + (1.0 - MODK_SCALE_FROM) * e,
            offset_x: 0.0,
            offset_y: MODK_SLIDE_PX * (1.0 - e),
        }
    }

    pub fn selection_y(&self, target_y: f32, now: Instant) -> f32 {
        let Some(sa) = self.selection else { return target_y };
        let t = (now.saturating_duration_since(sa.start).as_secs_f32()
            / SELECTION_DURATION.as_secs_f32()).clamp(0.0, 1.0);
        let e = ease_out_cubic(t);
        let y = sa.from_y + (sa.to_y - sa.from_y) * e;
        if (target_y - y).abs() < 0.25 { target_y } else { y }
    }

    /// Prune finished transitions. Returns `true` if any transition is still active
    /// (meaning `shell-ui` should schedule one more frame-callback redraw).
    pub fn settle(&mut self, now: Instant) -> bool {
        if let PanelPhase::Opening(start) = self.panel {
            if now.saturating_duration_since(start) >= OPEN_DURATION {
                self.panel = PanelPhase::Idle;
            }
        }
        if let PanelPhase::Closing(start) = self.panel {
            if now.saturating_duration_since(start) >= CLOSE_DURATION {
                self.panel = PanelPhase::Idle;
            }
        }
        if let Some(start) = self.modk_start {
            if now.saturating_duration_since(start) >= MODK_DURATION {
                self.modk_start = None;
            }
        }
        if let Some(sa) = self.selection {
            if now.saturating_duration_since(sa.start) >= SELECTION_DURATION {
                self.selection = None;
            }
        }
        if let Some(pa) = self.page {
            if now.saturating_duration_since(pa.start) >= PAGE_DURATION {
                self.page = None;
            }
        }
        self.is_active()
    }

    pub fn is_active(&self) -> bool {
        !matches!(self.panel, PanelPhase::Idle)
            || self.modk_start.is_some()
            || self.selection.is_some()
            || self.page.is_some()
    }

    pub fn is_closing(&self) -> bool {
        matches!(self.panel, PanelPhase::Closing(_))
    }
}

/// Apply `PanelTransform` centered around the surface midpoint.
pub fn apply_panel_transform(surface: &mut Surface, tr: PanelTransform) {
    if tr.is_identity() {
        return;
    }
    let cx = surface.logical_size.0 * 0.5;
    let cy = surface.logical_size.1 * 0.5;
    surface.scale_about(cx, cy, tr.scale);
    if tr.offset_x.abs() >= 0.05 || tr.offset_y.abs() >= 0.05 {
        surface.offset(tr.offset_x, tr.offset_y);
    }
    surface.scale_alpha(tr.alpha);
}

/// Apply `PanelTransform` to a Mod+K overlay anchored at its bottom-right.
pub fn apply_modk_transform(overlay: &mut Surface, tr: PanelTransform) {
    if tr.is_identity() {
        return;
    }
    if let Some(r) = overlay.input_regions.first().copied() {
        overlay.scale_about(r.right(), r.bottom(), tr.scale);
    }
    if tr.offset_x.abs() >= 0.05 || tr.offset_y.abs() >= 0.05 {
        overlay.offset(tr.offset_x, tr.offset_y);
    }
    overlay.scale_alpha(tr.alpha);
}

/// Glide the first `QuadKind::Selection` quad on `surface` vertically toward
/// `motion.selection_y`. Safe no-op when no selection quad is present.
pub fn apply_selection_glide(motion: &mut LauncherMotion, surface: &mut Surface, now: Instant) {
    let Some(pos) = surface.quads.iter().position(|q| q.kind == QuadKind::Selection) else {
        motion.update_selection_target(None, now);
        return;
    };
    let target_y = surface.quads[pos].rect.y;
    motion.update_selection_target(Some(target_y), now);
    surface.quads[pos].rect.y = motion.selection_y(target_y, now);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_curves_hit_exact_endpoints() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert!(ease_out_cubic(0.5) > 0.5, "ease-out must decelerate");
        assert_eq!(ease_out_spring(0.0), 0.0);
        assert_eq!(ease_out_spring(1.0), 1.0);
        let mid = ease_out_spring(0.5);
        assert!(mid > 0.85 && mid < 1.08, "spring mid={mid}");
    }

    #[test]
    fn open_close_modk_selection_page_endpoints_and_settle() {
        let t0 = Instant::now();
        let mut m = LauncherMotion::new(false);
        assert!(!m.is_active());

        m.trigger_open(t0);
        assert!(m.is_active());
        let p0 = m.panel_transform(t0);
        assert_eq!(p0.alpha, 0.0);
        assert!((p0.scale - OPEN_SCALE_FROM).abs() < 1e-4);
        assert!((p0.offset_y - OPEN_RISE_PX).abs() < 1e-4);

        let p_end = m.panel_transform(t0 + OPEN_DURATION);
        assert!((p_end.alpha - 1.0).abs() < 1e-4);
        assert!((p_end.scale - 1.0).abs() < 1e-4);
        assert!(p_end.offset_y.abs() < 1e-4);
        assert!(!m.settle(t0 + OPEN_DURATION));

        m.trigger_modk_open(t0);
        let mk0 = m.modk_transform(t0);
        assert_eq!(mk0.alpha, 0.0);
        assert!((mk0.offset_y - MODK_SLIDE_PX).abs() < 1e-4);
        let mk1 = m.modk_transform(t0 + MODK_DURATION);
        assert!((mk1.alpha - 1.0).abs() < 1e-4);
        assert!(mk1.offset_y.abs() < 1e-4);
        assert!(!m.settle(t0 + MODK_DURATION));

        m.update_selection_target(Some(100.0), t0);
        m.update_selection_target(Some(144.0), t0);
        assert!((m.selection_y(144.0, t0) - 100.0).abs() < 1e-3);
        let smid = m.selection_y(144.0, t0 + Duration::from_millis(45));
        assert!(smid > 100.0 && smid < 144.0);
        assert_eq!(m.selection_y(144.0, t0 + SELECTION_DURATION), 144.0);
        assert!(!m.settle(t0 + SELECTION_DURATION));

        m.trigger_page(true, t0);
        let pg0 = m.panel_transform(t0);
        assert!((pg0.offset_x - PAGE_NUDGE_PX).abs() < 1e-4);
        assert!(pg0.alpha < 1.0);
        let pg1 = m.panel_transform(t0 + PAGE_DURATION);
        assert!(pg1.is_identity());
        assert!(!m.settle(t0 + PAGE_DURATION));

        m.trigger_close(t0);
        let c0 = m.panel_transform(t0);
        assert_eq!(c0.alpha, 1.0);
        let c1 = m.panel_transform(t0 + CLOSE_DURATION);
        assert_eq!(c1.alpha, 0.0);
        assert!((c1.offset_y - CLOSE_DROP_PX).abs() < 1e-4);
        assert!(!m.settle(t0 + CLOSE_DURATION));
    }

    #[test]
    fn reduced_motion_snaps_immediately_with_zero_frames() {
        let t0 = Instant::now();
        let mut m = LauncherMotion::new(true);
        m.trigger_open(t0);
        m.trigger_modk_open(t0);
        m.trigger_page(true, t0);
        m.update_selection_target(Some(100.0), t0);
        m.update_selection_target(Some(188.0), t0);
        assert!(!m.is_active());
        assert!(m.panel_transform(t0).is_identity());
        assert!(m.modk_transform(t0).is_identity());
        assert_eq!(m.selection_y(188.0, t0), 188.0);
    }
}
