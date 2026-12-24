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
        .join("assets/breeze-fixtures").join(rel)
}
pub fn owned_icon(name: &str) -> PathBuf {
    if let Ok(root) = std::env::var("MATCHA_OWNED_ICONS") {
        return PathBuf::from(root).join(name);
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("assets/icons-owned").join(name)
}

fn primary() -> Color { Color::from_rgba(DARK.text_primary) }
fn secondary() -> Color { Color::from_rgba(DARK.text_secondary) }

/// Menu bar: clear default = NO background quad, NO blur region (locked).
/// Tinted = glass slab + blur region. Input = menu/tray hitboxes only,
/// never the full strip. Exclusive zone 32. Tray glyphs are real Breeze
/// symbolic icons tinted to text color; clock is Geist like the menus.
pub fn menu_bar(width: f32, tinted: bool, solid: bool) -> Surface {
    menu_bar_live(width, tinted, solid, "Files", "Wed Dec 23  10:12 PM")
}
pub fn menu_bar_live(width: f32, tinted: bool, solid: bool, app: &str, clock: &str) -> Surface {
    let mut s = Surface { logical_size: (width, BAR_H), exclusive_zone: 32, ..Default::default() };
    if tinted {
        let slab = Rect::new(0.0, 0.0, width, BAR_H);
        s.quads.push(Quad::new(slab, 0.0, glass_color(solid), QuadKind::Glass));
        if !solid { s.blur_regions.push(slab); }
    }
    // Typography (Brayan 2026-12-24: weights/spacing looked odd):
    // ONE size (13 Geist) and ONE baseline y for app, menus, and clock.
    // App semibold 600, menus/clock regular 400, nothing else. Gaps are
    // measured from estimated Geist text width, not fixed hitbox widths,
    // so visual spacing is uniform macOS-style (~20px between labels).
    const BAR_TEXT: f32 = 13.0;
    const BAR_Y: f32 = 8.5; // optically centered in 32px bar
    fn text_w(label: &str, weight: u16) -> f32 {
        // Geist advance estimate at 13px; semibold runs ~4% wider.
        let w: f32 = label.chars().map(|c| match c {
            'i' | 'l' | 'j' | 't' | 'f' | ' ' => 3.6,
            'W' | 'M' => 10.5,
            'm' | 'w' => 9.5,
            c if c.is_uppercase() => 8.2,
            c if c.is_ascii_digit() => 7.0,
            _ => 6.9,
        }).sum();
        if weight >= 600 { w * 1.04 } else { w }
    }
    let menus: [(&str, u16); 6] = [
        (app, 600), ("File", 400), ("Edit", 400),
        ("View", 400), ("Go", 400), ("Window", 400),
    ];
    let mut x = 16.0;
    for (i, (label, weight)) in menus.iter().enumerate() {
        let w = text_w(label, *weight);
        s.input_regions.push(Rect::new(x - 8.0, 2.0, w + 16.0, BAR_H - 4.0));
        s.texts.push(TextItem::new(x, BAR_Y, w + 4.0, label, BAR_TEXT, primary()).weight(*weight));
        // App group sits slightly apart from its menus, macOS-style.
        x += w + if i == 0 { 24.0 } else { 20.0 };
    }
    // Right cluster: tray icons on a uniform 28px pitch, optically
    // centered (16px glyph in 32px bar = y 8), then clock in the same
    // Geist 13/400 on the same baseline, right pad matches left pad.
    let clock_w = text_w(clock, 400);
    let clock_x = width - 16.0 - clock_w;
    s.input_regions.push(Rect::new(clock_x - 8.0, 2.0, clock_w + 16.0, BAR_H - 4.0));
    s.texts.push(TextItem::new(clock_x, BAR_Y, clock_w + 4.0, clock, BAR_TEXT, primary()).right());
    let mut rx = clock_x - 20.0 - 16.0;
    for rel in [
        "status/22/battery-100-symbolic.svg",
        "status/22/audio-volume-high-symbolic.svg",
        "status/22/network-wireless-connected-100-symbolic.svg",
    ] {
        s.input_regions.push(Rect::new(rx - 6.0, 2.0, 28.0, BAR_H - 4.0));
        s.icons.push(
            IconItem::new(Rect::new(rx, 8.0, 16.0, 16.0), breeze_icon(rel))
                .tinted(primary()).headroom(1.4),
        );
        rx -= 28.0;
    }
    // Control center (Matcha-owned) at the far left of the tray cluster.
    s.input_regions.push(Rect::new(rx - 6.0, 2.0, 28.0, BAR_H - 4.0));
    s.icons.push(IconItem::new(
        Rect::new(rx, 8.0, 16.0, 16.0), owned_icon("control-center.svg"),
    ).headroom(1.4));
    s
}

#[derive(Clone, Debug)]
pub struct DockApp {
    pub name: String,
    pub icon: PathBuf,
    pub running: bool,
    pub progress: Option<f32>,
    pub separator_before: bool,
    pub tooltip: Option<String>,
    pub action: String,
    pub pinned: bool,
    pub windows: u32,
    pub badge: Option<u32>,
    pub minimized: bool,
}
impl DockApp {
    pub fn new(name: impl Into<String>, icon: PathBuf, running: bool) -> Self {
        let name = name.into();
        Self { action: name.clone(), name, icon, running, progress: None,
               separator_before: false, tooltip: None, pinned: false,
               windows: if running { 1 } else { 0 }, badge: None, minimized: false }
    }
}

/// Brayan's real pinned set from Noctalia state (read-only discovery
/// 2026-12-24): luciole, steam, chatgpt, ghostty, vesktop, limusic, ardia.
/// Desktop ids; shell resolves real icons, never redraws them.
pub const PINNED_DESKTOP_IDS: [&str; 7] = [
    "dev.noctalia.luciole", "steam", "chatgpt", "com.mitchellh.ghostty",
    "vesktop", "limusic", "ardia",
];

/// Merge pinned (always visible, order kept) with running processes.
/// Running unpinned apps are appended, never hidden. Minimized windows
/// go after the separator, before Trash (caller appends Trash last).
pub fn merge_dock(pinned: Vec<DockApp>, running: Vec<DockApp>) -> Vec<DockApp> {
    let mut out: Vec<DockApp> = pinned.into_iter().map(|mut a| { a.pinned = true; a }).collect();
    let mut minimized = Vec::new();
    for app in running {
        if let Some(existing) = out.iter_mut().find(|a| a.action == app.action) {
            existing.running = true;
            existing.windows = existing.windows.max(app.windows).max(1);
            existing.badge = app.badge.or(existing.badge);
            existing.minimized = app.minimized;
        } else if app.minimized {
            minimized.push(app);
        } else {
            out.push(app);
        }
    }
    for (i, mut app) in minimized.into_iter().enumerate() {
        if i == 0 { app.separator_before = true; }
        out.push(app);
    }
    out
}

/// Trash status tiers (v10 B no drape): silhouette is status, tooltip
/// carries exact count + size, no badge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrashTier { Empty, Few, Half, Full, Overfull }
pub fn trash_tier(items: u64, bytes: u64) -> TrashTier {
    match (items, bytes) {
        (0, _) => TrashTier::Empty,
        (1..=3, _) => TrashTier::Few,
        (4..=9, _) => TrashTier::Half,
        (10..=19, _) => TrashTier::Full,
        _ => TrashTier::Overfull,
    }
}
pub fn trash_icon(tier: TrashTier) -> PathBuf {
    owned_icon(match tier {
        TrashTier::Empty => "trash-empty.svg",
        TrashTier::Few => "trash-few.svg",
        TrashTier::Half => "trash-half.svg",
        TrashTier::Full => "trash-full.svg",
        TrashTier::Overfull => "trash-overfull.svg",
    })
}
pub fn trash_tooltip(items: u64, bytes: u64) -> String {
    if items == 0 { return "Trash \u{b7} Empty".into(); }
    let size = if bytes >= 1_000_000_000 {
        format!("{:.1} GB", bytes as f64 / 1e9)
    } else if bytes >= 1_000_000 {
        format!("{} MB", bytes / 1_000_000)
    } else if bytes >= 1_000 {
        format!("{} KB", bytes / 1_000)
    } else { format!("{bytes} B") };
    format!("Trash \u{b7} {items} items \u{b7} {size}")
}

/// Proof dock set: Breeze icons for existing apps (stand-ins for the real
/// app icons on matcha), owned icons for shell surfaces.
pub fn proof_dock_apps() -> Vec<DockApp> {
    let app = |name: &str, icon: PathBuf, running| DockApp::new(name, icon, running);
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
        {
            let mut t = DockApp::new("Trash", trash_icon(TrashTier::Half), false);
            t.separator_before = true;
            t.tooltip = Some(trash_tooltip(7, 210_000_000));
            t
        },
    ]
}

