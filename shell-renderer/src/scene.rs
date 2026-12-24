//! Scene builders: bar, dock, launcher draw lists in logical px.
//! Real text runs and real icon paths; no placeholder bars or tiles.
//! Existing apps keep their real/Breeze icons; Matcha-owned SVG only for
//! shell surfaces (launcher, settings, clipboard, control center, crafts).

use super::*;
use matcha_theme::DARK;
use std::path::PathBuf;

pub const BAR_H: f32 = 32.0;
pub const DOCK_ICON: f32 = 48.0;
pub const DOCK_GAP: f32 = 8.0;
pub const DOCK_PAD: f32 = 12.0;
pub const DOCK_SLAB_H: f32 = DOCK_ICON + 2.0 * DOCK_PAD; // 72
/// Transparent headroom above the slab so a 1.4x icon (67.2) + shadow
/// never clips. Input/blur regions exclude it (click-through, clear).
pub const DOCK_HEADROOM: f32 = 28.0;
pub const DOCK_BOTTOM_MARGIN: f32 = 10.0;
pub const LAUNCHER_W: f32 = 880.0;
pub const LAUNCHER_H: f32 = 560.0;

/// Icon roots. On matcha these resolve through the icon theme / desktop
/// entries; in the VM proof they point at the vendored Breeze 6.33 tree
/// and the Matcha-owned masters next to this crate.
pub fn breeze_icon(rel: &str) -> PathBuf {
    if let Ok(root) = std::env::var("MATCHA_BREEZE_ICONS") {
        return PathBuf::from(root).join(rel);
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../astra-icon-passes/breeze-6.33/icons").join(rel)
}
pub fn owned_icon(name: &str) -> PathBuf {
    if let Ok(root) = std::env::var("MATCHA_OWNED_ICONS") {
        return PathBuf::from(root).join(name);
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../icon-redo-owned/svg").join(name)
}

fn primary() -> Color { Color::from_rgba(DARK.text_primary) }
fn secondary() -> Color { Color::from_rgba(DARK.text_secondary) }

/// Menu bar: clear default = NO background quad, NO blur region (locked).
/// Tinted = glass slab + blur region. Input = menu/tray hitboxes only,
/// never the full strip. Exclusive zone 32. Tray glyphs are real Breeze
/// symbolic icons tinted to text color; clock is Maple Mono.
pub fn menu_bar(width: f32, tinted: bool, solid: bool) -> Surface {
    let mut s = Surface { logical_size: (width, BAR_H), exclusive_zone: 32, ..Default::default() };
    if tinted {
        let slab = Rect::new(0.0, 0.0, width, BAR_H);
        s.quads.push(Quad::new(slab, 0.0, glass_color(solid), QuadKind::Glass));
        if !solid { s.blur_regions.push(slab); }
    }
    // App name (semibold) + menus, left. Widths are generous hitboxes;
    // shaped text sits inside them.
    let menus: [(&str, f32, u16); 6] = [
        ("Files", 52.0, 600), ("File", 34.0, 400), ("Edit", 34.0, 400),
        ("View", 40.0, 400), ("Go", 28.0, 400), ("Window", 58.0, 400),
    ];
    let mut x = 14.0;
    for (label, w, weight) in menus {
        s.input_regions.push(Rect::new(x - 6.0, 2.0, w + 12.0, BAR_H - 4.0));
        s.texts.push(TextItem::new(x, 8.0, w + 8.0, label, 13.0, primary()).weight(weight));
        x += w + 18.0;
    }
    // Tray + clock, right.
    let clock = "Wed Dec 23  10:12 PM";
    let clock_w = 150.0;
    let mut rx = width - 14.0 - clock_w;
    s.input_regions.push(Rect::new(rx - 6.0, 2.0, clock_w + 12.0, BAR_H - 4.0));
    s.texts.push(TextItem::new(rx, 8.5, clock_w, clock, 12.5, primary()).mono().right());
    for rel in [
        "status/22/battery-100-symbolic.svg",
        "status/22/audio-volume-high-symbolic.svg",
        "status/22/network-wireless-connected-100-symbolic.svg",
    ] {
        rx -= 30.0;
        s.input_regions.push(Rect::new(rx - 4.0, 2.0, 26.0, BAR_H - 4.0));
        s.icons.push(
            IconItem::new(Rect::new(rx, 8.0, 16.0, 16.0), breeze_icon(rel))
                .tinted(primary()).headroom(1.4),
        );
    }
    // Control center (Matcha-owned) at the far right of the tray cluster.
    rx -= 32.0;
    s.input_regions.push(Rect::new(rx - 4.0, 2.0, 26.0, BAR_H - 4.0));
    s.icons.push(IconItem::new(
        Rect::new(rx, 7.0, 18.0, 18.0), owned_icon("control-center.svg"),
    ).headroom(1.4));
    s
}

pub struct DockApp {
    pub name: &'static str,
    pub icon: PathBuf,
    pub running: bool,
    pub progress: Option<f32>,
}

/// Proof dock set: Breeze icons for existing apps (stand-ins for the real
/// app icons on matcha), owned icons for shell surfaces.
pub fn proof_dock_apps() -> Vec<DockApp> {
    let app = |name, icon: PathBuf, running| DockApp { name, icon, running, progress: None };
    vec![
        app("Launcher", owned_icon("launcher.svg"), false),
        app("Files", breeze_icon("apps/48/system-file-manager.svg"), true),
        app("Browser", breeze_icon("apps/48/internet-web-browser.svg"), true),
        app("Terminal", breeze_icon("apps/48/utilities-terminal.svg"), true),
        app("Text Editor", breeze_icon("apps/48/kate.svg"), false),
        app("Music", breeze_icon("apps/48/amarok.svg"), true),
        app("Photos", breeze_icon("apps/48/gwenview.svg"), false),
        app("Archive", breeze_icon("apps/48/ark.svg"), false),
        app("Clipboard", owned_icon("clipboard.svg"), false),
        app("Settings", owned_icon("settings.svg"), false),
    ]
}

/// Dock: fixed slab, icons grow in place (centers at rest, peak 1.4),
/// overflow into headroom. Hidden = 2px trigger strip surface only.
/// Smart auto-hide exclusive zone 0; pinned 82. Icons rasterize at
/// ceil(48 * scale * 1.4) once (headroom), whatever the animation does.
pub fn dock(apps: &[DockApp], pointer_x: Option<f32>, visible: bool, pinned: bool, solid: bool) -> Surface {
    let n = apps.len().max(1) as f32;
    let slab_w = n * DOCK_ICON + (n - 1.0) * DOCK_GAP + 2.0 * DOCK_PAD;
    if !visible {
        return Surface {
            logical_size: (slab_w, 2.0),
            input_regions: vec![Rect::new(0.0, 0.0, slab_w, 2.0)],
            exclusive_zone: 0,
            ..Default::default()
        };
    }
    let surf_h = DOCK_HEADROOM + DOCK_SLAB_H;
    let slab = Rect::new(0.0, DOCK_HEADROOM, slab_w, DOCK_SLAB_H);
    let mut s = Surface {
        logical_size: (slab_w, surf_h),
        exclusive_zone: if pinned { (DOCK_SLAB_H + DOCK_BOTTOM_MARGIN) as i32 } else { 0 },
        input_regions: vec![slab],
        ..Default::default()
    };
    if !solid { s.blur_regions.push(slab.inset(2.0)); }
    s.quads.push(Quad::new(slab, DARK.radius_dock, glass_color(solid), QuadKind::Glass));
    let base_y = DOCK_HEADROOM + DOCK_PAD + DOCK_ICON;
    for (i, app) in apps.iter().enumerate() {
        let cx = DOCK_PAD + DOCK_ICON / 2.0 + i as f32 * (DOCK_ICON + DOCK_GAP);
        let scale = pointer_x.map_or(1.0, |px| dock_scale((px - cx).abs()));
        let size = DOCK_ICON * scale;
        let icon = Rect::new(cx - size / 2.0, base_y - size, size, size);
        // Raster key uses the rest size + 1.4 headroom, not animated size:
        // one texture per (icon, display scale), stable through magnification.
        let mut item = IconItem::new(icon, app.icon.clone()).headroom(1.4);
        item.raster_logical = DOCK_ICON;
        s.icons.push(item);
        if app.running {
            s.quads.push(Quad::new(Rect::new(cx - 2.0, base_y + 5.0, 4.0, 4.0), 2.0,
                                   primary().with_alpha(0.95), QuadKind::Dot));
        }
        if let Some(p) = app.progress {
            let w = DOCK_ICON * p.clamp(0.0, 1.0);
            s.quads.push(Quad::new(Rect::new(cx - DOCK_ICON / 2.0, base_y + 4.0, w, 3.0), 1.5,
                                   Color::from_rgba(DARK.accent_sage), QuadKind::Solid));
        }
    }
    s
}

/// Icon texture size needed at max magnification + fractional scale:
/// ceil(48 * 1.4 * scale). 68/84/101/135 at 1/1.25/1.5/2x.
pub fn dock_icon_texture_px(scale: f32) -> u32 {
    (DOCK_ICON * 1.4 * scale).ceil() as u32
}

pub struct LauncherRow {
    pub title: &'static str,
    pub subtitle: &'static str,
    pub icon: PathBuf,
}

pub fn proof_launcher_rows() -> Vec<LauncherRow> {
    vec![
        LauncherRow { title: "Files", subtitle: "Home folder",
                      icon: breeze_icon("apps/48/system-file-manager.svg") },
        LauncherRow { title: "Terminal", subtitle: "Ghostty",
                      icon: breeze_icon("apps/48/utilities-terminal.svg") },
        LauncherRow { title: "Settings", subtitle: "Appearance, displays, sound",
                      icon: owned_icon("settings.svg") },
        LauncherRow { title: "Clipboard", subtitle: "Recent copies",
                      icon: owned_icon("clipboard.svg") },
        LauncherRow { title: "PdfCraft", subtitle: "Open a PDF",
                      icon: owned_icon("pdfcraft.svg") },
    ]
}

pub fn proof_favorites() -> Vec<(&'static str, PathBuf)> {
    vec![
        ("Files", breeze_icon("apps/48/system-file-manager.svg")),
        ("Browser", breeze_icon("apps/48/internet-web-browser.svg")),
        ("Terminal", breeze_icon("apps/48/utilities-terminal.svg")),
        ("Music", breeze_icon("apps/48/amarok.svg")),
        ("Photos", breeze_icon("apps/48/gwenview.svg")),
        ("Settings", owned_icon("settings.svg")),
    ]
}

/// Launcher: Raycast language. One search field, quiet sections, favorites
/// row (real icons + names), airy two-line rows (default density), flat
/// selection wash, footer with one primary action + subtle Mod+K hint
/// ONLY on the first screen (locked: Mod+K, not Ctrl+K).
pub fn launcher(
    rows: &[LauncherRow],
    selected: usize,
    favorites: &[(&str, PathBuf)],
    first_screen: bool,
    solid: bool,
) -> Surface {
    let panel = Rect::new(0.0, 0.0, LAUNCHER_W, LAUNCHER_H);
    let mut s = Surface {
        logical_size: (LAUNCHER_W, LAUNCHER_H),
        exclusive_zone: -1,
        input_regions: vec![panel],
        ..Default::default()
    };
    if !solid { s.blur_regions.push(panel.inset(3.0)); }
    s.quads.push(Quad::new(panel, DARK.radius_launcher, glass_color(solid), QuadKind::Glass));
    // Search field
    s.quads.push(Quad::new(Rect::new(20.0, 18.0, LAUNCHER_W - 40.0, 52.0), 14.0,
                           Color::hex(0xffffff, 0.06), QuadKind::Solid));
    s.texts.push(TextItem::new(44.0, 33.0, 500.0, "Search apps and files", 17.0,
                               secondary().with_alpha(0.85)));
    let mut y = 86.0;
    if !favorites.is_empty() {
        s.texts.push(TextItem::new(24.0, y, 200.0, "Favorites", 12.0,
                                   secondary().with_alpha(0.9)).weight(500));
        y += 24.0;
        for (i, (name, icon)) in favorites.iter().take(6).enumerate() {
            let x = 24.0 + i as f32 * 76.0;
            s.icons.push(IconItem::new(Rect::new(x + 8.0, y, 44.0, 44.0), icon.clone())
                .headroom(1.4));
            s.texts.push(TextItem::new(x - 8.0, y + 48.0, 76.0, name, 11.5, secondary()).center());
        }
        y += 78.0;
    }
    s.texts.push(TextItem::new(24.0, y, 200.0, "Suggestions", 12.0,
                               secondary().with_alpha(0.9)).weight(500));
    y += 24.0;
    for (i, row) in rows.iter().enumerate() {
        if y + 52.0 > LAUNCHER_H - 56.0 { break; } // never under the footer
        let row_rect = Rect::new(12.0, y, LAUNCHER_W - 24.0, 52.0);
        if i == selected {
            s.quads.push(Quad::new(row_rect, 12.0, Color::hex(0xffffff, 0.09), QuadKind::Selection));
        }
        s.icons.push(IconItem::new(Rect::new(24.0, y + 6.0, 40.0, 40.0), row.icon.clone())
            .headroom(1.4));
        // Airy two-line row: title 15 medium, subtitle 12.5 secondary.
        s.texts.push(TextItem::new(78.0, y + 7.0, 600.0, row.title, 15.0, primary()).weight(500));
        s.texts.push(TextItem::new(78.0, y + 28.0, 600.0, row.subtitle, 12.5, secondary()));
        y += 54.0;
    }
    // Footer: primary action right, subtle Mod+K first screen only.
    let fy = LAUNCHER_H - 40.0;
    s.quads.push(Quad::new(Rect::new(0.0, fy - 8.0, LAUNCHER_W, 1.0), 0.0,
                           edge_color().with_alpha(0.35), QuadKind::Hairline));
    s.texts.push(TextItem::new(LAUNCHER_W - 174.0, fy + 2.0, 150.0, "Open  \u{21b5}", 13.0,
                               primary()).weight(500).right());
    if first_screen {
        s.texts.push(TextItem::new(24.0, fy + 3.0, 120.0, "Mod+K", 11.0,
                                   secondary().with_alpha(0.65)).mono());
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clear_bar_has_no_glass_no_blur_real_text_and_tray() {
        let s = menu_bar(1920.0, false, false);
        assert!(s.quads.iter().all(|q| q.kind != QuadKind::Glass));
        assert!(s.blur_regions.is_empty());
        assert_eq!(s.exclusive_zone, 32);
        let input_area: f32 = s.input_regions.iter().map(|r| r.w * r.h).sum();
        assert!(input_area < 1920.0 * BAR_H * 0.6, "input {input_area}");
        assert!(s.texts.iter().any(|t| t.text == "Files" && t.weight == 600));
        assert!(s.texts.iter().any(|t| t.mono && t.text.contains("PM")), "mono clock");
        assert_eq!(s.icons.len(), 4, "3 breeze tray + owned control center");
        assert!(s.icons[..3].iter().all(|i| i.tint.is_some()), "symbolic tray tinted");
        assert!(s.icons[3].tint.is_none(), "owned icon untouched");
    }
    #[test]
    fn tinted_bar_glass_is_088() {
        let s = menu_bar(1920.0, true, false);
        let g = s.quads.iter().find(|q| q.kind == QuadKind::Glass).unwrap();
        assert!((g.color.3 - 0.88).abs() < 1e-6);
        assert_eq!(s.blur_regions.len(), 1);
        assert!(menu_bar(1920.0, true, true).blur_regions.is_empty(), "solid needs no blur");
    }
    #[test]
    fn dock_magnification_peak_and_headroom() {
        let a = proof_dock_apps();
        let cx = DOCK_PAD + DOCK_ICON / 2.0 + 3.0 * (DOCK_ICON + DOCK_GAP);
        let s = dock(&a, Some(cx), true, false, false);
        assert_eq!(s.icons.len(), a.len());
        assert!((s.icons[3].rect.w - 67.2).abs() < 0.01, "peak {}", s.icons[3].rect.w);
        assert!(s.icons[3].rect.y >= 0.0, "peak icon must not clip surface top");
        assert!(s.icons[2].rect.w > 48.0 && s.icons[2].rect.w < s.icons[3].rect.w);
        assert_eq!(s.input_regions[0].y, DOCK_HEADROOM);
        assert!(s.blur_regions[0].y >= DOCK_HEADROOM);
        assert_eq!(s.exclusive_zone, 0, "smart auto-hide");
        assert_eq!(dock(&a, None, true, true, false).exclusive_zone, 82, "pinned");
        // Every dock icon rasterizes at magnification size for its scale.
        for icon in &s.icons {
            assert_eq!(icon.headroom, 1.4);
        }
        assert_eq!(dock_icon_texture_px(1.0), 68);
    }
    #[test]
    fn hidden_dock_is_trigger_strip_only() {
        let s = dock(&proof_dock_apps(), None, false, false, false);
        assert_eq!(s.logical_size.1, 2.0);
        assert!(s.quads.is_empty() && s.blur_regions.is_empty() && s.icons.is_empty());
        assert_eq!(s.input_regions.len(), 1);
    }
    #[test]
    fn dock_icon_texture_sizes() {
        assert_eq!(dock_icon_texture_px(1.0), 68);
        assert_eq!(dock_icon_texture_px(1.25), 84);
        assert_eq!(dock_icon_texture_px(1.5), 101);
        assert_eq!(dock_icon_texture_px(2.0), 135);
    }
    #[test]
    fn launcher_first_screen_modk_only() {
        let rows = proof_launcher_rows();
        let favs = proof_favorites();
        let first = launcher(&rows, 0, &favs, true, false);
        let deep = launcher(&rows, 0, &favs, false, false);
        assert_eq!(first.texts.len(), deep.texts.len() + 1, "Mod+K hint first screen only");
        assert!(first.texts.iter().any(|t| t.text == "Mod+K"));
        assert!(!first.texts.iter().any(|t| t.text.contains("Ctrl")), "never Ctrl+K");
        let g = &first.quads[0];
        assert_eq!(g.kind, QuadKind::Glass);
        assert!((g.color.3 - 0.88).abs() < 1e-6);
        assert_eq!(g.radius, 28.0);
        assert_eq!(first.exclusive_zone, -1);
        assert!(first.quads.iter().any(|q| q.kind == QuadKind::Selection));
        // Favorites row + airy two-line rows carry real titles/subtitles.
        assert!(first.texts.iter().any(|t| t.text == "Favorites"));
        assert!(first.texts.iter().any(|t| t.text == "Ghostty"), "subtitle line");
        assert_eq!(first.icons.len(), 6 + rows.len());
    }
    #[test]
    fn icon_raster_px_is_ceil_logical_scale_headroom() {
        let dock_icon = IconItem::new(Rect::new(0.0, 0.0, 48.0, 48.0), "x.svg").headroom(1.4);
        assert_eq!(dock_icon.raster_px(1.0), 68);
        assert_eq!(dock_icon.raster_px(1.25), 84);
        assert_eq!(dock_icon.raster_px(1.5), 101);
        assert_eq!(dock_icon.raster_px(2.0), 135);
        let row_icon = IconItem::new(Rect::new(0.0, 0.0, 40.0, 40.0), "x.svg").headroom(1.4);
        assert_eq!(row_icon.raster_px(2.0), 112);
    }
}
