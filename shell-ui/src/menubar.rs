//! Pure menu bar & tray/menu adaptation, pointer routing, icon lookup,
//! pixmap cache seeding, keyboard navigation, and menu overlay state.
//!
//! No Wayland or D-Bus access here — `main.rs` drives `TrayHandle`,
//! Wayland surfaces, and `IconCache` through these helpers.
//!
//! Honest limits in this slice:
//! - Overlay icons (`overlay_icon_name` / `overlay_pixmaps`) render
//!   as a real 9px badge over the app's real icon. Pixmaps are seeded
//!   untouched (aspect-contain only): never desaturated or recolored.
//!   Owned status glyphs are only the system cluster (wifi/volume/
//!   battery/bluetooth/focus); every third-party app keeps its real
//!   StatusNotifier pixmap or theme icon.
//! - `menu_bar_layout` (Phase 2) uses `headroom = 1.4` for 18px bar
//!   icons (`raster_px` = 26 @1x, 51 @2x) and 16px menu icons (23 @1x,
//!   45 @2x), so pixmap/icon-data cache seeding computes keys using that
//!   exact headroom (`BAR_ICON_HEADROOM`) so `prewarm_surface` hits the
//!   cache and never tries to open `matcha-tray://` from disk.
//! - Submenu hover opens immediately (no 150ms dwell): `OpenSubmenu` is
//!   sent at most once per row per session, and already-populated
//!   children render immediately.

use matcha_render::icons::{decode_png_bytes, resize_contain, IconCache, IconKey, RgbaImage};
use matcha_render::menu::{
    max_visible_rows_for_height, menu_panel_fit, menu_with_submenu_fit, MenuEntry, MenuHit,
    MenuToggle, MenuView, MENU_ICON_SIZE, MENU_MAX_VISIBLE_ROWS,
};
use matcha_render::scene::{
    owned_icon, BarContent, BarGlass, BarHit, BarIcon, BarStatusItem, BarTrayItem, StatusGlyph,
    BAR_H, BAR_ICON_SIZE, BAR_TEXT_SIZE,
};
use surfaces_core::control_center::{ControlCenter, NetworkState};
use crate::live_data::{BatteryState, BatteryStatus};
use matcha_render::text::TextEngine;
use matcha_render::{Color, Rect, Surface, TextItem};
use matcha_settings::config::{Config, MenuBar};
use matcha_tray::{best_pixmap, ClickKind, IconCandidate, MenuNode, Pixmap, Status, ToggleKind, TrayItem};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;
pub const BTN_MIDDLE: u32 = 0x112;

/// Matches Phase 2 `menu_bar_layout` and `menu_panel` `IconItem::headroom`.
pub const ICON_HEADROOM: f32 = 1.4;
/// Hover dwell before showing a tray icon tooltip pill.
pub const TOOLTIP_DWELL: Duration = Duration::from_millis(600);
/// Gap between the menu bar bottom (32) and a dropped menu panel top (36).
pub const MENU_BAR_GAP: f32 = 4.0;
pub const MENU_TOP_Y: f32 = BAR_H + MENU_BAR_GAP;
/// Horizontal margin keeping menu panels inside output bounds.
pub const MENU_EDGE_PAD: f32 = 8.0;

const ICON_THEMES: &[&str] = &["breeze-dark", "breeze", "hicolor"];
const ICON_SUBDIRS: &[&str] = &[
    "status/22",
    "status/16",
    "status/scalable",
    "apps/22",
    "apps/scalable",
    "scalable/status",
    "scalable/apps",
    "22x22/status",
    "48x48/apps",
];

/// Return the configured base `BarGlass` independent of the `solid_background` override.
pub fn bar_glass_base_from_config(cfg: &Config) -> BarGlass {
    match cfg.menu_bar {
        MenuBar::Frosted => BarGlass::Tinted,
        MenuBar::Solid => BarGlass::Solid,
        MenuBar::Clear => BarGlass::Scrim,
    }
}

/// Derive effective bar glass from the configured base mode and runtime solid override.
pub fn effective_bar_glass(base: BarGlass, solid: bool) -> BarGlass {
    if solid { BarGlass::Solid } else { base }
}

/// Pure decision helper for Wayland `wl_surface.set_input_region`:
/// always send on the first commit (`sent == None`), including an
/// explicitly empty region (e.g. click-through tooltip). Subsequent
/// commits resend only when quantized rects change.
pub fn should_send_input_region(
    sent: &Option<Vec<(i32, i32, i32, i32)>>,
    next: &[(i32, i32, i32, i32)],
) -> bool {
    match sent {
        None => true,
        Some(prev) => prev.as_slice() != next,
    }
}

/// Compute the union of the previous and current SHM damage rects,
/// clamped to `(0..buf_w, 0..buf_h)`.
pub fn union_damage_rect(
    prev: Option<(i32, i32, i32, i32)>,
    curr: Option<(i32, i32, i32, i32)>,
    buf_w: i32,
    buf_h: i32,
) -> (i32, i32, i32, i32) {
    let rect = match (prev, curr) {
        (Some(a), Some(b)) => (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => (0, 0, buf_w, buf_h),
    };
    let x0 = rect.0.clamp(0, buf_w.max(0));
    let y0 = rect.1.clamp(0, buf_h.max(0));
    let x1 = rect.2.clamp(x0, buf_w.max(0));
    let y1 = rect.3.clamp(y0, buf_h.max(0));
    if x1 > x0 && y1 > y0 {
        (x0, y0, x1 - x0, y1 - y0)
    } else {
        (0, 0, buf_w.max(0), buf_h.max(0))
    }
}

/// Map `matcha-settings` config to the menu bar glass ladder.
///
/// Brayan 2026-12-24 override: `MenuBar::Clear` maps to `BarGlass::Scrim`
/// (alpha 0.40 + blur) because a fully transparent bar over wallpaper
/// felt unpolished. `solid_background` always forces `BarGlass::Solid`.
pub fn bar_glass_from_config(cfg: &Config) -> BarGlass {
    effective_bar_glass(bar_glass_base_from_config(cfg), cfg.solid_background)
}

/// Default icon theme roots: `/usr/share/icons` and `~/.local/share/icons`.
pub fn default_icon_roots() -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from("/usr/share/icons")];
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            roots.push(PathBuf::from(home).join(".local/share/icons"));
        }
    }
    roots
}

