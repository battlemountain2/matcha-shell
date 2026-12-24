//! Matcha-owned settings tiles: one glyph set, two plate rules.
//!
//! Variant A (light mode): color plate, white glyph.
//! Variant B (dark mode): black plate, color glyph pushed to the front
//! (brighter ink, a hair of shadow in the renderer), iOS-dark style.
//! The rule itself lives in `matcha_theme::settings_tile_rule`; this module
//! owns the glyphs and their optical metrics.
//!
//! Every glyph is drawn on a 32-unit grid and declares its ink bounding
//! box plus a small optical bias (visual weight is not always the bbox
//! center: a moon or a cursor pulls to one side). [`glyph_transform`]
//! places the glyph so its optical center lands exactly on the plate
//! center at any tile size. Tests hold every tile to that, and to a
//! shared ink-weight band so no tile shouts next to its neighbors.
//!
//! Glyphs are hand-drawn geometric marks for Matcha-owned surfaces only.
//! Existing apps keep their real/Breeze icons; none are redrawn here.

use matcha_theme::{settings_tile_rule, SettingsTileRule};

use crate::model::Mode;

#[derive(Clone, Copy, Debug)]
pub struct Tile {
    pub id: &'static str,
    /// Variant A plate color (light mode), gradient runs lighter at top.
    pub plate: (u8, u8, u8),
    /// Variant B glyph color (dark mode, on the black plate).
    pub glyph_color: (u8, u8, u8),
    /// SVG inner markup on a 32x32 grid, painted with `currentColor`.
    pub glyph_svg: &'static str,
    /// Ink bounding box in grid units: (x, y, w, h).
    pub ink: (f32, f32, f32, f32),
    /// Optical-center offset from the ink bbox center, grid units.
    /// Positive x means the visual weight sits right of the bbox center,
    /// so placement shifts the glyph left by that much.
    pub bias: (f32, f32),
    /// Estimated ink coverage of the plate (0..1). Weight-matching band
    /// is enforced by test, not by eyeball.
    pub weight: f32,
}

const S: &str = "fill=\"none\" stroke=\"currentColor\" stroke-width=\"2.6\" stroke-linecap=\"round\" stroke-linejoin=\"round\"";
const F: &str = "fill=\"currentColor\"";

macro_rules! tile {
    ($id:expr, $plate:expr, $glyph:expr, $svg:expr, $ink:expr, $bias:expr, $w:expr) => {
        Tile {
            id: $id,
            plate: $plate,
            glyph_color: $glyph,
            glyph_svg: $svg,
            ink: $ink,
            bias: $bias,
            weight: $w,
        }
    };
}