/// Dock: fixed slab, icons grow in place (centers at rest, peak 1.4),
/// overflow into headroom. Hidden = 2px trigger strip surface only.
/// Smart auto-hide exclusive zone 0; pinned 82. Icons rasterize at
/// ceil(48 * scale * 1.4) once (headroom), whatever the animation does.
pub fn dock(apps: &[DockApp], pointer_x: Option<f32>, visible: bool, pinned: bool, solid: bool) -> Surface {
    let n = apps.len().max(1) as f32;
    let seps = apps.iter().filter(|a| a.separator_before).count() as f32;
    let slab_w = n * DOCK_ICON + (n - 1.0) * DOCK_GAP + 2.0 * DOCK_PAD + seps * 17.0;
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
    let mut slot_x = DOCK_PAD;
    for app in apps.iter() {
        if app.separator_before {
            s.quads.push(Quad::new(
                Rect::new(slot_x + 8.0, DOCK_HEADROOM + 14.0, 1.0, DOCK_SLAB_H - 28.0),
                0.5, edge_color().with_alpha(0.5), QuadKind::Hairline));
            slot_x += 17.0;
        }
        let cx = slot_x + DOCK_ICON / 2.0;
        slot_x += DOCK_ICON + DOCK_GAP;
        let scale = pointer_x.map_or(1.0, |px| dock_scale((px - cx).abs()));
        let size = DOCK_ICON * scale;
        let icon = Rect::new(cx - size / 2.0, base_y - size, size, size);
        // Raster key uses the rest size + 1.4 headroom, not animated size:
        // one texture per (icon, display scale), stable through magnification.
        // Depth: alpha contact shadow under icon (renderer-side, artwork
        // untouched), tighter/darker as magnification lifts the icon.
        let sh_w = size * 0.78;
        s.quads.push(Quad::new(
            Rect::new(cx - sh_w / 2.0, base_y + 1.0, sh_w, 7.0),
            3.5, Color::hex(0x000000, 0.34), QuadKind::Solid));
        let mut item = IconItem::new(icon, app.icon.clone()).headroom(1.4);
        item.raster_logical = DOCK_ICON;
        s.icons.push(item);
        if app.running {
            // Clear running dots: one window = one dot, 2+ = two dots.
            let dots = if app.windows >= 2 { 2 } else { 1 };
            for d in 0..dots {
                let dx = cx + (d as f32 - (dots as f32 - 1.0) / 2.0) * 9.0;
                s.quads.push(Quad::new(Rect::new(dx - 2.5, base_y + 4.5, 5.0, 5.0), 2.5,
                                       Color::hex(0xe8e4c8, 0.98), QuadKind::Dot));
            }
        }
        if let Some(badge) = app.badge.filter(|b| *b > 0) {
            let label = if badge > 99 { "99+".to_string() } else { badge.to_string() };
            let bw = 18.0 + (label.len() as f32 - 1.0) * 7.0;
            let bx = cx + size / 2.0 - bw + 4.0;
            let by = (base_y - size - 4.0).max(0.0);
            s.quads.push(Quad::new(Rect::new(bx, by, bw, 18.0), 9.0,
                                   Color::hex(0xd8d98a, 1.0), QuadKind::Solid));
            s.texts.push(TextItem::new(bx, by + 2.5, bw, &label, 11.0,
                                       Color::hex(0x22241c, 1.0)).weight(600).center().mono());
        }
        if let Some(p) = app.progress {
            let w = DOCK_ICON * p.clamp(0.0, 1.0);
            s.quads.push(Quad::new(Rect::new(cx - DOCK_ICON / 2.0, base_y + 4.0, w, 3.0), 1.5,
                                   Color::from_rgba(DARK.accent_sage), QuadKind::Solid));
        }
        // Tooltip pill when pointer is over this icon (trash status etc).
        if let (Some(px), Some(tip)) = (pointer_x, &app.tooltip) {
            if (px - cx).abs() <= DOCK_ICON / 2.0 + 4.0 {
                let tw = (tip.chars().count() as f32 * 7.2 + 24.0).max(72.0);
                let tx = (cx - tw / 2.0).clamp(2.0, (slab_w - tw - 2.0).max(2.0));
                s.quads.push(Quad::new(Rect::new(tx, 0.0, tw, 24.0), 8.0,
                                       Color::hex(0x17181c, 0.92), QuadKind::Solid));
                s.texts.push(TextItem::new(tx, 5.0, tw, tip, 12.0, primary()).center());
            }
        }
    }
    s
}