/// Resolve a themed icon name through:
/// (a) `icon_theme_path` if non-empty,
/// (b) `breeze-dark`, `breeze`, `hicolor` under `roots`,
/// searching `ICON_SUBDIRS` with extensions `svg` then `png`.
/// Names ending in `-symbolic` set `symbolic = true` (primary tint).
pub fn resolve_themed_icon_in(
    name: &str,
    icon_theme_path: &str,
    roots: &[PathBuf],
) -> Option<(PathBuf, bool)> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let symbolic = name.ends_with("-symbolic")
        || name.ends_with("-symbolic.svg") || name.ends_with("-symbolic.png");
    // Some apps send an absolute path as IconName: use it verbatim.
    if name.starts_with('/') {
        let p = PathBuf::from(name);
        return p.is_file().then_some((p, symbolic));
    }
    let has_ext = name.ends_with(".svg") || name.ends_with(".png")
        || name.ends_with(".ico");

    let check_dir = |dir: &Path| -> Option<PathBuf> {
        if has_ext {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        } else {
            for ext in ["svg", "png", "ico"] {
                let p = dir.join(format!("{name}.{ext}"));
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    };

    // (a) App-provided IconThemePath first.
    let tp = icon_theme_path.trim();
    if !tp.is_empty() {
        let base = Path::new(tp);
        if let Some(p) = check_dir(base) {
            return Some((p, symbolic));
        }
        for sub in ICON_SUBDIRS {
            if let Some(p) = check_dir(&base.join(sub)) {
                return Some((p, symbolic));
            }
        }
    }

    // (b) Standard theme directories under configured roots.
    for root in roots {
        for theme in ICON_THEMES {
            let theme_dir = root.join(theme);
            for sub in ICON_SUBDIRS {
                if let Some(p) = check_dir(&theme_dir.join(sub)) {
                    return Some((p, symbolic));
                }
            }
        }
    }
    None
}

/// Synthetic cache key for a tray bar pixmap revision.
pub fn tray_pixmap_cache_key(item_key: &str, revision: u64) -> PathBuf {
    PathBuf::from(format!("matcha-tray://{item_key}/{revision}"))
}

/// Synthetic cache key for an inline DBusMenu PNG `icon-data` payload.
pub fn menu_icon_cache_key(hash: u64) -> PathBuf {
    PathBuf::from(format!("matcha-tray-menu://{hash:016x}"))
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Raster px requested by `IconItem::raster_px(scale)` for `logical` size
/// with `ICON_HEADROOM` (1.4).
pub fn icon_raster_px(logical: f32, scale: f32) -> u32 {
    (logical * scale * ICON_HEADROOM).ceil().max(1.0) as u32
}

fn seed_image_scales(
    cache: &mut IconCache,
    key_path: &Path,
    src: &RgbaImage,
    logical: f32,
    extra_scale: f32,
) {
    seed_image_scales_with(cache, key_path, src, logical, extra_scale);
}

fn seed_image_scales_with(
    cache: &mut IconCache,
    key_path: &Path,
    src: &RgbaImage,
    logical: f32,
    extra_scale: f32,
) {
    let mut scales = vec![1.0f32, 2.0f32];
    let s = extra_scale.max(1.0);
    if !scales.iter().any(|x| (*x - s).abs() < 0.01) {
        scales.push(s);
    }
    for scale in scales {
        let px = icon_raster_px(logical, scale);
        let key = IconKey::new(key_path, px);
        if !cache.contains(&key) {
            // Real pixmap, untouched: aspect-contain resize only.
            let resized = if src.w == px && src.h == px {
                src.clone()
            } else {
                resize_contain(src, px)
            };
            cache.insert(key, resized);
        }
    }
}

/// Tracks synthetic `matcha-tray://` paths inserted into `IconCache` so
/// stale revisions from animated tray icons are pruned without touching
/// dock or launcher icon cache entries. Also caches decoded inline
/// DBusMenu PNG payloads by content hash so submenu hover does not
/// repeatedly decode identical images and scale changes can re-seed cheaply.
#[derive(Default)]
pub struct TrayIconTracker {
    bar_paths: HashSet<PathBuf>,
    menu_paths: HashSet<PathBuf>,
    decoded_inline: HashMap<u64, Option<RgbaImage>>,
}

impl TrayIconTracker {
    pub fn track_bar(&mut self, path: PathBuf) {
        self.bar_paths.insert(path);
    }
    pub fn track_menu(&mut self, path: PathBuf) {
        self.menu_paths.insert(path);
    }
    pub fn prune_bar(&mut self, live: &HashSet<PathBuf>, cache: &mut IconCache) {
        let stale: Vec<PathBuf> = self
            .bar_paths
            .iter()
            .filter(|p| !live.contains(*p))
            .cloned()
            .collect();
        for p in stale {
            cache.invalidate(&p);
            self.bar_paths.remove(&p);
        }
    }
    pub fn prune_menu(&mut self, live: &HashSet<PathBuf>, cache: &mut IconCache) {
        let stale: Vec<PathBuf> = self
            .menu_paths
            .iter()
            .filter(|p| !live.contains(*p))
            .cloned()
            .collect();
        for p in stale {
            cache.invalidate(&p);
            self.menu_paths.remove(&p);
        }
        let live_hashes: HashSet<u64> = live
            .iter()
            .filter_map(|p| {
                p.to_str()
                    .and_then(|s| s.strip_prefix("matcha-tray-menu://"))
                    .and_then(|hex| u64::from_str_radix(hex, 16).ok())
            })
            .collect();
        self.decoded_inline.retain(|h, _| live_hashes.contains(h));
    }
    #[cfg(test)]
    pub fn bar_count(&self) -> usize {
        self.bar_paths.len()
    }
    #[cfg(test)]
    pub fn menu_count(&self) -> usize {
        self.menu_paths.len()
    }
    #[cfg(test)]
    pub fn inline_cache_len(&self) -> usize {
        self.decoded_inline.len()
    }
}

/// Seed a tray `Pixmap` into `IconCache` under `matcha-tray://{key}/{rev}`.
/// When `also_menu_size` is true, also seeds at `MENU_ICON_SIZE` (16px) so
/// overflow menu rows hit the cache at 1x and 2x without synthetic misses.
pub fn seed_tray_pixmap(
    cache: &mut IconCache,
    item_key: &str,
    pixmap: &Pixmap,
    extra_scale: f32,
) -> (PathBuf, u64) {
    let rev = pixmap.revision();
    let path = tray_pixmap_cache_key(item_key, rev);
    let src = RgbaImage {
        w: pixmap.width,
        h: pixmap.height,
        rgba: pixmap.to_rgba(),
    };
    seed_image_scales_with(cache, &path, &src, BAR_ICON_SIZE, extra_scale);
    (path, rev)
}

/// Seed a tray `Pixmap` at `MENU_ICON_SIZE` as well as `BAR_ICON_SIZE`.
pub fn seed_tray_pixmap_for_menu(
    cache: &mut IconCache,
    item_key: &str,
    pixmap: &Pixmap,
    extra_scale: f32,
) -> (PathBuf, u64) {
    let rev = pixmap.revision();
    let path = tray_pixmap_cache_key(item_key, rev);
    let src = RgbaImage {
        w: pixmap.width,
        h: pixmap.height,
        rgba: pixmap.to_rgba(),
    };
    seed_image_scales_with(cache, &path, &src, BAR_ICON_SIZE, extra_scale);
    seed_image_scales_with(cache, &path, &src, MENU_ICON_SIZE, extra_scale);
    (path, rev)
}

/// Resolve one `TrayItem`'s icon following `icon_candidates()` order.
/// Seeds pixmaps into `cache` and records synthetic paths in `live_keys`.
/// When `for_menu` is true, seeds pixmaps at `MENU_ICON_SIZE` too.
/// Falls back to untinted `launcher-fallback.svg` when nothing resolves.
pub fn resolve_tray_item_icon(
    item: &TrayItem,
    roots: &[PathBuf],
    cache: &mut IconCache,
    tracker: &mut TrayIconTracker,
    live_keys: &mut HashSet<PathBuf>,
    extra_scale: f32,
) -> BarIcon {
    resolve_tray_item_icon_sized(item, roots, cache, tracker, live_keys, extra_scale, false)
}

pub fn resolve_tray_item_icon_sized(
    item: &TrayItem,
    roots: &[PathBuf],
    cache: &mut IconCache,
    tracker: &mut TrayIconTracker,
    live_keys: &mut HashSet<PathBuf>,
    extra_scale: f32,
    for_menu: bool,
) -> BarIcon {
    for cand in item.icon_candidates() {
        match cand {
            IconCandidate::AttentionName(name) | IconCandidate::Name(name) => {
                if let Some((path, symbolic)) =
                    resolve_themed_icon_in(name, &item.icon_theme_path, roots)
                {
                    return BarIcon::Themed { path, symbolic };
                }
            }
            IconCandidate::AttentionPixmaps(pxs) | IconCandidate::Pixmaps(pxs) => {
                if let Some(best) = best_pixmap(pxs, 36) {
                    let (cache_key, revision) = if for_menu {
                        seed_tray_pixmap_for_menu(cache, &item.key, best, extra_scale)
                    } else {
                        seed_tray_pixmap(cache, &item.key, best, extra_scale)
                    };
                    tracker.track_bar(cache_key.clone());
                    live_keys.insert(cache_key.clone());
                    return BarIcon::Pixmap {
                        cache_key,
                        revision,
                    };
                }
            }
        }
    }
    BarIcon::Themed {
        path: owned_icon("launcher-fallback.svg"),
        symbolic: false,
    }
}

/// Resolve the real SNI overlay icon (badge), if the app sent one.
pub fn resolve_tray_overlay_icon(
    item: &TrayItem,
    roots: &[PathBuf],
    cache: &mut IconCache,
    tracker: &mut TrayIconTracker,
    live_keys: &mut HashSet<PathBuf>,
    extra_scale: f32,
) -> Option<BarIcon> {
    if !item.overlay_icon_name.is_empty() {
        if let Some((path, symbolic)) =
            resolve_themed_icon_in(&item.overlay_icon_name, &item.icon_theme_path, roots)
        {
            return Some(BarIcon::Themed { path, symbolic });
        }
    }
    if let Some(best) = best_pixmap(&item.overlay_pixmaps, 18) {
        let key = format!("{}/overlay", item.key);
        // Badge draws at 9 logical px; seed that raster size too or
        // prewarm misses the synthetic key and tries disk.
        let rev = best.revision();
        let cache_key = tray_pixmap_cache_key(&key, rev);
        let src = RgbaImage { w: best.width, h: best.height, rgba: best.to_rgba() };
        seed_image_scales(cache, &cache_key, &src, 9.0, extra_scale);
        let revision = rev;
        tracker.track_bar(cache_key.clone());
        live_keys.insert(cache_key.clone());
        return Some(BarIcon::Pixmap { cache_key, revision });
    }
    None
}

/// Adapt live `TrayItem`s into renderer `BarTrayItem`s, seeding pixmaps
/// and pruning stale revisions from `cache`. Items are ordered stably
/// (active/attention before passive, then case-insensitive label, then key)
/// so bar slots never reshuffle across restarts or D-Bus reconnects.
///
pub fn adapt_bar_tray(
    items: &[TrayItem],
    roots: &[PathBuf],
    cache: &mut IconCache,
    tracker: &mut TrayIconTracker,
    extra_scale: f32,
) -> Vec<BarTrayItem> {
    let mut ordered: Vec<&TrayItem> = items.iter().collect();
    ordered.sort_by(|a, b| {
        let rank = |it: &TrayItem| match it.status {
            Status::NeedsAttention => 0u8,
            Status::Active => 1u8,
            Status::Passive => 2u8,
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.label().to_lowercase().cmp(&b.label().to_lowercase()))
            .then_with(|| a.key.cmp(&b.key))
    });
    let mut live_keys = HashSet::new();
    let out: Vec<BarTrayItem> = ordered
        .into_iter()
        .map(|item| BarTrayItem {
            key: item.key.clone(),
            icon: resolve_tray_item_icon(item, roots, cache, tracker, &mut live_keys, extra_scale),
            overlay: resolve_tray_overlay_icon(item, roots, cache, tracker, &mut live_keys, extra_scale),
            attention: item.status == Status::NeedsAttention,
            passive: item.status == Status::Passive,
        })
        .collect();
    tracker.prune_bar(&live_keys, cache);
    out
}

/// Cached measured widths for `[app, "Window", clock]` keyed by `(app, clock, scale_bits)`.
/// Remeasures only when text or scale changes — never per hover frame.
#[derive(Default)]
pub struct BarWidthCache {
    key: Option<(String, String, u32)>,
    widths: Vec<f32>,
}

impl BarWidthCache {
    pub fn measure(
        &mut self,
        text: &mut TextEngine,
        app: &str,
        menus: &[String],
        clock: &str,
        scale: f32,
    ) -> Vec<f32> {
        let s = scale.max(1.0);
        let next_key = (app.to_string(), clock.to_string(), s.to_bits());
        if self.key.as_ref() == Some(&next_key) && self.widths.len() == 2 + menus.len() {
            return self.widths.clone();
        }
        let dummy = Color(1.0, 1.0, 1.0, 1.0);
        let mut ws = Vec::with_capacity(2 + menus.len());
        ws.push(text.measure(
            &TextItem::new(0.0, 0.0, 400.0, app, BAR_TEXT_SIZE, dummy).weight(600),
            s,
        ));
        for m in menus {
            ws.push(text.measure(
                &TextItem::new(0.0, 0.0, 400.0, m, BAR_TEXT_SIZE, dummy).weight(500),
                s,
            ));
        }
        ws.push(text.measure(
            &TextItem::new(0.0, 0.0, 400.0, clock, BAR_TEXT_SIZE, dummy).weight(500),
            s,
        ));
        self.key = Some(next_key);
        self.widths = ws.clone();
        ws
    }
}

/// Convenience helper building `BarContent` with `menus = ["Window"]`.
pub fn build_bar_content(
    app: &str,
    clock: &str,
    tray: Vec<BarTrayItem>,
    status: Vec<BarStatusItem>,
    text: &mut TextEngine,
    width_cache: &mut BarWidthCache,
    scale: f32,
) -> BarContent {
    let menus = vec!["Window".to_string()];
    let label_widths = width_cache.measure(text, app, &menus, clock, scale);
    BarContent {
        app: app.to_string(),
        menus,
        clock: clock.to_string(),
        tray,
        status,
        label_widths: Some(label_widths),
    }
}

/// Build the owned status cluster from real probe truth (daemon CC
/// snapshot + battery sysfs). Unknown hardware is omitted, known-off
/// is dimmed, Focus only shows when on (macOS behavior). Order left
/// to right: Focus, Bluetooth, Battery, Network, Volume, then CC.
pub fn status_cluster(cc: &ControlCenter, battery: Option<BatteryStatus>) -> Vec<BarStatusItem> {
    let mut out = Vec::new();
    if cc.focus {
        out.push(BarStatusItem::new(StatusGlyph::Focus));
    }
    if cc.bluetooth_known {
        out.push(if cc.bluetooth && !cc.airplane {
            BarStatusItem::new(StatusGlyph::Bluetooth)
        } else {
            BarStatusItem::dimmed(StatusGlyph::Bluetooth)
        });
    }
    if let Some(batt) = battery {
        // Real percent in every state; bolt only while charging
        // (Full / Not charging show fill, no bolt).
        out.push(BarStatusItem::new(match batt.state {
            BatteryState::Charging => StatusGlyph::BatteryCharging(batt.percent),
            _ => StatusGlyph::Battery(batt.percent),
        }));
    }
    match cc.network_state {
        NetworkState::WifiConnected => out.push(BarStatusItem::new(StatusGlyph::Wifi)),
        NetworkState::Ethernet => out.push(BarStatusItem::new(StatusGlyph::Ethernet)),
        NetworkState::WifiDisconnected | NetworkState::Off => {
            out.push(BarStatusItem::dimmed(StatusGlyph::WifiOff))
        }
        NetworkState::Unknown | NetworkState::Unavailable => {}
    }
    if cc.volume_known || cc.muted_known {
        out.push(BarStatusItem::new(if cc.muted {
            StatusGlyph::VolumeMute
        } else if cc.volume < 0.34 {
            StatusGlyph::VolumeLow
        } else {
            StatusGlyph::Volume
        }));
    }
    out
}

/// System-status category owned by Matcha's menu bar status cluster or
/// Control Center. Matching is table-driven across `(bus_name, id, icon_name,
/// title)` so duplicate colorful system applets never crowd the bar while
/// real third-party apps (Steam, Vesktop, Antigravity, VPN clients, etc.)
/// remain untouched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OwnedTrayCategory {
    Network,
    Bluetooth,
    Volume,
    Mic,
    Battery,
    DisplayBrightness,
    KeyboardBacklight,
}

impl OwnedTrayCategory {
    pub fn key(self) -> &'static str {
        match self {
            Self::Network => "status:network",
            Self::Bluetooth => "status:bluetooth",
            Self::Volume => "status:volume",
            Self::Mic => "status:mic",
            Self::Battery => "status:battery",
            Self::DisplayBrightness => "status:display",
            Self::KeyboardBacklight => "status:keyboard",
        }
    }

    /// True when Control Center owns this category unconditionally (so a
    /// duplicate system applet is hidden even when no dedicated status-bar
    /// glyph exists for it).
    pub fn always_owned_by_cc(self) -> bool {
        matches!(self, Self::Mic | Self::DisplayBrightness | Self::KeyboardBacklight)
    }
}

/// Table-driven dedupe rules matched case-insensitively against
/// `bus_name`, `id`, `icon_name`, and `title`. Keep tokens specific so
/// legitimate third-party apps (e.g. Steam, Discord/Vesktop, Surfshark,
/// Antigravity, Comic/Dynamic apps) never false-match.
pub const TRAY_DEDUPE_RULES: &[(OwnedTrayCategory, &[&str])] = &[
    (
        OwnedTrayCategory::Network,
        &[
            "nm-applet",
            "networkmanager",
            "org.freedesktop.networkmanager",
            "network-wireless",
            "network-wired",
            "network-tray",
            "connman-gtk",
            "wicd-gtk",
        ],
    ),
    (
        OwnedTrayCategory::Bluetooth,
        &[
            "blueman",
            "bluetooth-applet",
            "bluetooth-tray",
            "blueberry",
            "org.blueman",
            "org.bluez",
        ],
    ),
    (
        OwnedTrayCategory::Volume,
        &[
            "pasystray",
            "volumeicon",
            "audio-volume",
            "pulseaudio-system-tray",
            "xfce4-pulseaudio",
            "mate-volume-control",
            "kmix",
            "sound-applet",
        ],
    ),
    (
        OwnedTrayCategory::Mic,
        &[
            "audio-input-microphone",
            "microphone-sensitivity",
            "microphone-indicator",
            "mic-indicator",
            "mic-tray",
            "mic-mute",
            "micmute",
            "org.pipewire.mic",
            "wl-mic",
            "privacy-mic",
        ],
    ),
    (
        OwnedTrayCategory::Battery,
        &[
            "upower",
            "org.freedesktop.upower",
            "power-manager",
            "xfce4-power",
            "mate-power",
            "gnome-power",
            "power-profiles",
            "battery-indicator",
        ],
    ),
    (
        OwnedTrayCategory::DisplayBrightness,
        &[
            "display-brightness",
            "brightness-applet",
            "brightness-controller",
            "brightnessctl",
            "redshift",
            "gammastep",
            "wlsunset",
            "night-light",
            "nightlight",
        ],
    ),
    (
        OwnedTrayCategory::KeyboardBacklight,
        &[
            "kbd-backlight",
            "kbd_backlight",
            "keyboard-backlight",
            "keyboard-brightness",
        ],
    ),
];

/// Classify a tray item into an owned status/CC category using
/// `TRAY_DEDUPE_RULES` across `bus_name`, `id`, `icon_name`, and `title`.
pub fn classify_tray_item(item: &TrayItem) -> Option<OwnedTrayCategory> {
    let fields = [
        item.bus_name.to_lowercase(),
        item.id.to_lowercase(),
        item.icon_name.to_lowercase(),
        item.title.to_lowercase(),
    ];
    for &(cat, patterns) in TRAY_DEDUPE_RULES {
        if patterns
            .iter()
            .any(|pat| fields.iter().any(|f| f.contains(pat)))
        {
            return Some(cat);
        }
    }
    None
}

/// Which owned-status category key a third-party tray applet duplicates,
/// if any. Kept as `&'static str` for compatibility with status-key sets.
pub fn tray_status_category(item: &TrayItem) -> Option<&'static str> {
    classify_tray_item(item).map(OwnedTrayCategory::key)
}