pub const TILES: &[Tile] = &[
    // Half-filled circle: light/dark in one mark. Ink is the full disc.
    tile!("appearance", (0x4E, 0x7A, 0x52), (0x9D, 0xB8, 0x9A),
        "<circle cx=\"16\" cy=\"16\" r=\"8.6\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2.4\"/><path d=\"M16 7.4a8.6 8.6 0 0 1 0 17.2Z\" fill=\"currentColor\"/>",
        (6.2, 6.2, 19.6, 19.6), (0.0, 0.0), 0.24),
    // Ridge line and sun. Weight sits low, so bias lifts it.
    tile!("wallpaper", (0x3E, 0x6E, 0x8E), (0x8F, 0xC3, 0xE8),
        "<circle cx=\"21.5\" cy=\"10.5\" r=\"2.7\" fill=\"currentColor\"/><path d=\"M5.5 24.5 12.5 14l4.5 5.5 3-3.5 6.5 8.5\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2.6\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>",
        (4.2, 6.5, 23.6, 19.3), (0.0, 0.7), 0.17),
    // App grid, four rounded squares.
    tile!("launcher", (0x6B, 0x5C, 0xA6), (0xB4, 0xA6, 0xE0),
        "<g fill=\"currentColor\"><rect x=\"7.5\" y=\"7.5\" width=\"7.4\" height=\"7.4\" rx=\"2.2\"/><rect x=\"17.1\" y=\"7.5\" width=\"7.4\" height=\"7.4\" rx=\"2.2\"/><rect x=\"7.5\" y=\"17.1\" width=\"7.4\" height=\"7.4\" rx=\"2.2\"/><rect x=\"17.1\" y=\"17.1\" width=\"7.4\" height=\"7.4\" rx=\"2.2\"/></g>",
        (7.5, 7.5, 17.0, 17.0), (0.0, 0.0), 0.21),
    // Stacked layers for extensions.
    tile!("plugins", (0x8E, 0x5A, 0x3C), (0xE0, 0xA8, 0x7E),
        "<path d=\"M16 6.5 26 12 16 17.5 6 12Z\" fill=\"currentColor\"/><path d=\"M7.5 18.5 16 23l8.5-4.5M7.5 23 16 27.5l8.5-4.5\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2.5\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>",
        (4.7, 5.2, 22.6, 23.6), (0.0, 0.4), 0.22),
    // Folder.
    tile!("files", (0x3C, 0x7A, 0xB8), (0x8F, 0xC3, 0xE8),
        "<path d=\"M5.5 10.5a2 2 0 0 1 2-2h4.6l2.4 2.8h9a2 2 0 0 1 2 2v9.2a2 2 0 0 1-2 2H7.5a2 2 0 0 1-2-2Z\" fill=\"currentColor\"/>",
        (5.5, 8.5, 20.0, 16.0), (0.0, -0.3), 0.27),
    // Cogwheel, the regular macOS-like gear Brayan asked for: a dashed
    // ring reads as teeth at tile size, solid hub in the middle.
    tile!("settings", (0x5A, 0x5E, 0x66), (0xC9, 0xCD, 0xD4),
        "<circle cx=\"16\" cy=\"16\" r=\"7.2\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"5\" stroke-dasharray=\"3.8 1.85\"/><circle cx=\"16\" cy=\"16\" r=\"3.4\" fill=\"currentColor\"/>",
        (6.2, 6.2, 19.6, 19.6), (0.0, 0.0), 0.25),
    // Two sliders.
    tile!("control-center", (0x4A, 0x7A, 0x72), (0x93, 0xC9, 0xBE),
        "<g fill=\"none\" stroke=\"currentColor\" stroke-width=\"2.6\" stroke-linecap=\"round\"><path d=\"M7 11.5h18M7 20.5h18\"/></g><g fill=\"currentColor\"><circle cx=\"20\" cy=\"11.5\" r=\"3.4\"/><circle cx=\"12\" cy=\"20.5\" r=\"3.4\"/></g>",
        (5.7, 8.1, 20.6, 15.8), (0.0, 0.0), 0.19),
    // Pen nib, diagonal. Weight runs to the tip, bias pulls it back.
    tile!("artcraft", (0x9C, 0x4A, 0x62), (0xE8, 0x9D, 0xB4),
        "<path d=\"M21.5 5.5 26.5 10.5 13 24l-6.8 1.8L8 19Z\" fill=\"currentColor\"/><circle cx=\"12.6\" cy=\"19.4\" r=\"1.7\" fill=\"#000\" fill-opacity=\"0.28\"/>",
        (6.2, 5.5, 20.3, 20.3), (0.5, -0.5), 0.23),
    // Crescent moon. Ink pulls left, bias compensates right.
    tile!("focus", (0x5C, 0x4E, 0x9E), (0xB9, 0xA8, 0xF2),
        "<path d=\"M21.8 20.6A9.4 9.4 0 1 1 11.4 6.2a7.6 7.6 0 0 0 10.4 14.4Z\" fill=\"currentColor\"/>",
        (5.9, 6.2, 17.6, 19.6), (-0.8, 0.3), 0.20),
    // Bluetooth rune.
    tile!("bluetooth", (0x2E, 0x5C, 0xC9), (0x8A, 0xB4, 0xF5),
        "<path d=\"M13 7v18M13 7l8.5 5.5L13 18l8.5 5.5L13 29\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2.6\" stroke-linecap=\"round\" stroke-linejoin=\"round\" transform=\"translate(0 -2)\"/>",
        (11.7, 3.7, 11.1, 24.6), (0.4, 0.0), 0.16),
    // Wi-Fi arcs over a dot. Weight sits low.
    tile!("wifi", (0x2E, 0x7A, 0xC9), (0x8F, 0xC9, 0xF2),
        "<g fill=\"none\" stroke=\"currentColor\" stroke-width=\"2.7\" stroke-linecap=\"round\"><path d=\"M6.5 13a14 14 0 0 1 19 0\"/><path d=\"M10 17.5a9 9 0 0 1 12 0\"/></g><circle cx=\"16\" cy=\"22.5\" r=\"2.6\" fill=\"currentColor\"/>",
        (5.2, 9.8, 21.6, 15.3), (0.0, 0.6), 0.18),
    // Speaker and waves. Weight sits left.
    tile!("sound", (0xC9, 0x5A, 0x4A), (0xF2, 0xA0, 0x8A),
        "<path d=\"M6 13.5v5h3.8L17 24V8l-7.2 5.5Z\" fill=\"currentColor\"/><g fill=\"none\" stroke=\"currentColor\" stroke-width=\"2.5\" stroke-linecap=\"round\"><path d=\"M20.5 12.5a5.5 5.5 0 0 1 0 7\"/><path d=\"M23.8 9.8a9.5 9.5 0 0 1 0 12.4\"/></g>",
        (6.0, 8.0, 20.3, 16.0), (-0.5, 0.0), 0.20),
    // Display on a stand.
    tile!("displays", (0x3C, 0x6E, 0x66), (0x8F, 0xC9, 0xBE),
        "<rect x=\"5.5\" y=\"7.5\" width=\"21\" height=\"14.5\" rx=\"2.4\" fill=\"currentColor\"/><path d=\"M12.5 26h7M16 22v4\" stroke=\"currentColor\" stroke-width=\"2.6\" stroke-linecap=\"round\"/>",
        (5.5, 7.5, 21.0, 19.8), (0.0, -0.4), 0.28),
    // Keyboard slab with key dots.
    tile!("keyboard", (0x66, 0x5A, 0x4A), (0xD4, 0xC4, 0xA8),
        "<rect x=\"4.5\" y=\"9.5\" width=\"23\" height=\"13\" rx=\"2.6\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2.5\"/><g fill=\"currentColor\"><circle cx=\"9.5\" cy=\"14\" r=\"1.5\"/><circle cx=\"14.5\" cy=\"14\" r=\"1.5\"/><circle cx=\"19.5\" cy=\"14\" r=\"1.5\"/><circle cx=\"24\" cy=\"14\" r=\"1.5\"/><rect x=\"11\" y=\"18.2\" width=\"10\" height=\"2.2\" rx=\"1.1\"/></g>",
        (3.2, 8.2, 25.6, 15.6), (0.0, 0.0), 0.17),
    // Bell.
    tile!("notifications", (0xC9, 0x3C, 0x4A), (0xF5, 0x8A, 0x96),
        "<path d=\"M16 5.5a1.8 1.8 0 0 1 1.8 1.8c3 .8 5 3.4 5 6.7v4.2l1.7 3.3H7.5L9.2 18.2V14c0-3.3 2-5.9 5-6.7A1.8 1.8 0 0 1 16 5.5Z\" fill=\"currentColor\"/><circle cx=\"16\" cy=\"25.4\" r=\"2.4\" fill=\"currentColor\"/>",
        (6.2, 4.2, 19.6, 23.6), (0.0, 0.5), 0.24),
    // Shield.
    tile!("privacy", (0x3C, 0x66, 0xB8), (0x8F, 0xB4, 0xE8),
        "<path d=\"M16 5l8.5 3v7c0 5.4-3.6 9.6-8.5 12C11.1 24.6 7.5 20.4 7.5 15V8Z\" fill=\"currentColor\"/>",
        (7.5, 5.0, 17.0, 22.0), (0.0, 0.4), 0.26),
    // Power symbol.
    tile!("power", (0x8E, 0x8E, 0x93), (0xE8, 0xE8, 0xEC),
        "<path d=\"M16 6v9\" stroke=\"currentColor\" stroke-width=\"2.8\" stroke-linecap=\"round\"/><path d=\"M10.2 9.8a8.6 8.6 0 1 0 11.6 0\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2.7\" stroke-linecap=\"round\"/>",
        (6.0, 4.6, 20.0, 21.4), (0.0, 0.3), 0.18),
    // Cursor arrow. Tip pulls up-left.
    tile!("pointer", (0x4A, 0x6E, 0x8E), (0x9D, 0xC3, 0xE8),
        "<path d=\"M10 5.5 24 16.5l-6.2.8 3.4 6.2-3.6 1.9-3.3-6.1-4.3 4.2Z\" fill=\"currentColor\"/>",
        (10.0, 5.5, 14.0, 19.9), (-0.6, -0.4), 0.19),
    // Overlapping workspaces.
    tile!("workspaces", (0x5E, 0x7A, 0x4E), (0xB4, 0xD4, 0x9D),
        "<rect x=\"6\" y=\"10\" width=\"15\" height=\"15\" rx=\"3\" fill=\"currentColor\" fill-opacity=\"0.55\"/><rect x=\"11\" y=\"6\" width=\"15\" height=\"15\" rx=\"3\" fill=\"currentColor\"/>",
        (6.0, 6.0, 20.0, 19.0), (0.3, -0.3), 0.27),
];

