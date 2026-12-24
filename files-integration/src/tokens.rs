//! Shared visual tokens for the Files integration surfaces.
//!
//! Values mirror `files-hermes/tokens/matcha-tokens.json` (the one token
//! source for Files) and `~/workspace/design-brief-pack/TOKENS.md`.
//! This crate does not own tokens; it records the ones its models and
//! renders depend on so tests can pin them.

/// Glass sidebar alpha. Brayan's pick; deepest tint in the window.
pub const SIDEBAR_ALPHA: f32 = 0.62;
/// Glass header alpha (frosted chrome).
pub const HEADER_ALPHA: f32 = 0.88;
/// The file list is content, not chrome: fully opaque.
pub const LIST_ALPHA: f32 = 1.0;
/// Floating panel alpha (Quick Look frame, share sheet).
pub const PANEL_ALPHA: f32 = 0.88;
/// Compositor blur radius, owned by Umbriel, never by the app.
pub const BLUR_PX: u32 = 52;

pub const FONT_UI: &str = "Geist";
pub const FONT_MONO: &str = "Maple Mono";

pub const RADIUS_CONTROL: u32 = 8;
pub const RADIUS_CARD: u32 = 12;
pub const RADIUS_WINDOW: u32 = 16;
pub const RADIUS_PANEL: u32 = 24;

/// Quick Look zoom-from-file duration (TOKENS.md motion scale).
pub const QUICKLOOK_ZOOM_MS: u32 = 200;
/// Menu / popover duration (Convert popover, Mod+K actions).
pub const POPOVER_MS: u32 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    Sidebar,
    Header,
    List,
    Panel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlassMode {
    Glass,
    Solid,
}

/// Glass is only ever alpha *with* confirmed compositor blur.
/// Alpha-without-blur is never a state: until Umbriel acks blur regions
/// for the toplevel, and whenever the user asks for solid, reduce
/// transparency, or game mode is on, every region renders solid.
pub fn resolve_glass(
    blur_acked: bool,
    solid_toggle: bool,
    reduce_transparency: bool,
    game_mode: bool,
) -> GlassMode {
    if blur_acked && !solid_toggle && !reduce_transparency && !game_mode {
        GlassMode::Glass
    } else {
        GlassMode::Solid
    }
}

pub fn alpha_for(region: Region, mode: GlassMode) -> f32 {
    match mode {
        GlassMode::Solid => 1.0,
        GlassMode::Glass => match region {
            Region::Sidebar => SIDEBAR_ALPHA,
            Region::Header => HEADER_ALPHA,
            Region::List => LIST_ALPHA,
            Region::Panel => PANEL_ALPHA,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_alphas_are_the_locked_values() {
        assert_eq!(alpha_for(Region::Sidebar, GlassMode::Glass), 0.62);
        assert_eq!(alpha_for(Region::Header, GlassMode::Glass), 0.88);
        assert_eq!(alpha_for(Region::List, GlassMode::Glass), 1.0);
        assert_eq!(alpha_for(Region::Panel, GlassMode::Glass), 0.88);
    }

    #[test]
    fn no_blur_ack_means_solid_never_alpha_alone() {
        assert_eq!(resolve_glass(false, false, false, false), GlassMode::Solid);
        for region in [Region::Sidebar, Region::Header, Region::List, Region::Panel] {
            assert_eq!(alpha_for(region, GlassMode::Solid), 1.0);
        }
    }

    #[test]
    fn user_and_game_mode_overrides_force_solid() {
        assert_eq!(resolve_glass(true, false, false, false), GlassMode::Glass);
        assert_eq!(resolve_glass(true, true, false, false), GlassMode::Solid);
        assert_eq!(resolve_glass(true, false, true, false), GlassMode::Solid);
        assert_eq!(resolve_glass(true, false, false, true), GlassMode::Solid);
    }
}