/// Filter tray items duplicated by the owned status cluster.
pub fn dedup_tray<'a>(items: &'a [TrayItem], status: &[BarStatusItem]) -> Vec<&'a TrayItem> {
    let covered: HashSet<&str> = status.iter().map(|i| i.glyph.key()).collect();
    items
        .iter()
        .filter(|it| {
            tray_status_category(it).map(|c| !covered.contains(c)).unwrap_or(true)
        })
        .collect()
}

/// Filter tray items owned by either the live status cluster OR Control
/// Center (mic, display/brightness, keyboard backlight, plus known CC
/// audio/network/bluetooth controls). Keeps real third-party app icons.
pub fn dedup_tray_for_bar<'a>(
    items: &'a [TrayItem],
    status: &[BarStatusItem],
    cc: &ControlCenter,
) -> Vec<&'a TrayItem> {
    let mut covered: HashSet<&str> = status.iter().map(|i| i.glyph.key()).collect();
    if cc.volume_known || cc.muted_known {
        covered.insert(OwnedTrayCategory::Volume.key());
    }
    if cc.wifi_known || !matches!(cc.network_state, NetworkState::Unknown) {
        covered.insert(OwnedTrayCategory::Network.key());
    }
    if cc.bluetooth_known {
        covered.insert(OwnedTrayCategory::Bluetooth.key());
    }
    items
        .iter()
        .filter(|it| match classify_tray_item(it) {
            Some(cat) if cat.always_owned_by_cc() => false,
            Some(cat) => !covered.contains(cat.key()),
            None => true,
        })
        .collect()
}

/// Predicate for one `BarTrayItem` already adapted from `TrayItem`.
pub fn should_hide_tray_for_bar(
    item: &TrayItem,
    covered: &HashSet<&str>,
    cc: &ControlCenter,
) -> bool {
    match classify_tray_item(item) {
        Some(cat) if cat.always_owned_by_cc() => true,
        Some(OwnedTrayCategory::Volume) => {
            covered.contains("status:volume") || cc.volume_known || cc.muted_known
        }
        Some(OwnedTrayCategory::Network) => {
            covered.contains("status:network")
                || cc.wifi_known
                || !matches!(cc.network_state, NetworkState::Unknown)
        }
        Some(OwnedTrayCategory::Bluetooth) => {
            covered.contains("status:bluetooth") || cc.bluetooth_known
        }
        Some(cat) => covered.contains(cat.key()),
        None => false,
    }
}

/// Return the tooltip `(title, optional body)` for a tray item.
pub fn tooltip_for_item(item: &TrayItem) -> Option<(String, Option<String>)> {
    let label = item.label().trim();
    let tt_title = item.tooltip.title.trim();
    let tt_text = item.tooltip.text.trim();
    let title = if !tt_title.is_empty() {
        tt_title
    } else if !label.is_empty() {
        label
    } else if !tt_text.is_empty() {
        tt_text
    } else {
        return None;
    };
    let body = if !tt_text.is_empty() && tt_text != title {
        Some(tt_text.to_string())
    } else if !tt_title.is_empty() && !label.is_empty() && tt_title != label {
        // Show app label on second line only when tooltip title differs?
        // Actually prefer tooltip text; if empty and title != label, show nothing extra.
        None
    } else {
        None
    };
    Some((title.to_string(), body))
}

/// Subtitle for a DBusMenu header: tooltip text/title when non-empty
/// and distinct from `item.label()`.
pub fn menu_subtitle_for_item(item: &TrayItem) -> Option<String> {
    let label = item.label().trim();
    let text = item.tooltip.text.trim();
    if !text.is_empty() && text != label {
        return Some(text.to_string());
    }
    let title = item.tooltip.title.trim();
    if !title.is_empty() && title != label {
        return Some(title.to_string());
    }
    None
}

// --- Bar pointer routing ---

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BarAction {
    None,
    OpenAppMenu,
    OpenWindowMenu,
    OpenTrayMenu { key: String },
    OpenOverflowMenu,
    ToggleControlCenter,
    ToggleNotifications,
    ToggleSession,
    TrayClick { key: String, kind: ClickKind },
}

/// Pure hit test helper shared by bar and menu surfaces.
pub fn hit_test<T>(hits: &[(Rect, T)], px: f32, py: f32) -> Option<(Rect, &T)> {
    hits.iter()
        .find(|(r, _)| r.contains(px, py))
        .map(|(r, h)| (*r, h))
}

/// Pure routing function for pointer presses on the menu bar.
pub fn route_bar_click(hit: &BarHit, button: u32, item_is_menu: bool) -> BarAction {
    match button {
        BTN_LEFT => match hit {
            BarHit::Session => BarAction::ToggleSession,
            BarHit::AppMenu => BarAction::OpenAppMenu,
            BarHit::Menu(0) => BarAction::OpenWindowMenu,
            BarHit::Menu(_) => BarAction::None,
            BarHit::Tray(key) => {
                if item_is_menu {
                    BarAction::OpenTrayMenu { key: key.clone() }
                } else {
                    BarAction::TrayClick {
                        key: key.clone(),
                        kind: ClickKind::Primary,
                    }
                }
            }
            BarHit::TrayOverflow => BarAction::OpenOverflowMenu,
            // Owned status glyphs open Control Center (their controls
            // live there), same as the CC glyph itself.
            BarHit::Status(_) | BarHit::ControlCenter => BarAction::ToggleControlCenter,
            BarHit::Clock => BarAction::ToggleNotifications,
        },
        BTN_RIGHT => match hit {
            BarHit::Tray(key) => BarAction::OpenTrayMenu { key: key.clone() },
            BarHit::AppMenu => BarAction::OpenAppMenu,
            BarHit::Menu(0) => BarAction::OpenWindowMenu,
            _ => BarAction::None,
        },
        BTN_MIDDLE => match hit {
            BarHit::Tray(key) => BarAction::TrayClick {
                key: key.clone(),
                kind: ClickKind::Secondary,
            },
            _ => BarAction::None,
        },
        _ => BarAction::None,
    }
}

/// Convert a Wayland axis event component to DBusMenu/SNI scroll delta
/// (`sign * 120`, or `0` if no movement).
pub fn axis_to_sni_delta(discrete: i32, value120: i32, absolute: f64) -> i32 {
    if value120 != 0 {
        value120.signum() * 120
    } else if discrete != 0 {
        discrete.signum() * 120
    } else if absolute.abs() > f64::EPSILON {
        if absolute > 0.0 { 120 } else { -120 }
    } else {
        0
    }
}

/// Compute hidden tray items not represented in `bar_hits`.
pub fn overflow_items<'a>(items: &'a [TrayItem], bar_hits: &[(Rect, BarHit)]) -> Vec<&'a TrayItem> {
    let visible: HashSet<&str> = bar_hits
        .iter()
        .filter_map(|(_, h)| match h {
            BarHit::Tray(k) => Some(k.as_str()),
            _ => None,
        })
        .collect();
    items
        .iter()
        .filter(|it| !visible.contains(it.key.as_str()))
        .collect()
}

// --- Menu adaptation & state machine ---

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuSource {
    App,
    Window,
    Tray { key: String, request_id: u64 },
    Overflow,
}

/// Stable opaque window identifier captured when building the Window/App menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WindowTargetId(pub u64);

/// Input row describing one window for `build_window_menu`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowMenuEntry {
    pub target: Option<WindowTargetId>,
    pub title: String,
    pub app_id: String,
    pub activated: bool,
    pub can_activate: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalAction {
    OpenSettings,
    LockScreen,
    CloseWindow(Option<WindowTargetId>),
    ActivateWindow(WindowTargetId),
    MinimizeWindow(Option<WindowTargetId>),
    OverflowItemClick(String),
}

fn resolve_menu_entry_icon(
    node: &MenuNode,
    icon_theme_path: &str,
    roots: &[PathBuf],
    cache: &mut IconCache,
    tracker: &mut TrayIconTracker,
    live_keys: &mut HashSet<PathBuf>,
    extra_scale: f32,
) -> Option<BarIcon> {
    if !node.icon_name.is_empty() {
        if let Some((path, symbolic)) =
            resolve_themed_icon_in(&node.icon_name, icon_theme_path, roots)
        {
            return Some(BarIcon::Themed { path, symbolic });
        }
    }
    if !node.icon_data.is_empty() {
        let hash = fnv1a_64(&node.icon_data);
        let path = menu_icon_cache_key(hash);
        // Decode once per content hash; reuse cached RGBA for hover/scale re-seeding.
        let decoded = if let Some(entry) = tracker.decoded_inline.get(&hash) {
            entry.as_ref()
        } else {
            let img = decode_png_bytes(&node.icon_data).ok();
            // Cap inline cache to keep memory bounded even under noisy peers.
            if tracker.decoded_inline.len() >= 128 {
                tracker.decoded_inline.clear();
            }
            tracker.decoded_inline.insert(hash, img);
            tracker.decoded_inline.get(&hash).and_then(|e| e.as_ref())
        };
        if let Some(img) = decoded {
            seed_image_scales(cache, &path, img, MENU_ICON_SIZE, extra_scale);
            tracker.track_menu(path.clone());
            live_keys.insert(path.clone());
            return Some(BarIcon::Pixmap {
                cache_key: path,
                revision: hash,
            });
        }
    }
    None
}

/// Adapt visible children of a DBusMenu `MenuNode` into a `MenuView`.
pub fn adapt_menu_node(
    node: &MenuNode,
    title: Option<String>,
    subtitle: Option<String>,
    icon_theme_path: &str,
    roots: &[PathBuf],
    cache: &mut IconCache,
    tracker: &mut TrayIconTracker,
    live_keys: &mut HashSet<PathBuf>,
    extra_scale: f32,
) -> MenuView {
    let entries = node
        .visible_children()
        .into_iter()
        .map(|c| {
            let toggle = match c.toggle {
                ToggleKind::None => MenuToggle::None,
                ToggleKind::Checkmark => MenuToggle::Check(c.toggle_state == 1),
                ToggleKind::Radio => MenuToggle::Radio(c.toggle_state == 1),
            };
            let icon = if c.separator {
                None
            } else {
                resolve_menu_entry_icon(
                    c,
                    icon_theme_path,
                    roots,
                    cache,
                    tracker,
                    live_keys,
                    extra_scale,
                )
            };
            MenuEntry {
                id: c.id,
                label: c.label.clone(),
                enabled: c.enabled && !c.separator,
                separator: c.separator,
                icon,
                toggle,
                shortcut: c.shortcut_display(),
                submenu: c.is_submenu(),
            }
        })
        .collect();
    MenuView {
        title,
        subtitle,
        entries,
        hover: None,
        scroll: 0,
    }
}

/// Build the local App menu (Settings, Lock Screen, separator, Close <app>).
///
/// Local entry ids are negative so DBusMenu ids are untouched.
/// Honest label: no app-quit protocol exists, so this entry closes the
/// captured focused window and is disabled when no wlr handle was captured.
pub fn build_app_menu(
    app_name: &str,
    focused_target: Option<WindowTargetId>,
) -> (MenuView, HashMap<i32, LocalAction>) {
    let close_label = if app_name.trim().is_empty() {
        "Close Window".to_string()
    } else {
        format!("Close {app_name}")
    };
    let mut actions = HashMap::new();
    actions.insert(-1, LocalAction::OpenSettings);
    actions.insert(-2, LocalAction::LockScreen);
    actions.insert(-4, LocalAction::CloseWindow(focused_target));
    let view = MenuView {
        title: None,
        subtitle: None,
        entries: vec![
            MenuEntry {
                shortcut: "Mod+,".into(),
                ..MenuEntry::item(-1, "Settings\u{2026}")
            },
            MenuEntry::item(-2, "Lock Screen"),
            MenuEntry::separator(-3),
            MenuEntry {
                enabled: focused_target.is_some(),
                shortcut: "Ctrl+Q".into(),
                ..MenuEntry::item(-4, close_label)
            },
        ],
        hover: None,
        scroll: 0,
    };
    (view, actions)
}

/// Build the local Window menu (stable handle identities + Minimize/Close Window).
///
/// Empty window list renders a single disabled `"No Windows"` entry.
/// Fallback sources (`ext-foreign-toplevel-list` / `/proc`) pass
/// `can_activate: false` and `target: None`, so rows are honestly disabled.
pub fn build_window_menu(
    windows: &[WindowMenuEntry],
    focused_target: Option<WindowTargetId>,
) -> (MenuView, HashMap<i32, LocalAction>) {
    let mut entries = Vec::new();
    let mut actions = HashMap::new();
    if windows.is_empty() {
        entries.push(MenuEntry {
            enabled: false,
            ..MenuEntry::item(-1, "No Windows")
        });
    } else {
        for (i, w) in windows.iter().enumerate() {
            let id = -(i as i32 + 1);
            let label = if !w.title.trim().is_empty() {
                w.title.clone()
            } else if !w.app_id.trim().is_empty() {
                w.app_id.clone()
            } else {
                "Untitled Window".to_string()
            };
            let enabled = w.can_activate && w.target.is_some();
            entries.push(MenuEntry {
                enabled,
                toggle: MenuToggle::Check(w.activated),
                ..MenuEntry::item(id, label)
            });
            if let Some(target) = w.target.filter(|_| w.can_activate) {
                actions.insert(id, LocalAction::ActivateWindow(target));
            }
        }
        let base = -(windows.len() as i32 + 1);
        entries.push(MenuEntry::separator(base));
        entries.push(MenuEntry {
            enabled: focused_target.is_some(),
            ..MenuEntry::item(base - 1, "Minimize")
        });
        actions.insert(base - 1, LocalAction::MinimizeWindow(focused_target));
        entries.push(MenuEntry {
            enabled: focused_target.is_some(),
            ..MenuEntry::item(base - 2, "Close Window")
        });
        actions.insert(base - 2, LocalAction::CloseWindow(focused_target));
    }
    let view = MenuView {
        title: None,
        subtitle: None,
        entries,
        hover: None,
        scroll: 0,
    };
    (view, actions)
}

