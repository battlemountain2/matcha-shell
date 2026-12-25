//! Mirrored from crates/matcha-theme tokens (single source there).
//! Duplicated as constants so this crate stays std-only and dependency-free;
//! tests pin the calibrated values so drift fails loudly.
//! Brayan 2026-12-24: 0.88 too opaque vs Raycast; calibrated to 0.76 panel glass.

pub const GLASS_OPACITY: f32 = 0.76;
pub const GLASS_ALPHA: u8 = 194; // round(0.76 * 255)
pub const SOLID_OPACITY: f32 = 1.0;
pub const PANEL_CARD_ALPHA: f32 = 0.05;
pub const PANEL_CARD_BORDER_ALPHA: f32 = 0.10;
pub const PANEL_SELECTION_ALPHA: f32 = 0.10;
pub const PANEL_HAIRLINE_ALPHA: f32 = 0.18;
pub const PANEL_SUBTLE_HAIRLINE_ALPHA: f32 = 0.14;
pub const BAR_SCRIM_ALPHA: f32 = 0.32;
pub const BLUR_PANEL_PX: f32 = 52.0; // compositor-side (Umbriel)
pub const FONT_UI: &str = "Geist";
pub const FONT_MONO: &str = "Maple Mono";

pub mod dark {
    pub const GLASS_PANEL: (u8, u8, u8) = (0x23, 0x25, 0x29);
    pub const GLASS_EDGE: (u8, u8, u8) = (0x4A, 0x4D, 0x52);
    pub const TEXT_PRIMARY: (u8, u8, u8) = (0xF2, 0xEF, 0xE9);
    pub const TEXT_SECONDARY: (u8, u8, u8) = (0xB8, 0xB4, 0xAC);
    pub const ACCENT: (u8, u8, u8) = (0x9D, 0xB8, 0x9A);
}

/// Shared panel metrics. One spacing scale across every surface.
pub mod metric {
    pub const PAD: f32 = 16.0;
    pub const GAP: f32 = 12.0;
    pub const RADIUS_PANEL: f32 = 24.0;
    pub const RADIUS_CARD: f32 = 18.0;
    pub const RADIUS_TILE: f32 = 18.0;
    /// Control center locked width: Mac-like, a little smaller than macOS.
    pub const CONTROL_CENTER_WIDTH: f32 = 420.0;
    pub const NOTIFICATION_WIDTH: f32 = 380.0;
    pub const CALENDAR_WIDTH: f32 = 360.0;
    pub const SOUND_WIDTH: f32 = 380.0;
}
