//! Matcha Shell desktop surfaces, piece 1: pure models.
//!
//! Control center, notification stacks, calendar panel, sound switcher,
//! overview placeholder, and the tray/status ownership rule (menu bar
//! owns status, dock is pinned + window apps only).
//!
//! Std-only, no rendering, no IPC: state machines + layout geometry that
//! shell-renderer draws and the daemon feeds. Calibrated tokens: glass
//! opacity 0.76, Geist UI, Maple Mono numbers, control center 420px.

pub mod calendar;
pub mod control_center;
pub mod geometry;
pub mod notifications;
pub mod overview;
pub mod probe;
pub mod sound;
pub mod system_controls;
pub mod tokens;
pub mod tray;

#[cfg(test)]
mod tests {
    use crate::tokens::*;

    #[test]
    fn locked_tokens() {
        // Brayan 2026-12-24: 0.88 too opaque vs Raycast; mirrored at 0.76.
        assert_eq!(GLASS_OPACITY, 0.76);
        assert!((f32::from(GLASS_ALPHA) / 255.0 - 0.76).abs() < 0.002);
        assert_eq!(SOLID_OPACITY, 1.0);
        assert!(PANEL_CARD_ALPHA <= 0.06);
        assert_eq!(PANEL_SELECTION_ALPHA, 0.10);
        assert_eq!(BAR_SCRIM_ALPHA, 0.32);
        assert_eq!(FONT_UI, "Geist");
        assert_eq!(FONT_MONO, "Maple Mono");
        assert_eq!(metric::CONTROL_CENTER_WIDTH, 420.0);
        assert_eq!(BLUR_PANEL_PX, 52.0);
    }

    #[test]
    fn focus_and_dnd_are_the_same_switch() {
        // Control center Focus drives notification DND; one flag, wired
        // by the daemon, semantics pinned here.
        let mut cc = crate::control_center::ControlCenter::default();
        let mut nc = crate::notifications::NotificationCenter::new();
        cc.toggle(crate::control_center::Tile::Focus);
        nc.set_do_not_disturb(cc.focus);
        let (_, p) = nc.post("Mail", "x", "y", 0, vec![]);
        assert_eq!(p, crate::notifications::Presentation::Stored);
    }
}