/// Build the overflow menu listing tray items hidden past the bar's
/// visible slot cap. Clicking an entry behaves like left-clicking the
/// tray item directly. No header. Seeds pixmaps at `MENU_ICON_SIZE` too.
pub fn build_overflow_menu(
    hidden: &[&TrayItem],
    roots: &[PathBuf],
    cache: &mut IconCache,
    tracker: &mut TrayIconTracker,
    extra_scale: f32,
) -> (MenuView, HashMap<i32, LocalAction>) {
    let mut entries = Vec::with_capacity(hidden.len());
    let mut actions = HashMap::new();
    let mut live_keys = HashSet::new();
    for (i, item) in hidden.iter().enumerate() {
        let id = -(i as i32 + 1);
        let icon = resolve_tray_item_icon_sized(
            item,
            roots,
            cache,
            tracker,
            &mut live_keys,
            extra_scale,
            true,
        );
        entries.push(MenuEntry {
            icon: Some(icon),
            ..MenuEntry::item(id, item.label())
        });
        actions.insert(id, LocalAction::OverflowItemClick(item.key.clone()));
    }
    let view = MenuView {
        title: None,
        subtitle: None,
        entries,
        hover: None,
        scroll: 0,
    };
    (view, actions)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuNavKey {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Escape,
    Home,
    End,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuNavEffect {
    None,
    Changed,
    OpenSubmenu { id: i32, request_fetch: bool },
    Activate { id: i32, in_child: bool },
    CloseMenu,
}

/// Find the next enabled non-separator entry id moving by `dir` (`1` or `-1`), wrapping.
pub fn step_entry(entries: &[MenuEntry], current: Option<i32>, dir: i32) -> Option<i32> {
    let selectable: Vec<i32> = entries
        .iter()
        .filter(|e| e.enabled && !e.separator)
        .map(|e| e.id)
        .collect();
    if selectable.is_empty() {
        return None;
    }
    let Some(cur) = current else {
        return if dir >= 0 {
            selectable.first().copied()
        } else {
            selectable.last().copied()
        };
    };
    let Some(pos) = selectable.iter().position(|id| *id == cur) else {
        return if dir >= 0 {
            selectable.first().copied()
        } else {
            selectable.last().copied()
        };
    };
    let next = if dir >= 0 {
        (pos + 1) % selectable.len()
    } else {
        (pos + selectable.len() - 1) % selectable.len()
    };
    Some(selectable[next])
}

/// Pure outcome for a pointer press on an open menu surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuPressEffect {
    CloseMenu,
    Ignore,
    OpenSubmenu(i32),
    Activate { id: i32, in_child: bool },
}

/// Pure routing for pointer presses on an open menu surface.
/// Enforces:
/// - Outside click (`hit == None`) closes the menu.
/// - Only primary button (`BTN_LEFT`) opens submenus or activates entries.
/// - Entry must be enabled BEFORE checking submenu or activating.
pub fn route_menu_press(
    menu: &MenuState,
    hit: Option<MenuHit>,
    button: u32,
) -> MenuPressEffect {
    let Some(hit) = hit else {
        return MenuPressEffect::CloseMenu;
    };
    if button != BTN_LEFT {
        return MenuPressEffect::Ignore;
    }
    match hit {
        MenuHit::Parent(id) => {
            if !menu.is_entry_enabled(id, false) {
                return MenuPressEffect::Ignore;
            }
            if menu.is_submenu_entry(id) {
                MenuPressEffect::OpenSubmenu(id)
            } else {
                MenuPressEffect::Activate {
                    id,
                    in_child: false,
                }
            }
        }
        MenuHit::Child(id) => {
            if menu.is_entry_enabled(id, true) {
                MenuPressEffect::Activate { id, in_child: true }
            } else {
                MenuPressEffect::Ignore
            }
        }
    }
}

/// Pure maximum visible rows helper matching `MenuState::compose`.
pub fn menu_max_rows_for_output(view: &MenuView, output_h: f32) -> usize {
    let avail_h = (output_h - MENU_TOP_Y - MENU_EDGE_PAD).max(160.0);
    let has_title = view.title.as_deref().is_some_and(|s| !s.is_empty());
    let has_subtitle = view.subtitle.as_deref().is_some_and(|s| !s.is_empty());
    max_visible_rows_for_height(avail_h, has_title, has_subtitle, view.entries.len())
}

/// Clamp and apply a wheel scroll delta (in rows) to a `MenuView`.
pub fn scroll_menu_view(view: &mut MenuView, delta_rows: i32) -> bool {
    scroll_menu_view_with_limit(view, delta_rows, MENU_MAX_VISIBLE_ROWS)
}

/// Clamp and apply a wheel scroll delta using output-derived `max_rows`.
pub fn scroll_menu_view_with_limit(
    view: &mut MenuView,
    delta_rows: i32,
    max_rows: usize,
) -> bool {
    let max_scroll = view.entries.len().saturating_sub(max_rows.max(1));
    let next = (view.scroll as i32 + delta_rows).clamp(0, max_scroll as i32) as usize;
    if next != view.scroll {
        view.scroll = next;
        true
    } else {
        false
    }
}

/// Keep `view.scroll` containing the hovered entry when navigating via keyboard.
fn ensure_hover_visible(view: &mut MenuView, max_rows: usize) {
    let Some(hid) = view.hover else { return };
    let Some(idx) = view.entries.iter().position(|e| e.id == hid) else { return };
    let cap = max_rows.max(1);
    if idx < view.scroll {
        view.scroll = idx;
    } else if idx >= view.scroll + cap {
        view.scroll = idx + 1 - cap;
    }
}

/// Track a pending (in-flight `OpenMenu`) request as cancellable interactive state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PendingMenuState {
    pub active: Option<(u64, String, Rect)>,
}

impl PendingMenuState {
    pub fn start(&mut self, request_id: u64, key: String, anchor: Rect) {
        self.active = Some((request_id, key, anchor));
    }
    pub fn is_pending(&self) -> bool {
        self.active.is_some()
    }
    pub fn matches(&self, request_id: u64, key: &str) -> bool {
        self.active
            .as_ref()
            .is_some_and(|(rid, k, _)| *rid == request_id && k == key)
    }
    pub fn cancel(&mut self) -> Option<(u64, String, Rect)> {
        self.active.take()
    }
    /// Consume pending state only if `(request_id, key)` still matches.
    /// Cancelled/stale responses return `None` so callers never fall back.
    pub fn take_matching(&mut self, request_id: u64, key: &str) -> Option<(u64, String, Rect)> {
        if self.matches(request_id, key) {
            self.active.take()
        } else {
            None
        }
    }
    pub fn take_matching_id(&mut self, request_id: u64) -> Option<(u64, String, Rect)> {
        if self.active.as_ref().is_some_and(|(rid, _, _)| *rid == request_id) {
            self.active.take()
        } else {
            None
        }
    }
}

#[derive(Clone, Debug)]
pub struct MenuState {
    pub source: MenuSource,
    pub root: MenuView,
    pub child: Option<(i32, MenuView)>,
    /// Lazy submenu intent awaiting `MenuUpdated`: `(parent_id, focus_child)`.
    pub pending_submenu: Option<(i32, bool)>,
    pub anchor: Rect,
    pub open_hit: BarHit,
    pub tray_tree: Option<MenuNode>,
    pub requested_submenus: HashSet<i32>,
    pub local_actions: HashMap<i32, LocalAction>,
    pub child_focused: bool,
    pub icon_theme_path: String,
}

impl MenuState {
    pub fn local(
        source: MenuSource,
        root: MenuView,
        local_actions: HashMap<i32, LocalAction>,
        anchor: Rect,
        open_hit: BarHit,
    ) -> Self {
        Self {
            source,
            root,
            child: None,
            pending_submenu: None,
            anchor,
            open_hit,
            tray_tree: None,
            requested_submenus: HashSet::new(),
            local_actions,
            child_focused: false,
            icon_theme_path: String::new(),
        }
    }

    pub fn tray(
        key: String,
        request_id: u64,
        title: Option<String>,
        subtitle: Option<String>,
        icon_theme_path: String,
        tree: MenuNode,
        anchor: Rect,
        roots: &[PathBuf],
        cache: &mut IconCache,
        tracker: &mut TrayIconTracker,
        extra_scale: f32,
    ) -> Self {
        let mut live_keys = HashSet::new();
        let root = adapt_menu_node(
            &tree,
            title,
            subtitle,
            &icon_theme_path,
            roots,
            cache,
            tracker,
            &mut live_keys,
            extra_scale,
        );
        tracker.prune_menu(&live_keys, cache);
        Self {
            open_hit: BarHit::Tray(key.clone()),
            source: MenuSource::Tray { key, request_id },
            root,
            child: None,
            pending_submenu: None,
            anchor,
            tray_tree: Some(tree),
            requested_submenus: HashSet::new(),
            local_actions: HashMap::new(),
            child_focused: false,
            icon_theme_path,
        }
    }

    /// Re-seed active inline menu icons after a surface scale change.
    pub fn reseed_icons(
        &mut self,
        roots: &[PathBuf],
        cache: &mut IconCache,
        tracker: &mut TrayIconTracker,
        extra_scale: f32,
    ) {
        if let Some(tree) = self.tray_tree.clone() {
            self.refresh_tray(tree, roots, cache, tracker, extra_scale);
        }
    }

    /// Refresh an open tray menu from `MenuUpdated`, preserving hover ids,
    /// materializing any pending lazy submenu request, and keeping open
    /// submenu state where the entries still exist.
    pub fn refresh_tray(
        &mut self,
        tree: MenuNode,
        roots: &[PathBuf],
        cache: &mut IconCache,
        tracker: &mut TrayIconTracker,
        extra_scale: f32,
    ) {
        let old_hover = self.root.hover;
        let old_scroll = self.root.scroll;
        let title = self.root.title.clone();
        let subtitle = self.root.subtitle.clone();
        let mut live_keys = HashSet::new();
        let mut new_root = adapt_menu_node(
            &tree,
            title,
            subtitle,
            &self.icon_theme_path,
            roots,
            cache,
            tracker,
            &mut live_keys,
            extra_scale,
        );
        if let Some(hid) = old_hover {
            if new_root.entries.iter().any(|e| e.id == hid && e.enabled && !e.separator) {
                new_root.hover = Some(hid);
            }
        }
        new_root.scroll = old_scroll.min(new_root.entries.len().saturating_sub(1));
        self.root = new_root;

        if let Some((pending_id, focus_child)) = self.pending_submenu {
            let eligible = self.is_entry_enabled(pending_id, false)
                && self.is_submenu_entry(pending_id);
            if eligible {
                if let Some(parent_node) = tree.visible_children().into_iter().find(|c| c.id == pending_id) {
                    if !parent_node.visible_children().is_empty() {
                        let mut child_view = adapt_menu_node(
                            parent_node,
                            None,
                            None,
                            &self.icon_theme_path,
                            roots,
                            cache,
                            tracker,
                            &mut live_keys,
                            extra_scale,
                        );
                        if focus_child {
                            child_view.hover = step_entry(&child_view.entries, None, 1);
                        }
                        self.child = Some((pending_id, child_view));
                        self.child_focused = focus_child;
                        self.pending_submenu = None;
                    } else {
                        self.child = None;
                        self.child_focused = false;
                    }
                } else {
                    self.pending_submenu = None;
                    self.child = None;
                    self.child_focused = false;
                }
            } else {
                self.pending_submenu = None;
                self.child = None;
                self.child_focused = false;
            }
        } else if let Some((parent_id, old_child)) = self.child.take() {
            let eligible = self.is_entry_enabled(parent_id, false)
                && self.is_submenu_entry(parent_id);
            if eligible {
                if let Some(parent_node) = tree.visible_children().into_iter().find(|c| c.id == parent_id) {
                    if !parent_node.visible_children().is_empty() {
                        let mut child_view = adapt_menu_node(
                            parent_node,
                            None,
                            None,
                            &self.icon_theme_path,
                            roots,
                            cache,
                            tracker,
                            &mut live_keys,
                            extra_scale,
                        );
                        if let Some(ch) = old_child.hover {
                            if child_view
                                .entries
                                .iter()
                                .any(|e| e.id == ch && e.enabled && !e.separator)
                            {
                                child_view.hover = Some(ch);
                            }
                        }
                        child_view.scroll = old_child
                            .scroll
                            .min(child_view.entries.len().saturating_sub(1));
                        self.child = Some((parent_id, child_view));
                    } else {
                        self.child_focused = false;
                    }
                } else {
                    self.child_focused = false;
                }
            } else {
                self.child_focused = false;
            }
        }

        tracker.prune_menu(&live_keys, cache);
        self.tray_tree = Some(tree);
    }

