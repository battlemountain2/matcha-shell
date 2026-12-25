//! Mirrored from crates/matcha-theme tokens (single source there).
//! Duplicated as constants so this crate stays std-only and dependency-free;
//! tests pin the calibrated values so drift fails loudly.
//! Polish round iter 3: calibrated to Raycast near-black #0E0F12 at 0.68
//! panel glass, 0.56 layered Mod+K glass (#1A1C22), 0.38 bar scrim.

pub const GLASS_OPACITY: f32 = 0.68;
pub const GLASS_ALPHA: u8 = 173; // round(0.68 * 255)
pub const MODK_GLASS_OPACITY: f32 = 0.68;
pub const MODK_GLASS_ALPHA: u8 = 173; // round(0.68 * 255)
pub const SOLID_OPACITY: f32 = 1.0;
pub const PANEL_CARD_ALPHA: f32 = 0.05;
pub const PANEL_CARD_BORDER_ALPHA: f32 = 0.075;
pub const PANEL_RIM_ALPHA: f32 = 0.12;
pub const MODK_RIM_ALPHA: f32 = 0.22;
pub const PANEL_SELECTION_ALPHA: f32 = 0.11;
pub const PANEL_HAIRLINE_ALPHA: f32 = 0.14;
pub const PANEL_SUBTLE_HAIRLINE_ALPHA: f32 = 0.10;
pub const BAR_SCRIM_ALPHA: f32 = 0.38;
pub const BLUR_PANEL_PX: f32 = 52.0; // compositor-side (Umbriel)
pub const FONT_UI: &str = "Geist";
pub const FONT_MONO: &str = "Maple Mono";

pub mod dark {
    pub const GLASS_PANEL: (u8, u8, u8) = (0x0E, 0x0F, 0x12);
    pub const GLASS_MODK: (u8, u8, u8) = (0x1A, 0x1C, 0x22);
    pub const GLASS_EDGE: (u8, u8, u8) = (0x5A, 0x5E, 0x66);
    pub const TEXT_PRIMARY: (u8, u8, u8) = (0xF2, 0xEF, 0xE9);
    pub const TEXT_SECONDARY: (u8, u8, u8) = (0xC2, 0xC0, 0xBA);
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