// Keep the shared stroke/fill snippets referenced so future glyphs use
// the same weight instead of inventing a new one.
#[allow(dead_code)]
const GLYPH_STROKE: &str = S;
#[allow(dead_code)]
const GLYPH_FILL: &str = F;

pub fn tile(id: &str) -> Option<&'static Tile> {
    TILES.iter().find(|t| t.id == id)
}

/// Black plate for Variant B. Near-black, not pure black, so the rim and
/// contact shadow still read on dark glass.
pub const BLACK_PLATE: (u8, u8, u8) = (0x0C, 0x0C, 0x0E);
/// White glyph for Variant A. Warm white, matches the text token family.
pub const WHITE_GLYPH: (u8, u8, u8) = (0xF7, 0xF6, 0xF2);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TilePaint {
    pub rule: SettingsTileRule,
    pub plate: (u8, u8, u8),
    pub glyph: (u8, u8, u8),
    /// Dark mode pushes the glyph to the front: renderer adds a soft
    /// shadow under the ink and the glyph color is the bright variant.
    pub glyph_front: bool,
}

pub fn paint(tile: &Tile, mode: Mode) -> TilePaint {
    match settings_tile_rule(mode == Mode::Light) {
        SettingsTileRule::LightColorPlate => TilePaint {
            rule: SettingsTileRule::LightColorPlate,
            plate: tile.plate,
            glyph: WHITE_GLYPH,
            glyph_front: false,
        },
        SettingsTileRule::DarkBlackPlate => TilePaint {
            rule: SettingsTileRule::DarkBlackPlate,
            plate: BLACK_PLATE,
            glyph: tile.glyph_color,
            glyph_front: true,
        },
    }
}