    /// Open a submenu flyout immediately from the current `tray_tree`
    /// if the node has children. For lazy submenus with no children yet,
    /// clears any stale sibling, records `pending_submenu` + focus intent,
    /// and returns `true` so the caller sends `TrayCommand::OpenSubmenu`.
    /// Disabled parents are rejected without opening or fetching.
    pub fn open_submenu(
        &mut self,
        parent_id: i32,
        focus_child: bool,
        roots: &[PathBuf],
        cache: &mut IconCache,
        tracker: &mut TrayIconTracker,
        extra_scale: f32,
    ) -> bool {
        if !self.is_entry_enabled(parent_id, false) || !self.is_submenu_entry(parent_id) {
            return false;
        }
        // Clear any stale sibling submenu when opening a different parent.
        if self.child.as_ref().is_some_and(|(pid, _)| *pid != parent_id) {
            self.child = None;
            self.child_focused = false;
        }
        let should_fetch = matches!(self.source, MenuSource::Tray { .. })
            && self.requested_submenus.insert(parent_id);

        let mut populated = false;
        if let Some(tree) = &self.tray_tree {
            if let Some(node) = find_node_by_id(tree, parent_id) {
                if !node.visible_children().is_empty() {
                    let mut live_keys = HashSet::new();
                    let mut child_view = adapt_menu_node(
                        node,
                        None,
                        None,
                        &self.icon_theme_path,
                        roots,
                        cache,
                        tracker,
                        &mut live_keys,
                        extra_scale,
                    );
                    if focus_child {
                        child_view.hover = step_entry(&child_view.entries, None, 1);
                    }
                    self.child = Some((parent_id, child_view));
                    self.child_focused = focus_child;
                    self.pending_submenu = None;
                    populated = true;
                }
            }
        }
        if !populated {
            self.pending_submenu = Some((parent_id, focus_child));
        }
        should_fetch
    }

    pub fn cancel_pending_submenu(&mut self) {
        self.pending_submenu = None;
    }

    pub fn close_child(&mut self) -> bool {
        self.pending_submenu = None;
        self.child_focused = false;
        self.child.take().is_some()
    }

    pub fn is_submenu_entry(&self, id: i32) -> bool {
        self.root.entries.iter().any(|e| e.id == id && e.submenu)
    }

    pub fn is_entry_enabled(&self, id: i32, in_child: bool) -> bool {
        let view = if in_child {
            match &self.child {
                Some((_, c)) => c,
                None => return false,
            }
        } else {
            &self.root
        };
        view.entries
            .iter()
            .any(|e| e.id == id && e.enabled && !e.separator)
    }

    /// Pure keyboard navigation state machine.
    pub fn handle_key(&mut self, key: MenuNavKey) -> MenuNavEffect {
        self.handle_key_with_limit(key, MENU_MAX_VISIBLE_ROWS)
    }

    /// Keyboard navigation constrained to output-derived `max_rows`.
    pub fn handle_key_with_limit(&mut self, key: MenuNavKey, max_rows: usize) -> MenuNavEffect {
        match key {
            MenuNavKey::Up | MenuNavKey::Down => {
                let dir = if key == MenuNavKey::Down { 1 } else { -1 };
                if !self.child_focused {
                    self.pending_submenu = None;
                }
                let view = if self.child_focused {
                    match &mut self.child {
                        Some((_, c)) => c,
                        None => {
                            self.child_focused = false;
                            &mut self.root
                        }
                    }
                } else {
                    &mut self.root
                };
                let next = step_entry(&view.entries, view.hover, dir);
                if next != view.hover {
                    view.hover = next;
                    ensure_hover_visible(view, max_rows);
                    MenuNavEffect::Changed
                } else {
                    MenuNavEffect::None
                }
            }
            MenuNavKey::Home | MenuNavKey::End => {
                let dir = if key == MenuNavKey::Home { 1 } else { -1 };
                if !self.child_focused {
                    self.pending_submenu = None;
                }
                let view = if self.child_focused {
                    match &mut self.child {
                        Some((_, c)) => c,
                        None => &mut self.root,
                    }
                } else {
                    &mut self.root
                };
                let next = step_entry(&view.entries, None, dir);
                if next != view.hover {
                    view.hover = next;
                    ensure_hover_visible(view, max_rows);
                    MenuNavEffect::Changed
                } else {
                    MenuNavEffect::None
                }
            }
            MenuNavKey::Right => {
                if self.child_focused {
                    return MenuNavEffect::None;
                }
                let Some(id) = self.root.hover else {
                    return MenuNavEffect::None;
                };
                if !self.is_entry_enabled(id, false) || !self.is_submenu_entry(id) {
                    return MenuNavEffect::None;
                }
                let request_fetch = matches!(self.source, MenuSource::Tray { .. })
                    && !self.requested_submenus.contains(&id);
                if let Some((pid, child)) = &mut self.child {
                    if *pid == id {
                        self.child_focused = true;
                        if child.hover.is_none() {
                            child.hover = step_entry(&child.entries, None, 1);
                        }
                    }
                }
                MenuNavEffect::OpenSubmenu { id, request_fetch }
            }
            MenuNavKey::Left => {
                if self.child_focused || self.child.is_some() || self.pending_submenu.is_some() {
                    self.close_child();
                    MenuNavEffect::Changed
                } else {
                    MenuNavEffect::None
                }
            }
            MenuNavKey::Enter => {
                if self.child_focused {
                    if let Some((_, child)) = &self.child {
                        if let Some(id) = child.hover {
                            if self.is_entry_enabled(id, true) {
                                return MenuNavEffect::Activate { id, in_child: true };
                            }
                        }
                    }
                    MenuNavEffect::None
                } else if let Some(id) = self.root.hover {
                    if !self.is_entry_enabled(id, false) {
                        MenuNavEffect::None
                    } else if self.is_submenu_entry(id) {
                        let request_fetch = matches!(self.source, MenuSource::Tray { .. })
                            && !self.requested_submenus.contains(&id);
                        MenuNavEffect::OpenSubmenu { id, request_fetch }
                    } else {
                        MenuNavEffect::Activate {
                            id,
                            in_child: false,
                        }
                    }
                } else {
                    MenuNavEffect::None
                }
            }
            MenuNavKey::Escape => {
                if self.child.is_some() || self.pending_submenu.is_some() {
                    self.close_child();
                    MenuNavEffect::Changed
                } else {
                    MenuNavEffect::CloseMenu
                }
            }
        }
    }

    /// Compose the menu (with optional left-flyout submenu) inside a
    /// fullscreen catcher surface. Blur covers panel rect(s) only.
    ///
    /// Anchoring:
    /// - Panel top = `36` (bar `32` + `4` gap).
    /// - Tray / Overflow menus right-align to `anchor.right() + 8`, clamped.
    /// - App / Window menus left-align to `anchor.x - 8`, clamped.
    pub fn compose(
        &self,
        output_w: f32,
        output_h: f32,
        solid: bool,
    ) -> (Surface, Vec<(Rect, MenuHit)>, Rect) {
        let align_right = matches!(self.source, MenuSource::Tray { .. } | MenuSource::Overflow);
        let avail_h = (output_h - MENU_TOP_Y - MENU_EDGE_PAD).max(160.0);
        let (mut panel_surf, mut hits, parent_rect) = if let Some((pid, child)) = &self.child {
            let sub = menu_with_submenu_fit(&self.root, child, *pid, solid, avail_h);
            (sub.surface, sub.hits, sub.parent_rect)
        } else {
            let (s, h, pw) = menu_panel_fit(&self.root, solid, avail_h);
            let panel_h = s.logical_size.1 - 1.0 - 6.0;
            let pr = Rect::new(1.0, 1.0, pw, panel_h);
            let mapped = h.into_iter().map(|(r, id)| (r, MenuHit::Parent(id))).collect();
            (s, mapped, pr)
        };

        let surf_w = panel_surf.logical_size.0;
        let surf_h = panel_surf.logical_size.1;
        let desired_x = if align_right {
            (self.anchor.right() + MENU_EDGE_PAD) - parent_rect.right()
        } else {
            (self.anchor.x - MENU_EDGE_PAD) - parent_rect.x
        };
        let max_x = (output_w - surf_w - MENU_EDGE_PAD).max(MENU_EDGE_PAD);
        let dx = desired_x.clamp(MENU_EDGE_PAD, max_x);
        let desired_y = MENU_TOP_Y - parent_rect.y;
        let max_y = (output_h - surf_h - MENU_EDGE_PAD).max(MENU_TOP_Y);
        let dy = desired_y.clamp(BAR_H, max_y);

        panel_surf.offset(dx, dy);
        for (r, _) in &mut hits {
            r.x += dx;
            r.y += dy;
        }
        let placed_parent = Rect::new(
            parent_rect.x + dx,
            parent_rect.y + dy,
            parent_rect.w,
            parent_rect.h,
        );

        let catcher = Surface {
            logical_size: (output_w, output_h),
            quads: panel_surf.quads,
            texts: panel_surf.texts,
            icons: panel_surf.icons,
            blur_regions: panel_surf.blur_regions,
            input_regions: vec![Rect::new(0.0, 0.0, output_w, output_h)],
            exclusive_zone: -1,
            overlays: panel_surf.overlays,
        };
        (catcher, hits, placed_parent)
    }
}