/// Dock hit test in surface-local logical px. Returns app index.
pub fn dock_hit(apps: &[DockApp], x: f32, y: f32) -> Option<usize> {
    if y < DOCK_HEADROOM { return None; }
    let mut slot_x = DOCK_PAD;
    for (i, app) in apps.iter().enumerate() {
        if app.separator_before { slot_x += 17.0; }
        if x >= slot_x - 4.0 && x < slot_x + DOCK_ICON + 4.0 { return Some(i); }
        slot_x += DOCK_ICON + DOCK_GAP;
    }
    None
}
pub fn dock_width(apps: &[DockApp]) -> f32 {
    let n = apps.len().max(1) as f32;
    let seps = apps.iter().filter(|a| a.separator_before).count() as f32;
    n * DOCK_ICON + (n - 1.0) * DOCK_GAP + 2.0 * DOCK_PAD + seps * 17.0
}

/// Icon texture size needed at max magnification + fractional scale:
/// ceil(48 * 1.4 * scale). 68/84/101/135 at 1/1.25/1.5/2x.
pub fn dock_icon_texture_px(scale: f32) -> u32 {
    (DOCK_ICON * 1.4 * scale).ceil() as u32
}

#[derive(Clone, Debug)]
pub struct LauncherRow {
    pub title: String,
    pub subtitle: String,
    pub icon: PathBuf,
    pub action: String,
}
impl LauncherRow {
    pub fn new(title: impl Into<String>, subtitle: impl Into<String>, icon: PathBuf) -> Self {
        let title = title.into();
        Self { action: title.clone(), title, subtitle: subtitle.into(), icon }
    }
}

