//! Scene builders: bar, dock, launcher draw lists in logical px.
//! Real text runs and real icon paths; no placeholder bars or tiles.
//! Existing apps keep their real/Breeze icons; Matcha-owned SVG only for
//! shell surfaces (launcher, settings, clipboard, control center, crafts).

use super::*;
use matcha_theme::DARK;
use std::path::PathBuf;

pub const BAR_H: f32 = 32.0;
pub const BAR_PAD_X: f32 = 16.0;
pub const BAR_TEXT_SIZE: f32 = 13.0;
/// Optically centered top offset for 13px Geist/sans in a 32px bar.
/// `cosmic-text` shapes with `line_height = 13.0 * 1.35 = 17.55`, so
/// `(32.0 - 17.55) / 2.0 = 7.225`; nudging down ~0.275px to `7.5` puts
/// the cap-height/x-height visual center right on `y = 16.0` (verified
/// against rendered pixels in the Phase 2 proof closeups).
pub const BAR_TEXT_Y: f32 = 7.5;
pub const BAR_APP_MENU_GAP: f32 = 22.0;
pub const BAR_MENU_GAP: f32 = 18.0;
pub const BAR_CLOCK_TRAY_GAP: f32 = 14.0;
pub const BAR_ICON_SIZE: f32 = 16.0;
pub const BAR_TRAY_ICON_SIZE: f32 = 16.0;
pub const BAR_TRAY_PITCH: f32 = 26.0;
/// Extra gap + hairline divider between the owned status cluster and the
/// third-party tray group so both clusters share one 26px rhythm with a
/// clear separator.
pub const BAR_CC_TRAY_GAP: f32 = 16.0;
pub const BAR_MIN_CENTER_GAP: f32 = 24.0;
/// Cap visible tray slots so the bar keeps macOS Tahoe breathing room;
/// excess items collapse into the overflow chevron/menu.
pub const BAR_MAX_TRAY_SLOTS: usize = 6;
pub const BAR_PILL_Y: f32 = 4.0;
pub const BAR_PILL_H: f32 = 24.0;
pub const BAR_PILL_RADIUS: f32 = 12.0; // capsule (h/2), macOS Tahoe hover pill
pub const BAR_HOVER_ALPHA: f32 = 0.10;
pub const BAR_OPEN_ALPHA: f32 = 0.16;
/// Third-party tray artwork renders at full opacity: the app's real
/// icon, never desaturated/recolored to match owned glyphs.
pub const BAR_TRAY_OPACITY: f32 = 1.0; // real app icons, untouched
pub const BAR_PASSIVE_OPACITY: f32 = 0.50;
pub const BAR_ATTENTION_DOT: f32 = 4.0;
pub const BAR_ATTENTION_Y: f32 = 26.0;
pub const BAR_GLASS_SCRIM_ALPHA: f32 = matcha_theme::BAR_SCRIM_ALPHA;
pub const BAR_GLASS_TINTED_ALPHA: f32 = 0.52;
pub const BAR_GLASS_SOLID_ALPHA: f32 = 0.96;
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

/// Menu bar glass ladder (Brayan 2026-12-24 calibration):
/// scrim 0.32 (default), tinted 0.58, solid 0.96 (no blur).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarGlass { Scrim, Tinted, Solid }

impl BarGlass {
    pub fn alpha(self) -> f32 {
        match self {
            BarGlass::Scrim => BAR_GLASS_SCRIM_ALPHA,
            BarGlass::Tinted => BAR_GLASS_TINTED_ALPHA,
            BarGlass::Solid => BAR_GLASS_SOLID_ALPHA,
        }
    }
    pub fn from_flags(tinted: bool, solid: bool) -> Self {
        if solid {
            BarGlass::Solid
        } else if tinted {
            BarGlass::Tinted
        } else {
            BarGlass::Scrim
        }
    }
}

/// Renderer-side icon source for menu bar tray items and menu entries.
/// Avoids depending on `matcha-tray`; `shell-ui` adapts SNI/DBusMenu
/// models into this enum.
///
/// Pixmap cache contract: for `BarIcon::Pixmap { cache_key, revision }`,
/// `IconItem.path` is set directly to `cache_key`. Callers (`shell-ui`)
/// must pre-seed `IconCache` with the decoded RGBA raster under that key
/// (embedding `revision` in `cache_key`, e.g. `tray-pixmap://<id>/<rev>.png`,
/// ensures animated icons never serve stale rasters and trigger a GPU
/// atlas rebuild when updated). Both `IconCache::prewarm`, `cpu.rs`, and
/// `gpu.rs` already skip prewarming cached keys and draw them straight
/// from the cache. Pixmap and full-color themed icons are never tinted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BarIcon {
    Themed { path: PathBuf, symbolic: bool },
    Pixmap { cache_key: PathBuf, revision: u64 },
}

impl BarIcon {
    /// Build an `IconItem` honoring the symbolic tint rule: only
    /// `Themed { symbolic: true }` is tinted with `tint_color`.
    pub(crate) fn to_icon_item(&self, rect: Rect, tint_color: Color, headroom: f32) -> IconItem {
        match self {
            BarIcon::Themed { path, symbolic } => {
                let item = IconItem::new(rect, path.clone()).headroom(headroom);
                if *symbolic { item.tinted(tint_color) } else { item }
            }
            BarIcon::Pixmap { cache_key, .. } => {
                IconItem::new(rect, cache_key.clone()).headroom(headroom)
            }
        }
    }
}

/// One status icon slot in the menu bar right cluster.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarTrayItem {
    pub key: String,
    pub icon: BarIcon,
    /// Real SNI OverlayIcon (name/pixmap from the app), drawn as a
    /// 9px badge at the icon's bottom-right. Never an owned redraw.
    pub overlay: Option<BarIcon>,
    pub attention: bool,
    pub passive: bool,
}

/// Matcha-owned system status glyphs (SF-style, hand-authored in
/// `assets/icons-owned/status-*.svg`). These are shell surfaces, so owned
/// artwork is correct here; third-party SNI tray icons stay real and are
/// never redrawn into this set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusGlyph {
    Wifi,
    WifiOff,
    Ethernet,
    Volume,
    VolumeLow,
    VolumeMute,
    Bluetooth,
    Focus,
    Battery(u8), // charge percent 0..=100, bucketed to the nearest master
    /// Charging at a real percent: fill tracks charge, bolt is a
    /// transparent knockout in the fill (never a fixed 75% fill).
    BatteryCharging(u8),
}

impl StatusGlyph {
    pub fn icon_name(self) -> &'static str {
        match self {
            StatusGlyph::Wifi => "status-wifi.svg",
            StatusGlyph::WifiOff => "status-wifi-off.svg",
            StatusGlyph::Ethernet => "status-ethernet.svg",
            StatusGlyph::Volume => "status-volume.svg",
            StatusGlyph::VolumeLow => "status-volume-low.svg",
            StatusGlyph::VolumeMute => "status-volume-mute.svg",
            StatusGlyph::Bluetooth => "status-bluetooth.svg",
            StatusGlyph::Focus => "status-focus.svg",
            StatusGlyph::Battery(pct) => match pct {
                0..=12 => "status-battery-0.svg",
                13..=37 => "status-battery-25.svg",
                38..=62 => "status-battery-50.svg",
                63..=87 => "status-battery-75.svg",
                _ => "status-battery-100.svg",
            },
            StatusGlyph::BatteryCharging(pct) => match pct {
                0..=12 => "status-battery-charging-0.svg",
                13..=37 => "status-battery-charging-25.svg",
                38..=62 => "status-battery-charging-50.svg",
                63..=87 => "status-battery-charging-75.svg",
                _ => "status-battery-charging-100.svg",
            },
        }
    }
    pub fn icon_path(self) -> PathBuf { owned_icon(self.icon_name()) }
    /// Optical render size inside the shared 16px slot / 28px pitch:
    /// wide shallow battery gets more room, tall narrow bluetooth/ethernet
    /// stay balanced so ink weight reads uniform across the cluster.
    pub fn optical_size(self) -> f32 {
        match self {
            StatusGlyph::Battery(_) | StatusGlyph::BatteryCharging(_) => 18.5,
            StatusGlyph::Bluetooth | StatusGlyph::Focus => 15.5,
            StatusGlyph::Ethernet => 16.0,
            _ => BAR_ICON_SIZE,
        }
    }
    /// Stable key used for hit-testing / tooltips (`status:wifi`, ...).
    pub fn key(self) -> &'static str {
        match self {
            StatusGlyph::Wifi | StatusGlyph::WifiOff | StatusGlyph::Ethernet => "status:network",
            StatusGlyph::Volume | StatusGlyph::VolumeLow | StatusGlyph::VolumeMute => "status:volume",
            StatusGlyph::Bluetooth => "status:bluetooth",
            StatusGlyph::Focus => "status:focus",
            StatusGlyph::Battery(_) | StatusGlyph::BatteryCharging(_) => "status:battery",
        }
    }
}

/// One owned status slot. `dimmed` = known-off state (bluetooth off,
/// wifi disconnected) drawn at passive opacity, never hidden silently
/// when the hardware exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarStatusItem {
    pub glyph: StatusGlyph,
    pub dimmed: bool,
}
impl BarStatusItem {
    pub fn new(glyph: StatusGlyph) -> Self { Self { glyph, dimmed: false } }
    pub fn dimmed(glyph: StatusGlyph) -> Self { Self { glyph, dimmed: true } }
}

/// Caller-supplied content for `menu_bar_layout`.
#[derive(Clone, Debug, PartialEq)]
pub struct BarContent {
    pub app: String,
    pub menus: Vec<String>,
    pub clock: String,
    /// Real third-party SNI tray items (icons untouched).
    pub tray: Vec<BarTrayItem>,
    /// Matcha-owned system status cluster, drawn between the tray group
    /// and Control Center. Empty = no fake status icons.
    pub status: Vec<BarStatusItem>,
    /// Measured logical widths for `[app, menus..., clock]` from
    /// `TextEngine::measure` when available; `None` (or mismatched len)
    /// falls back to the tuned Geist advance estimate.
    pub label_widths: Option<Vec<f32>>,
}