fn find_node_by_id(node: &MenuNode, id: i32) -> Option<&MenuNode> {
    if node.id == id {
        return Some(node);
    }
    for c in &node.children {
        if let Some(found) = find_node_by_id(c, id) {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn sample_tray_item(key: &str, name: &str) -> TrayItem {
        TrayItem {
            key: key.into(),
            bus_name: ":1.1".into(),
            path: "/StatusNotifierItem".into(),
            id: name.into(),
            title: name.into(),
            category: "ApplicationStatus".into(),
            status: Status::Active,
            icon_name: String::new(),
            icon_theme_path: String::new(),
            icon_pixmaps: Vec::new(),
            attention_icon_name: String::new(),
            attention_pixmaps: Vec::new(),
            overlay_icon_name: String::new(),
            overlay_pixmaps: Vec::new(),
            tooltip: Default::default(),
            menu_path: Some("/Menu".into()),
            item_is_menu: false,
            window_id: 0,
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "matcha-menubar-test-{}-{}",
            std::process::id(),
            tag
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn bar_glass_mapping_honors_scrim_default_and_solid_override() {
        let mut cfg = Config::default();
        assert_eq!(cfg.menu_bar, MenuBar::Clear);
        assert_eq!(bar_glass_from_config(&cfg), BarGlass::Scrim);

        cfg.menu_bar = MenuBar::Frosted;
        assert_eq!(bar_glass_from_config(&cfg), BarGlass::Tinted);

        cfg.menu_bar = MenuBar::Solid;
        assert_eq!(bar_glass_from_config(&cfg), BarGlass::Solid);

        cfg.menu_bar = MenuBar::Clear;
        cfg.solid_background = true;
        assert_eq!(bar_glass_from_config(&cfg), BarGlass::Solid);
    }

    #[test]
    fn bar_click_routing_covers_every_branch() {
        let tk = "k1".to_string();
        assert_eq!(route_bar_click(&BarHit::AppMenu, BTN_LEFT, false), BarAction::OpenAppMenu);
        assert_eq!(route_bar_click(&BarHit::Menu(0), BTN_LEFT, false), BarAction::OpenWindowMenu);
        assert_eq!(route_bar_click(&BarHit::Menu(1), BTN_LEFT, false), BarAction::None);
        assert_eq!(
            route_bar_click(&BarHit::Tray(tk.clone()), BTN_LEFT, false),
            BarAction::TrayClick { key: tk.clone(), kind: ClickKind::Primary }
        );
        assert_eq!(
            route_bar_click(&BarHit::Tray(tk.clone()), BTN_LEFT, true),
            BarAction::OpenTrayMenu { key: tk.clone() }
        );
        assert_eq!(route_bar_click(&BarHit::TrayOverflow, BTN_LEFT, false), BarAction::OpenOverflowMenu);
        assert_eq!(route_bar_click(&BarHit::ControlCenter, BTN_LEFT, false), BarAction::ToggleControlCenter);
        assert_eq!(route_bar_click(&BarHit::Clock, BTN_LEFT, false), BarAction::ToggleNotifications);

        assert_eq!(
            route_bar_click(&BarHit::Tray(tk.clone()), BTN_RIGHT, false),
            BarAction::OpenTrayMenu { key: tk.clone() }
        );
        assert_eq!(route_bar_click(&BarHit::AppMenu, BTN_RIGHT, false), BarAction::OpenAppMenu);
        assert_eq!(route_bar_click(&BarHit::Menu(0), BTN_RIGHT, false), BarAction::OpenWindowMenu);
        assert_eq!(route_bar_click(&BarHit::ControlCenter, BTN_RIGHT, false), BarAction::None);
        assert_eq!(route_bar_click(&BarHit::Clock, BTN_RIGHT, false), BarAction::None);

        assert_eq!(
            route_bar_click(&BarHit::Tray(tk.clone()), BTN_MIDDLE, false),
            BarAction::TrayClick { key: tk, kind: ClickKind::Secondary }
        );
        assert_eq!(route_bar_click(&BarHit::Clock, BTN_MIDDLE, false), BarAction::None);
        assert_eq!(route_bar_click(&BarHit::Clock, 0x113, false), BarAction::None);
    }

    #[test]
    fn icon_lookup_respects_theme_path_order_svg_before_png_and_symbolic() {
        let root = temp_dir("icons");
        let app_theme = root.join("app-theme");
        let breeze_dark = root.join("icons/breeze-dark/status/22");
        let hicolor = root.join("icons/hicolor/48x48/apps");
        std::fs::create_dir_all(app_theme.join("status/22")).unwrap();
        std::fs::create_dir_all(&breeze_dark).unwrap();
        std::fs::create_dir_all(&hicolor).unwrap();

        let p_app = app_theme.join("status/22/my-app-symbolic.svg");
        let p_bd_svg = breeze_dark.join("vol.svg");
        let p_bd_png = breeze_dark.join("vol.png");
        let p_hi_png = hicolor.join("only-png.png");
        for p in [&p_app, &p_bd_svg, &p_bd_png, &p_hi_png] {
            std::fs::write(p, b"x").unwrap();
        }

        let roots = vec![root.join("icons")];
        // App icon_theme_path wins + -symbolic flag.
        let (got, sym) = resolve_themed_icon_in("my-app-symbolic", app_theme.to_str().unwrap(), &roots).unwrap();
        assert_eq!(got, p_app);
        assert!(sym);

        // SVG preferred over PNG in same dir.
        let (got, sym) = resolve_themed_icon_in("vol", "", &roots).unwrap();
        assert_eq!(got, p_bd_svg);
        assert!(!sym);

        // Falls through to hicolor/48x48/apps PNG.
        let (got, sym) = resolve_themed_icon_in("only-png", "", &roots).unwrap();
        assert_eq!(got, p_hi_png);
        assert!(!sym);

        // Unknown name returns None.
        assert!(resolve_themed_icon_in("does-not-exist", "", &roots).is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tray_adaptation_seeds_pixmap_prunes_stale_and_falls_back() {
        let mut cache = IconCache::default();
        let mut tracker = TrayIconTracker::default();

        let mut it = sample_tray_item("pix", "Discord");
        it.status = Status::NeedsAttention;
        it.icon_pixmaps.push(Pixmap {
            width: 2,
            height: 2,
            argb: Arc::from([255, 10, 20, 30].repeat(4)),
        });

        let bar_items = adapt_bar_tray(&[it.clone()], &[], &mut cache, &mut tracker, 1.0);
        assert_eq!(bar_items.len(), 1);
        assert!(bar_items[0].attention);
        assert!(!bar_items[0].passive);
        let first_key = match &bar_items[0].icon {
            BarIcon::Pixmap { cache_key, .. } => cache_key.clone(),
            other => panic!("expected pixmap, got {other:?}"),
        };
        assert!(cache.contains(&IconKey::new(&first_key, icon_raster_px(BAR_ICON_SIZE, 1.0))));
        assert!(cache.contains(&IconKey::new(&first_key, icon_raster_px(BAR_ICON_SIZE, 2.0))));
        assert_eq!(tracker.bar_count(), 1);

        // New revision prunes the old synthetic path from cache.
        it.icon_pixmaps[0].argb = Arc::from([255, 200, 100, 50].repeat(4));
        let bar_items2 = adapt_bar_tray(&[it], &[], &mut cache, &mut tracker, 1.0);
        let second_key = match &bar_items2[0].icon {
            BarIcon::Pixmap { cache_key, .. } => cache_key.clone(),
            other => panic!("expected pixmap, got {other:?}"),
        };
        assert_ne!(first_key, second_key);
        assert!(!cache.contains(&IconKey::new(&first_key, icon_raster_px(BAR_ICON_SIZE, 1.0))));
        assert!(cache.contains(&IconKey::new(&second_key, icon_raster_px(BAR_ICON_SIZE, 1.0))));
        assert_eq!(tracker.bar_count(), 1);

        // Item with no icons resolves to untinted fallback SVG.
        let mut bare = sample_tray_item("bare", "Bare");
        bare.status = Status::Passive;
        let out = adapt_bar_tray(&[bare], &[], &mut cache, &mut tracker, 1.0);
        assert!(out[0].passive);
        assert_eq!(tracker.bar_count(), 0, "removed pixmap pruned");
        match &out[0].icon {
            BarIcon::Themed { path, symbolic } => {
                assert!(path.ends_with("launcher-fallback.svg"));
                assert!(!symbolic);
            }
            other => panic!("expected fallback themed icon, got {other:?}"),
        }
    }

    #[test]
    fn menu_node_adapts_visible_toggles_shortcuts_and_submenus() {
        let root = MenuNode {
            id: 0,
            label: String::new(),
            enabled: true,
            visible: true,
            separator: false,
            icon_name: String::new(),
            icon_data: Vec::new(),
            toggle: ToggleKind::None,
            toggle_state: -1,
            shortcuts: vec![],
            children_display: false,
            children: vec![
                MenuNode {
                    id: 1,
                    label: "Hidden".into(),
                    enabled: true,
                    visible: false,
                    separator: false,
                    icon_name: String::new(),
                    icon_data: Vec::new(),
                    toggle: ToggleKind::None,
                    toggle_state: -1,
                    shortcuts: vec![],
                    children_display: false,
                    children: vec![],
                },
                MenuNode {
                    id: 2,
                    label: "Muted".into(),
                    enabled: true,
                    visible: true,
                    separator: false,
                    icon_name: String::new(),
                    icon_data: Vec::new(),
                    toggle: ToggleKind::Checkmark,
                    toggle_state: 1,
                    shortcuts: vec!["Ctrl+M".into()],
                    children_display: false,
                    children: vec![],
                },
                MenuNode {
                    id: 3,
                    label: String::new(),
                    enabled: false,
                    visible: true,
                    separator: true,
                    icon_name: String::new(),
                    icon_data: Vec::new(),
                    toggle: ToggleKind::None,
                    toggle_state: -1,
                    shortcuts: vec![],
                    children_display: false,
                    children: vec![],
                },
                MenuNode {
                    id: 4,
                    label: "Profiles".into(),
                    enabled: true,
                    visible: true,
                    separator: false,
                    icon_name: String::new(),
                    icon_data: Vec::new(),
                    toggle: ToggleKind::Radio,
                    toggle_state: 0,
                    shortcuts: vec![],
                    children_display: true,
                    children: vec![],
                },
            ],
        };
        let mut cache = IconCache::default();
        let mut tracker = TrayIconTracker::default();
        let mut live = HashSet::new();
        let view = adapt_menu_node(
            &root,
            Some("Audio".into()),
            Some("Speakers".into()),
            "",
            &[],
            &mut cache,
            &mut tracker,
            &mut live,
            1.0,
        );
        assert_eq!(view.entries.len(), 3, "hidden entry dropped");
        assert_eq!(view.entries[0].id, 2);
        assert_eq!(view.entries[0].toggle, MenuToggle::Check(true));
        assert_eq!(view.entries[0].shortcut, "Ctrl+M");
        assert!(view.entries[1].separator);
        assert_eq!(view.entries[2].toggle, MenuToggle::Radio(false));
        assert!(view.entries[2].submenu);
    }

    #[test]
    fn keyboard_nav_skips_separators_disabled_wraps_and_handles_submenu() {
        let mut ms = MenuState::local(
            MenuSource::App,
            MenuView {
                entries: vec![
                    MenuEntry::item(1, "First"),
                    MenuEntry::separator(2),
                    MenuEntry { enabled: false, ..MenuEntry::item(3, "Disabled") },
                    MenuEntry { submenu: true, ..MenuEntry::item(4, "Sub") },
                ],
                ..Default::default()
            },
            HashMap::new(),
            Rect::new(10.0, 4.0, 60.0, 24.0),
            BarHit::AppMenu,
        );
        assert_eq!(ms.handle_key(MenuNavKey::Down), MenuNavEffect::Changed);
        assert_eq!(ms.root.hover, Some(1));
        assert_eq!(ms.handle_key(MenuNavKey::Down), MenuNavEffect::Changed);
        assert_eq!(ms.root.hover, Some(4), "skips separator and disabled");
        assert_eq!(ms.handle_key(MenuNavKey::Down), MenuNavEffect::Changed);
        assert_eq!(ms.root.hover, Some(1), "wraps to first");
        assert_eq!(ms.handle_key(MenuNavKey::End), MenuNavEffect::Changed);
        assert_eq!(ms.root.hover, Some(4));
        assert_eq!(
            ms.handle_key(MenuNavKey::Right),
            MenuNavEffect::OpenSubmenu { id: 4, request_fetch: false }
        );
        ms.child = Some((
            4,
            MenuView {
                entries: vec![MenuEntry::item(40, "Leaf")],
                hover: Some(40),
                ..Default::default()
            },
        ));
        ms.child_focused = true;
        assert_eq!(
            ms.handle_key(MenuNavKey::Enter),
            MenuNavEffect::Activate { id: 40, in_child: true }
        );
        // Escape closes child first, then root.
        assert_eq!(ms.handle_key(MenuNavKey::Escape), MenuNavEffect::Changed);
        assert!(ms.child.is_none());
        assert_eq!(ms.handle_key(MenuNavKey::Escape), MenuNavEffect::CloseMenu);
    }

    #[test]
    fn overflow_hidden_set_excludes_visible_bar_hits() {
        let items = vec![
            sample_tray_item("a", "A"),
            sample_tray_item("b", "B"),
            sample_tray_item("c", "C"),
        ];
        let hits = vec![
            (Rect::new(0.0, 0.0, 10.0, 24.0), BarHit::AppMenu),
            (Rect::new(100.0, 0.0, 26.0, 24.0), BarHit::Tray("a".into())),
            (Rect::new(130.0, 0.0, 26.0, 24.0), BarHit::Tray("c".into())),
            (Rect::new(160.0, 0.0, 50.0, 24.0), BarHit::Clock),
        ];
        let hidden = overflow_items(&items, &hits);
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].key, "b");
    }

    #[test]
    fn local_app_and_window_menus_reflect_capabilities() {
        let (app_view, app_actions) = build_app_menu("Ghostty", None);
        assert_eq!(app_view.entries.len(), 4);
        assert_eq!(app_view.entries[3].label, "Close Ghostty");
        assert!(!app_view.entries[3].enabled);
        assert_eq!(app_actions.get(&-1), Some(&LocalAction::OpenSettings));
        assert_eq!(app_actions.get(&-4), Some(&LocalAction::CloseWindow(None)));

        let (empty_win, empty_actions) = build_window_menu(&[], None);
        assert_eq!(empty_win.entries.len(), 1);
        assert_eq!(empty_win.entries[0].label, "No Windows");
        assert!(!empty_win.entries[0].enabled);
        assert!(empty_actions.is_empty());

        // Fallback source (ext/proc): window rows honestly disabled, no actions.
        let fallback_wins = vec![
            WindowMenuEntry {
                target: None,
                app_id: "ghostty".into(),
                title: "Matcha".into(),
                activated: true,
                can_activate: false,
            },
        ];
        let (fb_view, fb_actions) = build_window_menu(&fallback_wins, None);
        assert!(!fb_view.entries[0].enabled, "fallback window row must be disabled");
        assert!(!fb_actions.contains_key(&-1));
        assert!(!fb_view.entries[2].enabled, "Minimize disabled without wlr handle");
        assert!(!fb_view.entries[3].enabled, "Close Window disabled without wlr handle");

        // Duplicate titles and list reorder must retain distinct stable targets.
        let t1 = WindowTargetId(101);
        let t2 = WindowTargetId(202);
        let wins = vec![
            WindowMenuEntry {
                target: Some(t1),
                app_id: "ghostty".into(),
                title: "Terminal".into(),
                activated: true,
                can_activate: true,
            },
            WindowMenuEntry {
                target: Some(t2),
                app_id: "ghostty".into(),
                title: "Terminal".into(),
                activated: false,
                can_activate: true,
            },
        ];
        let (win_view, win_actions) = build_window_menu(&wins, Some(t1));
        assert_eq!(win_view.entries[0].toggle, MenuToggle::Check(true));
        assert_eq!(win_actions.get(&-1), Some(&LocalAction::ActivateWindow(t1)));
        assert_eq!(win_actions.get(&-2), Some(&LocalAction::ActivateWindow(t2)));
        assert!(win_view.entries[3].enabled);
        assert!(win_view.entries[4].enabled);
        assert_eq!(win_actions.get(&-4), Some(&LocalAction::MinimizeWindow(Some(t1))));
        assert_eq!(win_actions.get(&-5), Some(&LocalAction::CloseWindow(Some(t1))));
        // Building a reordered list swaps row IDs but preserves each target identity.
        let reordered = vec![wins[1].clone(), wins[0].clone()];
        let (_, reordered_actions) = build_window_menu(&reordered, Some(t1));
        assert_eq!(reordered_actions.get(&-1), Some(&LocalAction::ActivateWindow(t2)));
        assert_eq!(reordered_actions.get(&-2), Some(&LocalAction::ActivateWindow(t1)));
    }

    #[test]
    fn axis_scroll_maps_to_120_steps() {
        assert_eq!(axis_to_sni_delta(0, 120, 0.0), 120);
        assert_eq!(axis_to_sni_delta(0, -15, 0.0), -120);
        assert_eq!(axis_to_sni_delta(1, 0, 0.0), 120);
        assert_eq!(axis_to_sni_delta(-2, 0, 0.0), -120);
        assert_eq!(axis_to_sni_delta(0, 0, 4.5), 120);
        assert_eq!(axis_to_sni_delta(0, 0, -0.2), -120);
        assert_eq!(axis_to_sni_delta(0, 0, 0.0), 0);
    }

    #[test]
    fn should_send_input_region_sends_initial_empty_then_dedupes() {
        // Tooltip first commit: None -> empty region MUST send!
        let mut sent: Option<Vec<(i32, i32, i32, i32)>> = None;
        assert!(should_send_input_region(&sent, &[]));
        sent = Some(Vec::new());
        // Duplicate empty commit skips resend.
        assert!(!should_send_input_region(&sent, &[]));
        // Transition tooltip -> menu sends fullscreen region.
        let full = vec![(0, 0, 1920, 1080)];
        assert!(should_send_input_region(&sent, &full));
        sent = Some(full.clone());
        assert!(!should_send_input_region(&sent, &full));
        // Transition menu -> tooltip sends empty region again.
        assert!(should_send_input_region(&sent, &[]));
    }

    #[test]
    fn union_damage_rect_covers_shrinking_menu_and_closed_flyout() {
        // Flyout closed: old bounds covered x=100..600, new bounds cover x=350..600.
        let (x, y, w, h) = union_damage_rect(
            Some((100, 36, 600, 400)),
            Some((350, 36, 600, 260)),
            1920,
            1080,
        );
        assert_eq!((x, y, w, h), (100, 36, 500, 364));
        // Clamped to buffer dimensions.
        let (cx, cy, cw, ch) = union_damage_rect(Some((-10, -5, 2000, 1200)), None, 1920, 1080);
        assert_eq!((cx, cy, cw, ch), (0, 0, 1920, 1080));
    }

    #[test]
    fn solid_override_does_not_clobber_configured_base_glass() {
        let mut cfg = Config::default();
        cfg.menu_bar = MenuBar::Clear;
        let base_clear = bar_glass_base_from_config(&cfg);
        assert_eq!(effective_bar_glass(base_clear, false), BarGlass::Scrim);
        assert_eq!(effective_bar_glass(base_clear, true), BarGlass::Solid);
        assert_eq!(effective_bar_glass(base_clear, false), BarGlass::Scrim);

        cfg.menu_bar = MenuBar::Frosted;
        let base_frosted = bar_glass_base_from_config(&cfg);
        assert_eq!(effective_bar_glass(base_frosted, false), BarGlass::Tinted);
        assert_eq!(effective_bar_glass(base_frosted, true), BarGlass::Solid);
        assert_eq!(effective_bar_glass(base_frosted, false), BarGlass::Tinted);
    }

    fn mk_node(id: i32, label: &str, enabled: bool, children_display: bool, children: Vec<MenuNode>) -> MenuNode {
        MenuNode {
            id,
            label: label.into(),
            enabled,
            visible: true,
            separator: false,
            icon_name: String::new(),
            icon_data: Vec::new(),
            toggle: ToggleKind::None,
            toggle_state: -1,
            shortcuts: vec![],
            children_display,
            children,
        }
    }

    #[test]
    fn lazy_submenu_materializes_on_refresh_and_clears_stale_sibling() {
        let mut cache = IconCache::default();
        let mut tracker = TrayIconTracker::default();
        let initial = mk_node(
            0,
            "",
            true,
            false,
            vec![
                mk_node(10, "Populated", true, true, vec![mk_node(11, "Old Leaf", true, false, vec![])]),
                mk_node(20, "Lazy", true, true, vec![]),
            ],
        );
        let mut ms = MenuState::tray(
            "k".into(),
            1,
            None,
            None,
            String::new(),
            initial,
            Rect::new(100.0, 4.0, 26.0, 24.0),
            &[],
            &mut cache,
            &mut tracker,
            1.0,
        );

        // First open populated sibling 10.
        let _ = ms.open_submenu(10, false, &[], &mut cache, &mut tracker, 1.0);
        assert_eq!(ms.child.as_ref().map(|(id, _)| *id), Some(10));

        // Now request lazy submenu 20 with keyboard focus intent.
        let need_fetch = ms.open_submenu(20, true, &[], &mut cache, &mut tracker, 1.0);
        assert!(need_fetch, "lazy submenu must request OpenSubmenu");
        assert!(ms.child.is_none(), "stale sibling 10 must be cleared");
        assert_eq!(ms.pending_submenu, Some((20, true)));

        // MenuUpdated arrives with populated children under 20 (no pointer motion).
        let updated = mk_node(
            0,
            "",
            true,
            false,
            vec![
                mk_node(10, "Populated", true, true, vec![mk_node(11, "Old Leaf", true, false, vec![])]),
                mk_node(20, "Lazy", true, true, vec![mk_node(21, "Fresh Child", true, false, vec![])]),
            ],
        );
        ms.refresh_tray(updated.clone(), &[], &mut cache, &mut tracker, 1.0);
        assert_eq!(ms.pending_submenu, None);
        assert!(ms.child_focused, "focus intent preserved");
        let (cid, child_view) = ms.child.as_ref().expect("lazy child materialized");
        assert_eq!(*cid, 20);
        assert_eq!(child_view.entries[0].id, 21);
        assert_eq!(child_view.hover, Some(21));

        // Navigating away cancels pending intent so a late refresh does not pop it open.
        ms.close_child();
        ms.pending_submenu = Some((20, false));
        ms.cancel_pending_submenu();
        ms.refresh_tray(updated, &[], &mut cache, &mut tracker, 1.0);
        assert!(ms.child.is_none());
    }

    #[test]
    fn submenu_disabled_or_hidden_during_refresh_does_not_materialize_or_stay_open() {
        let mut cache = IconCache::default();
        let mut tracker = TrayIconTracker::default();
        let initial = mk_node(
            0,
            "",
            true,
            false,
            vec![mk_node(20, "Lazy", true, true, vec![])],
        );
        let mut ms = MenuState::tray(
            "k".into(),
            1,
            None,
            None,
            String::new(),
            initial,
            Rect::new(100.0, 4.0, 26.0, 24.0),
            &[],
            &mut cache,
            &mut tracker,
            1.0,
        );

        // Request lazy submenu 20 with keyboard focus intent.
        assert!(ms.open_submenu(20, true, &[], &mut cache, &mut tracker, 1.0));
        assert_eq!(ms.pending_submenu, Some((20, true)));

        // Peer disables submenu 20 while its lazy response arrives with children.
        let disabled_with_children = mk_node(
            0,
            "",
            true,
            false,
            vec![mk_node(
                20,
                "Lazy",
                false,
                true,
                vec![mk_node(21, "Should Not Open", true, false, vec![])],
            )],
        );
        ms.refresh_tray(disabled_with_children, &[], &mut cache, &mut tracker, 1.0);
        assert!(ms.child.is_none(), "disabled pending submenu must not materialize");
        assert_eq!(ms.pending_submenu, None, "pending intent must be cleared");
        assert!(!ms.child_focused, "child focus must be cleared");

        // Re-enabled submenu with children opens normally, then gets disabled while open.
        let enabled_with_children = mk_node(
            0,
            "",
            true,
            false,
            vec![mk_node(
                20,
                "Lazy",
                true,
                true,
                vec![mk_node(21, "Leaf", true, false, vec![])],
            )],
        );
        ms.refresh_tray(enabled_with_children, &[], &mut cache, &mut tracker, 1.0);
        ms.open_submenu(20, true, &[], &mut cache, &mut tracker, 1.0);
        assert!(ms.child.is_some() && ms.child_focused);

        let hidden_parent = MenuNode {
            visible: false,
            ..mk_node(
                20,
                "Lazy",
                true,
                true,
                vec![mk_node(21, "Leaf", true, false, vec![])],
            )
        };
        ms.refresh_tray(
            mk_node(0, "", true, false, vec![hidden_parent]),
            &[],
            &mut cache,
            &mut tracker,
            1.0,
        );
        assert!(ms.child.is_none(), "hidden open submenu must close on refresh");
        assert_eq!(ms.pending_submenu, None);
        assert!(!ms.child_focused, "child focus must clear when open parent hidden");

        // Open again, then disable open parent on refresh -> must close & clear focus.
        let enabled_again = mk_node(
            0,
            "",
            true,
            false,
            vec![mk_node(
                20,
                "Lazy",
                true,
                true,
                vec![mk_node(21, "Leaf", true, false, vec![])],
            )],
        );
        ms.refresh_tray(enabled_again, &[], &mut cache, &mut tracker, 1.0);
        ms.open_submenu(20, true, &[], &mut cache, &mut tracker, 1.0);
        assert!(ms.child.is_some() && ms.child_focused);
        let disabled_open = mk_node(
            0,
            "",
            true,
            false,
            vec![mk_node(
                20,
                "Lazy",
                false,
                true,
                vec![mk_node(21, "Leaf", true, false, vec![])],
            )],
        );
        ms.refresh_tray(disabled_open, &[], &mut cache, &mut tracker, 1.0);
        assert!(ms.child.is_none(), "disabled open submenu must close on refresh");
        assert_eq!(ms.pending_submenu, None);
        assert!(!ms.child_focused, "child focus must clear when open parent disabled");

        // Also check pending parent that becomes hidden or loses submenu flag.
        let non_submenu = mk_node(
            0,
            "",
            true,
            false,
            vec![mk_node(20, "Now Plain", true, false, vec![])],
        );
        ms.refresh_tray(
            mk_node(0, "", true, false, vec![mk_node(20, "Lazy", true, true, vec![])]),
            &[],
            &mut cache,
            &mut tracker,
            1.0,
        );
        ms.pending_submenu = Some((20, true));
        ms.refresh_tray(non_submenu, &[], &mut cache, &mut tracker, 1.0);
        assert!(ms.child.is_none());
        assert_eq!(ms.pending_submenu, None);
        assert!(!ms.child_focused);
    }

    #[test]
    fn disabled_submenu_and_secondary_buttons_dispatch_nothing() {
        let mut cache = IconCache::default();
        let mut tracker = TrayIconTracker::default();
        let tree = mk_node(
            0,
            "",
            true,
            false,
            vec![
                mk_node(1, "Enabled Item", true, false, vec![]),
                mk_node(2, "Disabled Sub", false, true, vec![mk_node(20, "Child", true, false, vec![])]),
                mk_node(3, "Enabled Sub", true, true, vec![mk_node(30, "Child", true, false, vec![])]),
            ],
        );
        let mut ms = MenuState::tray(
            "k".into(),
            1,
            None,
            None,
            String::new(),
            tree,
            Rect::new(100.0, 4.0, 26.0, 24.0),
            &[],
            &mut cache,
            &mut tracker,
            1.0,
        );

        assert_eq!(route_menu_press(&ms, Some(MenuHit::Parent(2)), BTN_LEFT), MenuPressEffect::Ignore);
        assert!(!ms.open_submenu(2, false, &[], &mut cache, &mut tracker, 1.0));
        assert!(ms.child.is_none());

        assert_eq!(route_menu_press(&ms, Some(MenuHit::Parent(1)), BTN_RIGHT), MenuPressEffect::Ignore);
        assert_eq!(route_menu_press(&ms, Some(MenuHit::Parent(1)), BTN_MIDDLE), MenuPressEffect::Ignore);
        assert_eq!(route_menu_press(&ms, Some(MenuHit::Parent(3)), BTN_RIGHT), MenuPressEffect::Ignore);
        assert_eq!(route_menu_press(&ms, Some(MenuHit::Parent(3)), BTN_LEFT), MenuPressEffect::OpenSubmenu(3));
        assert_eq!(
            route_menu_press(&ms, Some(MenuHit::Parent(1)), BTN_LEFT),
            MenuPressEffect::Activate { id: 1, in_child: false }
        );
        assert_eq!(route_menu_press(&ms, None, BTN_LEFT), MenuPressEffect::CloseMenu);
    }

    #[test]
    fn pending_menu_cancel_suppresses_late_open_and_failure() {
        let mut pending = PendingMenuState::default();
        pending.start(7, "tray-a".into(), Rect::new(50.0, 4.0, 26.0, 24.0));
        assert!(pending.is_pending());
        // Escape / outside-click cancels.
        assert_eq!(pending.cancel().map(|(r, _, _)| r), Some(7));
        assert!(!pending.is_pending());
        // Late MenuOpened or MenuFailed does not match -> no late menu, no ContextMenu.
        assert!(pending.take_matching(7, "tray-a").is_none());
        assert!(pending.take_matching_id(7).is_none());
    }

    #[test]
    fn overflow_pixmap_seeds_menu_size_zero_misses_at_1x_and_2x() {
        let mut cache = IconCache::default();
        let mut tracker = TrayIconTracker::default();
        let mut pix_item = sample_tray_item("ov-pix", "OverflowPix");
        pix_item.icon_pixmaps.push(Pixmap {
            width: 4,
            height: 4,
            argb: Arc::from([255, 40, 120, 200].repeat(16)),
        });
        let hidden = vec![&pix_item];
        let (view, _) = build_overflow_menu(&hidden, &[], &mut cache, &mut tracker, 2.0);
        let key_path = match &view.entries[0].icon {
            Some(BarIcon::Pixmap { cache_key, .. }) => cache_key.clone(),
            other => panic!("expected pixmap icon, got {other:?}"),
        };
        assert!(cache.contains(&IconKey::new(&key_path, icon_raster_px(MENU_ICON_SIZE, 1.0))));
        assert!(cache.contains(&IconKey::new(&key_path, icon_raster_px(MENU_ICON_SIZE, 2.0))));
        let (surf, _, _) = menu_panel_fit(&view, false, 600.0);
        assert!(matcha_render::cpu::prewarm_surface(&surf, 1.0, &mut cache).is_empty());
        assert!(matcha_render::cpu::prewarm_surface(&surf, 2.0, &mut cache).is_empty());
    }

    #[test]
    fn inline_menu_icon_cached_by_hash_and_rejects_oversized_png() {
        let dir = temp_dir("inline-png");
        let png_path = dir.join("tiny.png");
        matcha_render::cpu::Image {
            w: 4,
            h: 4,
            rgba: vec![255u8; 4 * 4 * 4],
        }
        .write_png(&png_path)
        .unwrap();
        let png_bytes = std::fs::read(&png_path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let mut valid_node = mk_node(1, "Icon", true, false, vec![]);
        valid_node.icon_data = png_bytes;

        // Crafted oversized PNG IHDR (512x512) with 0-byte IDAT and valid CRC.
        fn crc32(data: &[u8]) -> u32 {
            let mut c: u32 = 0xffff_ffff;
            for &b in data {
                c ^= b as u32;
                for _ in 0..8 {
                    c = if c & 1 != 0 { (c >> 1) ^ 0xedb8_8320 } else { c >> 1 };
                }
            }
            !c
        }
        let mut bad_png = Vec::new();
        bad_png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(b"IHDR");
        ihdr.extend_from_slice(&512u32.to_be_bytes());
        ihdr.extend_from_slice(&512u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        bad_png.extend_from_slice(&13u32.to_be_bytes());
        bad_png.extend_from_slice(&ihdr);
        bad_png.extend_from_slice(&crc32(&ihdr).to_be_bytes());
        bad_png.extend_from_slice(&0u32.to_be_bytes());
        bad_png.extend_from_slice(b"IDAT");
        bad_png.extend_from_slice(&crc32(b"IDAT").to_be_bytes());
        let mut bad_node = mk_node(2, "BadIcon", true, false, vec![]);
        bad_node.icon_data = bad_png;

        let tree = mk_node(0, "", true, false, vec![valid_node, bad_node]);
        let mut cache = IconCache::default();
        let mut tracker = TrayIconTracker::default();
        let mut ms = MenuState::tray(
            "k".into(),
            1,
            None,
            None,
            String::new(),
            tree,
            Rect::new(100.0, 4.0, 26.0, 24.0),
            &[],
            &mut cache,
            &mut tracker,
            1.0,
        );
        assert!(ms.root.entries[0].icon.is_some());
        assert!(ms.root.entries[1].icon.is_none(), "oversized PNG must fall back to None");
        // Re-seeding at scale 3.0 populates 3x cache key from cached RGBA.
        ms.reseed_icons(&[], &mut cache, &mut tracker, 3.0);
        let key_path = match &ms.root.entries[0].icon {
            Some(BarIcon::Pixmap { cache_key, .. }) => cache_key.clone(),
            other => panic!("expected pixmap icon, got {other:?}"),
        };
        assert!(cache.contains(&IconKey::new(&key_path, icon_raster_px(MENU_ICON_SIZE, 3.0))));
        assert!(tracker.inline_cache_len() >= 1);
    }

    #[test]
    fn status_cluster_known_off_dimmed_unknown_omitted() {
        let mut cc = ControlCenter::default();
        cc.focus = true;
        cc.bluetooth_known = true;
        cc.bluetooth = false;
        cc.network_state = NetworkState::WifiDisconnected;
        cc.volume_known = true;
        cc.muted = true;
        let items = status_cluster(&cc, Some(BatteryStatus {
            percent: 82, state: BatteryState::Discharging }));
        let keys: Vec<&str> = items.iter().map(|i| i.glyph.key()).collect();
        assert_eq!(keys, ["status:focus", "status:bluetooth", "status:battery",
                          "status:network", "status:volume"]);
        assert!(items[1].dimmed, "bluetooth known-off dimmed");
        assert!(items[3].dimmed, "wifi disconnected dimmed");
        assert_eq!(items[4].glyph, StatusGlyph::VolumeMute);
        // Unknown everything + no battery: empty cluster, no fake glyphs.
        let cc2 = ControlCenter::default();
        assert!(status_cluster(&cc2, None).is_empty());
        // Charging at 10% keeps 10% fill + bolt; Full has no bolt.
        let charging = status_cluster(&cc2, Some(BatteryStatus {
            percent: 10, state: BatteryState::Charging }));
        assert_eq!(charging[0].glyph, StatusGlyph::BatteryCharging(10));
        assert_eq!(charging[0].glyph.icon_name(), "status-battery-charging-0.svg");
        let full = status_cluster(&cc2, Some(BatteryStatus {
            percent: 100, state: BatteryState::Full }));
        assert_eq!(full[0].glyph, StatusGlyph::Battery(100));
    }

    #[test]
    fn dedup_hides_covered_applets_keeps_real_tray() {
        let mk = |id: &str, icon: &str| TrayItem {
            key: id.into(), bus_name: ":1.1".into(), path: "/StatusNotifierItem".into(),
            id: id.into(), title: id.into(), category: "ApplicationStatus".into(),
            status: matcha_tray::Status::Active, icon_name: icon.into(),
            icon_theme_path: String::new(), icon_pixmaps: Vec::new(),
            attention_icon_name: String::new(), attention_pixmaps: Vec::new(),
            overlay_icon_name: String::new(), overlay_pixmaps: Vec::new(),
            tooltip: Default::default(), menu_path: None, item_is_menu: false,
            window_id: 0,
        };
        let items = vec![
            mk("nm-applet", "network-wireless-signal-excellent-symbolic"),
            mk("pasystray", "audio-volume-high-symbolic"),
            mk("discord", "discord"),
            mk("localsend", "localsend"),
        ];
        let status = vec![
            BarStatusItem::new(StatusGlyph::Wifi),
            BarStatusItem::new(StatusGlyph::Volume),
        ];
        let kept: Vec<&str> = dedup_tray(&items, &status).iter().map(|i| i.id.as_str()).collect();
        assert_eq!(kept, ["discord", "localsend"], "real SNI icons stay");
        // No owned coverage: applets reappear.
        assert_eq!(dedup_tray(&items, &[]).len(), 4);
    }

    #[test]
    fn dedup_table_matches_bus_id_icon_title_and_cc_owned() {
        let mk_full = |bus: &str, id: &str, icon: &str, title: &str| TrayItem {
            key: format!("{bus}/StatusNotifierItem"),
            bus_name: bus.into(),
            path: "/StatusNotifierItem".into(),
            id: id.into(),
            title: title.into(),
            category: "SystemServices".into(),
            status: matcha_tray::Status::Active,
            icon_name: icon.into(),
            icon_theme_path: String::new(),
            icon_pixmaps: Vec::new(),
            attention_icon_name: String::new(),
            attention_pixmaps: Vec::new(),
            overlay_icon_name: String::new(),
            overlay_pixmaps: Vec::new(),
            tooltip: Default::default(),
            menu_path: None,
            item_is_menu: false,
            window_id: 0,
        };
        // Table-driven classification across all 4 identity fields.
        let cases = [
            (mk_full("org.freedesktop.NetworkManager", "app", "x", "x"), Some(OwnedTrayCategory::Network)),
            (mk_full(":1.9", "nm-applet", "x", "x"), Some(OwnedTrayCategory::Network)),
            (mk_full(":1.9", "app", "network-wireless-signal-good", "x"), Some(OwnedTrayCategory::Network)),
            (mk_full(":1.9", "blueman-tray", "x", "x"), Some(OwnedTrayCategory::Bluetooth)),
            (mk_full(":1.9", "app", "audio-volume-high-symbolic", "x"), Some(OwnedTrayCategory::Volume)),
            (mk_full(":1.9", "easyeffects", "sliders", "Easy Effects"), None), // real app, never hidden
            (mk_full(":1.9", "app", "audio-input-microphone", "Microphone"), Some(OwnedTrayCategory::Mic)),
            (mk_full(":1.9", "mic-indicator", "x", "x"), Some(OwnedTrayCategory::Mic)),
            (mk_full("org.freedesktop.UPower", "x", "x", "Power"), Some(OwnedTrayCategory::Battery)),
            (mk_full(":1.9", "gammastep", "x", "x"), Some(OwnedTrayCategory::DisplayBrightness)),
            (mk_full(":1.9", "app", "display-brightness-symbolic", "x"), Some(OwnedTrayCategory::DisplayBrightness)),
            (mk_full(":1.9", "app", "keyboard-backlight", "x"), Some(OwnedTrayCategory::KeyboardBacklight)),
            // Real third-party apps must NEVER be deduped.
            (mk_full(":1.10", "steam", "steam_tray_mono", "Steam"), None),
            (mk_full(":1.11", "vesktop", "vesktop", "Vesktop"), None),
            (mk_full(":1.12", "antigravity", "antigravity", "Antigravity"), None),
            (mk_full(":1.13", "surfshark", "surfshark-tray", "Surfshark"), None),
            (mk_full(":1.14", "comic-reader", "comic", "Comic Reader"), None),
            (mk_full(":1.15", "syncthingtray", "syncthing", "Syncthing"), None),
        ];
        for (it, want) in &cases {
            assert_eq!(classify_tray_item(it), *want, "bus={} id={} icon={} title={}", it.bus_name, it.id, it.icon_name, it.title);
        }
        // CC-owned categories (mic, display, keyboard) are hidden even with empty status cluster.
        let cc = ControlCenter::default();
        let items = vec![
            mk_full(":1.2", "mic-indicator", "audio-input-microphone", "Mic"),
            mk_full(":1.3", "surfshark", "surfshark", "Surfshark"),
            mk_full(":1.4", "easyeffects", "sliders", "Easy Effects"),
            mk_full(":1.5", "antigravity", "antigravity", "Antigravity"),
            mk_full(":1.6", "steam", "steam", "Steam"),
            mk_full(":1.7", "gammastep", "display-brightness", "Brightness"),
        ];
        let mut cc_with_vol = cc.clone();
        cc_with_vol.volume_known = true;
        let kept: Vec<&str> = dedup_tray_for_bar(&items, &[], &cc_with_vol)
            .iter()
            .map(|i| i.id.as_str())
            .collect();
        assert_eq!(kept, ["surfshark", "easyeffects", "antigravity", "steam"], "real apps kept with real icons");
    }


    #[test]
    fn tray_pixmap_untouched_and_overlay_badge_resolves() {
        // Saturated brand color must survive seeding byte-identical
        // (no desaturate/harmonize), overlay pixmap becomes a badge.
        let mut item = TrayItem {
            key: "app".into(), bus_name: ":1.1".into(),
            path: "/StatusNotifierItem".into(), id: "app".into(),
            title: "App".into(), category: "ApplicationStatus".into(),
            status: Status::Active, icon_name: String::new(),
            icon_theme_path: String::new(),
            icon_pixmaps: vec![Pixmap { width: 2, height: 2,
                argb: Arc::from([255u8, 255, 0, 128].repeat(4)) }],
            attention_icon_name: String::new(), attention_pixmaps: Vec::new(),
            overlay_icon_name: String::new(),
            overlay_pixmaps: vec![Pixmap { width: 1, height: 1,
                argb: Arc::from([255u8, 0, 200, 0]) }],
            tooltip: Default::default(), menu_path: None,
            item_is_menu: false, window_id: 0,
        };
        item.key = "app".into();
        let mut cache = IconCache::default();
        let mut tracker = TrayIconTracker::default();
        let out = adapt_bar_tray(&[item], &[], &mut cache, &mut tracker, 1.0);
        assert_eq!(out.len(), 1);
        assert!(matches!(out[0].overlay, Some(BarIcon::Pixmap { .. })),
                "overlay badge: {:?}", out[0].overlay);
        let BarIcon::Pixmap { cache_key, .. } = &out[0].icon else {
            panic!("expected pixmap icon");
        };
        let px = icon_raster_px(BAR_ICON_SIZE, 1.0);
        let img = cache.get(&IconKey::new(cache_key, px)).unwrap();
        let center = ((img.h / 2 * img.w + img.w / 2) * 4) as usize;
        assert_eq!(&img.rgba[center..center + 4], &[255, 0, 128, 255],
                   "brand color untouched");
    }

    #[test]
    fn adapt_bar_tray_sorts_stably_and_fits_aspect() {
        let mk_px = |w: u32, h: u32, v: u8| matcha_tray::Pixmap {
            width: w,
            height: h,
            argb: std::sync::Arc::from([255u8, v, v, v].repeat((w * h) as usize)),
        };
        let mk_it = |key: &str, title: &str, status: matcha_tray::Status, w: u32, h: u32| TrayItem {
            key: key.into(), bus_name: ":1.1".into(), path: "/StatusNotifierItem".into(),
            id: title.into(), title: title.into(), category: "ApplicationStatus".into(),
            status, icon_name: String::new(), icon_theme_path: String::new(),
            icon_pixmaps: vec![mk_px(w, h, 220)], attention_icon_name: String::new(),
            attention_pixmaps: Vec::new(), overlay_icon_name: String::new(),
            overlay_pixmaps: Vec::new(), tooltip: Default::default(),
            menu_path: None, item_is_menu: false, window_id: 0,
        };
        let items = vec![
            mk_it("z", "Zed", matcha_tray::Status::Active, 32, 16),
            mk_it("p", "Passive", matcha_tray::Status::Passive, 24, 24),
            mk_it("a", "Antigravity", matcha_tray::Status::Active, 24, 24),
            mk_it("n", "Notice", matcha_tray::Status::NeedsAttention, 24, 24),
        ];
        let mut cache = IconCache::default();
        let mut tracker = TrayIconTracker::default();
        let adapted = adapt_bar_tray(&items, &[], &mut cache, &mut tracker, 1.0);
        let keys: Vec<&str> = adapted.iter().map(|b| b.key.as_str()).collect();
        assert_eq!(keys, ["n", "a", "z", "p"], "attention -> active alpha -> passive");
        // Wide 32x16 pixmap must preserve aspect ratio (transparent top/bottom bands).
        let z_path = match &adapted[2].icon {
            BarIcon::Pixmap { cache_key, .. } => cache_key.clone(),
            _ => panic!("expected pixmap"),
        };
        let px = icon_raster_px(BAR_ICON_SIZE, 1.0);
        let img = cache.get(&IconKey::new(z_path, px)).expect("seeded");
        assert_eq!((img.w, img.h), (px, px));
        // Top row must be transparent padding, middle row opaque!
        assert_eq!(img.rgba[3], 0, "top padding must stay transparent for 2:1 icon");
        let mid_alpha = img.rgba[(((px / 2) * px + px / 2) * 4 + 3) as usize];
        assert!(mid_alpha > 200, "center must be opaque, got {mid_alpha}");
    }
}