pub fn proof_launcher_rows() -> Vec<LauncherRow> {
    vec![
        LauncherRow::new("Files", "Home folder", breeze_icon("apps/48/system-file-manager.svg")),
        LauncherRow::new("Terminal", "Ghostty", breeze_icon("apps/48/utilities-terminal.svg")),
        LauncherRow::new("Settings", "Appearance, displays, sound", owned_icon("settings.svg")),
        LauncherRow::new("Clipboard", "Recent copies", owned_icon("clipboard.svg")),
        LauncherRow::new("PdfCraft", "Open a PDF", owned_icon("pdfcraft.svg")),
    ]
}

pub fn proof_favorites() -> Vec<(String, PathBuf)> {
    vec![
        ("Files".into(), breeze_icon("apps/48/system-file-manager.svg")),
        ("Browser".into(), breeze_icon("apps/48/internet-web-browser.svg")),
        ("Terminal".into(), breeze_icon("apps/48/utilities-terminal.svg")),
        ("Music".into(), breeze_icon("apps/48/amarok.svg")),
        ("Photos".into(), breeze_icon("apps/48/gwenview.svg")),
        ("Settings".into(), owned_icon("settings.svg")),
    ]
}

/// Launcher: Raycast language. One search field, quiet sections, favorites
/// row (real icons + names), airy two-line rows (default density), flat
/// selection wash, footer with one primary action + subtle Mod+K hint
/// ONLY on the first screen (locked: Mod+K, not Ctrl+K).
pub fn launcher(
    rows: &[LauncherRow],
    selected: usize,
    favorites: &[(String, PathBuf)],
    first_screen: bool,
    solid: bool,
) -> Surface {
    launcher_live(rows, selected, favorites, first_screen, solid, "", "Open",
                  if first_screen { Some("Mod+K") } else { None })
}

/// Live launcher: query text in search field, footer primary action,
/// Mod+K label only when caller says so (first screen subtle, then
/// per-page actions label inside pages, never everywhere).
#[allow(clippy::too_many_arguments)]
pub fn launcher_live(
    rows: &[LauncherRow],
    selected: usize,
    favorites: &[(String, PathBuf)],
    first_screen: bool,
    solid: bool,
    query: &str,
    footer_action: &str,
    modk_label: Option<&str>,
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
    if query.is_empty() {
        s.texts.push(TextItem::new(44.0, 33.0, 500.0, "Search apps and files", 17.0,
                                   secondary().with_alpha(0.85)));
    } else {
        s.texts.push(TextItem::new(44.0, 33.0, 760.0, query, 17.0, primary()));
    }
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
        s.texts.push(TextItem::new(78.0, y + 7.0, 600.0, &row.title, 15.0, primary()).weight(500));
        let sub: String = if row.subtitle.chars().count() > 72 {
            row.subtitle.chars().take(71).collect::<String>() + "…"
        } else { row.subtitle.clone() };
        s.texts.push(TextItem::new(78.0, y + 28.0, 600.0, &sub, 12.5, secondary()));
        y += 54.0;
    }
    // Footer: primary action right, subtle Mod+K first screen only.
    let fy = LAUNCHER_H - 40.0;
    s.quads.push(Quad::new(Rect::new(0.0, fy - 8.0, LAUNCHER_W, 1.0), 0.0,
                           edge_color().with_alpha(0.35), QuadKind::Hairline));
    s.texts.push(TextItem::new(LAUNCHER_W - 274.0, fy + 2.0, 250.0,
                               &format!("{footer_action}  \u{21b5}"), 13.0,
                               primary()).weight(500).right());
    let _ = first_screen;
    if let Some(label) = modk_label {
        s.texts.push(TextItem::new(24.0, fy + 3.0, 320.0, label, 11.0,
                                   secondary().with_alpha(0.65)).mono());
    }
    s
}


