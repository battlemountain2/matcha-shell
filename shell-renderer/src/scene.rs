//! Scene builders: bar, dock, launcher draw lists in logical px.
//! Real text runs and real icon paths; no placeholder bars or tiles.
//! Existing apps keep their real/Breeze icons; Matcha-owned SVG only for
//! shell surfaces (launcher, settings, clipboard, control center, crafts).

use super::*;
use matcha_theme::DARK;
use std::path::PathBuf;

pub const BAR_H: f32 = 32.0;
pub const DOCK_ICON: f32 = 48.0;
/// Rest gap between icon boxes (Astra 2026-12-24: 8 was cramped and
/// fixed centers overlapped 8.6px at peak; neighbor-push keeps this
/// exact gap between scaled boxes at every magnification).
pub const DOCK_GAP: f32 = 12.0;
pub const DOCK_PAD: f32 = 16.0;
pub const DOCK_PAD_TOP: f32 = 12.0;
/// Bottom dot zone under the icon baseline.
pub const DOCK_DOT_ZONE: f32 = 14.0;
pub const DOCK_SLAB_H: f32 = DOCK_PAD_TOP + DOCK_ICON + DOCK_DOT_ZONE; // 74
/// Transparent headroom above the slab: peak icon rises 19.2 above its
/// rest top, tooltip (24 + 10 gap) sits above that, never clips.
/// Input/blur regions exclude it except the hovered icon/tooltip.
pub const DOCK_HEADROOM: f32 = 46.0;
/// Separator total width between boxes: 12 | 1 | 12 (replaces the gap).
pub const DOCK_SEP_W: f32 = 25.0;
/// Extra surface width reserved for magnification growth so neighbor-
/// push never resizes the layer surface per pointer frame. Peak growth
/// sum is ~48px at center; 56 covers ends + rounding.
pub const DOCK_GROWTH_RESERVE: f32 = 56.0;
pub const DOCK_BOTTOM_MARGIN: f32 = 10.0;
pub const LAUNCHER_W: f32 = 880.0;
pub const LAUNCHER_H: f32 = 560.0;
/// 4pt grid (symmetry audit 2026-12-24): every panel inset, gap and
/// row pitch is a multiple of 4; left/right pads always equal.
pub const GRID: f32 = 4.0;
pub const PANEL_PAD: f32 = 16.0;
pub const ROW_PAD: f32 = 12.0;
pub const ROW_H: f32 = 44.0;
pub const ROW_GAP: f32 = 2.0;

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
fn accent() -> Color { Color::from_rgba(DARK.accent_sage) }