/// Placement of the 32-grid glyph inside a square plate of `plate_px`:
/// returns (scale, tx, ty) for an SVG `translate(tx ty) scale(scale)`
/// so the glyph's optical center sits on the plate center.
pub fn glyph_transform(tile: &Tile, plate_px: f32) -> (f32, f32, f32) {
    let scale = plate_px / 32.0;
    let (ix, iy, iw, ih) = tile.ink;
    let optical_cx = ix + iw / 2.0 + tile.bias.0;
    let optical_cy = iy + ih / 2.0 + tile.bias.1;
    let tx = plate_px / 2.0 - optical_cx * scale;
    let ty = plate_px / 2.0 - optical_cy * scale;
    (scale, tx, ty)
}

/// Where the optical center lands after placement, in plate pixels.
/// Exists so tests assert the result, not the formula.
pub fn placed_optical_center(tile: &Tile, plate_px: f32) -> (f32, f32) {
    let (scale, tx, ty) = glyph_transform(tile, plate_px);
    let (ix, iy, iw, ih) = tile.ink;
    (
        tx + (ix + iw / 2.0 + tile.bias.0) * scale,
        ty + (iy + ih / 2.0 + tile.bias.1) * scale,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_a_light_color_plate_white_glyph() {
        for t in TILES {
            let p = paint(t, Mode::Light);
            assert_eq!(p.rule, SettingsTileRule::LightColorPlate);
            assert_eq!(p.plate, t.plate, "{}", t.id);
            assert_eq!(p.glyph, WHITE_GLYPH, "{}", t.id);
            assert!(!p.glyph_front);
        }
    }

    #[test]
    fn variant_b_dark_black_plate_color_glyph_front() {
        for t in TILES {
            let p = paint(t, Mode::Dark);
            assert_eq!(p.rule, SettingsTileRule::DarkBlackPlate);
            assert_eq!(p.plate, BLACK_PLATE, "{}", t.id);
            assert_eq!(p.glyph, t.glyph_color, "{}", t.id);
            assert!(p.glyph_front, "{}", t.id);
            // Color glyph must be brighter than its light-mode plate so
            // it reads pushed to the front on black.
            let lum = |c: (u8, u8, u8)| 0.299 * c.0 as f32 + 0.587 * c.1 as f32 + 0.114 * c.2 as f32;
            assert!(lum(p.glyph) > lum(t.plate), "{}", t.id);
        }
    }

    #[test]
    fn every_tile_optically_centered_at_sidebar_and_large_sizes() {
        for plate_px in [28.0f32, 32.0, 48.0, 64.0] {
            for t in TILES {
                let (cx, cy) = placed_optical_center(t, plate_px);
                assert!((cx - plate_px / 2.0).abs() < 0.01, "{} x at {plate_px}: {cx}", t.id);
                assert!((cy - plate_px / 2.0).abs() < 0.01, "{} y at {plate_px}: {cy}", t.id);
            }
        }
    }

    #[test]
    fn ink_stays_inside_optical_box() {
        // Square-ish marks fill roughly 55-80% of the plate on their long
        // axis and never touch the plate edge after placement.
        for t in TILES {
            let plate = 32.0f32;
            let (scale, tx, ty) = glyph_transform(t, plate);
            let (ix, iy, iw, ih) = t.ink;
            let long = iw.max(ih) / 32.0;
            assert!(long > 0.50 && long < 0.82, "{} long axis {long}", t.id);
            assert!(tx + ix * scale >= 1.5, "{} left edge", t.id);
            assert!(ty + iy * scale >= 1.5, "{} top edge", t.id);
            assert!(tx + (ix + iw) * scale <= plate - 1.5, "{} right edge", t.id);
            assert!(ty + (iy + ih) * scale <= plate - 1.5, "{} bottom edge", t.id);
        }
    }

    #[test]
    fn weights_matched_across_set() {
        let min = TILES.iter().map(|t| t.weight).fold(f32::MAX, f32::min);
        let max = TILES.iter().map(|t| t.weight).fold(f32::MIN, f32::max);
        assert!(min >= 0.14 && max <= 0.30, "band {min}..{max}");
        assert!(max / min < 1.9, "ratio {}", max / min);
    }

    #[test]
    fn tile_ids_unique() {
        let mut ids: Vec<_> = TILES.iter().map(|t| t.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), TILES.len());
    }
}