/// Clipboard panel (Mod+V): entries left, preview right, Raycast shape.
/// Frosted 0.88, Mod+K per-page actions label in footer.
pub fn clipboard(entries: &[(String, bool)], selected: usize, solid: bool) -> Surface {
    let panel = Rect::new(0.0, 0.0, LAUNCHER_W, LAUNCHER_H);
    let mut s = Surface {
        logical_size: (LAUNCHER_W, LAUNCHER_H),
        exclusive_zone: -1,
        input_regions: vec![panel],
        ..Default::default()
    };
    if !solid { s.blur_regions.push(panel.inset(3.0)); }
    s.quads.push(Quad::new(panel, DARK.radius_launcher, glass_color(solid), QuadKind::Glass));
    s.texts.push(TextItem::new(24.0, 22.0, 300.0, "Clipboard", 17.0, primary()).weight(600));
    s.icons.push(IconItem::new(Rect::new(LAUNCHER_W - 52.0, 18.0, 28.0, 28.0),
                               owned_icon("clipboard.svg")).headroom(1.4));
    let list_w = 420.0;
    s.quads.push(Quad::new(Rect::new(list_w + 24.0, 64.0, 1.0, LAUNCHER_H - 128.0), 0.0,
                           edge_color().with_alpha(0.35), QuadKind::Hairline));
    let mut y = 64.0;
    if entries.is_empty() {
        s.texts.push(TextItem::new(24.0, y + 8.0, 380.0, "No copies yet", 14.0, secondary()));
        s.texts.push(TextItem::new(24.0, y + 32.0, 380.0, "Copy something and it lands here", 12.5, secondary()));
    }
    for (i, (text, pinned)) in entries.iter().enumerate() {
        if y + 52.0 > LAUNCHER_H - 56.0 { break; }
        if i == selected {
            s.quads.push(Quad::new(Rect::new(12.0, y, list_w, 52.0), 12.0,
                                   Color::hex(0xffffff, 0.09), QuadKind::Selection));
        }
        let title: String = text.chars().take(42).collect();
        s.texts.push(TextItem::new(24.0, y + 7.0, 390.0, &title, 14.5, primary()).weight(500));
        s.texts.push(TextItem::new(24.0, y + 28.0, 390.0,
                                   if *pinned { "Pinned" } else { "Text" }, 12.0, secondary()));
        y += 54.0;
    }
    if let Some((text, _)) = entries.get(selected) {
        let preview: String = text.chars().take(220).collect();
        // Preview pane: solid-ish card, content hero.
        s.quads.push(Quad::new(Rect::new(list_w + 48.0, 64.0, LAUNCHER_W - list_w - 72.0, 300.0),
                               16.0, Color::hex(0xffffff, 0.05), QuadKind::Solid));
        for (i, chunk) in preview.as_bytes().chunks(46).take(12).enumerate() {
            let line = String::from_utf8_lossy(chunk);
            s.texts.push(TextItem::new(list_w + 68.0, 84.0 + i as f32 * 22.0, 360.0,
                                       &line, 14.0, primary()));
        }
    }
    let fy = LAUNCHER_H - 40.0;
    s.quads.push(Quad::new(Rect::new(0.0, fy - 8.0, LAUNCHER_W, 1.0), 0.0,
                           edge_color().with_alpha(0.35), QuadKind::Hairline));
    s.texts.push(TextItem::new(24.0, fy + 3.0, 340.0, "Mod+K  Pin \u{b7} Remove \u{b7} Clear", 11.0,
                               secondary().with_alpha(0.65)).mono());
    s.texts.push(TextItem::new(LAUNCHER_W - 274.0, fy + 2.0, 250.0, "Paste  \u{21b5}", 13.0,
                               primary()).weight(500).right());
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
        assert!(s.texts.iter().all(|t| t.size == 13.0 && t.y == 8.5), "one size, one baseline");
        assert!(s.texts.iter().filter(|t| t.text != "Files").all(|t| t.weight == 400));
        assert!(s.texts.iter().any(|t| t.text.contains("PM") && !t.mono), "Geist clock");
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