/// Menu bar: macOS-style tinted glass by default (Brayan 2026-12-24:
/// clear bar over olive wallpaper felt light/unpolished). Default =
/// dark olive-neutral scrim alpha 0.40 + blur; tinted = 0.58; solid =
/// 0.96 no blur. Input = menu/tray hitboxes only, never full strip.
pub fn menu_bar(width: f32, tinted: bool, solid: bool) -> Surface {
    menu_bar_live(width, tinted, solid, "Files", "Wed Dec 23  10:12 PM")
}
pub fn menu_bar_live(width: f32, tinted: bool, solid: bool, app: &str, clock: &str) -> Surface {
    let mut s = Surface { logical_size: (width, BAR_H), exclusive_zone: 32, ..Default::default() };
    {
        let slab = Rect::new(0.0, 0.0, width, BAR_H);
        let alpha = if solid { 0.96 } else if tinted { 0.58 } else { 0.40 };
        s.quads.push(Quad::new(slab, 0.0,
            Color::hex(0x141a10, alpha), QuadKind::Glass));
        // Specular bottom hairline: glass edge, macOS-style.
        s.quads.push(Quad::new(Rect::new(0.0, BAR_H - 1.0, width, 1.0), 0.0,
            Color::hex(0xffffff, 0.09), QuadKind::Hairline));
        if !solid { s.blur_regions.push(slab); }
    }
    // Typography (Brayan 2026-12-24: weights/spacing looked odd):
    // ONE size (13 Geist) and ONE baseline y for app, menus, and clock.
    // App bold 700, menus/clock medium 500 (400 Geist thins out on
    // blur over mid-tone wallpaper; AGY/Astra 2026-12-24). Gaps are
    // measured from estimated Geist text width, not fixed hitbox widths,
    // so visual spacing is uniform macOS-style (~20px between labels).
    const BAR_TEXT: f32 = 13.5;
    const BAR_Y: f32 = 8.0; // optically centered in 32px bar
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
        if weight >= 600 { w * 1.06 } else { w * 1.02 }
    }
    let menus: [(&str, u16); 6] = [
        (app, 700), ("File", 500), ("Edit", 500),
        ("View", 500), ("Go", 500), ("Window", 500),
    ];
    let mut x = 18.0;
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
    let clock_w = text_w(clock, 500);
    let clock_x = width - 18.0 - clock_w;
    s.input_regions.push(Rect::new(clock_x - 8.0, 2.0, clock_w + 16.0, BAR_H - 4.0));
    s.texts.push(TextItem::new(clock_x, BAR_Y, clock_w + 4.0, clock, BAR_TEXT, primary()).weight(500).right());
    let mut rx = clock_x - 18.0 - 17.0;
    for rel in [
        "status/22/battery-100-symbolic.svg",
        "status/22/audio-volume-high-symbolic.svg",
        "status/22/network-wireless-connected-100-symbolic.svg",
    ] {
        s.input_regions.push(Rect::new(rx - 4.5, 2.0, 26.0, BAR_H - 4.0));
        s.icons.push(
            IconItem::new(Rect::new(rx, 7.5, 17.0, 17.0), breeze_icon(rel))
                .tinted(primary()).headroom(1.4),
        );
        rx -= 26.0;
    }
    // Control center (Matcha-owned) at the far left of the tray cluster.
    s.input_regions.push(Rect::new(rx - 4.5, 2.0, 26.0, BAR_H - 4.0));
    s.icons.push(IconItem::new(
        Rect::new(rx - 0.5, 7.0, 18.0, 18.0), owned_icon("control-center.svg"),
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
    let app = |name: &str, icon: PathBuf, running| {
        let mut d = DockApp::new(name, icon, running);
        d.tooltip = Some(name.to_string());
        d
    };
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

/// One laid-out dock slot: icon center/size in surface coords.
#[derive(Clone, Copy, Debug)]
pub struct DockSlot {
    pub cx: f32,
    pub size: f32,
    pub sep_x: Option<f32>,
}

/// Rest slab width (no magnification).
pub fn dock_rest_width(apps: &[DockApp]) -> f32 {
    let n = apps.len().max(1) as f32;
    let seps = apps.iter().filter(|a| a.separator_before).count() as f32;
    n * DOCK_ICON + (n - 1.0) * DOCK_GAP + 2.0 * DOCK_PAD
        + seps * (DOCK_SEP_W - DOCK_GAP)
}
/// Fixed layer-surface width: rest + growth reserve. The slab grows
/// symmetrically inside it; the surface never resizes on hover.
pub fn dock_width(apps: &[DockApp]) -> f32 {
    dock_rest_width(apps) + DOCK_GROWTH_RESERVE
}

/// Neighbor-push layout: scale from distance to REST centers (no
/// feedback jitter), then cumulative positions keep exactly DOCK_GAP
/// between scaled boxes. Slab centered in the fixed surface.
pub fn dock_layout(apps: &[DockApp], pointer_x: Option<f32>) -> (Rect, Vec<DockSlot>) {
    let surf_w = dock_width(apps);
    let rest_w = dock_rest_width(apps);
    // Rest centers in surface coords.
    let mut rest_cx = Vec::with_capacity(apps.len());
    let mut x = (surf_w - rest_w) / 2.0 + DOCK_PAD;
    for app in apps {
        if app.separator_before { x += DOCK_SEP_W - DOCK_GAP; }
        rest_cx.push(x + DOCK_ICON / 2.0);
        x += DOCK_ICON + DOCK_GAP;
    }
    let sizes: Vec<f32> = rest_cx.iter()
        .map(|cx| DOCK_ICON * pointer_x.map_or(1.0, |px| dock_scale((px - cx).abs())))
        .collect();
    let growth: f32 = sizes.iter().map(|s| s - DOCK_ICON).sum();
    let slab_w = rest_w + growth;
    let slab = Rect::new((surf_w - slab_w) / 2.0, DOCK_HEADROOM, slab_w, DOCK_SLAB_H);
    let mut slots = Vec::with_capacity(apps.len());
    let mut x = slab.x + DOCK_PAD;
    for (i, app) in apps.iter().enumerate() {
        let mut sep_x = None;
        if app.separator_before {
            sep_x = Some(x - DOCK_GAP + 12.0);
            x += DOCK_SEP_W - DOCK_GAP;
        }
        let size = sizes[i];
        slots.push(DockSlot { cx: x + size / 2.0, size, sep_x });
        x += size + DOCK_GAP;
    }
    (slab, slots)
}

/// Dock: neighbor-push magnification (peak 1.4), slab grows inside a
/// fixed surface, overflow into headroom. Hidden = 2px trigger strip.
/// Smart auto-hide exclusive zone 0; pinned 84. Icons rasterize at
/// ceil(48 * scale * 1.4) once (headroom), whatever the animation does.
pub fn dock(apps: &[DockApp], pointer_x: Option<f32>, visible: bool, pinned: bool, solid: bool) -> Surface {
    let surf_w = dock_width(apps);
    if !visible {
        return Surface {
            logical_size: (surf_w, 2.0),
            input_regions: vec![Rect::new(0.0, 0.0, surf_w, 2.0)],
            exclusive_zone: 0,
            ..Default::default()
        };
    }
    let surf_h = DOCK_HEADROOM + DOCK_SLAB_H;
    let (slab, slots) = dock_layout(apps, pointer_x);
    let mut s = Surface {
        logical_size: (surf_w, surf_h),
        exclusive_zone: if pinned { (DOCK_SLAB_H + DOCK_BOTTOM_MARGIN) as i32 } else { 0 },
        input_regions: vec![slab],
        ..Default::default()
    };
    if !solid { s.blur_regions.push(slab.inset(2.0)); }
    s.quads.push(Quad::new(slab, 22.0, glass_color(solid), QuadKind::Glass));
    let base_y = DOCK_HEADROOM + DOCK_PAD_TOP + DOCK_ICON;
    for (app, slot) in apps.iter().zip(&slots) {
        if let Some(sep_x) = slot.sep_x {
            s.quads.push(Quad::new(
                Rect::new(sep_x, DOCK_HEADROOM + 20.0, 1.0, 34.0),
                0.5, edge_color().with_alpha(0.5), QuadKind::Hairline));
        }
        let (cx, size) = (slot.cx, slot.size);
        let icon = Rect::new(cx - size / 2.0, base_y - size, size, size);
        // Raster key uses the rest size + 1.4 headroom, not animated size:
        // one texture per (icon, display scale), stable through magnification.
        // Depth: alpha contact shadow under icon (renderer-side, artwork
        // untouched).
        let sh_w = size * 0.78;
        s.quads.push(Quad::new(
            Rect::new(cx - sh_w / 2.0, base_y + 1.0, sh_w, 5.0),
            2.5, Color::hex(0x000000, 0.14), QuadKind::Solid));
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
            let bw = (18.0 + (label.len() as f32 - 1.0) * 7.0).max(18.0);
            // Fixed size, anchored right edge +3 / top -3 of scaled icon;
            // neighbor-push guarantees clearance, no occlusion.
            let bx = cx + size / 2.0 + 3.0 - bw;
            let by = (base_y - size - 3.0).max(0.0);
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
        // Tooltip pill 10px above the live scaled icon top, every app.
        if let (Some(px), Some(tip)) = (pointer_x, &app.tooltip) {
            if (px - cx).abs() <= size / 2.0 + DOCK_GAP / 2.0 {
                let tw = (tip.chars().count() as f32 * 7.2 + 20.0).max(44.0);
                let tx = (cx - tw / 2.0).clamp(6.0, (surf_w - tw - 6.0).max(6.0));
                let ty = (base_y - size - 34.0).max(2.0);
                s.quads.push(Quad::new(Rect::new(tx, ty, tw, 24.0), 8.0,
                                       Color::hex(0x17181c, 0.92), QuadKind::Solid));
                s.texts.push(TextItem::new(tx, ty + 5.0, tw, tip, 12.0, primary())
                    .weight(500).center());
            }
        }
    }
    s
}

/// Dock hit test in surface-local logical px, against the neighbor-
/// push layout at the pointer position. Returns app index.
pub fn dock_hit(apps: &[DockApp], x: f32, y: f32) -> Option<usize> {
    let (slab, slots) = dock_layout(apps, Some(x));
    if y < DOCK_HEADROOM - 20.0 || y > slab.bottom() { return None; }
    for (i, slot) in slots.iter().enumerate() {
        if (x - slot.cx).abs() <= slot.size / 2.0 + DOCK_GAP / 2.0 {
            return Some(i);
        }
    }
    None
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
    pub alias: Option<String>,
    pub kind: String,
}
impl LauncherRow {
    pub fn new(title: impl Into<String>, subtitle: impl Into<String>, icon: PathBuf) -> Self {
        let title = title.into();
        Self { action: title.clone(), title, subtitle: subtitle.into(), icon,
               alias: None, kind: "Command".into() }
    }
    pub fn alias(mut self, a: &str) -> Self { self.alias = Some(a.into()); self }
    pub fn kind(mut self, k: &str) -> Self { self.kind = k.into(); self }
}

/// Grey monochrome launcher icon system: owned SVG, neutral plate,
/// recognizable silhouette even desaturated (Raycast principle).
/// Existing apps keep real icons in production; these cover commands,
/// fallbacks, and proof rows.
pub fn launcher_icon(name: &str) -> PathBuf { owned_icon(&format!("launcher-{name}.svg")) }

pub fn proof_launcher_rows() -> Vec<LauncherRow> {
    vec![
        LauncherRow::new("Files", "Home folder", launcher_icon("files")).kind("Application"),
        LauncherRow::new("Terminal", "Ghostty", launcher_icon("terminal")).alias("term").kind("Application"),
        LauncherRow::new("Search Clipboard", "Clipboard History", launcher_icon("clipboard")).alias("clip"),
        LauncherRow::new("Translate", "Spanish / English", launcher_icon("translate")).alias("trans"),
        LauncherRow::new("Emoji & Symbols", "Search emoji", launcher_icon("emoji")).alias("emoji"),
    ]
}

pub fn proof_favorites() -> Vec<(String, PathBuf)> {
    vec![
        ("Files".into(), launcher_icon("files")),
        ("Browser".into(), launcher_icon("browser")),
        ("Terminal".into(), launcher_icon("terminal")),
        ("Music".into(), launcher_icon("music")),
        ("Photos".into(), launcher_icon("photos")),
        ("Settings".into(), launcher_icon("settings")),
    ]
}

/// Live widget data injected into `launcher_live_full`. Live root populates
/// only real sources (CPU from /proc/stat, Calendar date from localtime);
/// weather and media stay `None` until live providers exist. Proof mode
/// passes `WidgetSnapshot::proof_fixtures()` explicitly.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CpuWidget { pub percent: u8 }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CalendarWidget { pub date_label: String, pub events: Vec<(String, String)> }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WeatherWidget { pub temp: String, pub city: String, pub condition: String, pub high_low: String }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaWidget { pub artist: String, pub title: String }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WidgetSnapshot {
    pub cpu: Option<CpuWidget>,
    pub calendar: Option<CalendarWidget>,
    pub weather: Option<WeatherWidget>,
    pub media: Option<MediaWidget>,
}

impl WidgetSnapshot {
    pub fn any(&self) -> bool {
        self.card_count() > 0
    }
    pub fn card_count(&self) -> usize {
        self.cpu.is_some() as usize
            + self.calendar.is_some() as usize
            + self.weather.is_some() as usize
            + self.media.is_some() as usize
    }
    /// Explicit proof-only fixtures (never used by live root).
    pub fn proof_fixtures() -> Self {
        Self {
            cpu: Some(CpuWidget { percent: 51 }),
            calendar: Some(CalendarWidget {
                date_label: "24 Dec".into(),
                events: vec![("Christmas Eve".into(), "All day".into())],
            }),
            weather: Some(WeatherWidget {
                temp: "16°".into(),
                city: "Albuquerque".into(),
                condition: "Clear".into(),
                high_low: "H:38° L:13°".into(),
            }),
            media: Some(MediaWidget {
                artist: "reziee".into(),
                title: "This Open-Sour…".into(),
            }),
        }
    }
}

/// Shared root launcher vertical layout so render, keyboard navigation,
/// and pointer hit-testing always agree (including empty/whitespace query
/// and variable widget counts).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RootLayout {
    pub has_widgets: bool,
    pub widgets_y: f32,
    pub widgets_h: f32,
    pub favs_header_y: f32,
    pub favs_start_y: f32,
    pub fav_shown: usize,
    pub sugg_header_y: f32,
    pub sugg_start_y: f32,
    pub row_h: f32,
    pub row_pitch: f32,
    pub footer_y: f32,
    pub visible_rows: usize,
    pub total_visible: usize,
}

