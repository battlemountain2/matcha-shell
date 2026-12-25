//! GENERATED from tokens/tokens.toml by tools/gen_tokens.py. DO NOT EDIT.
//! Glass levels calibrated to let backdrop blur and wallpaper hues read through
//! while keeping crisp dark contrast behind primary and secondary text.

/// Panel glass opacity calibrated against Raycast refs (`02-29-10.png`,
/// `02-32-47.png`) over busy wallpaper with sigma=16 / saturate=1.2 blur:
/// Iteration 1 (0.62 over #131417) washed slightly pale on bright cream walls.
/// Iteration 2 (0.68 over deeper #0E0F12) keeps dark areas obsidian, bright
/// walls smoky charcoal (~73-77 luminance vs Raycast ~51-62), vivid hue bleed,
/// and AA+ text contrast across both light and dark wallpapers.
pub const GLASS_OPACITY: f32 = 0.68;
/// round(GLASS_OPACITY * 255); alpha byte for glass surfaces.
pub const GLASS_ALPHA: u8 = 173;
/// Elevated floating popover/Mod+K glass opacity (translucent layered
/// glass so the underlying blurred launcher shows softly through).
pub const MODK_GLASS_OPACITY: f32 = 0.68;
/// round(MODK_GLASS_OPACITY * 255).
pub const MODK_GLASS_ALPHA: u8 = 173;
pub const GLASS_OPACITY_TOGGLE: bool = true;
/// Solid toggle remains fully opaque.
pub const SOLID_OPACITY: f32 = 1.0;
/// Inner cards/modules white wash over panel glass (<= 0.06 to avoid milky stacking).
pub const PANEL_CARD_ALPHA: f32 = 0.05;
/// Subtle rounded border hairline for cards/modules (whisper-quiet macOS edge).
pub const PANEL_CARD_BORDER_ALPHA: f32 = 0.075;
/// Outer specular hairline rim on floating panels.
pub const PANEL_RIM_ALPHA: f32 = 0.12;
/// Crisper outer specular hairline rim on elevated Mod+K/popover glass.
pub const MODK_RIM_ALPHA: f32 = 0.22;
/// Selected row/item highlight over glass.
pub const PANEL_SELECTION_ALPHA: f32 = 0.11;
/// Primary panel divider hairline alpha.
pub const PANEL_HAIRLINE_ALPHA: f32 = 0.14;
/// Subtle metadata/row divider hairline alpha.
pub const PANEL_SUBTLE_HAIRLINE_ALPHA: f32 = 0.10;
/// Menu bar default scrim alpha (neutral near-black #0E0F12, zero olive cast,
/// calibrated to keep white glyphs crisp over bright walls).
pub const BAR_SCRIM_ALPHA: f32 = 0.38;
pub const BLUR_PANEL_PX: f32 = 52.0;
pub const BLUR_SIDEBAR_PX: f32 = 44.0;
pub const GLASS_SATURATE: f32 = 1.2;
pub const DOCK_MAGNIFICATION_PEAK: f32 = 1.4;
pub const DOCK_MAGNIFICATION_SIGMA_PX: f32 = 60.0;

/// Dark palette colors the shell consumes, as (r, g, b).
pub mod dark {
    pub const GLASS_PANEL: (u8, u8, u8) = (0x0E, 0x0F, 0x12); // #0E0F12 Raycast near-black
    pub const GLASS_SIDEBAR: (u8, u8, u8) = (0x0A, 0x0B, 0x0E); // #0A0B0E
    pub const GLASS_MODK: (u8, u8, u8) = (0x1A, 0x1C, 0x22); // #1A1C22 elevated layered glass
    pub const GLASS_EDGE: (u8, u8, u8) = (0x5A, 0x5E, 0x66); // #5A5E66
    pub const TEXT_PRIMARY: (u8, u8, u8) = (0xF2, 0xEF, 0xE9); // #F2EFE9
    pub const TEXT_SECONDARY: (u8, u8, u8) = (0xC2, 0xC0, 0xBA); // #C2C0BA
    pub const ACCENT: (u8, u8, u8) = (0x9D, 0xB8, 0x9A); // #9DB89A
}

pub const RADIUS_LAUNCHER_PX: f32 = 28.0;
pub const RADIUS_DOCK_PX: f32 = 20.0;
pub const FONT_UI: &str = "Geist";
pub const FONT_MONO: &str = "Maple Mono";
