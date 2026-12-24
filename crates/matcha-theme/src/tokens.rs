//! GENERATED from tokens/tokens.toml by tools/gen_tokens.py. DO NOT EDIT.

pub const GLASS_OPACITY: f32 = 0.88;
/// round(GLASS_OPACITY * 255); alpha byte for glass surfaces.
pub const GLASS_ALPHA: u8 = 224;
pub const GLASS_OPACITY_TOGGLE: bool = true;
pub const BLUR_PANEL_PX: f32 = 52.0;
pub const BLUR_SIDEBAR_PX: f32 = 44.0;
pub const GLASS_SATURATE: f32 = 1.2;
pub const DOCK_MAGNIFICATION_PEAK: f32 = 1.4;
pub const DOCK_MAGNIFICATION_SIGMA_PX: f32 = 60.0;

/// Dark palette colors the shell consumes, as (r, g, b).
pub mod dark {
    pub const GLASS_PANEL: (u8, u8, u8) = (0x23, 0x25, 0x29); // #232529
    pub const GLASS_SIDEBAR: (u8, u8, u8) = (0x1E, 0x1F, 0x23); // #1E1F23
    pub const GLASS_EDGE: (u8, u8, u8) = (0x4A, 0x4D, 0x52); // #4A4D52
    pub const TEXT_PRIMARY: (u8, u8, u8) = (0xF2, 0xEF, 0xE9); // #F2EFE9
    pub const TEXT_SECONDARY: (u8, u8, u8) = (0xB8, 0xB4, 0xAC); // #B8B4AC
    pub const ACCENT: (u8, u8, u8) = (0x9D, 0xB8, 0x9A); // #9DB89A
}

pub const RADIUS_LAUNCHER_PX: f32 = 28.0;
pub const RADIUS_DOCK_PX: f32 = 20.0;
pub const FONT_UI: &str = "Geist";
pub const FONT_MONO: &str = "Maple Mono";