/// Shared footer geometry on launcher root and sub-pages.
pub const FOOTER_Y: f32 = LAUNCHER_H - 48.0;
pub const FOOTER_MENU_RECT: Rect = Rect { x: 22.0, y: FOOTER_Y, w: 36.0, h: 36.0 };
pub const FOOTER_PRIMARY_RECT: Rect = Rect { x: LAUNCHER_W - 12.0 - 130.0 - 8.0 - 144.0, y: FOOTER_Y, w: 144.0, h: 36.0 };
pub const FOOTER_ACTIONS_RECT: Rect = Rect { x: LAUNCHER_W - 12.0 - 130.0, y: FOOTER_Y, w: 130.0, h: 36.0 };

pub fn root_layout(query_empty: bool, has_widgets: bool, fav_count: usize, row_count: usize) -> RootLayout {
    let row_h = 44.0;
    let row_pitch = 48.0;
    let widgets_y = 88.0;
    let show_widgets = query_empty && has_widgets;
    let widgets_h = if show_widgets { 76.0 } else { 0.0 };
    let mut y = if show_widgets { widgets_y + widgets_h + 16.0 } else { 88.0 };
    let favs_header_y = y;
    let mut fav_shown = 0usize;
    let mut favs_start_y = y;
    if query_empty && fav_count > 0 {
        y += 28.0;
        favs_start_y = y;
        for _ in 0..fav_count.min(3) {
            if y > LAUNCHER_H - 170.0 { break; }
            y += row_pitch;
            fav_shown += 1;
        }
    }
    let sugg_header_y = y;
    y += 28.0;
    let sugg_start_y = y;
    let mut visible_rows = 0usize;
    let mut ry = y;
    for _ in 0..row_count {
        if ry + row_h > LAUNCHER_H - 56.0 { break; }
        ry += row_pitch;
        visible_rows += 1;
    }
    RootLayout {
        has_widgets: show_widgets,
        widgets_y,
        widgets_h,
        favs_header_y,
        favs_start_y,
        fav_shown,
        sugg_header_y,
        sugg_start_y,
        row_h,
        row_pitch,
        footer_y: FOOTER_Y,
        visible_rows,
        total_visible: fav_shown + visible_rows,
    }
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
    let fixtures = WidgetSnapshot::proof_fixtures();
    launcher_live_full(rows, selected, favorites, first_screen, solid, "", true,
                       "Open", if first_screen { Some("Mod+K") } else { None },
                       Some(&fixtures), None)
}