/// Interactive hit target inside the menu bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BarHit {
    /// Diamond Facet mark (macOS Apple-menu spot): session/power.
    Session,
    AppMenu,
    Menu(usize),
    Tray(String),
    TrayOverflow,
    /// Owned status glyph key (`status:wifi` family, see StatusGlyph::key).
    Status(String),
    ControlCenter,
    Clock,
}

/// Hover/open state driving menu bar pills. `open` draws a stronger pill
/// than `hover` (and wins when both reference the same hit).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BarState {
    pub hover: Option<BarHit>,
    pub open: Option<BarHit>,
}

/// Tuned Geist advance-width estimate in logical px (used when the caller
/// has not supplied measured widths from `TextEngine::measure`).
pub(crate) fn estimate_text_width(label: &str, size: f32, weight: u16) -> f32 {
    let base: f32 = label.chars().map(|c| match c {
        'i' | 'l' | 'j' | '!' | '|' | '.' | ',' | ':' | ';' | '\'' => 3.2,
        ' ' => 3.5,
        't' | 'f' | 'r' | 'I' | '(' | ')' | '[' | ']' | '-' => 4.4,
        'W' | 'M' => 10.6,
        'm' | 'w' => 9.6,
        '@' | '%' => 10.0,
        c if c.is_uppercase() => 8.1,
        c if c.is_ascii_digit() => 7.2,
        '_' | '—' | '–' => 7.6,
        c if c as u32 > 0x7f => 7.8,
        _ => 6.8,
    }).sum();
    let scale = size / 13.0;
    let weight_mul = if weight >= 600 { 1.04 } else if weight >= 500 { 1.01 } else { 1.0 };
    base * scale * weight_mul
}

fn bar_pill_quad(rect: Rect, hit: &BarHit, state: &BarState) -> Option<Quad> {
    let alpha = if state.open.as_ref() == Some(hit) {
        BAR_OPEN_ALPHA
    } else if state.hover.as_ref() == Some(hit) {
        BAR_HOVER_ALPHA
    } else {
        return None;
    };
    Some(Quad::new(rect, BAR_PILL_RADIUS, Color::hex(0xffffff, alpha), QuadKind::Selection))
}

/// Proof status cluster used ONLY by the legacy `menu_bar` /
/// `menu_bar_live` proof wrappers. Owned SF-style glyphs, not Breeze
/// symbolic fixtures: Brayan could not tell the menu bar had been
/// updated because proofs (and the legacy wrapper) still drew Breeze
/// battery/audio/network. Live shell-ui feeds real probe state into
/// `BarContent.status` and real SNI items into `BarContent.tray`.
pub fn proof_bar_status_fixtures() -> Vec<BarStatusItem> {
    vec![
        BarStatusItem::new(StatusGlyph::Focus),
        BarStatusItem::new(StatusGlyph::Bluetooth),
        BarStatusItem::new(StatusGlyph::Battery(82)),
        BarStatusItem::new(StatusGlyph::Wifi),
        BarStatusItem::new(StatusGlyph::Volume),
    ]
}

/// Back-compat name: no longer Breeze tray fixtures. Returns no tray
/// items; status glyphs live in `proof_bar_status_fixtures`.
pub fn proof_bar_tray_fixtures() -> Vec<BarTrayItem> { Vec::new() }

