//! Design tokens. Single source: tokens/tokens.toml at the repo root,
//! generated into src/tokens.rs, assets/tokens.css, assets/tokens.json by
//! tools/gen_tokens.py. Edit the TOML, never the generated files.
//! Dark first. Glass is frosted at fixed 0.88 opacity (toggle option),
//! blur 52px panel reference; content opaque.

pub mod tokens;
pub use tokens::*;

#[derive(Clone, Copy, Debug)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

pub struct Theme {
    pub glass_panel: Rgba,
    pub glass_sidebar: Rgba,
    pub glass_edge: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub accent_sage: Rgba,
    pub glass_opacity: f32,
    pub blur_panel_px: f32,   // compositor-side (Umbriel)
    pub blur_sidebar_px: f32, // secondary surfaces; explicit exception
    pub glass_saturate: f32,
    pub radius_launcher: f32,
    pub radius_dock: f32,
    pub font_ui: &'static str,
    pub font_mono: &'static str,
}

const fn rgba(rgb: (u8, u8, u8), alpha: u8) -> Rgba {
    Rgba(rgb.0, rgb.1, rgb.2, alpha)
}

pub const DARK: Theme = Theme {
    glass_panel: rgba(dark::GLASS_PANEL, GLASS_ALPHA),
    glass_sidebar: rgba(dark::GLASS_SIDEBAR, GLASS_ALPHA),
    glass_edge: rgba(dark::GLASS_EDGE, 255),
    text_primary: rgba(dark::TEXT_PRIMARY, 255),
    text_secondary: rgba(dark::TEXT_SECONDARY, 255),
    accent_sage: rgba(dark::ACCENT, 255),
    glass_opacity: GLASS_OPACITY,
    blur_panel_px: BLUR_PANEL_PX,
    blur_sidebar_px: BLUR_SIDEBAR_PX,
    glass_saturate: GLASS_SATURATE,
    radius_launcher: RADIUS_LAUNCHER_PX,
    radius_dock: RADIUS_DOCK_PX,
    font_ui: FONT_UI,
    font_mono: FONT_MONO,
};

/// Dock magnification: gaussian falloff around pointer x, peak locked at
/// 1.4. No window previews.
pub fn dock_scale(distance_px: f32) -> f32 {
    let sigma = DOCK_MAGNIFICATION_SIGMA_PX;
    1.0 + (DOCK_MAGNIFICATION_PEAK - 1.0)
        * (-(distance_px * distance_px) / (2.0 * sigma * sigma)).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locked_glass_tokens() {
        assert_eq!(GLASS_OPACITY, 0.88);
        assert_eq!(DARK.glass_opacity, 0.88);
        // Alpha byte is the nearest 8-bit step to 0.88.
        assert!((f32::from(GLASS_ALPHA) / 255.0 - 0.88).abs() < 0.002);
        assert_eq!(DARK.glass_panel.3, GLASS_ALPHA);
        assert_eq!(DARK.glass_sidebar.3, GLASS_ALPHA);
        assert_eq!(BLUR_PANEL_PX, 52.0);
        assert_eq!(DARK.blur_panel_px, 52.0);
    }

    #[test]
    fn magnification_peaks_at_locked_1_4() {
        assert!((dock_scale(0.0) - 1.4).abs() < 1e-6);
        assert!(dock_scale(0.0) > dock_scale(70.0));
        assert!(dock_scale(70.0) > dock_scale(210.0));
        assert!((dock_scale(10_000.0) - 1.0).abs() < 0.001);
        // Neighbors at one icon pitch (48px icon + 8px gap) still lift,
        // but stay well under the peak.
        let neighbor = dock_scale(56.0);
        assert!(neighbor > 1.2 && neighbor < 1.35, "neighbor {neighbor}");
    }
}