/// Compatibility wrapper: no proof widget data injected.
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
    launcher_live_full(rows, selected, favorites, first_screen, solid, query,
                       query.trim().is_empty(), footer_action, modk_label,
                       None, None)
}

/// Non-overlapping header prompt distinguishing editable capture from
/// read-only confirmation prompts (never shows a fake caret or "Enter saves").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderPrompt<'a> {
    Edit(&'a str, &'a str),
    Confirm(&'a str),
}

/// Live launcher with explicit widget snapshot, normalized `query_empty`,
/// optional inline capture/confirmation prompt, and optional non-editable status banner.
#[allow(clippy::too_many_arguments)]
pub fn launcher_live_full(
    rows: &[LauncherRow],
    selected: usize,
    favorites: &[(String, PathBuf)],
    first_screen: bool,
    solid: bool,
    query: &str,
    query_empty: bool,
    footer_action: &str,
    modk_label: Option<&str>,
    widgets: Option<&WidgetSnapshot>,
    capture: Option<(&str, &str)>,
) -> Surface {
    launcher_live_with_prompt(
        rows, selected, favorites, first_screen, solid, query, query_empty,
        footer_action, modk_label, widgets,
        capture.map(|(p, b)| HeaderPrompt::Edit(p, b)), None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn launcher_live_with_prompt(
    rows: &[LauncherRow],
    selected: usize,
    favorites: &[(String, PathBuf)],
    first_screen: bool,
    solid: bool,
    query: &str,
    query_empty: bool,
    footer_action: &str,
    modk_label: Option<&str>,
    widgets: Option<&WidgetSnapshot>,
    prompt: Option<HeaderPrompt<'_>>,
    status: Option<&str>,
) -> Surface {
    let panel = Rect::new(0.0, 0.0, LAUNCHER_W, LAUNCHER_H);
    let mut s = Surface { logical_size: (LAUNCHER_W, LAUNCHER_H), exclusive_zone: -1,
        input_regions: vec![panel], ..Default::default() };
    if !solid { s.blur_regions.push(panel.inset(3.0)); }
    s.quads.push(Quad::new(panel, 24.0, glass_color(solid), QuadKind::Glass));
    // Search header directly on glass, Raycast rhythm, Matcha mark left
    s.icons.push(IconItem::new(Rect::new(24.0, 22.0, 32.0, 32.0), owned_icon("launcher.svg")).headroom(2.0));
    match prompt {
        Some(HeaderPrompt::Edit(label_prompt, buffer)) => {
            let label = format!("{label_prompt}: {buffer}");
            s.texts.push(TextItem::new(68.0, 28.0, 580.0, &label, 18.0, primary()).weight(500));
            let cx = (68.0 + label.chars().count() as f32 * 9.6 + 4.0).min(650.0);
            s.quads.push(Quad::new(Rect::new(cx, 26.0, 2.0, 24.0), 1.0, accent(), QuadKind::Solid));
            s.texts.push(TextItem::new(LAUNCHER_W - 224.0, 31.0, 200.0,
                                       "Enter saves · Esc cancels", 12.0, secondary()).right());
        }
        Some(HeaderPrompt::Confirm(msg)) => {
            s.texts.push(TextItem::new(68.0, 28.0, 580.0, msg, 18.0, primary()).weight(500));
            s.texts.push(TextItem::new(LAUNCHER_W - 224.0, 31.0, 200.0,
                                       "Enter confirms · Esc cancels", 12.0, secondary()).right());
        }
        None if query.is_empty() => {
            s.quads.push(Quad::new(Rect::new(68.0, 26.0, 2.0, 24.0), 1.0, accent(), QuadKind::Solid));
            s.texts.push(TextItem::new(76.0, 27.0, 700.0, "Search for apps or commands...", 20.0, secondary().with_alpha(0.8)));
        }
        None => {
            s.texts.push(TextItem::new(68.0, 27.0, 760.0, query, 20.0, primary()).weight(500));
        }
    }
    s.quads.push(Quad::new(Rect::new(0.0, 76.0, LAUNCHER_W, 1.0), 0.0, edge_color().with_alpha(0.3), QuadKind::Hairline));
    let has_widgets = widgets.map(|w| w.any()).unwrap_or(false);
    let lay = root_layout(query_empty, has_widgets, favorites.len(), rows.len());
    // Widget cards only on root screen, only for present real sources (or proof fixtures).
    if lay.has_widgets {
        if let Some(ws) = widgets {
            let n = ws.card_count();
            let (ch, gap) = (lay.widgets_h, 12.0f32);
            let cw = (LAUNCHER_W - 24.0 - gap * (n.saturating_sub(1)) as f32) / n.max(1) as f32;
            let y = lay.widgets_y;
            let mut slot = 0usize;
            let mut next_x = |s: &mut Surface| {
                let x = 12.0 + slot as f32 * (cw + gap);
                slot += 1;
                s.quads.push(Quad::new(Rect::new(x, y, cw, ch), 16.0,
                                       Color::hex(0xffffff, 0.045), QuadKind::Solid));
                x
            };
            if let Some(cpu) = &ws.cpu {
                let x = next_x(&mut s);
                let pct_val = cpu.percent.min(100);
                let pct = format!("{pct_val}%");
                s.texts.push(TextItem::new(x + 14.0, y + 12.0, 120.0, &pct, 24.0, primary()).weight(600));
                s.texts.push(TextItem::new(x + 14.0, y + 46.0, 90.0, "CPU", 12.0, secondary()).weight(500));
                let ring = Rect::new(x + cw - 62.0, y + 14.0, 48.0, 48.0);
                s.quads.push(Quad::ring_track(ring, 3.8, Color::hex(0xffffff, 0.14)));
                if pct_val > 0 {
                    s.quads.push(Quad::ring_arc(ring, 3.8, pct_val as f32 / 100.0,
                                                Color::hex(0x8fce9f, 1.0)));
                }
            }
            if let Some(cal) = &ws.calendar {
                let x = next_x(&mut s);
                s.texts.push(TextItem::new(x + 14.0, y + 10.0, 56.0, "Today", 13.0, primary()).weight(600));
                s.texts.push(TextItem::new(x + 62.0, y + 10.0, (cw - 76.0).max(40.0),
                                           &cal.date_label, 13.0, secondary()));
                if cal.events.is_empty() {
                    s.texts.push(TextItem::new(x + 14.0, y + 38.0, cw - 28.0,
                                               "No calendar source", 12.5, secondary().with_alpha(0.75)));
                } else {
                    for (r, (title, when)) in cal.events.iter().take(2).enumerate() {
                        let ry = y + 32.0 + r as f32 * 21.0;
                        let mark = if r == 0 { "widget-cal-ring.svg" } else { "widget-cal-check.svg" };
                        s.icons.push(IconItem::new(Rect::new(x + 14.0, ry + 1.0, 14.0, 14.0),
                                                   owned_icon(mark)).headroom(2.0));
                        s.texts.push(TextItem::new(x + 34.0, ry, (cw - 102.0).max(40.0),
                                                   title, 13.0, primary()).weight(500));
                        s.texts.push(TextItem::new(x + cw - 64.0, ry + 1.0, 50.0,
                                                   when, 12.0, secondary()).right());
                    }
                }
            }
            if let Some(wx) = &ws.weather {
                let x = next_x(&mut s);
                s.texts.push(TextItem::new(x + 14.0, y + 10.0, 90.0, &wx.temp, 26.0, primary()).weight(600));
                s.texts.push(TextItem::new(x + 14.0, y + 48.0, 110.0, &wx.city, 13.0, primary()).weight(500));
                s.icons.push(IconItem::new(Rect::new(x + cw - 32.0, y + 10.0, 18.0, 18.0),
                                           owned_icon("widget-moon.svg")).headroom(2.0));
                s.texts.push(TextItem::new(x + cw - 86.0, y + 32.0, 68.0, &wx.condition, 13.0, primary()).weight(500).right());
                s.texts.push(TextItem::new(x + cw - 98.0, y + 50.0, 80.0, &wx.high_low, 12.0, secondary()).right());
            }
            if let Some(media) = &ws.media {
                let x = next_x(&mut s);
                s.icons.push(IconItem::new(Rect::new(x + 14.0, y + 12.0, 20.0, 20.0),
                                           owned_icon("widget-play.svg")).headroom(2.0));
                s.texts.push(TextItem::new(x + 14.0, y + 36.0, 108.0, &media.artist, 12.0, secondary()).weight(500));
                s.texts.push(TextItem::new(x + 14.0, y + 52.0, 104.0, &media.title, 13.0, primary()).weight(500));
                s.icons.push(IconItem::new(Rect::new(x + cw - 68.0, y + 12.0, 56.0, 56.0),
                                           owned_icon("widget-media.svg")).headroom(2.0));
            }
        }
    }
    let mut y = lay.favs_header_y;
    let row_h = lay.row_h;
    let mut idx = 0usize;
    if lay.fav_shown > 0 {
        s.texts.push(TextItem::new(24.0, y, 200.0, "Favorites", 12.0, secondary()).weight(600));
        y = lay.favs_start_y;
        for (name, icon) in favorites.iter().take(lay.fav_shown) {
            let r = Rect::new(12.0, y, LAUNCHER_W - 24.0, row_h);
            if idx == selected {
                s.quads.push(Quad::new(r, 12.0, Color::hex(0xffffff, 0.11), QuadKind::Selection));
            }
            s.icons.push(IconItem::new(Rect::new(24.0, y + 6.0, 32.0, 32.0), icon.clone()).headroom(2.0));
            s.texts.push(TextItem::new(68.0, y + 13.0, 300.0, name, 14.0, primary()).weight(500));
            s.texts.push(TextItem::new(LAUNCHER_W - 180.0, y + 14.0, 156.0, "Application", 12.0, secondary()).right());
            y += lay.row_pitch; idx += 1;
        }
    }
    s.texts.push(TextItem::new(24.0, lay.sugg_header_y, 300.0,
                               if query_empty { "Suggestions" } else { "Results" },
                               12.0, secondary()).weight(600));
    y = lay.sugg_start_y;
    for row in rows.iter().take(lay.visible_rows) {
        let rw = if row.action == "matcha-extra-row" { 520.0 } else { LAUNCHER_W - 24.0 };
        let r = Rect::new(12.0, y, rw, row_h);
        if idx == selected {
            s.quads.push(Quad::new(r, 12.0, Color::hex(0xffffff, 0.11), QuadKind::Selection));
        }
        s.icons.push(IconItem::new(Rect::new(24.0, y + 6.0, 32.0, 32.0), row.icon.clone()).headroom(2.0));
        let kind_reserve = if row.action == "matcha-extra-row" { 16.0 } else { 132.0 };
        let content_right = rw - kind_reserve;
        let title_w = row.title.chars().count() as f32 * 7.8 + 14.0;
        let alias_w = row.alias.as_ref()
            .map(|a| (a.chars().count() as f32 * 7.0 + 18.0).max(40.0))
            .unwrap_or(0.0);
        let alias_x = content_right - alias_w;
        let text_right = if alias_w > 0.0 { alias_x - 18.0 } else { content_right };
        s.texts.push(TextItem::new(68.0, y + 13.0, (text_right - 68.0).max(60.0),
                                   &row.title, 14.0, primary()).weight(500));
        let tx = 68.0 + title_w;
        if !row.subtitle.is_empty() && tx < text_right - 24.0 {
            let max_sub = ((text_right - tx) / 6.9).max(0.0) as usize;
            let sub = if row.subtitle.chars().count() > max_sub && max_sub > 1 {
                row.subtitle.chars().take(max_sub - 1).collect::<String>() + "…"
            } else { row.subtitle.clone() };
            s.texts.push(TextItem::new(tx, y + 14.0, (text_right - tx).max(20.0),
                                       &sub, 13.0, secondary()));
        }
        if let Some(alias) = &row.alias {
            if alias_x >= tx + 18.0 || row.subtitle.is_empty() {
                s.quads.push(Quad::new(Rect::new(alias_x, y + 11.0, alias_w, 22.0), 6.0,
                                       Color::hex(0xffffff, 0.08), QuadKind::Solid));
                s.texts.push(TextItem::new(alias_x, y + 15.0, alias_w, alias, 11.5,
                                           primary().with_alpha(0.84)).weight(500).center());
            }
        }
        if row.action != "matcha-extra-row" {
            s.texts.push(TextItem::new(LAUNCHER_W - 140.0, y + 14.0, 116.0, &row.kind,
                                       12.0, secondary()).right());
        }
        y += lay.row_pitch; idx += 1;
    }
    if let Some(row) = rows.get(selected.saturating_sub(lay.fav_shown)) {
        if row.action == "matcha-extra-row" {
            let card = Rect::new(556.0, 118.0, 300.0, 128.0);
            let half = card.w / 2.0;
            s.quads.push(Quad::new(Rect::new(card.x + half, card.y + 16.0, 1.0, card.h - 32.0), 0.0,
                                   edge_color().with_alpha(0.35), QuadKind::Hairline));
            let expr_size = if row.subtitle.chars().count() > 12 { 17.0 } else { 22.0 };
            let ans_size = if row.title.chars().count() > 10 { 22.0 } else { 30.0 };
            s.texts.push(TextItem::new(card.x + 12.0, card.y + 52.0 + (30.0 - expr_size), half - 24.0,
                                       &row.subtitle, expr_size, primary()).weight(500).center());
            s.texts.push(TextItem::new(card.x + half + 12.0, card.y + 52.0 + (30.0 - ans_size), half - 24.0,
                                       &row.title, ans_size, primary()).weight(600).center());
            s.texts.push(TextItem::new(card.x + half - 10.0, card.y + 62.0, 20.0, "\u{2192}", 15.0,
                                       secondary().with_alpha(0.7)).center());
            for (lx, label) in [(card.x, "Expression"), (card.x + half, "Result")] {
                let pill = Rect::new(lx + half / 2.0 - 44.0, card.y + 96.0, 88.0, 22.0);
                s.texts.push(TextItem::new(pill.x, pill.y + 4.5, pill.w, label, 11.0, secondary().with_alpha(0.75)).weight(500).center());
            }
        }
    }
    // Footer: circular Actions button left, optional status toast, split Primary + Actions pills right.
    let fy = FOOTER_Y;
    s.quads.push(Quad::new(Rect::new(0.0, fy - 12.0, LAUNCHER_W, 1.0), 0.0, edge_color().with_alpha(0.3), QuadKind::Hairline));
    s.quads.push(Quad::new(FOOTER_MENU_RECT, 18.0,
                           Color::hex(0xffffff, 0.09), QuadKind::Dot));
    s.icons.push(IconItem::new(Rect::new(FOOTER_MENU_RECT.x + 9.0, fy + 9.0, 18.0, 18.0),
                               owned_icon("cc-overview.svg")).tinted(primary()).headroom(2.0));
    s.input_regions.push(FOOTER_MENU_RECT);
    if let Some(msg) = status.filter(|m| !m.is_empty()) {
        let max_w = FOOTER_PRIMARY_RECT.x - FOOTER_MENU_RECT.right() - 24.0;
        let tw = (msg.chars().count() as f32 * 6.9 + 24.0).clamp(120.0, max_w.max(120.0));
        let pill = Rect::new(FOOTER_MENU_RECT.right() + 12.0, fy + 2.0, tw, 32.0);
        s.quads.push(Quad::new(pill, 16.0, Color::hex(0xffffff, 0.08), QuadKind::Solid));
        s.texts.push(TextItem::new(pill.x + 12.0, pill.y + 8.0, pill.w - 24.0,
                                   msg, 12.0, primary().with_alpha(0.92)).weight(500));
    }
    if !footer_action.is_empty() {
        let primary_rect = FOOTER_PRIMARY_RECT;
        s.quads.push(Quad::new(primary_rect, 18.0, Color::hex(0xffffff, 0.08), QuadKind::Solid));
        s.texts.push(TextItem::new(primary_rect.x + 14.0, fy + 10.0, primary_rect.w - 42.0,
                                   footer_action, 13.0, primary()).weight(500));
        s.texts.push(TextItem::new(primary_rect.right() - 28.0, fy + 10.0, 20.0,
                                   "↵", 13.0, secondary()).center());
    }
    if let Some(label) = modk_label {
        let actions_rect = FOOTER_ACTIONS_RECT;
        s.quads.push(Quad::new(actions_rect, 18.0, Color::hex(0xffffff, 0.06), QuadKind::Solid));
        let label = if label.contains("Actions") { label.to_string() } else { format!("Actions {label}") };
        s.texts.push(TextItem::new(actions_rect.x + 8.0, fy + 10.0, actions_rect.w - 16.0,
                                   &label, 12.0, secondary()).center());
    }
    let _ = first_screen;
    s
}

/// File search (Raycast ref): list left, metadata preview right on
/// plain glass (no card slab), footer Open + Actions Mod+K.
pub fn file_search(query: &str, files: &[(&str, &str)], selected: usize, solid: bool) -> Surface {
    let panel = Rect::new(0.0, 0.0, LAUNCHER_W, LAUNCHER_H);
    let mut s = Surface { logical_size: (LAUNCHER_W, LAUNCHER_H), exclusive_zone: -1,
        input_regions: vec![panel], ..Default::default() };
    if !solid { s.blur_regions.push(panel.inset(3.0)); }
    s.quads.push(Quad::new(panel, 26.0, glass_color(solid), QuadKind::Glass));
    s.texts.push(TextItem::new(24.0, 24.0, 30.0, "\u{2190}", 18.0, secondary()).center());
    s.texts.push(TextItem::new(68.0, 27.0, 500.0, query, 20.0, primary()).weight(500));
    s.quads.push(Quad::new(Rect::new(0.0, 76.0, LAUNCHER_W, 1.0), 0.0, edge_color().with_alpha(0.3), QuadKind::Hairline));
    let list_w = 372.0;
    s.quads.push(Quad::new(Rect::new(list_w, 76.0, 1.0, LAUNCHER_H - 128.0), 0.0, edge_color().with_alpha(0.3), QuadKind::Hairline));
    s.texts.push(TextItem::new(24.0, 92.0, 200.0, "Files", 12.0, secondary()).weight(600));
    let mut y = 118.0;
    for (i, (name, icon)) in files.iter().enumerate() {
        if i == selected {
            s.quads.push(Quad::new(Rect::new(12.0, y, 336.0, 44.0), 12.0,
                                   Color::hex(0xffffff, 0.11), QuadKind::Selection));
        }
        s.icons.push(IconItem::new(Rect::new(24.0, y + 6.0, 32.0, 32.0), launcher_icon(icon)).headroom(2.0));
        s.texts.push(TextItem::new(68.0, y + 13.0, 280.0, name, 14.0, primary()).weight(500));
        y += 48.0;
    }
    if let Some((name, icon)) = files.get(selected) {
        s.icons.push(IconItem::new(Rect::new(578.0, 96.0, 96.0, 96.0), launcher_icon(icon)).headroom(2.0)); // center 620 = pane center
        s.texts.push(TextItem::new(384.0, 262.0, 200.0, "Metadata", 12.0, secondary()).weight(600));
        let meta = [("Name", *name), ("Where", "~/Documents/Matcha"), ("Type", "Document"),
                    ("Size", "910 bytes"), ("Modified", "Today at 08.56")];
        let mut my = 292.0;
        for (k, v) in meta {
            s.texts.push(TextItem::new(384.0, my, 120.0, k, 13.0, secondary()));
            s.texts.push(TextItem::new(556.0, my, 300.0, v, 13.0, primary()).right());
            s.quads.push(Quad::new(Rect::new(384.0, my + 24.0, 472.0, 1.0), 0.0, edge_color().with_alpha(0.22), QuadKind::Hairline));
            my += 36.0;
        }
    }
    let fy = LAUNCHER_H - 48.0;
    s.quads.push(Quad::new(Rect::new(0.0, fy - 4.0, LAUNCHER_W, 1.0), 0.0, edge_color().with_alpha(0.3), QuadKind::Hairline));
    s.icons.push(IconItem::new(Rect::new(20.0, fy + 6.0, 22.0, 22.0), launcher_icon("search")).headroom(2.0));
    s.texts.push(TextItem::new(50.0, fy + 9.0, 200.0, "Search Files", 13.0, secondary()));
    s.texts.push(TextItem::new(LAUNCHER_W - 300.0, fy + 9.0, 276.0, "Open  \u{21b5}    Actions  Mod+K", 13.0, primary()).weight(500).right());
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
    // Type filter chip (Raycast: All Types / Text / Images / Files / Links)
    let chip = Rect::new(LAUNCHER_W - 152.0, 20.0, 128.0, 32.0);
    s.quads.push(Quad::new(chip, 8.0, Color::hex(0xffffff, 0.07), QuadKind::Solid));
    s.texts.push(TextItem::new(chip.x, chip.y + 7.0, chip.w, "All Types  \u{2304}", 12.5, primary()).weight(500).center());
    let list_w = 416.0;
    s.quads.push(Quad::new(Rect::new(452.0, 72.0, 1.0, LAUNCHER_H - 136.0), 0.0,
                           edge_color().with_alpha(0.35), QuadKind::Hairline));
    let mut y = 84.0;
    if entries.is_empty() {
        s.texts.push(TextItem::new(24.0, y + 8.0, 380.0, "No copies yet", 14.0, secondary()));
        s.texts.push(TextItem::new(24.0, y + 32.0, 380.0, "Copy something and it lands here", 12.5, secondary()));
    }
    for (i, (text, pinned)) in entries.iter().enumerate() {
        if y + 56.0 > LAUNCHER_H - 64.0 { break; }
        if i == selected {
            s.quads.push(Quad::new(Rect::new(12.0, y, list_w, 56.0), 12.0,
                                   Color::hex(0xffffff, 0.11), QuadKind::Selection));
        }
        let title: String = text.chars().take(42).collect();
        s.texts.push(TextItem::new(24.0, y + 10.0, 390.0, &title, 14.0, primary()).weight(500));
        s.texts.push(TextItem::new(24.0, y + 32.0, 390.0,
                                   if *pinned { "Pinned" } else { "Text" }, 12.0, secondary()));
        y += 60.0;
    }
    if let Some((text, _)) = entries.get(selected) {
        let preview: String = text.chars().take(220).collect();
        // Preview pane: plain on glass, no slab (Brayan weird
        // background rule applies here too).
        for (i, chunk) in preview.as_bytes().chunks(46).take(12).enumerate() {
            let line = String::from_utf8_lossy(chunk);
            s.texts.push(TextItem::new(476.0, 84.0 + i as f32 * 20.0, 380.0,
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
    fn default_bar_tinted_glass_real_text_and_tray() {
        let s = menu_bar(1920.0, false, false);
        let g = s.quads.iter().find(|q| q.kind == QuadKind::Glass).unwrap();
        assert!((g.color.3 - 0.40).abs() < 1e-6, "default scrim alpha");
        assert_eq!(s.blur_regions.len(), 1);
        assert_eq!(s.exclusive_zone, 32);
        let input_area: f32 = s.input_regions.iter().map(|r| r.w * r.h).sum();
        assert!(input_area < 1920.0 * BAR_H * 0.6, "input {input_area}");
        assert!(s.texts.iter().any(|t| t.text == "Files" && t.weight == 700));
        assert!(s.texts.iter().all(|t| t.size == 13.5 && t.y == 8.0), "one size, one baseline");
        assert!(s.texts.iter().filter(|t| t.text != "Files").all(|t| t.weight == 500));
        assert!(s.texts.iter().any(|t| t.text.contains("PM") && !t.mono), "Geist clock");
        assert_eq!(s.icons.len(), 4, "3 breeze tray + owned control center");
        assert!(s.icons[..3].iter().all(|i| i.tint.is_some()), "symbolic tray tinted");
        assert!(s.icons[3].tint.is_none(), "owned icon untouched");
    }
    #[test]
    fn tinted_bar_glass_is_058() {
        let s = menu_bar(1920.0, true, false);
        let g = s.quads.iter().find(|q| q.kind == QuadKind::Glass).unwrap();
        assert!((g.color.3 - 0.58).abs() < 1e-6);
        assert_eq!(s.blur_regions.len(), 1);
        assert!(menu_bar(1920.0, true, true).blur_regions.is_empty(), "solid needs no blur");
    }
    #[test]
    fn dock_magnification_peak_and_headroom() {
        let a = proof_dock_apps();
        let cx = DOCK_GROWTH_RESERVE / 2.0 + DOCK_PAD + DOCK_ICON / 2.0 + 3.0 * (DOCK_ICON + DOCK_GAP);
        let s = dock(&a, Some(cx), true, false, false);
        assert_eq!(s.icons.len(), a.len());
        assert!((s.icons[3].rect.w - 67.2).abs() < 0.01, "peak {}", s.icons[3].rect.w);
        assert!(s.icons[3].rect.y >= 0.0, "peak icon must not clip surface top");
        assert!(s.icons[2].rect.w > 48.0 && s.icons[2].rect.w < s.icons[3].rect.w);
        assert_eq!(s.input_regions[0].y, DOCK_HEADROOM);
        // Neighbor-push: scaled boxes never overlap, exact 12px gap
        // (separator slot gets its wider 25px channel).
        for w in s.icons.windows(2) {
            let gap = w[1].rect.x - w[0].rect.right();
            assert!(gap >= DOCK_GAP - 0.01, "icon gap {gap} must not overlap");
        }
        // Rest spacing: 48 icon, 12 gap, 16 pad (Brayan: too close).
        let rest = dock(&a, None, true, false, false);
        assert!((rest.icons[1].rect.x - rest.icons[0].rect.right() - 12.0).abs() < 0.01);
        assert!((rest.input_regions[0].w - dock_rest_width(&a)).abs() < 0.01);
        assert_eq!(rest.logical_size.0, dock_width(&a), "fixed surface, slab grows inside");
        assert!(s.blur_regions[0].y >= DOCK_HEADROOM);
        assert_eq!(s.exclusive_zone, 0, "smart auto-hide");
        assert_eq!(dock(&a, None, true, true, false).exclusive_zone, 84, "pinned");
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
        assert!(first.texts.iter().any(|t| t.text.contains("Mod+K")));
        assert!(!first.texts.iter().any(|t| t.text.contains("Ctrl")), "never Ctrl+K");
        let g = &first.quads[0];
        assert_eq!(g.kind, QuadKind::Glass);
        assert!((g.color.3 - 0.88).abs() < 1e-6);
        assert_eq!(g.radius, 24.0); // canonical panel radius, symmetry audit
        assert_eq!(first.exclusive_zone, -1);
        assert!(first.quads.iter().any(|q| q.kind == QuadKind::Selection));
        // Favorites row + airy two-line rows carry real titles/subtitles.
        assert!(first.texts.iter().any(|t| t.text == "Favorites"));
        assert!(first.texts.iter().any(|t| t.text == "Ghostty"), "subtitle line");
        assert!(first.icons.len() >= 6); // header/footer marks + favorites/rows, clipped to panel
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
    #[test]
    fn cpu_ring_arc_reflects_percentage() {
        let widgets_low = WidgetSnapshot {
            cpu: Some(CpuWidget { percent: 15 }),
            ..Default::default()
        };
        let widgets_high = WidgetSnapshot {
            cpu: Some(CpuWidget { percent: 85 }),
            ..Default::default()
        };
        let s_low = launcher_live_with_prompt(&[], 0, &[], true, false, "", true,
                                              "Open", Some("Mod+K"), Some(&widgets_low), None, None);
        let s_high = launcher_live_with_prompt(&[], 0, &[], true, false, "", true,
                                               "Open", Some("Mod+K"), Some(&widgets_high), None, None);
        let arc_low = s_low.quads.iter().find(|q| q.kind == QuadKind::RingArc).unwrap();
        let arc_high = s_high.quads.iter().find(|q| q.kind == QuadKind::RingArc).unwrap();
        assert!((arc_low.progress - 0.15).abs() < 1e-4);
        assert!((arc_high.progress - 0.85).abs() < 1e-4);
    }
}