/// Menu bar layout (iOS/macOS Tahoe polish, Brayan 2026-12-24 locks).
///
/// - Height `32`, exclusive zone `32`, input regions = hitboxes only.
/// - One type size (`13px` Geist), one baseline (`BAR_TEXT_Y`), app
///   weight `600`, menus and clock weight `500`.
/// - Symmetric `16px` left/right padding; app->first menu gap `22px`,
///   menu->menu gap `18px`, clock->tray gap `14px`.
/// - Tray icons `18px` on a `28px` pitch (optically centered at `y = 7`);
///   `26px`-wide hitboxes keep a `2px` gap between neighbors and before
///   the clock hitbox. Control center (`18px` owned icon) sits at the
///   left end of the right cluster with `6px` extra gap before the tray
///   group (`16px` total vs `10px` inside the tray group); when the tray
///   is empty, control center sits `14px` left of the clock with no fake
///   status icons.
/// - Overflow: visible tray slots are bounded by both available bar
///   width (preserving `BAR_MIN_CENTER_GAP`) and `BAR_MAX_TRAY_SLOTS`;
///   excess items collapse into a single `TrayOverflow` chevron hit at
///   the left end of the tray group, inside the same slot budget so left
///   menus and right cluster never collide.
/// - Glass: base slab (`QuadKind::Glass`) at the calibrated alpha (`0.32`
///   scrim / `0.58` tinted / `0.96` solid), subtle top-half vertical
///   light falloff (`+0.03` white), top specular hairline (`0.05`), and
///   bottom hairline (`0.09`). Blur region = full bar rect except
///   `Solid` (none).
pub fn menu_bar_layout(
    width: f32,
    glass: BarGlass,
    content: &BarContent,
    state: &BarState,
) -> (Surface, Vec<(Rect, BarHit)>) {
    let mut s = Surface {
        logical_size: (width, BAR_H),
        exclusive_zone: BAR_H as i32,
        ..Default::default()
    };
    let mut hits: Vec<(Rect, BarHit)> = Vec::new();

    // Neutral near-black glass slab (no olive cast!) + ultra-subtle top
    // light falloff + crisp bottom hairline. Full bar blur region.
    let slab = Rect::new(0.0, 0.0, width, BAR_H);
    s.quads.push(Quad::new(slab, 0.0, Color::from_rgba(DARK.glass_panel).with_alpha(glass.alpha()), QuadKind::Glass));
    s.quads.push(Quad::new(
        Rect::new(0.0, 0.0, width, 1.0),
        0.0,
        Color::hex(0xffffff, 0.06),
        QuadKind::Hairline,
    ));
    s.quads.push(Quad::new(
        Rect::new(0.0, BAR_H - 1.0, width, 1.0),
        0.0,
        Color::hex(0xffffff, 0.10),
        QuadKind::Hairline,
    ));
    if glass != BarGlass::Solid {
        s.blur_regions.push(slab);
    }

    let expected_widths = 1 + content.menus.len() + 1;
    let measured = content.label_widths.as_deref().filter(|ws| ws.len() == expected_widths);
    let label_w = |idx: usize, text: &str, weight: u16| -> f32 {
        measured
            .map(|ws| ws[idx].max(1.0))
            .unwrap_or_else(|| estimate_text_width(text, BAR_TEXT_SIZE, weight))
    };

    // Left cluster: Diamond Facet mark (session/power, macOS
    // Apple-menu spot), app name (600), caller-provided menus (500).
    let mark_pill = Rect::new(8.0, BAR_PILL_Y, 32.0, BAR_PILL_H);
    if let Some(q) = bar_pill_quad(mark_pill, &BarHit::Session, state) {
        s.quads.push(q);
    }
    s.input_regions.push(mark_pill);
    hits.push((mark_pill, BarHit::Session));
    // Bare Diamond glyph (session-mark), not the launcher app
    // tile: a plated icon reads as an app, the Apple-menu spot
    // wants a glyph. 16px at x=16 (BAR_PAD_X optical left pad,
    // centered in the 32px mark pill), 18px gap to the app name.
    s.icons.push(IconItem::new(Rect::new(16.0, 8.0, 16.0, 16.0),
                               owned_icon("session-mark.svg")).headroom(2.0));
    let mut x = BAR_PAD_X + 34.0;
    let mut left_hitbox_right = mark_pill.right();

    let app_w = label_w(0, &content.app, 600);
    let app_pill = Rect::new(x - 8.0, BAR_PILL_Y, app_w + 16.0, BAR_PILL_H);
    if let Some(q) = bar_pill_quad(app_pill, &BarHit::AppMenu, state) {
        s.quads.push(q);
    }
    s.input_regions.push(app_pill);
    hits.push((app_pill, BarHit::AppMenu));
    s.texts.push(
        TextItem::new(x, BAR_TEXT_Y, app_w + 8.0, &content.app, BAR_TEXT_SIZE, primary())
            .weight(600)
            .clip(Rect::new(app_pill.x, 0.0, app_pill.w, BAR_H)),
    );
    left_hitbox_right = left_hitbox_right.max(app_pill.right());
    x += app_w + BAR_APP_MENU_GAP;

    for (i, menu_label) in content.menus.iter().enumerate() {
        let mw = label_w(1 + i, menu_label, 500);
        let hit = BarHit::Menu(i);
        let pill = Rect::new(x - 8.0, BAR_PILL_Y, mw + 16.0, BAR_PILL_H);
        if let Some(q) = bar_pill_quad(pill, &hit, state) {
            s.quads.push(q);
        }
        s.input_regions.push(pill);
        hits.push((pill, hit));
        s.texts.push(
            TextItem::new(x, BAR_TEXT_Y, mw + 8.0, menu_label, BAR_TEXT_SIZE, primary())
                .weight(500)
                .clip(Rect::new(pill.x, 0.0, pill.w, BAR_H)),
        );
        left_hitbox_right = left_hitbox_right.max(pill.right());
        x += mw + BAR_MENU_GAP;
    }

    // Right cluster: clock right-aligned to `width - BAR_PAD_X`.
    // Give the right-aligned text box 12px extra headroom on the LEFT so
    // the glyph right edge lands exactly at `width - BAR_PAD_X`.
    let clock_w = label_w(1 + content.menus.len(), &content.clock, 500);
    let clock_right = width - BAR_PAD_X;
    let clock_left = clock_right - clock_w;
    let clock_pill = Rect::new(clock_left - 8.0, BAR_PILL_Y, clock_w + 16.0, BAR_PILL_H);
    let clock_box_w = clock_w + 12.0;
    let clock_text = TextItem::new(
        clock_right - clock_box_w,
        BAR_TEXT_Y,
        clock_box_w,
        &content.clock,
        BAR_TEXT_SIZE,
        primary(),
    )
    .weight(500)
    .right()
    .clip(Rect::new(clock_pill.x, 0.0, clock_pill.w, BAR_H));

    // Compute overflow budget for tray slots between left cluster and clock.
    let tray_right = clock_left - BAR_CLOCK_TRAY_GAP;
    let min_cluster_x = left_hitbox_right + BAR_MIN_CENTER_GAP;
    let avail = tray_right - min_cluster_x;
    let icon_y = (BAR_H - BAR_ICON_SIZE) * 0.5; // 7.0: exact vertical center in 32px

    // Right cluster, left to right: [SNI tray + overflow] [owned status]
    // [Control Center] clock. Status + CC are reserved first (they are
    // shell truth, never overflowed away); tray slots get what remains.
    // Each slot takes 28px pitch; the leftmost slot only consumes 18px.
    let status_n = content.status.len();
    let reserved = (status_n + 1) as f32 * BAR_TRAY_PITCH; // status slots + CC
    let tray_avail = avail - reserved;
    let width_slots = if tray_avail >= BAR_TRAY_PITCH {
        ((tray_avail - (BAR_TRAY_PITCH - BAR_ICON_SIZE)) / BAR_TRAY_PITCH)
            .floor().max(0.0) as usize
    } else {
        0
    };
    let max_slots = width_slots.min(BAR_MAX_TRAY_SLOTS);
    let (visible_count, has_overflow) = if content.tray.is_empty() || max_slots == 0 {
        (0, false)
    } else if content.tray.len() > max_slots {
        (max_slots.saturating_sub(1), true)
    } else {
        (content.tray.len(), false)
    };

    // Control Center anchors the right end of the cluster, 14px left of
    // the clock (macOS order); status glyphs sit left of it, tray left
    // of those. Extra BAR_CC_TRAY_GAP separates tray from status/CC.
    let cc_x = tray_right - BAR_ICON_SIZE;
    let status_right = cc_x - (BAR_TRAY_PITCH - BAR_ICON_SIZE);
    let tray_group_right = if status_n > 0 {
        status_right - status_n as f32 * BAR_TRAY_PITCH - BAR_CC_TRAY_GAP
    } else {
        status_right - BAR_CC_TRAY_GAP
    };

    // Place tray icons right-to-left so the rightmost item stays anchored
    // at `BAR_CLOCK_TRAY_GAP` left of the clock regardless of overflow.
    // Push tray icons first, then overflow, then Control Center so legacy
    // callers/tests keep tray icons at `icons[..visible_count]` and CC last.
    let mut rx = tray_group_right - BAR_ICON_SIZE;
    let mut slot_hits: Vec<(Rect, BarHit)> = Vec::new();
    for item in content.tray.iter().take(visible_count).rev() {
        let hit = BarHit::Tray(item.key.clone());
        let pill = Rect::new(rx - 4.0, BAR_PILL_Y, BAR_ICON_SIZE + 8.0, BAR_PILL_H);
        let is_open = state.open.as_ref() == Some(&hit);
        let is_hover = state.hover.as_ref() == Some(&hit);
        if let Some(q) = bar_pill_quad(pill, &hit, state) {
            s.quads.push(q);
        }
        s.input_regions.push(pill);
        slot_hits.push((pill, hit));
        let tray_y = (BAR_H - BAR_TRAY_ICON_SIZE) * 0.5;
        let tray_x = rx + (BAR_ICON_SIZE - BAR_TRAY_ICON_SIZE) * 0.5;
        let mut icon = item
            .icon
            .to_icon_item(Rect::new(tray_x, tray_y, BAR_TRAY_ICON_SIZE, BAR_TRAY_ICON_SIZE), primary(), 1.4);
        if item.passive {
            icon = icon.opacity(BAR_PASSIVE_OPACITY);
        } else if !is_open && !is_hover && !item.attention {
            icon = icon.opacity(BAR_TRAY_OPACITY);
        }
        s.icons.push(icon);
        if let Some(overlay) = &item.overlay {
            let badge = 9.0;
            s.icons.push(overlay.to_icon_item(
                Rect::new(tray_x + BAR_TRAY_ICON_SIZE - badge + 1.0,
                          tray_y + BAR_TRAY_ICON_SIZE - badge + 1.0,
                          badge, badge),
                primary(), 1.4).z(1));
        }
        if item.attention && !is_open {
            // Hide the attention dot while this item's menu is open so the
            // 4px dot (y=26..30) never straddles the open pill bottom (y=28);
            // opening the menu visually acknowledges the attention state.
            let dot_x = rx + (BAR_ICON_SIZE - BAR_ATTENTION_DOT) * 0.5;
            s.quads.push(Quad::new(
                Rect::new(dot_x, BAR_ATTENTION_Y, BAR_ATTENTION_DOT, BAR_ATTENTION_DOT),
                BAR_ATTENTION_DOT * 0.5,
                accent(),
                QuadKind::Dot,
            ));
        }
        rx -= BAR_TRAY_PITCH;
    }

    if has_overflow {
        let hit = BarHit::TrayOverflow;
        let pill = Rect::new(rx - 4.0, BAR_PILL_Y, BAR_ICON_SIZE + 8.0, BAR_PILL_H);
        if let Some(q) = bar_pill_quad(pill, &hit, state) {
            s.quads.push(q);
        }
        s.input_regions.push(pill);
        slot_hits.push((pill, hit));
        // No chevron SVG exists in assets/icons-owned; use crisp glyph.
        s.texts.push(
            TextItem::new(rx, BAR_TEXT_Y - 0.5, BAR_ICON_SIZE, "\u{2039}", 15.0, primary())
                .weight(500)
                .center()
                .clip(Rect::new(rx, 0.0, BAR_ICON_SIZE, BAR_H)),
        );
    }

    // Subtle vertical divider separating third-party tray cluster from the
    // owned white status cluster when both are visible.
    if (visible_count > 0 || has_overflow) && status_n > 0 {
        let sep_x = (tray_group_right + BAR_CC_TRAY_GAP * 0.5 + (BAR_TRAY_PITCH - BAR_ICON_SIZE) * 0.5).round();
        s.quads.push(Quad::new(
            Rect::new(sep_x, 10.0, 1.0, 12.0),
            0.5,
            Color::hex(0xffffff, 0.18),
            QuadKind::Hairline,
        ));
    }

    // Owned status glyphs, right-to-left from just left of CC so the
    // cluster stays anchored to the clock. Tinted primary like SF
    // Symbols; dimmed = known-off.
    let mut sx = status_right - BAR_ICON_SIZE;
    let mut status_hits: Vec<(Rect, BarHit)> = Vec::new();
    for item in content.status.iter().rev() {
        let hit = BarHit::Status(item.glyph.key().to_string());
        let pill = Rect::new(sx - 4.0, BAR_PILL_Y, BAR_ICON_SIZE + 8.0, BAR_PILL_H);
        if let Some(q) = bar_pill_quad(pill, &hit, state) {
            s.quads.push(q);
        }
        s.input_regions.push(pill);
        status_hits.push((pill, hit));
        let os = item.glyph.optical_size();
        let mut icon = IconItem::new(
            Rect::new(
                sx + (BAR_ICON_SIZE - os) * 0.5,
                icon_y + (BAR_ICON_SIZE - os) * 0.5,
                os,
                os,
            ),
            item.glyph.icon_path(),
        )
        .tinted(primary())
        .headroom(1.4);
        if item.dimmed {
            icon = icon.opacity(BAR_PASSIVE_OPACITY);
        }
        s.icons.push(icon);
        sx -= BAR_TRAY_PITCH;
    }
    status_hits.reverse();

    // Control Center (Matcha-owned icon, untouched tint).
    let cc_pill = Rect::new(cc_x - 4.0, BAR_PILL_Y, BAR_ICON_SIZE + 8.0, BAR_PILL_H);
    let cc_hit = BarHit::ControlCenter;
    let cc_area_ok = cc_pill.x >= left_hitbox_right + 4.0 && cc_x >= BAR_PAD_X;
    if cc_area_ok {
        if let Some(q) = bar_pill_quad(cc_pill, &cc_hit, state) {
            s.quads.push(q);
        }
        s.input_regions.push(cc_pill);
        hits.push((cc_pill, cc_hit));
        s.icons.push(
            IconItem::new(
                Rect::new(cc_x, icon_y, BAR_ICON_SIZE, BAR_ICON_SIZE),
                owned_icon("control-center.svg"),
            )
            .headroom(1.4),
        );
    }

    // Order right-side hits left-to-right (Overflow, Tray..., Status...,
    // ControlCenter, Clock). CC was pushed above; move it after status.
    slot_hits.reverse();
    let cc_hit_entry = hits.iter().position(|(_, h)| *h == BarHit::ControlCenter)
        .map(|i| hits.remove(i));
    hits.extend(slot_hits);
    hits.extend(status_hits);
    if let Some(e) = cc_hit_entry { hits.push(e); }

    // Clock pill + text + hit.
    if let Some(q) = bar_pill_quad(clock_pill, &BarHit::Clock, state) {
        s.quads.push(q);
    }
    s.input_regions.push(clock_pill);
    hits.push((clock_pill, BarHit::Clock));
    s.texts.push(clock_text);

    (s, hits)
}

/// Legacy wrapper for existing callers/proofs. Delegates to
/// `menu_bar_layout` with proof fixture tray items and `["Window"]`.
pub fn menu_bar(width: f32, tinted: bool, solid: bool) -> Surface {
    menu_bar_live(width, tinted, solid, "Files", "Wed Dec 23  10:12 PM")
}
/// Legacy wrapper used by `shell-ui` until Phase 3 wires live tray state.
pub fn menu_bar_live(width: f32, tinted: bool, solid: bool, app: &str, clock: &str) -> Surface {
    let content = BarContent {
        app: app.to_string(),
        menus: vec!["Window".to_string()],
        clock: clock.to_string(),
        tray: Vec::new(),
        status: proof_bar_status_fixtures(),
        label_widths: None,
    };
    let (s, _) = menu_bar_layout(width, BarGlass::from_flags(tinted, solid), &content, &BarState::default());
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
    if !solid { s.blur_regions.push(slab); }
    s.quads.push(Quad::new(slab, 22.0, glass_color(solid), QuadKind::Glass));
    s.quads.push(Quad::rim(slab, 22.0, 1.0, Color::hex(0xffffff, matcha_theme::PANEL_RIM_ALPHA)));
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
pub struct CalendarWidget {
    pub date_label: String,
    pub events: Vec<(String, String)>,
    /// Honest empty-state line when `events` is empty: distinguishes
    /// "No calendar source" from "No events today" from a sync error.
    pub empty_label: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WeatherWidget {
    pub temp: String,
    pub city: String,
    pub condition: String,
    pub high_low: String,
    /// Freshness line, e.g. "Updated 12m ago" / "Stale · offline".
    /// Empty only in proof fixtures.
    pub stale_label: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaWidget {
    pub artist: String,
    pub title: String,
    /// False = honest Not Playing card (no MPRIS player).
    pub playing: bool,
    /// Paused track: shown as paused, never as playing.
    pub paused: bool,
}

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
                empty_label: String::new(),
            }),
            weather: Some(WeatherWidget {
                temp: "16°".into(),
                city: "Albuquerque".into(),
                condition: "Clear".into(),
                high_low: "H:38° L:13°".into(),
                stale_label: String::new(),
            }),
            media: Some(MediaWidget {
                artist: "reziee".into(),
                title: "This Open-Sour…".into(),
                playing: true,
                paused: false,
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

/// Shared slim Raycast footer geometry on launcher root and sub-pages.
/// One engineered pill component: identical height, radius, outer padding,
/// label-to-chip gap, chip height/radius/padding and text baseline for the
/// primary action and Actions. Only label/chip content widths differ.
pub const FOOTER_BAR_H: f32 = 40.0;
pub const FOOTER_PILL_H: f32 = 28.0;
pub const FOOTER_MENU_SIZE: f32 = 28.0;
pub const FOOTER_PAD_X: f32 = 16.0;
pub const FOOTER_PILL_PAD_X: f32 = 12.0;
pub const FOOTER_PILL_GAP: f32 = 8.0;
pub const FOOTER_PILL_RADIUS: f32 = 14.0; // capsule: FOOTER_PILL_H / 2 (macOS/Raycast footer)
pub const FOOTER_CHIP_H: f32 = 20.0;
pub const FOOTER_CHIP_PAD_X: f32 = 7.0;
pub const FOOTER_CHIP_RADIUS: f32 = 10.0; // capsule: FOOTER_CHIP_H / 2
pub const FOOTER_Y: f32 = LAUNCHER_H - FOOTER_BAR_H;

fn footer_text_w(text: &str, size: f32) -> f32 {
    // Deterministic Geist-width estimate shared by geometry and hit rects.
    // Narrow/wide classes avoid the old chars*constant drift between pills.
    text.chars().map(|c| match c {
        ' ' => 0.30, 'i' | 'l' | 'j' | '|' => 0.28, 'm' | 'w' | 'M' | 'W' => 0.86,
        '↵' => 0.92, '+' => 0.58, 'A'..='Z' => 0.68, '0'..='9' => 0.56,
        _ => 0.54,
    }).sum::<f32>() * size
}
pub fn footer_chip_w(chip: &str) -> f32 {
    (footer_text_w(chip, 11.0) + FOOTER_CHIP_PAD_X * 2.0).ceil()
}
pub fn footer_pill_w(label: &str, chip: &str) -> f32 {
    (FOOTER_PILL_PAD_X + footer_text_w(label, 12.0) + FOOTER_PILL_GAP
        + footer_chip_w(chip) + FOOTER_PILL_PAD_X).ceil()
}
pub const FOOTER_ACTIONS_W: f32 = 126.0;
pub const FOOTER_MENU_RECT: Rect = Rect { x: FOOTER_PAD_X, y: FOOTER_Y + (FOOTER_BAR_H - FOOTER_MENU_SIZE) * 0.5, w: FOOTER_MENU_SIZE, h: FOOTER_MENU_SIZE };
pub const FOOTER_ACTIONS_RECT: Rect = Rect { x: LAUNCHER_W - FOOTER_PAD_X - FOOTER_ACTIONS_W, y: FOOTER_Y + (FOOTER_BAR_H - FOOTER_PILL_H) * 0.5, w: FOOTER_ACTIONS_W, h: FOOTER_PILL_H };
pub const FOOTER_PRIMARY_RECT: Rect = Rect { x: LAUNCHER_W - FOOTER_PAD_X - FOOTER_ACTIONS_W - FOOTER_PILL_GAP - 92.0, y: FOOTER_Y + (FOOTER_BAR_H - FOOTER_PILL_H) * 0.5, w: 92.0, h: FOOTER_PILL_H };

/// Internal label/chip rects for a footer pill. Label is left-aligned at the
/// shared padding; chip is right-aligned at the same padding, vertically
/// centered. This is the symmetry contract every footer surface uses.
pub fn footer_pill_parts(rect: Rect, chip: &str) -> (Rect, Rect) {
    let chip_w = footer_chip_w(chip);
    let chip_rect = Rect::new(rect.right() - FOOTER_PILL_PAD_X - chip_w,
        rect.y + (rect.h - FOOTER_CHIP_H) * 0.5, chip_w, FOOTER_CHIP_H);
    let label_rect = Rect::new(rect.x + FOOTER_PILL_PAD_X, rect.y,
        chip_rect.x - FOOTER_PILL_GAP - (rect.x + FOOTER_PILL_PAD_X), rect.h);
    (label_rect, chip_rect)
}

/// Translucent macOS capsule material for footer controls, calibrated
/// against Raycast's footer buttons: a dark translucent tint so the
/// capsule reads as glass over the 0.68 panel (never an opaque slab),
/// a whisper white wash, and a concentric inset rim for the specular
/// edge. The old straight specular hairline floated inside the
/// capsule with hard ends; an inset rim (rect -1px, radius -1)
/// follows the crown and stays concentric with the outer rim.
/// `emphasis` (primary action) is visibly stronger than the quiet
/// Actions capsule; geometry/typography/baseline are identical.
pub fn draw_footer_capsule(s: &mut Surface, rect: Rect, emphasis: bool) {
    let radius = rect.h * 0.5;
    // Dark translucent tint: capsule separates from panel glass by value,
    // wallpaper hue still bleeds through (alpha well under panel 0.68).
    s.quads.push(Quad::new(rect, radius,
        Color::hex(0x000000, if emphasis { 0.34 } else { 0.20 }), QuadKind::Solid));
    s.quads.push(Quad::new(rect, radius,
        Color::hex(0xffffff, if emphasis { 0.13 } else { 0.06 }), QuadKind::Solid));
    // Concentric specular rim: inset exactly 1px, radius shrinks
    // by the same 1px so the two rims never converge or cross.
    let inset = Rect::new(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, rect.h - 2.0);
    s.quads.push(Quad::rim(inset, (radius - 1.0).max(0.0), 1.0,
        Color::hex(0xffffff, if emphasis { 0.15 } else { 0.09 })));
    s.quads.push(Quad::rim(rect, radius, 1.0,
        Color::hex(0xffffff, if emphasis { 0.16 } else { 0.07 })));
}

/// Recessed chip material shared by footer key chips and row alias
/// pills: darker than its host capsule/row, hollow rim, capsule
/// radius. One material so alias pills and kbd chips cannot drift
/// into different-looking controls (alias was a flat white wash).
pub fn draw_recessed_chip(s: &mut Surface, rect: Rect) {
    let radius = rect.h * 0.5;
    s.quads.push(Quad::new(rect, radius,
        Color::hex(0x000000, 0.22), QuadKind::Solid));
    s.quads.push(Quad::rim(rect, radius, 1.0,
        Color::hex(0xffffff, 0.08)));
}

/// Draw one footer pill (label + key chip) on the capsule material.
/// The chip is a recessed translucent capsule: darker than the pill,
/// rim only, so the key reads inset like macOS/Raycast kbd chips.
/// Chip vertical inset is (28-20)/2 = 4 and chip radius 10 =
/// pill radius 14 - 4: concentric with the pill crown.
pub fn draw_footer_pill(s: &mut Surface, rect: Rect, label: &str, chip: &str, emphasis: bool) {
    let (label_rect, chip_rect) = footer_pill_parts(rect, chip);
    draw_footer_capsule(s, rect, emphasis);
    // Same baseline for label and chip text (12px label, 11px chip).
    s.texts.push(TextItem::new(label_rect.x, rect.y + 7.0, label_rect.w,
        label, 12.0, if emphasis { primary() } else { secondary().with_alpha(0.95) }).weight(500));
    draw_recessed_chip(s, chip_rect);
    s.texts.push(TextItem::new(chip_rect.x, rect.y + 7.5, chip_rect.w,
        chip, 11.0, secondary()).weight(500).center());
}

/// Compute `(menu_btn, primary_pill, actions_pill)` for a panel of height
/// `panel_h`. Widths derive from the same pill formula for both actions.
pub fn footer_rects(panel_h: f32, primary_label: &str) -> (Rect, Rect, Rect) {
    let fy = panel_h - FOOTER_BAR_H;
    let py = fy + (FOOTER_BAR_H - FOOTER_PILL_H) * 0.5;
    let menu_btn = Rect::new(FOOTER_PAD_X, fy + (FOOTER_BAR_H - FOOTER_MENU_SIZE) * 0.5, FOOTER_MENU_SIZE, FOOTER_MENU_SIZE);
    let aw = footer_pill_w("Actions", "Mod+K");
    let actions = Rect::new(LAUNCHER_W - FOOTER_PAD_X - aw, py, aw, FOOTER_PILL_H);
    let pw = if primary_label.is_empty() { 0.0 } else { footer_pill_w(primary_label, "↵") };
    let primary = Rect::new(actions.x - FOOTER_PILL_GAP - pw, py, pw, FOOTER_PILL_H);
    (menu_btn, primary, actions)
}

pub fn root_panel_height(lay: &RootLayout, has_extra_card: bool) -> f32 {
    let mut body_bottom = if lay.visible_rows > 0 {
        lay.sugg_start_y + lay.visible_rows as f32 * lay.row_pitch - 4.0
    } else if lay.fav_shown > 0 {
        lay.favs_start_y + lay.fav_shown as f32 * lay.row_pitch - 4.0
    } else {
        lay.sugg_header_y + 28.0
    };
    if has_extra_card {
        body_bottom = body_bottom.max(lay.sugg_start_y + 132.0);
    }
    (body_bottom + 14.0 + FOOTER_BAR_H).clamp(240.0, LAUNCHER_H)
}

pub fn root_layout(query_empty: bool, has_widgets: bool, fav_count: usize, row_count: usize) -> RootLayout {
    let row_h = 42.0;
    let row_pitch = 44.0;
    let widgets_y = 86.0;
    let show_widgets = query_empty && has_widgets;
    let widgets_h = if show_widgets { 76.0 } else { 0.0 };
    let mut y = if show_widgets { widgets_y + widgets_h + 14.0 } else { 86.0 };
    let favs_header_y = y;
    let mut fav_shown = 0usize;
    let mut favs_start_y = y;
    if query_empty && fav_count > 0 {
        y += 24.0;
        favs_start_y = y;
        for _ in 0..fav_count.min(3) {
            if y > LAUNCHER_H - 170.0 { break; }
            y += row_pitch;
            fav_shown += 1;
        }
        y += 6.0;
    }
    let sugg_header_y = y;
    y += 24.0;
    let sugg_start_y = y;
    let mut visible_rows = 0usize;
    let mut ry = y;
    for _ in 0..row_count {
        if ry + row_h > LAUNCHER_H - FOOTER_BAR_H - 10.0 { break; }
        ry += row_pitch;
        visible_rows += 1;
    }
    let mut lay = RootLayout {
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
    };
    let h = root_panel_height(&lay, false);
    lay.footer_y = h - FOOTER_BAR_H;
    lay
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
    let has_widgets = widgets.map(|w| w.any()).unwrap_or(false);
    let lay = root_layout(query_empty, has_widgets, favorites.len(), rows.len());
    let has_extra_card = rows.first().is_some_and(|r| r.action == "matcha-extra-row") && selected == lay.fav_shown;
    let panel_h = root_panel_height(&lay, has_extra_card);
    let panel = Rect::new(0.0, 0.0, LAUNCHER_W, panel_h);
    let mut s = Surface { logical_size: (LAUNCHER_W, panel_h), exclusive_zone: -1,
        input_regions: vec![panel], ..Default::default() };
    if !solid { s.blur_regions.push(panel); }
    s.quads.push(Quad::new(panel, 22.0, glass_color(solid), QuadKind::Glass));
    s.quads.push(Quad::rim(panel, 22.0, 1.0, Color::hex(0xffffff, matcha_theme::PANEL_RIM_ALPHA)));
    // Search header directly on glass, Raycast rhythm, Matcha mark left
    s.icons.push(IconItem::new(Rect::new(24.0, 21.0, 28.0, 28.0), owned_icon("launcher.svg")).headroom(2.0));
    match prompt {
        Some(HeaderPrompt::Edit(label_prompt, buffer)) => {
            let label = format!("{label_prompt}: {buffer}");
            s.texts.push(TextItem::new(64.0, 24.0, 580.0, &label, 17.5, primary()).weight(500));
            let cx = (64.0 + label.chars().count() as f32 * 9.4 + 4.0).min(650.0);
            s.quads.push(Quad::new(Rect::new(cx, 23.0, 2.0, 24.0), 1.0, accent(), QuadKind::Solid));
            s.texts.push(TextItem::new(LAUNCHER_W - 224.0, 27.0, 200.0,
                                       "Enter saves · Esc cancels", 12.0, secondary()).right());
        }
        Some(HeaderPrompt::Confirm(msg)) => {
            s.texts.push(TextItem::new(64.0, 24.0, 580.0, msg, 17.5, primary()).weight(500));
            s.texts.push(TextItem::new(LAUNCHER_W - 224.0, 27.0, 200.0,
                                       "Enter confirms · Esc cancels", 12.0, secondary()).right());
        }
        None if query.is_empty() => {
            s.quads.push(Quad::new(Rect::new(64.0, 23.0, 2.0, 24.0), 1.0, accent(), QuadKind::Solid));
            s.texts.push(TextItem::new(72.0, 23.0, 700.0, "Search for apps or commands...", 19.0, secondary().with_alpha(0.84)));
        }
        None => {
            s.texts.push(TextItem::new(64.0, 23.0, 760.0, query, 19.0, primary()).weight(500));
        }
    }
    s.quads.push(Quad::new(Rect::new(0.0, 70.0, LAUNCHER_W, 1.0), 0.0, edge_color().with_alpha(matcha_theme::PANEL_HAIRLINE_ALPHA), QuadKind::Hairline));
    // Widget cards only on root screen, only for present real sources (or proof fixtures).
    if lay.has_widgets {
        if let Some(ws) = widgets {
            let n = ws.card_count();
            let (ch, gap) = (lay.widgets_h, 12.0f32);
            // Cards stretch to fill the row (no dead space on the
            // right with 2-3 live sources); a single card caps at
            // 430 and the group centers.
            let cw = ((LAUNCHER_W - 24.0 - gap * (n.saturating_sub(1)) as f32) / n.max(1) as f32)
                .min(430.0);
            let group_w = cw * n as f32 + gap * (n.saturating_sub(1)) as f32;
            let group_x = (LAUNCHER_W - group_w) * 0.5;
            let y = lay.widgets_y;
            let mut slot = 0usize;
            let mut next_x = |s: &mut Surface| {
                let x = group_x + slot as f32 * (cw + gap);
                slot += 1;
                // Clipboard grammar: no background slab, rim only on glass.
                s.quads.push(Quad::rim(Rect::new(x, y, cw, ch), 16.0, 1.0,
                                       Color::hex(0xffffff, matcha_theme::PANEL_CARD_BORDER_ALPHA)));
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
                                               if cal.empty_label.is_empty() { "No calendar source" } else { &cal.empty_label },
                                               12.5, secondary().with_alpha(0.85)));
                } else {
                    for (r, (title, when)) in cal.events.iter().take(2).enumerate() {
                        let ry = y + 32.0 + r as f32 * 21.0;
                        let mark = "widget-cal-ring.svg";
                        s.icons.push(IconItem::new(Rect::new(x + 14.0, ry + 1.0, 14.0, 14.0),
                                                   owned_icon(mark)).headroom(2.0));
                        s.texts.push(TextItem::new(x + 34.0, ry, (cw - 134.0).max(36.0),
                                                   title, 13.0, primary()).weight(500));
                        s.texts.push(TextItem::new(x + cw - 92.0, ry + 1.0, 78.0,
                                                   when, 12.0, secondary()).right());
                    }
                }
            }
            if let Some(wx) = &ws.weather {
                let x = next_x(&mut s);
                s.texts.push(TextItem::new(x + 14.0, y + 10.0, 90.0, &wx.temp, 26.0, primary()).weight(600));
                s.texts.push(TextItem::new(x + 14.0, y + 44.0, (cw - 132.0).max(40.0), &wx.city, 13.0, primary()).weight(500));
                if matches!(wx.condition.as_str(), "Clear" | "Mostly clear") {
                    s.icons.push(IconItem::new(Rect::new(x + cw - 32.0, y + 10.0, 18.0, 18.0),
                                               owned_icon("widget-moon.svg")).headroom(2.0));
                }
                s.texts.push(TextItem::new(x + cw - 86.0, y + 32.0, 68.0, &wx.condition, 13.0, primary()).weight(500).right());
                s.texts.push(TextItem::new(x + cw - 98.0, y + 50.0, 80.0, &wx.high_low, 12.0, secondary()).right());
                if !wx.stale_label.is_empty() {
                    s.texts.push(TextItem::new(x + 14.0, y + 60.0, (cw - 118.0).max(60.0), &wx.stale_label,
                                               10.5, secondary().with_alpha(0.8)));
                }
            }
            if let Some(media) = &ws.media {
                let x = next_x(&mut s);
                if media.playing || media.paused {
                    if media.paused {
                        s.texts.push(TextItem::new(x + 14.0, y + 12.0, 90.0, "Paused",
                                                   12.0, secondary()).weight(600));
                    } else {
                        s.icons.push(IconItem::new(Rect::new(x + 14.0, y + 12.0, 20.0, 20.0),
                                                   owned_icon("widget-play.svg")).headroom(2.0));
                    }
                    s.texts.push(TextItem::new(x + 14.0, y + 36.0, (cw - 96.0).max(60.0), &media.artist, 12.0, secondary()).weight(500));
                    s.texts.push(TextItem::new(x + 14.0, y + 52.0, (cw - 96.0).max(60.0), &media.title, 13.0, primary()).weight(500));
                    s.icons.push(IconItem::new(Rect::new(x + cw - 68.0, y + 12.0, 56.0, 56.0),
                                               owned_icon("widget-media.svg")).headroom(2.0));
                } else {
                    // Honest empty state: no MPRIS player, no fake track.
                    s.texts.push(TextItem::new(x + 14.0, y + 14.0, cw - 28.0, "Not Playing",
                                               15.0, primary()).weight(600));
                    s.texts.push(TextItem::new(x + 14.0, y + 40.0, cw - 28.0,
                                               "No media player", 12.5, secondary()));
                }
            }
        }
    }
    let mut y = lay.favs_header_y;
    let row_h = lay.row_h;
    let mut idx = 0usize;
    if lay.fav_shown > 0 {
        s.texts.push(TextItem::new(24.0, y, 200.0, "Favorites", 11.5, secondary().with_alpha(0.86)).weight(600));
        y = lay.favs_start_y;
        for (name, icon) in favorites.iter().take(lay.fav_shown) {
            let r = Rect::new(12.0, y, LAUNCHER_W - 24.0, row_h);
            if idx == selected {
                s.quads.push(Quad::new(r, 10.0, Color::hex(0xffffff, matcha_theme::PANEL_SELECTION_ALPHA), QuadKind::Selection));
            }
            s.icons.push(IconItem::new(Rect::new(24.0, y + 6.0, 30.0, 30.0), icon.clone()).headroom(2.0));
            s.texts.push(TextItem::new(66.0, y + 12.0, 300.0, name, 14.0, primary()).weight(500));
            s.texts.push(TextItem::new(LAUNCHER_W - 180.0, y + 13.0, 156.0, "Application", 12.0, secondary().with_alpha(0.80)).right());
            y += lay.row_pitch; idx += 1;
        }
    }
    s.texts.push(TextItem::new(24.0, lay.sugg_header_y, 300.0,
                               if query_empty { "Suggestions" } else { "Results" },
                               11.5, secondary().with_alpha(0.86)).weight(600));
    y = lay.sugg_start_y;
    for row in rows.iter().take(lay.visible_rows) {
        let rw = if row.action == "matcha-extra-row" { 520.0 } else { LAUNCHER_W - 24.0 };
        let r = Rect::new(12.0, y, rw, row_h);
        if idx == selected {
            s.quads.push(Quad::new(r, 10.0, Color::hex(0xffffff, matcha_theme::PANEL_SELECTION_ALPHA), QuadKind::Selection));
        }
        s.icons.push(IconItem::new(Rect::new(24.0, y + 6.0, 30.0, 30.0), row.icon.clone()).headroom(2.0));
        let kind_reserve = if row.action == "matcha-extra-row" { 16.0 } else { 132.0 };
        let content_right = rw - kind_reserve;
        let title_w = row.title.chars().count() as f32 * 7.8 + 14.0;
        let alias_w = row.alias.as_ref()
            .map(|a| (a.chars().count() as f32 * 7.0 + 18.0).max(40.0))
            .unwrap_or(0.0);
        let alias_x = content_right - alias_w;
        let text_right = if alias_w > 0.0 { alias_x - 18.0 } else { content_right };
        s.texts.push(TextItem::new(68.0, y + 12.0, (text_right - 68.0).max(60.0),
                                   &row.title, 14.0, primary()).weight(500).highlight(if query_empty { "" } else { query }));
        let tx = 68.0 + title_w;
        if !row.subtitle.is_empty() && tx < text_right - 24.0 {
            let max_sub = ((text_right - tx) / 6.9).max(0.0) as usize;
            let sub = if row.subtitle.chars().count() > max_sub && max_sub > 1 {
                row.subtitle.chars().take(max_sub - 1).collect::<String>() + "…"
            } else { row.subtitle.clone() };
            s.texts.push(TextItem::new(tx, y + 13.0, (text_right - tx).max(20.0),
                                       &sub, 12.5, secondary()));
        }
        if let Some(alias) = &row.alias {
            if alias_x >= tx + 18.0 || row.subtitle.is_empty() {
                draw_recessed_chip(&mut s, Rect::new(alias_x, y + 10.0, alias_w, 21.0));
                s.texts.push(TextItem::new(alias_x, y + 13.5, alias_w, alias, 11.0,
                                           primary().with_alpha(0.84)).weight(500).center());
            }
        }
        if row.action != "matcha-extra-row" {
            s.texts.push(TextItem::new(LAUNCHER_W - 140.0, y + 13.0, 116.0, &row.kind,
                                       12.0, secondary().with_alpha(0.80)).right());
        }
        y += lay.row_pitch; idx += 1;
    }
    // Detail card only when the claimed row is the first result row;
    // a low-ranked translate miss must not float a card over row 0.
    if let Some(row) = rows.first().filter(|_| selected == lay.fav_shown) {
        if row.action == "matcha-extra-row" {
            let card = Rect::new(556.0, lay.sugg_start_y, 300.0, 128.0);
            s.quads.push(Quad::rim(card, 16.0, 1.0,
                                   Color::hex(0xffffff, matcha_theme::PANEL_CARD_BORDER_ALPHA)));
            let half = card.w / 2.0;
            s.quads.push(Quad::new(Rect::new(card.x + half, card.y + 16.0, 1.0, card.h - 32.0), 0.0,
                                   edge_color().with_alpha(matcha_theme::PANEL_HAIRLINE_ALPHA), QuadKind::Hairline));
            let expr_size = if row.subtitle.chars().count() > 12 { 17.0 } else { 22.0 };
            let ans_size = if row.title.chars().count() > 10 { 22.0 } else { 30.0 };
            s.texts.push(TextItem::new(card.x + 12.0, card.y + 52.0 + (30.0 - expr_size), half - 24.0,
                                       &row.subtitle, expr_size, primary()).weight(500).center());
            s.texts.push(TextItem::new(card.x + half + 12.0, card.y + 52.0 + (30.0 - ans_size), half - 24.0,
                                       &row.title, ans_size, primary()).weight(600).center());
            s.texts.push(TextItem::new(card.x + half - 10.0, card.y + 62.0, 20.0, "\u{2192}", 15.0,
                                       secondary().with_alpha(0.84)).center());
            let (left_label, right_label) = match row.kind.as_str() {
                "Translate" => ("Phrase", "Translation"),
                "Unit" => ("Convert", "Result"),
                "Date" => ("Until", "Days"),
                _ => ("Expression", "Result"),
            };
            for (lx, label) in [(card.x, left_label), (card.x + half, right_label)] {
                let pill = Rect::new(lx + half / 2.0 - 44.0, card.y + 96.0, 88.0, 22.0);
                s.quads.push(Quad::new(pill, 11.0,
                                       Color::hex(0xffffff, 0.07), QuadKind::Solid));
                s.texts.push(TextItem::new(pill.x, pill.y + 4.5, pill.w, label, 11.0, secondary().with_alpha(0.85)).weight(500).center());
            }
        }
    }
    // Slim Raycast footer: compact menu icon left (no name), optional status toast,
    // snugly sized Primary + compact Actions Mod+K pills right.
    let fy = panel_h - FOOTER_BAR_H;
    let (menu_rect, primary_rect, actions_rect) = footer_rects(panel_h, footer_action);
    s.quads.push(Quad::new(Rect::new(0.0, fy, LAUNCHER_W, 1.0), 0.0, edge_color().with_alpha(matcha_theme::PANEL_HAIRLINE_ALPHA), QuadKind::Hairline));
    draw_footer_capsule(&mut s, menu_rect, false);
    s.icons.push(IconItem::new(Rect::new(menu_rect.x + 7.0, menu_rect.y + 7.0, 14.0, 14.0),
                               owned_icon("cc-overview.svg")).tinted(primary().with_alpha(0.90)).headroom(2.0));
    s.input_regions.push(menu_rect);
    if let Some(msg) = status.filter(|m| !m.is_empty()) {
        let right_edge = if !footer_action.is_empty() { primary_rect.x } else { actions_rect.x };
        let max_w = right_edge - menu_rect.right() - 20.0;
        let tw = (msg.chars().count() as f32 * 6.8 + 20.0).clamp(100.0, max_w.max(100.0));
        let pill = Rect::new(menu_rect.right() + 10.0, menu_rect.y, tw, FOOTER_PILL_H);
        draw_footer_capsule(&mut s, pill, false);
        s.texts.push(TextItem::new(pill.x + 10.0, pill.y + 7.0, pill.w - 20.0,
                                   msg, 11.5, primary().with_alpha(0.92)).weight(500));
    }
    if !footer_action.is_empty() {
        draw_footer_pill(&mut s, primary_rect, footer_action, "↵", true);
    }
    if modk_label.is_some() {
        draw_footer_pill(&mut s, actions_rect, "Actions", "Mod+K", false);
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
    if !solid { s.blur_regions.push(panel); }
    s.quads.push(Quad::new(panel, 26.0, glass_color(solid), QuadKind::Glass));
    s.quads.push(Quad::rim(panel, 26.0, 1.0, Color::hex(0xffffff, matcha_theme::PANEL_RIM_ALPHA)));
    s.texts.push(TextItem::new(24.0, 24.0, 30.0, "\u{2190}", 18.0, secondary()).center());
    s.texts.push(TextItem::new(68.0, 27.0, 500.0, query, 20.0, primary()).weight(500));
    s.quads.push(Quad::new(Rect::new(0.0, 76.0, LAUNCHER_W, 1.0), 0.0, edge_color().with_alpha(matcha_theme::PANEL_HAIRLINE_ALPHA), QuadKind::Hairline));
    let list_w = 372.0;
    s.quads.push(Quad::new(Rect::new(list_w, 76.0, 1.0, LAUNCHER_H - 128.0), 0.0, edge_color().with_alpha(matcha_theme::PANEL_HAIRLINE_ALPHA), QuadKind::Hairline));
    s.texts.push(TextItem::new(24.0, 92.0, 200.0, "Files", 12.0, secondary()).weight(600));
    let mut y = 118.0;
    for (i, (name, icon)) in files.iter().enumerate() {
        if i == selected {
            s.quads.push(Quad::new(Rect::new(12.0, y, 336.0, 44.0), 12.0,
                                   Color::hex(0xffffff, matcha_theme::PANEL_SELECTION_ALPHA), QuadKind::Selection));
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
            s.quads.push(Quad::new(Rect::new(384.0, my + 24.0, 472.0, 1.0), 0.0, edge_color().with_alpha(matcha_theme::PANEL_SUBTLE_HAIRLINE_ALPHA), QuadKind::Hairline));
            my += 36.0;
        }
    }
    let fy = LAUNCHER_H - FOOTER_BAR_H;
    s.quads.push(Quad::new(Rect::new(0.0, fy, LAUNCHER_W, 1.0), 0.0, edge_color().with_alpha(matcha_theme::PANEL_HAIRLINE_ALPHA), QuadKind::Hairline));
    let (menu_rect, primary_rect, actions_rect) = footer_rects(LAUNCHER_H, "Open");
    draw_footer_capsule(&mut s, menu_rect, false);
    s.icons.push(IconItem::new(Rect::new(menu_rect.x + 7.0, menu_rect.y + 7.0, 14.0, 14.0), owned_icon("cc-overview.svg")).tinted(primary().with_alpha(0.90)).headroom(2.0));
    draw_footer_pill(&mut s, primary_rect, "Open", "↵", true);
    draw_footer_pill(&mut s, actions_rect, "Actions", "Mod+K", false);
    s
}

/// Clipboard panel (Mod+V): entries left, preview right, Raycast shape.
/// Frosted 0.76 (calibrated), Mod+K per-page actions label in footer.
pub fn clipboard(entries: &[(String, bool)], selected: usize, solid: bool) -> Surface {
    let panel = Rect::new(0.0, 0.0, LAUNCHER_W, LAUNCHER_H);
    let mut s = Surface {
        logical_size: (LAUNCHER_W, LAUNCHER_H),
        exclusive_zone: -1,
        input_regions: vec![panel],
        ..Default::default()
    };
    if !solid { s.blur_regions.push(panel); }
    s.quads.push(Quad::new(panel, DARK.radius_launcher, glass_color(solid), QuadKind::Glass));
    s.quads.push(Quad::rim(panel, DARK.radius_launcher, 1.0, Color::hex(0xffffff, matcha_theme::PANEL_RIM_ALPHA)));
    s.texts.push(TextItem::new(24.0, 22.0, 300.0, "Clipboard", 17.0, primary()).weight(600));
    // Type filter chip (Raycast: All Types / Text / Images / Files / Links)
    let chip = Rect::new(LAUNCHER_W - 152.0, 20.0, 128.0, 32.0);
    s.quads.push(Quad::new(chip, 8.0, Color::hex(0xffffff, 0.07), QuadKind::Solid));
    s.texts.push(TextItem::new(chip.x, chip.y + 7.0, chip.w, "All Types  \u{2304}", 12.5, primary()).weight(500).center());
    let list_w = 416.0;
    s.quads.push(Quad::new(Rect::new(452.0, 72.0, 1.0, LAUNCHER_H - 136.0), 0.0,
                           edge_color().with_alpha(matcha_theme::PANEL_HAIRLINE_ALPHA), QuadKind::Hairline));
    let mut y = 84.0;
    if entries.is_empty() {
        s.texts.push(TextItem::new(24.0, y + 8.0, 380.0, "No copies yet", 14.0, secondary()));
        s.texts.push(TextItem::new(24.0, y + 32.0, 380.0, "Copy something and it lands here", 12.5, secondary()));
    }
    for (i, (text, pinned)) in entries.iter().enumerate() {
        if y + 56.0 > LAUNCHER_H - 64.0 { break; }
        if i == selected {
            s.quads.push(Quad::new(Rect::new(12.0, y, list_w, 56.0), 12.0,
                                   Color::hex(0xffffff, matcha_theme::PANEL_SELECTION_ALPHA), QuadKind::Selection));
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
    let fy = LAUNCHER_H - FOOTER_BAR_H;
    s.quads.push(Quad::new(Rect::new(0.0, fy, LAUNCHER_W, 1.0), 0.0,
                           edge_color().with_alpha(matcha_theme::PANEL_HAIRLINE_ALPHA), QuadKind::Hairline));
    let (menu_rect, primary_rect, actions_rect) = footer_rects(LAUNCHER_H, "Paste");
    draw_footer_capsule(&mut s, menu_rect, false);
    s.icons.push(IconItem::new(Rect::new(menu_rect.x + 7.0, menu_rect.y + 7.0, 14.0, 14.0), owned_icon("cc-overview.svg")).tinted(primary().with_alpha(0.90)).headroom(2.0));
    draw_footer_pill(&mut s, primary_rect, "Paste", "↵", true);
    draw_footer_pill(&mut s, actions_rect, "Actions", "Mod+K", false);
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn footer_pills_share_engineered_geometry() {
        let (menu, primary, actions) = footer_rects(LAUNCHER_H, "Open");
        assert_eq!(menu.h, primary.h); assert_eq!(primary.h, actions.h);
        assert_eq!(menu.y, primary.y); assert_eq!(primary.y, actions.y);
        assert_eq!(actions.right(), LAUNCHER_W - FOOTER_PAD_X);
        assert_eq!(actions.x - primary.right(), FOOTER_PILL_GAP);
        for (rect, chip) in [(primary, "↵"), (actions, "Mod+K")] {
            let (label, chip_rect) = footer_pill_parts(rect, chip);
            assert_eq!(label.x - rect.x, FOOTER_PILL_PAD_X);
            assert_eq!(rect.right() - chip_rect.right(), FOOTER_PILL_PAD_X);
            assert_eq!(chip_rect.x - label.right(), FOOTER_PILL_GAP);
            assert_eq!(chip_rect.h, FOOTER_CHIP_H);
            assert_eq!(chip_rect.y - rect.y, (FOOTER_PILL_H - FOOTER_CHIP_H) * 0.5);
        }
        // Long primary labels grow by same formula, never squeeze chip.
        let (_, long, _) = footer_rects(LAUNCHER_H, "Open Link");
        assert!(long.w > primary.w);
    }
    #[test]
    fn footer_pills_are_translucent_capsules() {
        // macOS/Raycast footer: capsule radius = h/2, every material
        // layer translucent (panel glass 0.68 shows through), chip
        // recessed capsule, specular top hairline present.
        assert_eq!(FOOTER_PILL_RADIUS, FOOTER_PILL_H * 0.5);
        assert_eq!(FOOTER_CHIP_RADIUS, FOOTER_CHIP_H * 0.5);
        assert_eq!(BAR_PILL_RADIUS, BAR_PILL_H * 0.5);
        let mut s = Surface::default();
        let rect = Rect::new(0.0, 0.0, 120.0, FOOTER_PILL_H);
        draw_footer_pill(&mut s, rect, "Open", "\u{21b5}", true);
        assert!(s.quads.iter().all(|q| q.color.3 < 0.68),
                "footer material must stay translucent: {:?}", s.quads.iter().map(|q| q.color.3).collect::<Vec<_>>());
        assert!(s.quads.iter().any(|q| q.rect == rect && q.radius == FOOTER_PILL_RADIUS));
        // Specular edge is a concentric inset rim, never a straight
        // hairline floating inside the capsule.
        assert!(!s.quads.iter().any(|q| q.kind == QuadKind::Hairline),
                "no straight specular hairline");
        let inset = Rect::new(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, rect.h - 2.0);
        assert!(s.quads.iter().any(|q| q.kind == QuadKind::Rim && q.rect == inset
                && q.radius == FOOTER_PILL_RADIUS - 1.0),
                "concentric inset specular rim");
        // Primary capsule is visibly stronger than the quiet one.
        let mut quiet = Surface::default();
        draw_footer_pill(&mut quiet, rect, "Actions", "Mod+K", false);
        let wash = |surf: &Surface| surf.quads.iter()
            .filter(|q| q.rect == rect && q.color.0 > 0.9)
            .map(|q| q.color.3).fold(0.0f32, f32::max);
        assert!(wash(&s) > wash(&quiet), "primary emphasis {} vs quiet {}",
                wash(&s), wash(&quiet));
        let (_, chip) = footer_pill_parts(rect, "\u{21b5}");
        assert!(s.quads.iter().any(|q| q.rect == chip && q.radius == FOOTER_CHIP_RADIUS));
    }
    #[test]
    fn default_bar_tinted_glass_real_text_and_tray() {
        let s = menu_bar(1920.0, false, false);
        let g = s.quads.iter().find(|q| q.kind == QuadKind::Glass).unwrap();
        // Raycast calibration (polish round iter 2): 0.38 neutral near-black scrim.
        assert!((g.color.3 - BAR_GLASS_SCRIM_ALPHA).abs() < 1e-6, "default scrim alpha");
        assert!((g.color.3 - 0.38).abs() < 1e-6, "default scrim alpha 0.38");
        assert_eq!(s.blur_regions.len(), 1);
        assert_eq!(s.exclusive_zone, 32);
        let input_area: f32 = s.input_regions.iter().map(|r| r.w * r.h).sum();
        assert!(input_area < 1920.0 * BAR_H * 0.6, "input {input_area}");
        // Updated for Phase 2 typography lock: 13px Geist, app 600, menus/clock 500, one baseline.
        assert!(s.texts.iter().any(|t| t.text == "Files" && t.weight == 600));
        assert!(s.texts.iter().all(|t| t.size == BAR_TEXT_SIZE && t.y == BAR_TEXT_Y), "one size, one baseline");
        assert!(s.texts.iter().filter(|t| t.text != "Files").all(|t| t.weight == 500));
        assert!(s.texts.iter().any(|t| t.text.contains("PM") && !t.mono), "Geist clock");
        // Bare Diamond mark first (16px glyph at the 16px pad),
        // then 5 owned status glyphs + owned control center.
        assert_eq!(s.icons.len(), 7, "mark + 5 status glyphs + control center");
        assert!(s.icons[0].path.ends_with("session-mark.svg"));
        assert_eq!(s.icons[0].rect, Rect::new(16.0, 8.0, 16.0, 16.0));
        assert!(s.icons[1..6].iter().all(|i| i.tint.is_some()), "status glyphs tinted primary");
        assert!(s.icons[1..6].iter().all(|i| i.path.to_string_lossy().contains("status-")),
                "owned status masters, never Breeze symbolic fixtures");
        assert!(s.icons[6].tint.is_none(), "owned CC icon untouched");
        assert!(s.icons[6].path.ends_with("control-center.svg"));
    }
    #[test]
    fn tinted_bar_glass_is_052() {
        let s = menu_bar(1920.0, true, false);
        let g = s.quads.iter().find(|q| q.kind == QuadKind::Glass).unwrap();
        assert!((g.color.3 - 0.52).abs() < 1e-6);
        assert_eq!(s.blur_regions.len(), 1);
        assert!(menu_bar(1920.0, true, true).blur_regions.is_empty(), "solid needs no blur");
        assert!((menu_bar(1920.0, true, true).quads.iter().find(|q| q.kind == QuadKind::Glass).unwrap().color.3 - 0.96).abs() < 1e-6);
    }

    fn mk_tray(n: usize) -> Vec<BarTrayItem> {
        (0..n).map(|i| BarTrayItem {
            key: format!("tray-{i}"),
            icon: if i % 3 == 0 {
                BarIcon::Pixmap { cache_key: PathBuf::from(format!("tray-pixmap://item-{i}/1.png")), revision: 1 }
            } else {
                BarIcon::Themed {
                    path: breeze_icon("status/22/audio-volume-high-symbolic.svg"),
                    symbolic: i % 2 == 1,
                }
            },
            overlay: None,
            attention: i == 1,
            passive: i == 2,
        }).collect()
    }

    #[test]
    fn bar_layout_hitboxes_ordered_non_overlapping_and_symmetric() {
        let content = BarContent {
            app: "Files".into(),
            menus: vec!["Window".into()],
            clock: "Thu Dec 24  10:12 PM".into(),
            tray: mk_tray(4),
            status: proof_bar_status_fixtures(),
            label_widths: Some(vec![34.0, 50.0, 140.0]),
        };
        let state = BarState {
            hover: Some(BarHit::Menu(0)),
            open: Some(BarHit::Tray("tray-1".into())),
        };
        let (s, hits) = menu_bar_layout(1920.0, BarGlass::Scrim, &content, &state);
        assert_eq!(s.exclusive_zone, 32);
        assert_eq!(s.input_regions.len(), hits.len());
        // Strict left-to-right non-overlapping hitboxes.
        for w in hits.windows(2) {
            assert!(w[0].0.right() <= w[1].0.x + 1e-4, "overlap {:?} vs {:?}", w[0], w[1]);
        }
        // Symmetric 16px outer padding around text labels.
        let app_t = s.texts.iter().find(|t| t.text == "Files").unwrap();
        let clock_t = s.texts.iter().find(|t| t.text.contains("PM")).unwrap();
        assert_eq!(app_t.x, BAR_PAD_X + 34.0); // after Diamond mark
        assert!((clock_t.x + clock_t.w - (1920.0 - BAR_PAD_X)).abs() < 1e-4);
        // Hover pill 0.10, open pill 0.16, radius 6.
        let pills: Vec<_> = s.quads.iter().filter(|q| q.kind == QuadKind::Selection).collect();
        assert_eq!(pills.len(), 2);
        assert!(pills.iter().any(|q| (q.color.3 - BAR_HOVER_ALPHA).abs() < 1e-6 && q.radius == BAR_PILL_RADIUS));
        assert!(pills.iter().any(|q| (q.color.3 - BAR_OPEN_ALPHA).abs() < 1e-6 && q.radius == BAR_PILL_RADIUS));
        // Attention dot is hidden while that item's own menu is open so it
        // never straddles the open pill bottom edge (y=28), and shown when closed.
        assert!(!s.quads.iter().any(|q| q.kind == QuadKind::Dot));
        assert!(s.icons.iter().any(|i| (i.opacity - BAR_PASSIVE_OPACITY).abs() < 1e-6));
        // Symbolic themed icon tinted; pixmap and full-color themed untouched.
        assert!(s.icons.iter().any(|i| i.path.to_string_lossy().contains("tray-pixmap://") && i.tint.is_none()));
        assert!(s.icons.iter().any(|i| i.tint.is_some()));
        // Top specular hairline + bottom hairline + tray/status cluster divider.
        assert_eq!(s.quads.iter().filter(|q| q.kind == QuadKind::Hairline).count(), 3);
        let bar_glass = s.quads.iter().find(|q| q.kind == QuadKind::Glass).unwrap();
        assert_eq!(bar_glass.color, Color::from_rgba(DARK.glass_panel).with_alpha(BarGlass::Scrim.alpha()));

        // When tray-1's menu is closed, its attention dot renders at y = BAR_ATTENTION_Y.
        let closed_state = BarState {
            hover: None,
            open: Some(BarHit::Tray("tray-0".into())),
        };
        let (s_closed, _) = menu_bar_layout(1920.0, BarGlass::Scrim, &content, &closed_state);
        assert!(s_closed.quads.iter().any(|q| q.kind == QuadKind::Dot && (q.rect.y - BAR_ATTENTION_Y).abs() < 1e-4));
    }

    #[test]
    fn bar_layout_empty_tray_has_only_control_center_and_clock() {
        let content = BarContent {
            app: "Ghostty".into(),
            menus: vec!["Window".into()],
            clock: "10:12 PM".into(),
            tray: vec![],
            status: vec![],
            label_widths: None,
        };
        let (s, hits) = menu_bar_layout(1280.0, BarGlass::Tinted, &content, &BarState::default());
        assert_eq!(s.icons.len(), 2, "Diamond mark + control center when tray empty");
        assert!(s.icons[0].path.ends_with("session-mark.svg"), "bare Diamond mark first");
        assert!(s.icons[1].path.ends_with("control-center.svg"));
        assert!(hits.iter().any(|(_, h)| *h == BarHit::Session));
        assert!(!hits.iter().any(|(_, h)| matches!(h, BarHit::Tray(_) | BarHit::TrayOverflow)));
        assert!(hits.iter().any(|(_, h)| *h == BarHit::ControlCenter));
        assert!(hits.iter().any(|(_, h)| *h == BarHit::Clock));
        assert!(s.quads.iter().all(|q| q.kind != QuadKind::Selection), "no pill at rest");
    }

    #[test]
    fn bar_layout_widths_and_tray_counts_overflow() {
        for width in [1280.0f32, 2560.0] {
            for count in [0usize, 1, 8, 20] {
                let content = BarContent {
                    app: "Files".into(),
                    menus: vec!["Window".into()],
                    clock: "Thu Dec 24  10:12 PM".into(),
                    tray: mk_tray(count),
                    status: vec![],
                    label_widths: None,
                };
                let (s, hits) = menu_bar_layout(width, BarGlass::Scrim, &content, &BarState::default());
                for w in hits.windows(2) {
                    assert!(w[0].0.right() <= w[1].0.x + 1e-4, "width={width} count={count}: overlap {:?} {:?}", w[0], w[1]);
                }
                let has_ov = hits.iter().any(|(_, h)| *h == BarHit::TrayOverflow);
                let shown = hits.iter().filter(|(_, h)| matches!(h, BarHit::Tray(_))).count();
                if count <= BAR_MAX_TRAY_SLOTS {
                    assert!(!has_ov, "width={width} count={count} should not overflow");
                    assert_eq!(shown, count);
                } else {
                    assert!(has_ov, "width={width} count={count} must overflow");
                    assert_eq!(shown, BAR_MAX_TRAY_SLOTS - 1);
                }
                assert!(s.icons[1..].iter().all(|i| i.rect.y == 8.0 && i.rect.w == BAR_TRAY_ICON_SIZE));
            }
        }
        // Narrow width triggers overflow even with < BAR_MAX_TRAY_SLOTS items.
        let narrow = BarContent {
            app: "Files".into(),
            menus: vec!["Window".into()],
            clock: "10:12 PM".into(),
            tray: mk_tray(6),
            status: vec![],
            label_widths: None,
        };
        let (_, hits) = menu_bar_layout(340.0, BarGlass::Scrim, &narrow, &BarState::default());
        for w in hits.windows(2) {
            assert!(w[0].0.right() <= w[1].0.x + 1e-4, "narrow overlap {:?} {:?}", w[0], w[1]);
        }
        assert!(hits.iter().any(|(_, h)| *h == BarHit::TrayOverflow));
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
        assert_eq!(first.texts.len(), deep.texts.len() + 2, "Mod+K Actions label+chip first screen only");
        assert!(first.texts.iter().any(|t| t.text.contains("Mod+K")));
        assert!(!first.texts.iter().any(|t| t.text.contains("Ctrl")), "never Ctrl+K");
        let g = &first.quads[0];
        assert_eq!(g.kind, QuadKind::Glass);
        // Brayan 2026-12-24: 0.88 too opaque vs Raycast; calibrated to GLASS_OPACITY (0.76).
        assert!((g.color.3 - matcha_theme::GLASS_OPACITY).abs() < 1e-6);
        assert_eq!(g.radius, 22.0); // refined Raycast launcher radius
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
    #[test]
    fn status_cluster_order_and_battery_buckets() {
        assert_eq!(StatusGlyph::Battery(0).icon_name(), "status-battery-0.svg");
        assert_eq!(StatusGlyph::Battery(82).icon_name(), "status-battery-75.svg");
        assert_eq!(StatusGlyph::Battery(100).icon_name(), "status-battery-100.svg");
        // Charging keeps the real charge bucket at every level.
        assert_eq!(StatusGlyph::BatteryCharging(10).icon_name(),
                   "status-battery-charging-0.svg");
        assert_eq!(StatusGlyph::BatteryCharging(50).icon_name(),
                   "status-battery-charging-50.svg");
        assert_eq!(StatusGlyph::BatteryCharging(100).icon_name(),
                   "status-battery-charging-100.svg");
        for pct in [0u8, 25, 50, 75, 100] {
            assert!(StatusGlyph::BatteryCharging(pct).icon_path().exists());
            assert!(StatusGlyph::Battery(pct).icon_path().exists());
        }
        let content = BarContent {
            app: "Files".into(), menus: vec!["Window".into()],
            clock: "Thu Dec 24  10:12 PM".into(),
            tray: mk_tray(2), status: proof_bar_status_fixtures(),
            label_widths: None,
        };
        let (s, hits) = menu_bar_layout(1920.0, BarGlass::Scrim, &content, &BarState::default());
        for w in hits.windows(2) {
            assert!(w[0].0.right() <= w[1].0.x + 1e-4, "overlap {:?} {:?}", w[0], w[1]);
        }
        let kinds: Vec<String> = hits.iter().map(|(_, h)| format!("{h:?}")).collect();
        let pos = |needle: &str| kinds.iter().position(|k| k.contains(needle)).unwrap();
        assert!(pos("Tray(") < pos("Status"), "tray left of status: {kinds:?}");
        assert!(pos("Status") < pos("ControlCenter"), "status left of CC");
        assert!(pos("ControlCenter") < pos("Clock"), "CC left of clock");
        // Every status master exists on disk (no missing-icon fallback).
        for item in proof_bar_status_fixtures() {
            assert!(item.glyph.icon_path().exists(), "{}", item.glyph.icon_name());
        }
        assert_eq!(s.icons.len(), 1 + 2 + 5 + 1); // Diamond mark + tray + status + CC
    }
}
