//! Panel scene builders: control center, notifications, settings,
//! wallpaper, lock, app grid, overview, Mod+K menu.
//!
//! Each builder consumes the merged desktop-surfaces models
//! (surfaces-core / settings-ui / launcher-extras) and emits a
//! renderer `Surface` at the panel's logical size. main.rs offsets
//! it inside the fullscreen catcher surface; blur region is the
//! panel rect only, never the catcher. Calibrated glass 0.68, Geist/Maple by
//! token, Matcha-owned icons only for shell surfaces.

use matcha_launcher_extras::grid::AppGrid;
use matcha_launcher_extras::modk::Action;
use matcha_launcher_extras::rows::{extra_row, Row, Today};
use matcha_render::scene::{owned_icon, HeaderPrompt, LauncherRow};
use matcha_render::{edge_color, glass_color, modk_glass_color, Color, IconItem, Quad, QuadKind, Rect, Surface, TextItem};
use matcha_settings_ui::lock::LockScreen;
use matcha_settings_ui::model::SettingsWindow;
use matcha_settings_ui::registry::{self, Kind};
use matcha_settings_ui::wallpaper::{self, Picker, Rgb};
use matcha_shell_ui::WindowInfo;
use matcha_theme::DARK;
use std::path::PathBuf;
use surfaces_core::control_center::{layout, slider_fill, ControlCenter, KeyboardState, Tile};

fn primary() -> Color { Color::from_rgba(DARK.text_primary) }
fn secondary() -> Color { Color::from_rgba(DARK.text_secondary) }
fn accent() -> Color { Color::from_rgba(DARK.accent_sage) }
fn rgb(c: Rgb, a: f32) -> Color { Color(c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0, a) }

fn panel_surface(w: f32, h: f32, solid: bool, radius: f32) -> Surface {
    let panel = Rect::new(0.0, 0.0, w, h);
    let mut s = Surface {
        logical_size: (w, h),
        exclusive_zone: -1,
        input_regions: vec![panel],
        ..Default::default()
    };
    if !solid { s.blur_regions.push(panel); }
    s.quads.push(Quad::new(panel, radius, glass_color(solid), QuadKind::Glass));
    s.quads.push(Quad::rim(panel, radius, 1.0, Color::hex(0xffffff, matcha_theme::PANEL_RIM_ALPHA)));
    s
}

fn trunc(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        s.chars().take(max.saturating_sub(1)).collect::<String>() + "…"
    } else {
        s.to_string()
    }
}

fn header(s: &mut Surface, title: &str, w: f32) {
    s.texts.push(TextItem::new(24.0, 20.0, w - 48.0, title, 17.0, primary()).weight(600));
}

/// Calculator / translate / unit / date row for the launcher, from
/// launcher-extras claim-vs-fall-through routing. Enter copies the
/// answer (clipboard icon: that is the action).
pub fn extra_launcher_row(query: &str, today: Today) -> Option<(LauncherRow, Row)> {
    let row = extra_row(query, today)?;
    let mut lr = LauncherRow::new(
        row.title.clone(),
        row.subtitle.clone(),
        owned_icon(match row.kind { matcha_launcher_extras::rows::RowKind::Translate | matcha_launcher_extras::rows::RowKind::TranslateMiss => "launcher-translate.svg", _ => "launcher-calc.svg" }),
    );
    lr.action = "matcha-extra-row".into();
    Some((lr, row))
}

fn tile_icon(tile: Tile) -> PathBuf {
    owned_icon(match tile {
        Tile::Wifi => "cc-wifi.svg",
        Tile::Bluetooth => "cc-bluetooth.svg",
        Tile::Focus => "cc-focus.svg",
        Tile::Dark => "cc-dark.svg",
        Tile::Airplane => "cc-airplane.svg",
    })
}
fn tile_state(cc: &ControlCenter, tile: Tile) -> &'static str {
    match tile {
        Tile::Wifi => cc.wifi_subtitle(),
        Tile::Bluetooth => {
            if !cc.bluetooth_known { "Unknown" }
            else if cc.is_on(tile) { "On" }
            else { "Off" }
        }
        Tile::Focus => if cc.is_on(tile) { "Personal" } else { "Off" },
        Tile::Dark => {
            if !cc.dark_known { "Unknown" }
            else if cc.is_on(tile) { "On" }
            else { "Off" }
        }
        Tile::Airplane => if cc.is_on(tile) { "On" } else { "Off" },
    }
}
fn tile_visual_on(cc: &ControlCenter, tile: Tile) -> bool {
    match tile {
        Tile::Wifi => cc.wifi_known && cc.is_on(tile),
        Tile::Bluetooth => cc.bluetooth_known && cc.is_on(tile),
        Tile::Dark => cc.dark_known && cc.is_on(tile),
        Tile::Focus | Tile::Airplane => cc.is_on(tile),
    }
}
fn module(s: &mut Surface, r: Rect, radius: f32) {
    // Crisp frosted module elevation: single light translucent fill (<=0.06)
    // + continuous hollow rounded hairline rim (zero interior alpha stacking).
    s.quads.push(Quad::new(r, radius, Color::hex(0xffffff, matcha_theme::PANEL_CARD_ALPHA), QuadKind::Solid));
    s.quads.push(Quad::rim(r, radius, 1.0, Color::hex(0xffffff, matcha_theme::PANEL_CARD_BORDER_ALPHA)));
}
fn module_plain(s: &mut Surface, r: Rect, radius: f32) {
    // Clipboard no-background grammar: content directly on panel glass,
    // hollow rim only, zero interior fill stacking.
    s.quads.push(Quad::rim(r, radius, 1.0, Color::hex(0xffffff, matcha_theme::PANEL_CARD_BORDER_ALPHA)));
}
fn glyph_circle_state(s: &mut Surface, cx: f32, cy: f32, d: f32, icon: &str, on: bool, enabled: bool) {
    let r = Rect::new(cx - d / 2.0, cy - d / 2.0, d, d);
    if on {
        s.quads.push(Quad::new(Rect::new(r.x, r.y + 1.5, d, d), d / 2.0, Color::hex(0x000000, 0.22), QuadKind::Dot));
    }
    let fill = if on {
        accent()
    } else if enabled {
        Color::hex(0xffffff, 0.12)
    } else {
        Color::hex(0xffffff, 0.06)
    };
    s.quads.push(Quad::new(r, d / 2.0, fill, QuadKind::Dot));
    let g = d * 0.52;
    let tint = if on {
        Color::hex(0x131712, 1.0)
    } else if enabled {
        primary().with_alpha(0.92)
    } else {
        secondary().with_alpha(0.45)
    };
    s.icons.push(IconItem::new(Rect::new(cx - g / 2.0, cy - g / 2.0, g, g), owned_icon(icon)).tinted(tint).headroom(2.0));
}

/// Live media summary rendered inside Control Center's media card.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CcMediaView<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub playing: bool,
    pub paused: bool,
}

/// Shared hit rects for the three media transport buttons (Prev, Play/Pause, Next).
pub fn cc_media_buttons(media_card: surfaces_core::geometry::Rect) -> [Rect; 3] {
    let cy = media_card.y + 102.0;
    let xs = [media_card.x + 42.0, media_card.x + 94.0, media_card.x + 146.0];
    [
        Rect::new(xs[0] - 20.0, cy - 20.0, 40.0, 40.0),
        Rect::new(xs[1] - 22.0, cy - 22.0, 44.0, 44.0),
        Rect::new(xs[2] - 20.0, cy - 20.0, 40.0, 40.0),
    ]
}

/// Shared hit rect for the Airplane toggle inside Edit Controls.
pub fn cc_edit_airplane_rect() -> Rect {
    Rect::new(16.0, 64.0, 388.0, 64.0)
}

/// Control center 420x510: macOS pill modules at compact scale,
/// calibrated Raycast glass (#131417 @ 0.62 + full-panel blur + rim,
/// solid 1.0 toggle), live media card, capsule sliders, Edit Controls.
pub fn control_center(cc: &ControlCenter, solid: bool) -> Surface {
    control_center_with_state(cc, solid, None, false, None)
}

pub fn control_center_with_state(
    cc: &ControlCenter,
    solid: bool,
    media: Option<CcMediaView<'_>>,
    edit_open: bool,
    status: Option<&str>,
) -> Surface {
    let l = layout();
    let panel = Rect::new(0.0, 0.0, l.panel.w, l.panel.h);
    let mut s = Surface {
        logical_size: (l.panel.w, l.panel.h),
        exclusive_zone: -1,
        input_regions: vec![panel],
        ..Default::default()
    };
    if !solid { s.blur_regions.push(panel); }
    s.quads.push(Quad::new(panel, 28.0, glass_color(solid), QuadKind::Glass));
    s.quads.push(Quad::rim(panel, 28.0, 1.0, Color::hex(0xffffff, matcha_theme::PANEL_RIM_ALPHA)));

    if edit_open {
        // Edit Controls view: Airplane toggle lives here ONLY (Brayan lock).
        s.texts.push(TextItem::new(20.0, 22.0, 260.0, "Edit Controls", 16.0, primary()).weight(600));
        let air = cc_edit_airplane_rect();
        module(&mut s, air, 32.0);
        let air_on = cc.is_on(Tile::Airplane);
        glyph_circle_state(&mut s, air.x + 32.0, air.y + 32.0, 42.0, "cc-airplane.svg", air_on, true);
        s.texts.push(TextItem::new(air.x + 64.0, air.y + 14.0, 280.0, "Airplane Mode", 13.5, primary()).weight(600));
        s.texts.push(TextItem::new(
            air.x + 64.0, air.y + 35.0, 280.0,
            if air_on { "On · Wi-Fi and Bluetooth disabled" } else { "Off · Edit Controls only" },
            12.0, secondary(),
        ).weight(500));
        // Compact catalog preview of remaining addable controls (honest unavailable chips).
        s.texts.push(TextItem::new(20.0, 148.0, 380.0, "Available in catalog", 12.0, secondary()).weight(600));
        let extras: Vec<_> = surfaces_core::control_center::ExtraControl::ALL
            .iter()
            .copied()
            .filter(|e| *e != surfaces_core::control_center::ExtraControl::Airplane)
            .take(12)
            .collect();
        for (i, ex) in extras.iter().enumerate() {
            let col = (i % 2) as f32;
            let row = (i / 2) as f32;
            let r = Rect::new(16.0 + col * 200.0, 174.0 + row * 46.0, 188.0, 38.0);
            module(&mut s, r, 14.0);
            s.icons.push(
                IconItem::new(Rect::new(r.x + 12.0, r.y + 10.0, 18.0, 18.0), owned_icon(ex.icon()))
                    .tinted(secondary().with_alpha(0.75))
                    .headroom(2.0),
            );
            s.texts.push(TextItem::new(r.x + 38.0, r.y + 11.0, r.w - 48.0, ex.label(), 12.5, primary().with_alpha(0.86)).weight(500));
        }
        let done = Rect::new(l.edit_pill.x, l.edit_pill.y, l.edit_pill.w, l.edit_pill.h);
        s.quads.push(Quad::new(done, 16.0, accent().with_alpha(0.92), QuadKind::Solid));
        s.texts.push(TextItem::new(done.x, done.y + 8.0, done.w, "Done", 12.5, Color::hex(0x131712, 1.0)).weight(600).center());
        return s;
    }

    let sub_col = Color::hex(0xd6d4ce, 0.80);
    for (tile, gr) in &l.tiles {
        let r = Rect::new(gr.x, gr.y, gr.w, gr.h);
        module(&mut s, r, 32.0);
        let on = tile_visual_on(cc, *tile);
        let known = match tile {
            Tile::Wifi => cc.wifi_known || !matches!(cc.network_state, surfaces_core::control_center::NetworkState::Unknown),
            Tile::Bluetooth => cc.bluetooth_known,
            Tile::Dark => cc.dark_known,
            Tile::Focus | Tile::Airplane => true,
        };
        let enabled = cc.tile_enabled(*tile) && known;
        glyph_circle_state(&mut s, r.x + 32.0, r.y + 32.0, 42.0,
                           tile_icon(*tile).file_name().unwrap().to_str().unwrap(), on, enabled);
        let title_col = if cc.tile_enabled(*tile) { primary() } else { secondary().with_alpha(0.72) };
        s.texts.push(TextItem::new(r.x + 64.0, r.y + 13.0, r.w - 74.0, tile.label(), 13.5, title_col).weight(600));
        s.texts.push(TextItem::new(r.x + 64.0, r.y + 33.5, r.w - 74.0, tile_state(cc, *tile), 12.0, sub_col).weight(500));
    }
    // Media card 188x138: rich owned album artwork tile (sage waveform when
    // active, calm music note tile when idle), live MPRIS metadata,
    // symmetrical transport buttons (Prev / Play-Pause / Next).
    let m = Rect::new(l.media_card.x, l.media_card.y, l.media_card.w, l.media_card.h);
    module(&mut s, m, 24.0);
    let art = Rect::new(m.x + 14.0, m.y + 14.0, 46.0, 46.0);
    let is_active = media.as_ref().is_some_and(|mv| mv.playing || mv.paused);
    let is_playing = media.as_ref().is_some_and(|mv| mv.playing);
    let art_icon = if is_active { "widget-media.svg" } else { "launcher-music.svg" };
    let art_op = if is_playing { 1.0 } else if is_active { 0.68 } else { 0.72 };
    s.icons.push(IconItem::new(art, owned_icon(art_icon)).opacity(art_op).headroom(2.0));
    let (m_title, m_sub) = match &media {
        Some(mv) if mv.playing || mv.paused => (
            trunc(if mv.title.is_empty() { "Playing" } else { mv.title }, 14),
            trunc(if mv.artist.is_empty() {
                if mv.paused { "Paused" } else { "Playing" }
            } else {
                mv.artist
            }, 16),
        ),
        _ => ("Not Playing".to_string(), trunc(&cc.sound_output_name, 16)),
    };
    s.texts.push(TextItem::new(m.x + 70.0, m.y + 19.0, 106.0, &m_title, 13.0, primary()).weight(600));
    s.texts.push(TextItem::new(m.x + 70.0, m.y + 39.0, 106.0, &m_sub, 11.5, sub_col).weight(500));
    let btns = cc_media_buttons(l.media_card);
    for (i, icon) in ["cc-prev.svg", "cc-media.svg", "cc-next.svg"].iter().enumerate() {
        let cx = btns[i].x + btns[i].w * 0.5;
        let cy = btns[i].y + btns[i].h * 0.5;
        if i == 1 {
            glyph_circle_state(&mut s, cx, cy, 38.0, icon, is_playing, true);
        } else {
            s.icons.push(
                IconItem::new(Rect::new(cx - 10.0, cy - 10.0, 20.0, 20.0), owned_icon(icon))
                    .tinted(if is_active { primary().with_alpha(0.92) } else { secondary().with_alpha(0.68) })
                    .headroom(2.0),
            );
        }
    }
    // Slim macOS-style capsule sliders: icon + label left, crisp percent
    // top-right (legible at every value), 18px recessed track, soft sage-
    // grey fill, and refined circular thumb knob on the fill edge.
    let slider = |s: &mut Surface, card: surfaces_core::geometry::Rect,
                  track: surfaces_core::geometry::Rect, label: &str, icon: &str,
                  value: f32, known: bool| {
        let card = Rect::new(card.x, card.y, card.w, card.h);
        module(s, card, 22.0);
        let label_color = if known { primary() } else { secondary().with_alpha(0.70) };
        let icon_tint = if known { primary().with_alpha(0.86) } else { secondary().with_alpha(0.45) };
        s.icons.push(
            IconItem::new(Rect::new(card.x + 16.0, card.y + 10.5, 15.0, 15.0), owned_icon(icon))
                .tinted(icon_tint)
                .headroom(2.0),
        );
        s.texts.push(TextItem::new(card.x + 37.0, card.y + 9.5, 180.0, label, 13.0, label_color).weight(600));
        let track = Rect::new(track.x, track.y, track.w, track.h);
        let r = track.h * 0.5;
        let track_alpha = if known { 0.34 } else { 0.20 };
        s.quads.push(Quad::new(track, r, Color::hex(0x000000, track_alpha), QuadKind::Solid));
        s.quads.push(Quad::rim(track, r, 1.0, Color::hex(0xffffff, if known { 0.09 } else { 0.05 })));
        if known {
            let pct = format!("{}%", (value * 100.0).round() as i32);
            s.texts.push(TextItem::new(track.right() - 54.0, card.y + 10.0, 54.0, &pct, 12.0, sub_col).weight(500).right());
            let fill = slider_fill(surfaces_core::geometry::Rect::new(track.x, track.y, track.w, track.h), value);
            let fill_w = fill.w.max(if value > 0.0 { track.h } else { 0.0 }).min(track.w);
            if fill_w > 0.0 {
                // Soft sage-tinted light grey fill (calm, never stark white slab).
                s.quads.push(Quad::new(Rect::new(fill.x, fill.y, fill_w, fill.h), r,
                                       Color::hex(0xc6d2c2, 0.78), QuadKind::Solid));
                // Refined edge knob/thumb sitting cleanly at the fill cap.
                let kd = track.h - 2.0;
                let kx = (fill.x + fill_w - kd - 1.0).clamp(track.x + 1.0, track.right() - kd - 1.0);
                let ky = track.y + 1.0;
                s.quads.push(Quad::new(Rect::new(kx - 1.0, ky, kd + 2.0, kd + 2.0), (kd + 2.0) * 0.5,
                                       Color::hex(0x0e0f12, 0.26), QuadKind::Dot));
                s.quads.push(Quad::new(Rect::new(kx, ky, kd, kd), kd * 0.5,
                                       Color::hex(0xf2f4f0, 0.96), QuadKind::Dot));
            }
        } else {
            s.texts.push(TextItem::new(track.right() - 96.0, card.y + 10.0, 96.0, "Unavailable", 11.5, secondary().with_alpha(0.70)).weight(500).right());
        }
    };
    slider(&mut s, l.brightness_card, l.brightness_track, "Display", "cc-display.svg",
           cc.brightness, cc.brightness_known);
    slider(&mut s, l.volume_card, l.volume_track, "Sound", "cc-sound.svg",
           cc.effective_volume(), cc.volume_known);
    // Keyboard + LocalSend pills, same grammar as tiles.
    let keyboard_sub = match (cc.keyboard_state, cc.keyboard_backlight) {
        (KeyboardState::Known, Some(v)) if v > 0.0 =>
            format!("Backlight {}%", (v * 100.0).round() as i32),
        (KeyboardState::Known, Some(_)) => "Backlight off".to_string(),
        (KeyboardState::Absent, _) => "No backlight".to_string(),
        (KeyboardState::Unknown, _) | (KeyboardState::Known, None) => "Unknown".to_string(),
    };
    let localsend_sub = if !cc.localsend_known {
        "Unknown"
    } else if cc.localsend_available {
        "Share nearby"
    } else {
        "Not installed"
    };
    for (card, icon, title, sub, on, enabled) in [
        (l.keyboard_card, "cc-keyboard.svg", "Keyboard", keyboard_sub.as_str(),
         cc.keyboard_state == KeyboardState::Known && cc.keyboard_backlight.is_some_and(|v| v > 0.0),
         cc.keyboard_state == KeyboardState::Known),
        (l.localsend_card, "cc-localsend.svg", "LocalSend", localsend_sub,
         cc.localsend_known && cc.localsend_available,
         cc.localsend_known && cc.localsend_available),
    ] {
        let r = Rect::new(card.x, card.y, card.w, card.h);
        module(&mut s, r, 32.0);
        glyph_circle_state(&mut s, r.x + 32.0, r.y + 32.0, 42.0, icon, on, enabled);
        s.texts.push(TextItem::new(r.x + 64.0, r.y + 13.0, 114.0, title, 13.5, if enabled { primary() } else { secondary().with_alpha(0.75) }).weight(600));
        s.texts.push(TextItem::new(r.x + 64.0, r.y + 33.5, 114.0, sub, 12.0, sub_col).weight(500));
    }
    let e = Rect::new(l.edit_pill.x, l.edit_pill.y, l.edit_pill.w, l.edit_pill.h);
    module(&mut s, e, 16.0);
    s.texts.push(TextItem::new(e.x, e.y + 8.0, e.w, "Edit Controls", 12.5, primary().with_alpha(0.90)).weight(500).center());
    if let Some(msg) = status.filter(|m| !m.is_empty()) {
        s.texts.push(TextItem::new(16.0, e.y + 10.0, e.x - 24.0, &trunc(msg, 18), 10.5,
                                   Color::hex(0xec877d, 0.92)).weight(500));
    } else if cc.controls_live == Some(false) {
        s.texts.push(TextItem::new(16.0, e.y + 10.0, e.x - 24.0, "Dry-run", 11.0,
                                   secondary().with_alpha(0.72)).mono());
    }
    s
}

/// Notifications 380x560: daemon items newest first, DND pill.
pub fn notifications(items: &[(u64, String, String)], dnd: bool, selected: usize, solid: bool) -> Surface {
    notifications_with_prompt(items, dnd, selected, solid, None, None)
}

pub fn notifications_with_prompt(
    items: &[(u64, String, String)],
    dnd: bool,
    selected: usize,
    solid: bool,
    prompt: Option<HeaderPrompt<'_>>,
    status: Option<&str>,
) -> Surface {
    let (w, h) = (380.0, 560.0);
    let mut s = panel_surface(w, h, solid, 24.0);
    header(&mut s, "Notifications", w);
    if dnd {
        let pill = Rect::new(w - 92.0, 18.0, 68.0, 24.0);
        s.quads.push(Quad::new(pill, 12.0, accent().with_alpha(0.85), QuadKind::Solid));
        s.texts.push(TextItem::new(pill.x, pill.y + 5.0, pill.w, "Focus", 11.5,
                                   Color::hex(0x1c2018, 1.0)).weight(600).center());
    }
    let mut y = 60.0;
    if let Some(HeaderPrompt::Confirm(msg)) = prompt {
        let box_r = Rect::new(16.0, y, w - 32.0, 62.0);
        s.quads.push(Quad::new(box_r, 14.0, Color::hex(0xec877d, 0.16), QuadKind::Solid));
        s.texts.push(TextItem::new(box_r.x + 14.0, box_r.y + 10.0, box_r.w - 28.0,
                                   &trunc(msg, 42), 13.0, Color::hex(0xec877d, 1.0)).weight(600));
        s.texts.push(TextItem::new(box_r.x + 14.0, box_r.y + 34.0, box_r.w - 28.0,
                                   "Enter confirms · Esc cancels", 12.0, secondary()));
        y += 74.0;
    } else if let Some(msg) = status.filter(|m| !m.is_empty()) {
        let box_r = Rect::new(16.0, y, w - 32.0, 34.0);
        s.quads.push(Quad::new(box_r, 12.0, Color::hex(0xffffff, 0.08), QuadKind::Solid));
        s.texts.push(TextItem::new(box_r.x + 12.0, box_r.y + 9.0, box_r.w - 24.0,
                                   &trunc(msg, 44), 12.0, primary().with_alpha(0.92)).weight(500));
        y += 44.0;
    }
    if items.is_empty() {
        s.texts.push(TextItem::new(24.0, y + 8.0, w - 48.0, "No notifications", 14.0, secondary()));
        s.texts.push(TextItem::new(24.0, y + 32.0, w - 48.0,
                                   if dnd { "Focus is on; new ones land here quietly" }
                                   else { "New notifications land here" },
                                   12.5, secondary()));
    }
    for (i, (_, app, title)) in items.iter().enumerate() {
        if y + 76.0 > h - 48.0 { break; }
        let card = Rect::new(16.0, y, w - 32.0, 76.0);
        if i == selected {
            s.quads.push(Quad::new(card, 18.0, Color::hex(0xffffff, matcha_theme::PANEL_SELECTION_ALPHA), QuadKind::Selection));
        }
        s.quads.push(Quad::rim(card, 18.0, 1.0, Color::hex(0xffffff, matcha_theme::PANEL_CARD_BORDER_ALPHA)));
        s.icons.push(IconItem::new(Rect::new(card.x + 14.0, card.y + 14.0, 28.0, 28.0),
                                   owned_icon("settings-notifications.svg")).headroom(1.4));
        s.texts.push(TextItem::new(card.x + 54.0, card.y + 12.0, card.w - 70.0,
                                   &trunc(app, 30), 12.0, secondary()).weight(500));
        s.texts.push(TextItem::new(card.x + 54.0, card.y + 32.0, card.w - 70.0,
                                   &trunc(title, 38), 14.0, primary()));
        y += 86.0;
    }
    s.texts.push(TextItem::new(24.0, h - 34.0, w - 48.0,
                               "Mod+K  Copy \u{b7} Dismiss \u{b7} Clear", 11.0,
                               secondary().with_alpha(0.80)).mono());
    s
}

/// Shared Settings window geometry so rendering and pointer hit-testing
/// never drift.
pub const SETTINGS_W: f32 = 1060.0;
pub const SETTINGS_H: f32 = 700.0;
pub const SETTINGS_SIDEBAR_W: f32 = 248.0;
pub const SETTINGS_SIDEBAR_X: f32 = 12.0;
pub const SETTINGS_SIDEBAR_TOP: f32 = 156.0;
pub const SETTINGS_SIDEBAR_STEP: f32 = 46.0;
pub const SETTINGS_SIDEBAR_ROW_H: f32 = 40.0;
pub const SETTINGS_CX: f32 = SETTINGS_SIDEBAR_W + 36.0;
pub const SETTINGS_CW: f32 = SETTINGS_W - SETTINGS_CX - 36.0;
pub const SETTINGS_CONTROLS_TOP: f32 = 206.0;
pub const SETTINGS_CONTROLS_STEP: f32 = 56.0;
pub const SETTINGS_CONTROLS_ROW_H: f32 = 54.0;
pub const SETTINGS_CONTROLS_BOTTOM: f32 = SETTINGS_H - 28.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsHit {
    Sidebar(usize),
    Control(usize),
}

/// Hit-test a pointer click in Settings logical coordinates against the
/// exact same row geometry used by `settings_with_state`.
pub fn settings_hit_test(
    lx: f32,
    ly: f32,
    page_count: usize,
    control_count: usize,
) -> Option<SettingsHit> {
    if lx >= SETTINGS_SIDEBAR_X
        && lx < SETTINGS_SIDEBAR_W - SETTINGS_SIDEBAR_X
        && ly >= SETTINGS_SIDEBAR_TOP
    {
        let rel = ly - SETTINGS_SIDEBAR_TOP;
        let idx = (rel / SETTINGS_SIDEBAR_STEP) as usize;
        let in_row = rel - idx as f32 * SETTINGS_SIDEBAR_STEP;
        if idx < page_count && in_row < SETTINGS_SIDEBAR_ROW_H {
            return Some(SettingsHit::Sidebar(idx));
        }
    }
    if lx >= SETTINGS_CX - 12.0
        && lx < SETTINGS_CX + SETTINGS_CW + 12.0
        && ly >= SETTINGS_CONTROLS_TOP
        && ly < SETTINGS_CONTROLS_BOTTOM
    {
        let rel = ly - SETTINGS_CONTROLS_TOP;
        let idx = (rel / SETTINGS_CONTROLS_STEP) as usize;
        let in_row = rel - idx as f32 * SETTINGS_CONTROLS_STEP;
        let row_y = SETTINGS_CONTROLS_TOP + idx as f32 * SETTINGS_CONTROLS_STEP;
        if idx < control_count
            && in_row < SETTINGS_CONTROLS_ROW_H
            && row_y + SETTINGS_CONTROLS_ROW_H <= SETTINGS_CONTROLS_BOTTOM
        {
            return Some(SettingsHit::Control(idx));
        }
    }
    None
}

/// Settings 1060x700: frosted sidebar (0.62 dark) + solid content.
pub fn settings(win: &SettingsWindow, selected: usize, query: &str, solid: bool) -> Surface {
    settings_with_state(win, selected, query, solid, None, None, None)
}

pub fn settings_with_state(
    win: &SettingsWindow,
    selected: usize,
    query: &str,
    solid: bool,
    private_ics_status: Option<&str>,
    prompt: Option<HeaderPrompt<'_>>,
    status: Option<&str>,
) -> Surface {
    let (w, h) = (SETTINGS_W, SETTINGS_H);
    let mut s = panel_surface(w, h, solid, 16.0);
    let sidebar_w = SETTINGS_SIDEBAR_W;
    // Sidebar frost over the panel glass: opacity from the model.
    let mut side = glass_color(solid);
    side.3 = win.sidebar_opacity();
    s.quads.push(Quad::new(Rect::new(0.0, 0.0, sidebar_w, h), 16.0, side, QuadKind::Glass));
    for (i, c) in [0xe0655a, 0xe8b84b, 0x7fae6a].iter().enumerate() {
        s.quads.push(Quad::new(Rect::new(20.0 + i as f32 * 22.0, 18.0, 13.0, 13.0), 6.5, Color::hex(*c, 1.0), QuadKind::Dot));
    }
    s.quads.push(Quad::new(Rect::new(16.0, 46.0, sidebar_w - 32.0, 34.0), 17.0, Color::hex(0xffffff, 0.08), QuadKind::Solid));
    s.icons.push(IconItem::new(Rect::new(28.0, 54.0, 18.0, 18.0), owned_icon("launcher-search.svg")).tinted(secondary()).headroom(2.0));
    s.texts.push(TextItem::new(54.0, 54.0, 160.0, "Search", 13.5, secondary()));
    s.quads.push(Quad::new(Rect::new(20.0, 96.0, 40.0, 40.0), 20.0, accent(), QuadKind::Dot));
    s.texts.push(TextItem::new(20.0, 106.0, 40.0, "B", 16.0, Color::hex(0x1c2018, 1.0)).weight(600).center());
    s.texts.push(TextItem::new(72.0, 98.0, 160.0, "Brayan", 14.5, primary()).weight(600));
    s.texts.push(TextItem::new(72.0, 118.0, 160.0, "Matcha Shell", 12.0, secondary()));
    let mut y = SETTINGS_SIDEBAR_TOP;
    for page in registry::PAGES {
        let row = Rect::new(SETTINGS_SIDEBAR_X, y, sidebar_w - SETTINGS_SIDEBAR_X * 2.0, SETTINGS_SIDEBAR_ROW_H);
        if page.id == win.page {
            s.quads.push(Quad::new(row, 10.0, Color::hex(0xffffff, 0.10), QuadKind::Selection));
        }
        let icon = match page.id {
            "appearance" => owned_icon("settings-appearance.svg"),
            "wallpaper" => owned_icon("settings-displays.svg"),
            "launcher" => owned_icon("launcher.svg"),
            "plugins" => owned_icon("settings-privacy.svg"),
            _ => owned_icon("settings.svg"),
        };
        s.icons.push(IconItem::new(Rect::new(row.x + 10.0, row.y + 6.0, 28.0, 28.0), icon)
            .headroom(1.4));
        s.texts.push(TextItem::new(row.x + 48.0, row.y + 11.0, 160.0, page.title, 14.0,
                                   primary()).weight(500));
        y += SETTINGS_SIDEBAR_STEP;
    }
    let cx = SETTINGS_CX;
    let cw = SETTINGS_CW;
    let page_title = registry::page(win.page).map(|p| p.title).unwrap_or("Settings");
    s.icons.push(IconItem::new(Rect::new(cx + cw / 2.0 - 24.0, 32.0, 48.0, 48.0), owned_icon(match win.page { "appearance" => "settings-appearance.svg", "wallpaper" => "settings-displays.svg", "launcher" => "launcher.svg", _ => "settings.svg" })).headroom(2.0));
    s.texts.push(TextItem::new(cx, 86.0, cw, page_title, 22.0, primary()).weight(600).center());
    s.texts.push(TextItem::new(cx, 112.0, cw, "Matcha Shell settings, searchable and grouped", 12.5, secondary()).center());
    // Search field: typing lands on the exact control (model::search);
    // modal capture (e.g. masked Private ICS URL entry) borrows this box.
    s.quads.push(Quad::new(Rect::new(cx, 150.0, cw, 40.0), 12.0,
                           Color::hex(0xffffff, 0.06), QuadKind::Solid));
    match prompt {
        Some(HeaderPrompt::Edit(label_prompt, buffer)) => {
            let label = format!("{label_prompt}: {buffer}");
            s.texts.push(TextItem::new(cx + 16.0, 161.0, cw - 32.0, &label, 14.0, primary()));
        }
        Some(HeaderPrompt::Confirm(msg)) => {
            s.texts.push(TextItem::new(cx + 16.0, 161.0, cw - 32.0, msg, 14.0, primary()));
        }
        None if query.is_empty() => {
            s.texts.push(TextItem::new(cx + 16.0, 161.0, cw - 32.0, "Search settings", 14.0,
                                       secondary().with_alpha(0.85)));
        }
        None => {
            s.texts.push(TextItem::new(cx + 16.0, 161.0, cw - 32.0, query, 14.0, primary()));
        }
    }
    let controls = registry::controls_on(win.page);
    let mut y = SETTINGS_CONTROLS_TOP;
    for (i, c) in controls.iter().enumerate() {
        if y + SETTINGS_CONTROLS_ROW_H > SETTINGS_CONTROLS_BOTTOM { break; }
        let row = Rect::new(cx - 12.0, y, cw + 24.0, SETTINGS_CONTROLS_ROW_H);
        if i == selected || win.highlight == Some(c.id) {
            s.quads.push(Quad::new(row, 12.0, Color::hex(0xffffff, 0.09), QuadKind::Selection));
        }
        s.texts.push(TextItem::new(cx, y + 7.0, cw - 90.0, c.title, 14.5, primary())
            .weight(500));
        let subtitle = if c.id == "launcher.calendar_private_url" {
            private_ics_status.unwrap_or(c.subtitle)
        } else {
            c.subtitle
        };
        s.texts.push(TextItem::new(cx, y + 28.0, cw - 90.0, &trunc(subtitle, 72),
                                   12.0, secondary()));
        if c.kind == Kind::Toggle {
            let on = c.id == "appearance.solid_background" && win.solid_background;
            let pill = Rect::new(cx + cw - 52.0, y + 13.0, 46.0, 28.0);
            s.quads.push(Quad::new(pill, 14.0,
                                   if on { accent() } else { Color::hex(0xffffff, 0.14) },
                                   QuadKind::Solid));
            let knob_x = if on { pill.right() - 26.0 } else { pill.x + 3.0 };
            s.quads.push(Quad::new(Rect::new(knob_x, pill.y + 3.0, 22.0, 22.0), 11.0,
                                   Color::hex(0xf2f0e8, 1.0), QuadKind::Solid));
        }
        y += SETTINGS_CONTROLS_STEP;
    }
    if let Some(msg) = status.filter(|m| !m.is_empty()) {
        s.texts.push(TextItem::new(cx, h - 24.0, cw, &trunc(msg, 88), 11.5, secondary()));
    }
    s
}

/// Wallpaper picker 880x560: catalog scenes, palette, accent.
pub fn wallpaper(picker: &Picker, selected: usize, solid: bool) -> Surface {
    let (w, h) = (880.0, 560.0);
    let mut s = panel_surface(w, h, solid, 24.0);
    header(&mut s, "Wallpaper", w);
    let cols = 3;
    let card_w = (w - 48.0 - (cols as f32 - 1.0) * 16.0) / cols as f32;
    let card_h = 150.0;
    for (i, wp) in wallpaper::WALLPAPERS.iter().enumerate() {
        let col = (i % cols) as f32;
        let row = (i / cols) as f32;
        let x = 24.0 + col * (card_w + 16.0);
        let y = 60.0 + row * (card_h + 44.0);
        if i == selected {
            s.quads.push(Quad::new(Rect::new(x - 3.0, y - 3.0, card_w + 6.0, card_h + 6.0),
                                   18.0, accent(), QuadKind::Solid));
        }
        // Scene: sky, horizon band, ridge silhouettes.
        s.quads.push(Quad::new(Rect::new(x, y, card_w, card_h), 16.0,
                               rgb(wp.sky.0, 1.0), QuadKind::Solid));
        s.quads.push(Quad::new(Rect::new(x, y + card_h * 0.45, card_w, card_h * 0.55),
                               16.0, rgb(wp.sky.1, 1.0), QuadKind::Solid));
        for (j, ridge) in wp.ridges.iter().enumerate() {
            let ry = y + card_h * (0.58 + j as f32 * 0.14);
            s.quads.push(Quad::new(Rect::new(x, ry, card_w, card_h - (ry - y)),
                                   16.0, rgb(*ridge, 1.0), QuadKind::Solid));
        }
        s.texts.push(TextItem::new(x, y + card_h + 8.0, card_w, wp.name, 13.0, primary())
            .weight(500));
        if wp.id == picker.applied {
            s.quads.push(Quad::new(Rect::new(x + card_w - 14.0, y + card_h + 12.0, 8.0, 8.0),
                                   4.0, accent(), QuadKind::Dot));
        }
    }
    let sel = &wallpaper::WALLPAPERS[selected.min(wallpaper::WALLPAPERS.len() - 1)];
    let palette = sel.palette();
    let sy = h - 52.0;
    for (i, sw) in palette.swatches.iter().enumerate() {
        s.quads.push(Quad::new(Rect::new(24.0 + i as f32 * 36.0, sy, 28.0, 28.0),
                               8.0, rgb(*sw, 1.0), QuadKind::Solid));
    }
    s.texts.push(TextItem::new(220.0, sy + 6.0, 400.0,
                               &format!("Accent {}", palette.accent.hex()),
                               13.0, secondary()).mono());
    s.texts.push(TextItem::new(w - 274.0, sy + 6.0, 250.0, "Apply  \u{21b5}", 13.0,
                               primary()).weight(500).right());
    s
}

/// Lock screen, fullscreen: wallpaper scene, clock, glass password field.
/// Dots only, never characters (model contract). This is the lock UI
/// surface; authentication is not wired (see integration report).
pub fn lock(lock: &LockScreen, w: f32, h: f32) -> Surface {
    let wp = wallpaper::wallpaper(lock.wallpaper)
        .unwrap_or(&wallpaper::WALLPAPERS[0]);
    let mut s = Surface {
        logical_size: (w, h),
        exclusive_zone: -1,
        input_regions: vec![Rect::new(0.0, 0.0, w, h)],
        blur_regions: vec![Rect::new(0.0, 0.0, w, h)],
        ..Default::default()
    };
    s.quads.push(Quad::new(Rect::new(0.0, 0.0, w, h), 0.0, rgb(wp.sky.0, 1.0), QuadKind::Solid));
    s.quads.push(Quad::new(Rect::new(0.0, h * 0.45, w, h * 0.55), 0.0, rgb(wp.sky.1, 1.0), QuadKind::Solid));
    for (j, ridge) in wp.ridges.iter().enumerate() {
        let ry = h * (0.58 + j as f32 * 0.14);
        s.quads.push(Quad::new(Rect::new(0.0, ry, w, h - ry), 0.0, rgb(*ridge, 1.0), QuadKind::Solid));
    }
    let white = Color::hex(0xf7f6f2, 1.0);
    s.texts.push(TextItem::new(0.0, h * 0.16, w, &lock.date_label, 17.0,
                               white.with_alpha(0.9)).weight(500).center());
    s.texts.push(TextItem::new(0.0, h * 0.16 + 30.0, w, &lock.clock_label(), 84.0, white)
        .weight(600).center().mono());
    let cy = h * 0.62;
    s.quads.push(Quad::new(Rect::new(w / 2.0 - 36.0, cy, 72.0, 72.0), 36.0,
                           rgb(lock.glass_tint(), 0.85), QuadKind::Solid));
    s.texts.push(TextItem::new(w / 2.0 - 36.0, cy + 22.0, 72.0, &lock.avatar_initials,
                               26.0, white).weight(600).center());
    s.texts.push(TextItem::new(0.0, cy + 86.0, w, &lock.user_name, 16.0, white)
        .weight(500).center());
    let field = Rect::new(w / 2.0 - 140.0, cy + 122.0, 280.0, 44.0);
    s.quads.push(Quad::new(field, 22.0,
                           rgb(lock.glass_tint(), matcha_settings_ui::lock::LOCK_GLASS_OPACITY),
                           QuadKind::Glass));
    if lock.show_placeholder() {
        s.texts.push(TextItem::new(field.x, field.y + 13.0, field.w, "Password", 14.0,
                                   white.with_alpha(0.75)).center());
    } else {
        let dots = lock.dots();
        let total = dots as f32 * 16.0;
        for i in 0..dots {
            s.quads.push(Quad::new(
                Rect::new(w / 2.0 - total / 2.0 + i as f32 * 16.0 + 3.0,
                          field.y + 17.0, 10.0, 10.0),
                5.0, white, QuadKind::Dot));
        }
    }
    if lock.rejected {
        s.texts.push(TextItem::new(0.0, field.bottom() + 14.0, w, "Try again", 13.0,
                                   white.with_alpha(0.9)).center());
    }
    s
}

/// App grid 880x620: search, paged icons (real app icons), page dots.
pub fn app_grid(grid: &AppGrid, icon_of: &dyn Fn(&str) -> PathBuf, solid: bool) -> Surface {
    app_grid_with_status(grid, icon_of, solid, None)
}

pub fn app_grid_with_status(
    grid: &AppGrid,
    icon_of: &dyn Fn(&str) -> PathBuf,
    solid: bool,
    status: Option<&str>,
) -> Surface {
    let (w, h) = (880.0, 620.0);
    let mut s = panel_surface(w, h, solid, 24.0);
    s.quads.push(Quad::new(Rect::new(240.0, 24.0, 400.0, 44.0), 14.0,
                           Color::hex(0xffffff, 0.06), QuadKind::Solid));
    if grid.query().is_empty() {
        s.texts.push(TextItem::new(264.0, 37.0, 360.0, "Search", 15.0,
                                   secondary().with_alpha(0.85)).center());
    } else {
        s.texts.push(TextItem::new(264.0, 37.0, 360.0, grid.query(), 15.0, primary()).center());
    }
    let cols = grid.cols.max(1);
    let cell_w = (w - 96.0) / cols as f32;
    let cell_h = 118.0;
    let selected = grid.selected_in_page();
    for (i, app) in grid.page_apps().iter().enumerate() {
        let col = (i % cols) as f32;
        let row = (i / cols) as f32;
        let x = 48.0 + col * cell_w;
        let y = 96.0 + row * cell_h;
        if Some(i) == selected {
            s.quads.push(Quad::new(Rect::new(x + 6.0, y - 6.0, cell_w - 12.0, cell_h - 8.0),
                                   18.0, Color::hex(0xffffff, 0.09), QuadKind::Selection));
        }
        s.icons.push(IconItem::new(
            Rect::new(x + (cell_w - 64.0) / 2.0, y, 64.0, 64.0),
            icon_of(&app.id),
        ).headroom(1.4));
        s.texts.push(TextItem::new(x - 6.0, y + 72.0, cell_w + 12.0,
                                   &trunc(&app.name, 16), 12.0, primary()).center());
    }
    if grid.result_count() == 0 {
        s.texts.push(TextItem::new(0.0, 200.0, w, "No apps match", 15.0, secondary()).center());
    }
    if let Some(msg) = status.filter(|m| !m.is_empty()) {
        let tw = (msg.chars().count() as f32 * 6.9 + 28.0).clamp(140.0, 420.0);
        let pill = Rect::new((w - tw) / 2.0, h - 68.0, tw, 28.0);
        s.quads.push(Quad::new(pill, 14.0, Color::hex(0xffffff, 0.09), QuadKind::Solid));
        s.texts.push(TextItem::new(pill.x + 12.0, pill.y + 7.0, pill.w - 24.0,
                                   msg, 12.0, primary().with_alpha(0.92)).weight(500).center());
    }
    let pages = grid.page_count();
    if pages > 1 {
        let total = pages as f32 * 16.0;
        for i in 0..pages {
            let a = if i == grid.page() { 0.95 } else { 0.35 };
            s.quads.push(Quad::new(
                Rect::new(w / 2.0 - total / 2.0 + i as f32 * 16.0 + 4.0, h - 36.0, 8.0, 8.0),
                4.0, primary().with_alpha(a), QuadKind::Dot));
        }
    }
    s
}

/// Overview 880x560: workspace strip + compositor windows.
/// Window truth comes from foreign-toplevel; source label is shown
/// in the footer so a /proc fallback never masquerades as truth.
pub fn overview(windows: &[WindowInfo], workspace: u32, source: &str,
                selected: usize, solid: bool) -> Surface {
    let (w, h) = (880.0, 560.0);
    let mut s = panel_surface(w, h, solid, 24.0);
    header(&mut s, "Overview", w);
    for i in 1..=9u32 {
        let x = 24.0 + (i - 1) as f32 * 52.0;
        let pill = Rect::new(x, 56.0, 44.0, 32.0);
        let fill = if i == workspace {
            accent().with_alpha(0.85)
        } else {
            Color::hex(0xffffff, 0.06)
        };
        s.quads.push(Quad::new(pill, 10.0, fill, QuadKind::Solid));
        let label = if i == 9 { "9".to_string() } else { i.to_string() };
        s.texts.push(TextItem::new(pill.x, pill.y + 8.0, pill.w, &label, 13.0,
                                   if i == workspace { Color::hex(0x1c2018, 1.0) } else { primary() })
            .weight(500).center().mono());
    }
    if windows.is_empty() {
        s.texts.push(TextItem::new(24.0, 130.0, w - 48.0, "No windows reported", 14.0, secondary()));
    }
    let cols = 3;
    let card_w = (w - 48.0 - (cols as f32 - 1.0) * 16.0) / cols as f32;
    for (i, win) in windows.iter().take(9).enumerate() {
        let col = (i % cols) as f32;
        let row = (i / cols) as f32;
        let x = 24.0 + col * (card_w + 16.0);
        let y = 112.0 + row * 128.0;
        let card = Rect::new(x, y, card_w, 112.0);
        if i == selected {
            s.quads.push(Quad::new(card, 16.0, Color::hex(0xffffff, matcha_theme::PANEL_SELECTION_ALPHA), QuadKind::Selection));
        }
        s.quads.push(Quad::rim(card, 16.0, 1.0, Color::hex(0xffffff, matcha_theme::PANEL_CARD_BORDER_ALPHA)));
        s.texts.push(TextItem::new(x + 16.0, y + 14.0, card_w - 32.0,
                                   &trunc(&win.app_id, 30), 12.0, secondary()).weight(500));
        s.texts.push(TextItem::new(x + 16.0, y + 38.0, card_w - 32.0,
                                   &trunc(&win.title, 34), 14.0, primary()));
        let mut tags = Vec::new();
        if win.activated { tags.push("focused"); }
        if win.minimized { tags.push("minimized"); }
        if win.fullscreen { tags.push("fullscreen"); }
        if !tags.is_empty() {
            s.texts.push(TextItem::new(x + 16.0, y + 78.0, card_w - 32.0,
                                       &tags.join(" \u{b7} "), 11.5, accent()));
        }
    }
    s.texts.push(TextItem::new(24.0, h - 34.0, 500.0,
                               &format!("windows: {source}"), 11.0,
                               secondary().with_alpha(0.80)).mono());
    s
}

/// OSD capsule 308x68: translucent glass (0.68, same material as
/// every panel), owned glyph in a wash circle, label + percent,
/// 16-segment level bar (macOS blocks). Click-through: input
/// regions empty, no keyboard, auto-hide is the shell's timer.
/// Geometry: 16px insets both sides (glyph circle left, bar and
/// percent end at the right inset); label/bar block optically
/// centered against the glyph circle, not top-heavy.
pub fn osd(state: surfaces_core::osd::OsdState, solid: bool) -> Surface {
    use surfaces_core::osd::{OSD_BAR_W, OSD_GLYPH_D, OSD_H, OSD_PAD_X,
                             OSD_SEGMENTS, OSD_TEXT_X, OSD_W};
    let mut s = panel_surface(OSD_W, OSD_H, solid, OSD_H * 0.5);
    s.input_regions.clear();
    // Glyph circle, CC grammar (wash fill + tinted owned glyph).
    let (cx, cy, d) = (OSD_PAD_X + OSD_GLYPH_D * 0.5, OSD_H * 0.5, OSD_GLYPH_D);
    s.quads.push(Quad::new(Rect::new(cx - d / 2.0, cy - d / 2.0, d, d), d / 2.0,
                           Color::hex(0xffffff, 0.10), QuadKind::Dot));
    let g = 21.0;
    s.icons.push(IconItem::new(Rect::new(cx - g / 2.0, cy - g / 2.0, g, g),
                               owned_icon(state.kind.icon(state.level)))
        .tinted(primary().with_alpha(0.94)).headroom(2.0));
    // Label + percent share one baseline; percent right edge and
    // bar right edge both land on the 16px right inset.
    s.texts.push(TextItem::new(OSD_TEXT_X, 15.0, 140.0, state.kind.label(), 13.0, primary()).weight(600));
    s.texts.push(TextItem::new(OSD_W - OSD_PAD_X - 64.0, 15.0, 64.0, &state.percent_label(), 13.0,
                               secondary()).weight(500).right().mono());
    // Segment bar: filled = primary, empty = faint wash; 3px gaps,
    // radius 2.5 so segments read as blocks, not dots.
    let (bar_x, bar_y, bar_h) = (OSD_TEXT_X, 42.0, 7.0);
    let gap = 3.0;
    let seg_w = (OSD_BAR_W - gap * (OSD_SEGMENTS as f32 - 1.0)) / OSD_SEGMENTS as f32;
    let filled = state.filled_segments();
    for i in 0..OSD_SEGMENTS {
        let x = bar_x + i as f32 * (seg_w + gap);
        let color = if i < filled {
            primary().with_alpha(0.92)
        } else {
            Color::hex(0xffffff, 0.16)
        };
        s.quads.push(Quad::new(Rect::new(x, bar_y, seg_w, bar_h), 2.5, color, QuadKind::Solid));
    }
    s
}

/// Session/power panel 400x384: macOS Apple-menu tail, anchored
/// under the menu-bar mark (Panel::rect_in). Rows share the
/// launcher row grammar (selection wash, glyph circle, title +
/// subtitle); an armed destructive row turns into its confirm
/// state in place — no second dialog, Esc backs out. Lock renders
/// disabled (dim, unselectable) until PAM unlock exists.
pub const SESSION_W: f32 = 400.0;
pub const SESSION_H: f32 = 384.0;
pub const SESSION_ROW_TOP: f32 = 76.0;
pub const SESSION_ROW_PITCH: f32 = 56.0;
pub fn session_row_rect(i: usize) -> Rect {
    Rect::new(12.0, SESSION_ROW_TOP + i as f32 * SESSION_ROW_PITCH,
              SESSION_W - 24.0, 52.0)
}
pub fn session(menu: &surfaces_core::session::SessionMenu,
               user: &str, status: Option<&str>, solid: bool) -> Surface {
    use surfaces_core::session::SessionAction;
    let mut s = panel_surface(SESSION_W, SESSION_H, solid, 24.0);
    // Bare Diamond mark (same glyph as the menu bar, no app tile).
    s.icons.push(IconItem::new(Rect::new(24.0, 22.0, 24.0, 24.0),
                               owned_icon("session-mark.svg")).headroom(2.0));
    s.texts.push(TextItem::new(60.0, 25.0, SESSION_W - 84.0, &trunc(user, 34),
                               15.0, primary()).weight(600));
    for (i, action) in SessionAction::ALL.iter().enumerate() {
        let r = session_row_rect(i);
        let armed = menu.armed == Some(*action);
        let enabled = action.enabled();
        if enabled && i == menu.selected {
            s.quads.push(Quad::new(r, 14.0,
                if armed { Color::hex(0xec877d, 0.20) }
                else { Color::hex(0xffffff, matcha_theme::PANEL_SELECTION_ALPHA) },
                QuadKind::Selection));
        }
        let (cx, cy, d) = (r.x + 30.0, r.y + r.h * 0.5, 38.0);
        s.quads.push(Quad::new(Rect::new(cx - d / 2.0, cy - d / 2.0, d, d), d / 2.0,
            if armed { Color::hex(0xec877d, 0.85) }
            else if enabled { Color::hex(0xffffff, 0.10) }
            else { Color::hex(0xffffff, 0.05) },
            QuadKind::Dot));
        let g = 19.0;
        s.icons.push(IconItem::new(Rect::new(cx - g / 2.0, cy - g / 2.0, g, g),
                                   owned_icon(action.icon()))
            .tinted(if armed { Color::hex(0x2a1410, 1.0) }
                    else if enabled { primary().with_alpha(0.94) }
                    else { primary().with_alpha(0.38) })
            .headroom(2.0));
        let title = if armed { action.confirm_label() } else { action.label().to_string() };
        let sub = if armed { "Press Enter again to confirm · Esc cancels" }
                  else { action.subtitle() };
        s.texts.push(TextItem::new(r.x + 62.0, r.y + 10.0, r.w - 78.0, &trunc(&title, 36), 14.0,
                                   if enabled { primary() } else { primary().with_alpha(0.45) })
                       .weight(600));
        // Armed subtitle is a lighter red on the red wash (contrast);
        // disabled subtitle stays legible, just quiet.
        s.texts.push(TextItem::new(r.x + 62.0, r.y + 30.0, r.w - 78.0, &trunc(sub, 44), 12.0,
                                   if armed { Color::hex(0xf4b3aa, 1.0) }
                                   else if enabled { secondary() }
                                   else { secondary().with_alpha(0.72) })
                       .weight(500));
    }
    // Footer: status line if present, else the Esc hint — but not
    // while a row is armed, whose subtitle already says Esc
    // cancels (no duplicate Esc). Long status truncates instead
    // of overflowing the panel.
    let foot = match status.filter(|m| !m.is_empty()) {
        Some(m) => Some(trunc(m, 56)),
        None if menu.armed.is_none() => Some("Esc to cancel".to_string()),
        None => None,
    };
    if let Some(foot) = foot {
        s.texts.push(TextItem::new(24.0, SESSION_H - 30.0, SESSION_W - 48.0, &foot, 11.5,
                                   secondary()).weight(500).center());
    }
    s
}

/// Composite a layered overlay surface (e.g. `modk_menu`) above `base`.
/// Appends into `base.overlays` so both CPU and GPU renderers draw the
/// overlay in its own painter's-order pass (quads -> icons -> texts) ON
/// TOP of the complete base surface, letting translucent layered glass
/// softly reveal underlying launcher rows, icons, and text.
pub fn composite_overlay(base: &mut Surface, overlay: Surface) {
    base.overlays.push(overlay);
}

/// Shared Mod+K layout so rendering and pointer hit-testing agree.
pub struct ModkLayout {
    pub rect: Rect,
    pub start: usize,
    pub row_rects: Vec<(usize, Rect)>,
    pub can_scroll_up: bool,
    pub can_scroll_down: bool,
}

pub fn modk_layout(actions: &[Action], selected: usize, panel_w: f32, panel_h: f32) -> ModkLayout {
    let w = 340.0;
    let row_h = 32.0;
    let shown = actions.len().min(8);
    let start = if shown == 0 {
        0
    } else {
        selected.saturating_sub(shown / 2).min(actions.len().saturating_sub(shown))
    };
    let h = shown as f32 * row_h + 64.0;
    let dx = panel_w - w - 14.0;
    let footer_reserve = matcha_render::scene::FOOTER_BAR_H + 12.0;
    let dy = (panel_h - footer_reserve - h).max(176.0);
    let mut row_rects = Vec::with_capacity(shown);
    for vi in 0..shown {
        let i = start + vi;
        let y = dy + 31.0 + vi as f32 * row_h;
        row_rects.push((i, Rect::new(dx + 8.0, y, w - 16.0, row_h - 3.0)));
    }
    ModkLayout {
        rect: Rect::new(dx, dy, w, h),
        start,
        row_rects,
        can_scroll_up: start > 0,
        can_scroll_down: start + shown < actions.len(),
    }
}

pub fn rect_contains(r: Rect, x: f32, y: f32) -> bool {
    x >= r.x && x < r.right() && y >= r.y && y < r.bottom()
}

pub fn is_destructive_action(a: &Action) -> bool {
    matches!(a.safety, matcha_launcher_extras::modk::Safety::Confirm
                     | matcha_launcher_extras::modk::Safety::Undo)
        || matches!(a.id, "delete" | "delete-clip" | "clear-history" | "clear-calc"
                        | "clear-notifications" | "dismiss-notification" | "close-window" | "disable")
}

fn modk_action_icon(id: &str) -> &'static str {
    match id {
        "copy" | "copy-expression" | "copy-link" | "copy-keep-open" | "copy-path"
        | "copy-notification" | "duplicate" | "page:clipboard" => "cc-clipboard.svg",
        "page:calculator" => "cc-calculator.svg",
        "page:windows" | "fn:overview" | "app-grid" | "maximize" | "minimize"
        | "fullscreen" | "page:tools" | "page:functions" => "cc-overview.svg",
        "page:extensions" | "edit" | "set-alias" | "configure" | "settings"
        | "fn:settings" | "reset-overlay" => "cc-edit.svg",
        "page:emoji" | "favorite" | "unfavorite" | "pin" | "unpin" => "cc-location.svg",
        "tool:translate" | "swap" => "cc-translate.svg",
        "page:quicklinks" | "open" | "primary" => "cc-next.svg",
        "hide-root" | "show-root" => "cc-dark.svg",
        "create" | "save-snippet" | "page:snippets" => "cc-color-picker.svg",
        "delete" | "delete-clip" | "clear-history" | "clear-calc"
        | "clear-notifications" | "dismiss-notification" | "close-window" | "disable" => "cc-screenshot.svg",
        _ => "cc-edit.svg",
    }
}

fn shortcut_pill_width(shortcut: &str) -> f32 {
    (shortcut.chars().count() as f32 * 7.2 + 18.0).clamp(44.0, 96.0)
}

/// Mod+K actions menu card, drawn over the panel's bottom-right.
/// Coordinates are panel-local; caller composites.
pub fn modk_menu(actions: &[Action], selected: usize, panel_w: f32, panel_h: f32, solid: bool) -> Surface {
    modk_menu_titled(actions, selected, panel_w, panel_h, solid, None)
}

pub fn modk_menu_titled(actions: &[Action], selected: usize, panel_w: f32, panel_h: f32,
                        solid: bool, heading: Option<&str>) -> Surface {
    let lay = modk_layout(actions, selected, panel_w, panel_h);
    let Rect { x: dx, y: dy, w, h } = lay.rect;
    let mut s = Surface {
        logical_size: (panel_w, panel_h),
        exclusive_zone: -1,
        input_regions: vec![lay.rect],
        blur_regions: if solid { vec![] } else { vec![lay.rect] },
        ..Default::default()
    };
    // Subtle outer drop shadow ring (zero interior fill) + elevated layered
    // glass (#191A1E @ 0.82 / 1.0 solid) + crisp specular rim, matching
    // Raycast `02-32-47.png` floating actions panel.
    if !solid {
        s.quads.push(Quad::rim(
            Rect::new(dx - 2.0, dy - 2.0, w + 4.0, h + 4.0),
            18.0,
            4.0,
            Color::hex(0x000000, 0.24),
        ));
    }
    s.quads.push(Quad::new(lay.rect, 16.0, modk_glass_color(solid), QuadKind::Glass));
    s.quads.push(Quad::rim(lay.rect, 16.0, 1.0, Color::hex(0xffffff, matcha_theme::MODK_RIM_ALPHA)));
    let title = heading.filter(|t| !t.is_empty()).unwrap_or("Actions");
    s.texts.push(TextItem::new(dx + 16.0, dy + 10.0, w - 104.0, &trunc(title, 28), 11.5, secondary().with_alpha(0.90)).weight(600));
    if lay.can_scroll_up || lay.can_scroll_down {
        let up = if lay.can_scroll_up { "▲" } else { " " };
        let dn = if lay.can_scroll_down { "▼" } else { " " };
        let ind = format!("{}/{} {up}{dn}", selected.min(actions.len().saturating_sub(1)) + 1, actions.len());
        s.texts.push(TextItem::new(dx + w - 84.0, dy + 10.5, 68.0, &ind, 10.5,
                                   secondary().with_alpha(0.75)).mono().right());
    }
    let danger = Color::hex(0xec877d, 1.0);
    for (i, row_rect) in &lay.row_rects {
        let a = &actions[*i];
        let y = row_rect.y;
        if a.separator_before && *i > lay.start {
            s.quads.push(Quad::new(Rect::new(dx + 12.0, y - 1.5, w - 24.0, 1.0), 0.0,
                                   edge_color().with_alpha(matcha_theme::PANEL_HAIRLINE_ALPHA), QuadKind::Hairline));
        }
        let is_danger = is_destructive_action(a);
        if *i == selected {
            let fill = if is_danger {
                Color::hex(0xec877d, 0.16)
            } else {
                Color::hex(0xffffff, 0.13)
            };
            s.quads.push(Quad::new(*row_rect, 9.0, fill, QuadKind::Selection));
        }
        let icon_color = if is_danger { danger } else { secondary().with_alpha(0.90) };
        let label_color = if is_danger { danger } else { primary() };
        let icon_file = modk_action_icon(a.id);
        s.icons.push(IconItem::new(Rect::new(dx + 18.0, y + 6.5, 16.0, 16.0),
                                   owned_icon(icon_file)).tinted(icon_color).headroom(2.0));
        let pill_reserve = a.shortcut.map(shortcut_pill_width).unwrap_or(0.0);
        let label_w = (w - 66.0 - pill_reserve - 10.0).max(80.0);
        s.texts.push(TextItem::new(dx + 42.0, y + 6.5, label_w,
                                   &trunc(&a.label, 30), 13.0, label_color).weight(500));
        if let Some(shortcut) = a.shortcut {
            let pw = shortcut_pill_width(shortcut) * 0.9;
            let pill = Rect::new(dx + w - 14.0 - pw, y + 4.5, pw, 20.0);
            s.quads.push(Quad::new(pill, 6.0, Color::hex(0xffffff, 0.09), QuadKind::Solid));
            s.texts.push(TextItem::new(pill.x, pill.y + 3.5, pill.w, shortcut, 10.5,
                                       secondary().with_alpha(0.95)).mono().center());
        }
    }
    s.quads.push(Quad::new(Rect::new(dx, dy + h - 31.0, w, 1.0), 0.0,
                           edge_color().with_alpha(matcha_theme::PANEL_HAIRLINE_ALPHA), QuadKind::Hairline));
    let hint = if lay.can_scroll_down {
        "Type to jump · Scroll for more"
    } else {
        "Type a letter to jump"
    };
    s.texts.push(TextItem::new(dx + 16.0, dy + h - 22.0, w - 32.0,
                               hint, 11.5, secondary().with_alpha(0.82)));
    s
}

// ------------------------------------------------------- launcher pages
/// Unified sub-page scene (Vicinae/Raycast page family): back + title,
/// filter chips, search field, rows (or emoji grid), detail pane,
/// footer primary pill. One geometry for every page so symmetry and
/// typography cannot drift per page: 24px side pads both sides,
/// chips end flush at x=856, list text at x=68 like root rows,
/// title 14/500 + subtitle 13 secondary on one baseline, glass 0.68.
/// Widgets stay root-only; sub-pages are list + detail, no cards.
pub const PAGE_W: f32 = 880.0;
pub const PAGE_H: f32 = 560.0;
pub const PAGE_LIST_TOP: f32 = 144.0;
pub const PAGE_ROW_H: f32 = 44.0;
pub const PAGE_ROW_PITCH: f32 = 48.0;
pub const PAGE_FOOTER_Y: f32 = PAGE_H - matcha_render::scene::FOOTER_BAR_H;
// Emoji grid density: 12 cols x 4 rows = 48 cells (whole curated
// catalog visible, no scroll for the common case). 12*62 + 11*8 =
// 832 = content width exactly, so side pads stay 24/24. Glyph
// stays 36px; the cell shrinks around it instead of sparse air.
pub const EMOJI_COLS: usize = 12;
pub const EMOJI_CELL: f32 = 62.0;
pub const EMOJI_CELL_H: f32 = 56.0;
pub const EMOJI_GAP: f32 = 8.0;
pub const EMOJI_PITCH: f32 = EMOJI_CELL_H + EMOJI_GAP; // 64

use matcha_launcher_extras::pages::{spec, DetailKind, PageId, PageRow};

pub fn page_has_detail(page: PageId) -> bool {
    let d = spec(page).detail;
    d != DetailKind::None && d != DetailKind::Grid
}

pub fn page_visible_rows(page: PageId) -> usize {
    if page == PageId::Emoji {
        EMOJI_COLS * 4
    } else {
        7
    }
}

pub fn page_window_start(page: PageId, rows_len: usize, selected: usize) -> usize {
    let visible = page_visible_rows(page);
    if page == PageId::Emoji {
        if selected >= visible {
            ((selected / EMOJI_COLS) * EMOJI_COLS).saturating_sub(EMOJI_COLS * 3)
        } else {
            0
        }
    } else {
        selected.saturating_sub(visible - 1).min(rows_len.saturating_sub(visible))
    }
}

pub fn page_row_rect(page: PageId, vi: usize) -> Rect {
    let list_w = if page_has_detail(page) { 500.0 } else { PAGE_W - 24.0 };
    Rect::new(12.0, PAGE_LIST_TOP + vi as f32 * PAGE_ROW_PITCH, list_w, PAGE_ROW_H)
}

pub fn emoji_cell_rect(vi: usize) -> Rect {
    let col = (vi % EMOJI_COLS) as f32;
    let r = (vi / EMOJI_COLS) as f32;
    Rect::new(24.0 + col * (EMOJI_CELL + EMOJI_GAP),
              PAGE_LIST_TOP + r * EMOJI_PITCH, EMOJI_CELL, EMOJI_CELL_H)
}

/// Exact row/cell hit-test shared by pointer input and tests. Excludes
/// gutters, row gaps, dividers, detail pane, and empty slots.
pub fn page_row_hit(page: PageId, rows_len: usize, selected: usize, lx: f32, ly: f32) -> Option<usize> {
    let visible = page_visible_rows(page);
    let start = page_window_start(page, rows_len, selected);
    let count = rows_len.saturating_sub(start).min(visible);
    for vi in 0..count {
        let r = if page == PageId::Emoji {
            emoji_cell_rect(vi)
        } else {
            page_row_rect(page, vi)
        };
        if rect_contains(r, lx, ly) {
            return Some(start + vi);
        }
    }
    None
}

/// Exact root row hit-test using the shared `RootLayout`.
pub fn root_row_hit(lay: &matcha_render::scene::RootLayout, lx: f32, ly: f32) -> Option<usize> {
    use matcha_render::scene::LAUNCHER_W;
    for fi in 0..lay.fav_shown {
        let r = Rect::new(12.0, lay.favs_start_y + fi as f32 * lay.row_pitch,
                          LAUNCHER_W - 24.0, lay.row_h);
        if rect_contains(r, lx, ly) {
            return Some(fi);
        }
    }
    for ri in 0..lay.visible_rows {
        let r = Rect::new(12.0, lay.sugg_start_y + ri as f32 * lay.row_pitch,
                          LAUNCHER_W - 24.0, lay.row_h);
        if rect_contains(r, lx, ly) {
            return Some(lay.fav_shown + ri);
        }
    }
    None
}

fn wrap_chars(text: &str, max_chars: usize, max_lines: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for para in text.lines() {
        let mut cur = String::new();
        for ch in para.chars() {
            if cur.chars().count() >= max_chars {
                lines.push(std::mem::take(&mut cur));
                if lines.len() >= max_lines { return lines; }
            }
            cur.push(ch);
        }
        lines.push(cur);
        if lines.len() >= max_lines { return lines; }
    }
    lines
}

/// Filter chip rects, right-aligned to the 24px pad. Shared with the
/// shell's click handler so drawn chips and hitboxes cannot drift.
pub fn chip_rects(page: PageId) -> Vec<Rect> {
    let filters = spec(page).filters;
    let widths: Vec<f32> = filters.iter()
        .map(|f| f.chars().count() as f32 * 6.8 + 24.0).collect();
    let total: f32 = widths.iter().sum::<f32>()
        + (filters.len().saturating_sub(1) as f32) * 8.0;
    let mut x = PAGE_W - 24.0 - total;
    widths.iter().map(|w| {
        let r = Rect::new(x, 24.0, *w, 28.0);
        x += w + 8.0;
        r
    }).collect()
}

#[allow(clippy::too_many_arguments)]
pub fn launcher_page(page: PageId, rows: &[PageRow], selected: usize,
                     query: &str, filter_idx: usize, solid: bool,
                     capture: Option<(&str, &str)>) -> Surface {
    launcher_page_with_prompt(
        page, rows, selected, query, filter_idx, solid,
        capture.map(|(p, b)| HeaderPrompt::Edit(p, b)), None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn launcher_page_with_prompt(
    page: PageId,
    rows: &[PageRow],
    selected: usize,
    query: &str,
    filter_idx: usize,
    solid: bool,
    prompt: Option<HeaderPrompt<'_>>,
    status: Option<&str>,
) -> Surface {
    let sp = spec(page);
    let panel = Rect::new(0.0, 0.0, PAGE_W, PAGE_H);
    let mut s = Surface { logical_size: (PAGE_W, PAGE_H), exclusive_zone: -1,
        input_regions: vec![panel], ..Default::default() };
    if !solid { s.blur_regions.push(panel); }
    s.quads.push(Quad::new(panel, 24.0, glass_color(solid), QuadKind::Glass));
    s.quads.push(Quad::rim(panel, 24.0, 1.0, Color::hex(0xffffff, matcha_theme::PANEL_RIM_ALPHA)));
    // Header: back chevron + title left, filter chips right (flush pads).
    s.quads.push(Quad::new(Rect::new(24.0, 22.0, 32.0, 32.0), 16.0,
                           Color::hex(0xffffff, 0.07), QuadKind::Dot));
    s.texts.push(TextItem::new(24.0, 28.0, 32.0, "\u{2190}", 15.0, secondary()).center());
    s.texts.push(TextItem::new(68.0, 27.0, 320.0, sp.title, 17.0, primary()).weight(600));
    for (i, (chip, label)) in chip_rects(page).iter().zip(sp.filters).enumerate() {
        let on = i == filter_idx;
        s.quads.push(Quad::new(*chip, 14.0,
            Color::hex(0xffffff, if on { 0.14 } else { 0.055 }), QuadKind::Solid));
        s.texts.push(TextItem::new(chip.x, chip.y + 7.0, chip.w, label, 12.5,
            if on { primary() } else { secondary() }).weight(500).center());
    }
    // Search field (or inline capture / confirmation prompt).
    let field = Rect::new(24.0, 68.0, PAGE_W - 48.0, 44.0);
    s.quads.push(Quad::new(field, 14.0, Color::hex(0xffffff, 0.06), QuadKind::Solid));
    s.icons.push(IconItem::new(Rect::new(40.0, 80.0, 20.0, 20.0),
                               owned_icon("launcher-search.svg")).headroom(2.0));
    match prompt {
        Some(HeaderPrompt::Edit(label_prompt, buffer)) => {
            let label = format!("{label_prompt}: {buffer}");
            s.texts.push(TextItem::new(72.0, 80.0, 700.0, &label, 16.0, primary()).weight(500));
            let cx = 72.0 + label.chars().count() as f32 * 9.2 + 4.0;
            s.quads.push(Quad::new(Rect::new(cx.min(820.0), 78.0, 2.0, 24.0), 1.0,
                                   accent(), QuadKind::Solid));
            s.texts.push(TextItem::new(PAGE_W - 224.0, 83.0, 200.0, "Enter saves · Esc cancels",
                                       12.0, secondary()).right());
        }
        Some(HeaderPrompt::Confirm(msg)) => {
            s.texts.push(TextItem::new(72.0, 80.0, 560.0, msg, 16.0, primary()).weight(500));
            s.texts.push(TextItem::new(PAGE_W - 224.0, 83.0, 200.0, "Enter confirms · Esc cancels",
                                       12.0, secondary()).right());
        }
        None if query.is_empty() => {
            s.quads.push(Quad::new(Rect::new(72.0, 78.0, 2.0, 24.0), 1.0,
                                   accent(), QuadKind::Solid));
            s.texts.push(TextItem::new(82.0, 80.0, 700.0, sp.placeholder, 16.0,
                                       secondary().with_alpha(0.86)));
        }
        None => {
            s.texts.push(TextItem::new(72.0, 80.0, 760.0, query, 16.0, primary()).weight(500));
        }
    }
    s.quads.push(Quad::new(Rect::new(0.0, 128.0, PAGE_W, 1.0), 0.0,
                           edge_color().with_alpha(matcha_theme::PANEL_HAIRLINE_ALPHA), QuadKind::Hairline));

    let has_detail = page_has_detail(page);
    if has_detail {
        s.quads.push(Quad::new(Rect::new(536.0, 128.0, 1.0, PAGE_FOOTER_Y - 140.0), 0.0,
                               edge_color().with_alpha(matcha_theme::PANEL_HAIRLINE_ALPHA), QuadKind::Hairline));
    }
    if rows.is_empty() {
        // Empty state optically centered in the content area.
        let cy = PAGE_LIST_TOP + 140.0;
        s.texts.push(TextItem::new(24.0, cy, PAGE_W - 48.0, sp.empty_title, 15.0,
                                   primary()).weight(600).center());
        s.texts.push(TextItem::new(24.0, cy + 26.0, PAGE_W - 48.0, sp.empty_subtitle, 13.0,
                                   secondary()).center());
    } else if sp.detail == DetailKind::Grid {
        let visible = page_visible_rows(page);
        let start = page_window_start(page, rows.len(), selected);
        for (vi, row) in rows.iter().skip(start).take(visible).enumerate() {
            let i = start + vi;
            let cell = emoji_cell_rect(vi);
            if i == selected {
                s.quads.push(Quad::new(cell, 14.0, Color::hex(0xffffff, matcha_theme::PANEL_SELECTION_ALPHA),
                                       QuadKind::Selection));
            }
            let glyph = row.copy_text.as_deref().unwrap_or("");
            // 36px glyph optically centered in the 56px cell.
            s.texts.push(TextItem::new(cell.x, cell.y + 9.0, cell.w, glyph, 36.0,
                                       primary()).emoji().center());
            if row.pinned {
                s.quads.push(Quad::new(Rect::new(cell.right() - 12.0, cell.y + 8.0, 6.0, 6.0),
                                       3.0, accent(), QuadKind::Dot));
            }
        }
        // Dedicated preview strip shows the selected emoji's full name + category + custom keyword.
        if let Some(row) = rows.get(selected) {
            let name = row.title.split("  ").nth(1).unwrap_or(&row.title);
            let cat = row.detail.iter().find(|(k, _)| k == "Category")
                .map(|(_, v)| v.as_str()).unwrap_or("");
            let kw = row.alias.as_deref().map(|a| format!("  ·  Keyword: {a}")).unwrap_or_default();
            // Preview strip: 30px glyph and 13px label share an
            // optical center line. Emoji ink sits low in its em
            // box, so the glyph rides 11px above the label top and
            // the label drops 3px — baselines read aligned instead
            // of the label floating at the glyph's eye line.
            let preview_y = PAGE_FOOTER_Y - 40.0;
            let glyph = row.copy_text.as_deref().unwrap_or("");
            s.texts.push(TextItem::new(24.0, preview_y - 11.0, 40.0, glyph, 30.0, primary()).emoji());
            s.texts.push(TextItem::new(68.0, preview_y + 3.0, PAGE_W - 92.0,
                                       &trunc(&format!("{name}  ·  {cat}{kw}"), 72),
                                       13.0, primary()).weight(500));
        }
    } else {
        let visible = page_visible_rows(page);
        let start = page_window_start(page, rows.len(), selected);
        let list_w = if has_detail { 500.0 } else { PAGE_W - 24.0 };
        for (vi, row) in rows.iter().skip(start).take(visible).enumerate() {
            let i = start + vi;
            let row_rect = page_row_rect(page, vi);
            let y = row_rect.y;
            if i == selected {
                s.quads.push(Quad::new(row_rect, 12.0,
                                       Color::hex(0xffffff, matcha_theme::PANEL_SELECTION_ALPHA), QuadKind::Selection));
            }
            if row.icon.starts_with("cc-") {
                s.quads.push(Quad::new(Rect::new(24.0, y + 6.0, 32.0, 32.0), 8.0,
                                       Color::hex(0xffffff, 0.14), QuadKind::Solid));
                s.quads.push(Quad::new(Rect::new(24.75, y + 6.75, 30.5, 30.5), 7.25,
                                       Color::hex(0x3a3d3a, 1.0), QuadKind::Solid));
                s.icons.push(IconItem::new(Rect::new(30.0, y + 12.0, 20.0, 20.0),
                                           matcha_shell_ui::favicon::row_icon_path(&row.icon)).tinted(Color::hex(0xe6eae3, 1.0)).headroom(2.0));
            } else {
                if row.icon.starts_with("favicon:") {
                    // Real favicons untouched on a light plate so dark
                    // marks (GitHub) stay legible on dark glass.
                    s.quads.push(Quad::new(Rect::new(24.0, y + 6.0, 32.0, 32.0), 8.0,
                                           Color::hex(0xf2f4ef, 0.92), QuadKind::Solid));
                    s.icons.push(IconItem::new(Rect::new(27.0, y + 9.0, 26.0, 26.0),
                                               matcha_shell_ui::favicon::row_icon_path(&row.icon)).headroom(2.0));
                } else {
                    s.icons.push(IconItem::new(Rect::new(24.0, y + 6.0, 32.0, 32.0),
                                               matcha_shell_ui::favicon::row_icon_path(&row.icon)).headroom(2.0));
                }
            }
            let pin_reserve = if row.pinned { 16.0 } else { 0.0 };
            let content_right = if has_detail { 12.0 + list_w - 14.0 - pin_reserve } else { PAGE_W - 140.0 - pin_reserve };
            let alias_w = row.alias.as_ref()
                .map(|a| (a.chars().count() as f32 * 6.9 + 18.0).max(42.0))
                .unwrap_or(0.0);
            let alias_x = content_right - alias_w;
            let text_right = if alias_w > 0.0 { alias_x - 18.0 } else { content_right };
            let max_title_chars = ((text_right - 68.0) / 7.8).max(8.0) as usize;
            let title = trunc(&row.title, max_title_chars.min(if has_detail { 28 } else { 44 }));
            s.texts.push(TextItem::new(68.0, y + 13.0, (text_right - 68.0).max(60.0),
                                       &title, 14.0, primary()).weight(500).highlight(query));
            let tx = 68.0 + title.chars().count() as f32 * 7.8 + 14.0;
            if !row.subtitle.is_empty() && tx < text_right - 28.0 {
                let avail = text_right - tx;
                let sub = trunc(&row.subtitle, (avail / 6.9).max(4.0) as usize);
                s.texts.push(TextItem::new(tx, y + 14.0, avail.max(20.0), &sub, 13.0, secondary()));
            }
            if let Some(alias) = &row.alias {
                if alias_x >= 68.0 + 40.0 {
                    matcha_render::scene::draw_recessed_chip(
                        &mut s, Rect::new(alias_x, y + 11.0, alias_w, 22.0));
                    s.texts.push(TextItem::new(alias_x, y + 15.0, alias_w, alias, 11.5,
                                               primary().with_alpha(0.84)).weight(500).center());
                }
            }
            if row.pinned {
                s.quads.push(Quad::new(Rect::new(row_rect.right() - 14.0, y + 19.0, 6.0, 6.0),
                                       3.0, accent(), QuadKind::Dot));
            }
            if !has_detail {
                s.texts.push(TextItem::new(PAGE_W - 140.0, y + 14.0, 116.0, &row.kind,
                                           12.0, secondary()).right());
            }
        }
        if has_detail {
            if let Some(row) = rows.get(selected) {
                let dx = 560.0;
                let dw = PAGE_W - 24.0 - dx;
                if row.icon.starts_with("cc-") {
                    s.quads.push(Quad::new(Rect::new(dx, PAGE_LIST_TOP, 48.0, 48.0), 12.0,
                                           Color::hex(0xffffff, 0.14), QuadKind::Solid));
                    s.quads.push(Quad::new(Rect::new(dx + 1.0, PAGE_LIST_TOP + 1.0, 46.0, 46.0), 11.0,
                                           Color::hex(0x3a3d3a, 1.0), QuadKind::Solid));
                    s.icons.push(IconItem::new(Rect::new(dx + 10.0, PAGE_LIST_TOP + 10.0, 28.0, 28.0),
                                               matcha_shell_ui::favicon::row_icon_path(&row.icon)).tinted(Color::hex(0xe6eae3, 1.0)).headroom(2.0));
                } else if row.icon.starts_with("favicon:") {
                    s.quads.push(Quad::new(Rect::new(dx, PAGE_LIST_TOP, 48.0, 48.0), 12.0,
                                           Color::hex(0xf2f4ef, 0.92), QuadKind::Solid));
                    s.icons.push(IconItem::new(Rect::new(dx + 5.0, PAGE_LIST_TOP + 5.0, 38.0, 38.0),
                                               matcha_shell_ui::favicon::row_icon_path(&row.icon)).headroom(2.0));
                } else {
                    s.icons.push(IconItem::new(Rect::new(dx, PAGE_LIST_TOP, 48.0, 48.0),
                                               matcha_shell_ui::favicon::row_icon_path(&row.icon)).headroom(2.0));
                }
                let mut my = match page {
                    PageId::Calculator => {
                        s.texts.push(TextItem::new(dx, PAGE_LIST_TOP + 60.0, dw,
                            &trunc(&row.title, 22), 30.0, primary()).weight(600).mono());
                        PAGE_LIST_TOP + 118.0
                    }
                    PageId::Clipboard if row.icon.starts_with("image-file:") => {
                        s.texts.push(TextItem::new(dx + 60.0, PAGE_LIST_TOP + 14.0, dw - 60.0,
                            &trunc(&row.title, 30), 16.0, primary()).weight(600));
                        // Real image preview, aspect-contained by renderer.
                        let frame = Rect::new(dx, PAGE_LIST_TOP + 60.0, dw, 180.0);
                        module_plain(&mut s, frame, 14.0);
                        s.icons.push(IconItem::new(
                            Rect::new(frame.x + 8.0, frame.y + 8.0, frame.w - 16.0, frame.h - 16.0),
                            matcha_shell_ui::favicon::row_icon_path(&row.icon)).headroom(1.0));
                        PAGE_LIST_TOP + 258.0
                    }
                    PageId::Clipboard => {
                        let preview = row.copy_text.as_deref().unwrap_or(&row.title);
                        let lines = wrap_chars(preview, 36, 5);
                        let mut py = PAGE_LIST_TOP + 60.0;
                        for line in &lines {
                            s.texts.push(TextItem::new(dx, py, dw, line, 14.0, primary()).weight(500));
                            py += 20.0;
                        }
                        (py + 18.0).max(PAGE_LIST_TOP + 118.0)
                    }
                    PageId::Quicklinks => {
                        s.texts.push(TextItem::new(dx, PAGE_LIST_TOP + 60.0, dw,
                            &trunc(&row.title, 34), 16.0, primary()).weight(600));
                        let mut py = PAGE_LIST_TOP + 88.0;
                        if let Some(url) = &row.copy_text {
                            for line in wrap_chars(url, 38, 4) {
                                s.texts.push(TextItem::new(dx, py, dw, &line, 12.5, secondary()).mono());
                                py += 18.0;
                            }
                        }
                        (py + 16.0).max(PAGE_LIST_TOP + 132.0)
                    }
                    PageId::Snippets => {
                        s.texts.push(TextItem::new(dx, PAGE_LIST_TOP + 60.0, dw,
                            &trunc(&row.title, 34), 16.0, primary()).weight(600));
                        let mut py = PAGE_LIST_TOP + 88.0;
                        if let Some(body) = &row.copy_text {
                            for line in wrap_chars(body, 38, 5) {
                                s.texts.push(TextItem::new(dx, py, dw, &line, 13.0, primary()));
                                py += 19.0;
                            }
                        }
                        (py + 16.0).max(PAGE_LIST_TOP + 132.0)
                    }
                    _ => {
                        s.texts.push(TextItem::new(dx, PAGE_LIST_TOP + 60.0, dw,
                            &trunc(&row.title, 34), 16.0, primary()).weight(600));
                        s.texts.push(TextItem::new(dx, PAGE_LIST_TOP + 84.0, dw,
                            &trunc(&row.subtitle, 40), 13.0, secondary()));
                        PAGE_LIST_TOP + 126.0
                    }
                };
                for (k, v) in &row.detail {
                    if my + 28.0 > PAGE_FOOTER_Y - 16.0 { break; }
                    s.texts.push(TextItem::new(dx, my, 108.0, k, 13.0, secondary()));
                    s.texts.push(TextItem::new(dx + 108.0, my, dw - 108.0,
                        &trunc(v, 24), 13.0, primary()).right());
                    s.quads.push(Quad::new(Rect::new(dx, my + 24.0, dw, 1.0), 0.0,
                        edge_color().with_alpha(matcha_theme::PANEL_SUBTLE_HAIRLINE_ALPHA), QuadKind::Hairline));
                    my += 36.0;
                }
            }
        }
    }
    // Slim Raycast footer: compact icon-only menu button left, optional status pill,
    // snugly sized Primary + compact Actions Mod+K pills right.
    let fy = PAGE_FOOTER_Y;
    let (menu_btn, primary_rect, actions_rect) = matcha_render::scene::footer_rects(PAGE_H, sp.primary_action);
    s.quads.push(Quad::new(Rect::new(0.0, fy, PAGE_W, 1.0), 0.0,
                           edge_color().with_alpha(matcha_theme::PANEL_HAIRLINE_ALPHA), QuadKind::Hairline));
    matcha_render::scene::draw_footer_capsule(&mut s, menu_btn, false);
    s.icons.push(IconItem::new(Rect::new(menu_btn.x + 7.0, menu_btn.y + 7.0, 14.0, 14.0),
                               owned_icon("cc-overview.svg")).tinted(primary().with_alpha(0.90)).headroom(2.0));
    let can_act = rows.get(selected)
        .map(|r| page != PageId::Windows || r.controllable)
        .unwrap_or(false);
    if let Some(msg) = status.filter(|m| !m.is_empty()) {
        let right_edge = if can_act { primary_rect.x } else { actions_rect.x };
        let max_w = right_edge - menu_btn.right() - 20.0;
        let tw = (msg.chars().count() as f32 * 6.8 + 20.0).clamp(100.0, max_w.max(100.0));
        let pill = Rect::new(menu_btn.right() + 10.0, menu_btn.y, tw, matcha_render::scene::FOOTER_PILL_H);
        matcha_render::scene::draw_footer_capsule(&mut s, pill, false);
        s.texts.push(TextItem::new(pill.x + 10.0, pill.y + 7.0, pill.w - 20.0,
                                   msg, 11.5, primary().with_alpha(0.92)).weight(500));
    }
    if can_act {
        matcha_render::scene::draw_footer_pill(&mut s, primary_rect, sp.primary_action, "↵", true);
    }
    matcha_render::scene::draw_footer_pill(&mut s, actions_rect, "Actions", "Mod+K", false);
    s
}

// ------------------------------------------------------- calendar page
/// One month-grid cell for the Calendar page (shell computes dates).
#[derive(Clone, Copy, Debug)]
pub struct CalDay {
    pub day: u32,
    pub in_month: bool,
    pub is_today: bool,
    pub has_event: bool,
}
pub const CAL_AGENDA_X: f32 = 448.0;
pub const CAL_AGENDA_W: f32 = PAGE_W - 24.0 - CAL_AGENDA_X;
pub fn calendar_row_rect(vi: usize) -> Rect {
    Rect::new(CAL_AGENDA_X, PAGE_LIST_TOP + vi as f32 * PAGE_ROW_PITCH,
              CAL_AGENDA_W, PAGE_ROW_H)
}
pub fn calendar_row_hit(rows_len: usize, selected: usize, lx: f32, ly: f32) -> Option<usize> {
    let visible = 7usize;
    let start = selected.saturating_sub(visible - 1).min(rows_len.saturating_sub(visible));
    for vi in 0..rows_len.saturating_sub(start).min(visible) {
        if rect_contains(calendar_row_rect(vi), lx, ly) {
            return Some(start + vi);
        }
    }
    None
}

/// Calendar page: month grid left, agenda/source rows right, same
/// header/chips/search/footer geometry as every launcher page.
/// Glass 0.68 single slab, card wash only on the month module.
#[allow(clippy::too_many_arguments)]
pub fn calendar_page(
    rows: &[PageRow],
    selected: usize,
    query: &str,
    filter_idx: usize,
    solid: bool,
    prompt: Option<HeaderPrompt<'_>>,
    status: Option<&str>,
    month_label: &str,
    days: &[CalDay],
    source_label: &str,
) -> Surface {
    let sp = spec(PageId::Calendar);
    calendar_page_with_empty(
        rows, selected, query, filter_idx, solid, prompt, status,
        month_label, days, source_label, (sp.empty_title, sp.empty_subtitle),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn calendar_page_with_empty(
    rows: &[PageRow],
    selected: usize,
    query: &str,
    filter_idx: usize,
    solid: bool,
    prompt: Option<HeaderPrompt<'_>>,
    status: Option<&str>,
    month_label: &str,
    days: &[CalDay],
    source_label: &str,
    empty: (&str, &str),
) -> Surface {
    let sp = spec(PageId::Calendar);
    let panel = Rect::new(0.0, 0.0, PAGE_W, PAGE_H);
    let mut s = Surface { logical_size: (PAGE_W, PAGE_H), exclusive_zone: -1,
        input_regions: vec![panel], ..Default::default() };
    if !solid { s.blur_regions.push(panel); }
    s.quads.push(Quad::new(panel, 24.0, glass_color(solid), QuadKind::Glass));
    s.quads.push(Quad::rim(panel, 24.0, 1.0, Color::hex(0xffffff, matcha_theme::PANEL_RIM_ALPHA)));
    s.quads.push(Quad::new(Rect::new(24.0, 22.0, 32.0, 32.0), 16.0,
                           Color::hex(0xffffff, 0.07), QuadKind::Dot));
    s.texts.push(TextItem::new(24.0, 28.0, 32.0, "\u{2190}", 15.0, secondary()).center());
    s.texts.push(TextItem::new(68.0, 27.0, 320.0, sp.title, 17.0, primary()).weight(600));
    for (i, (chip, label)) in chip_rects(PageId::Calendar).iter().zip(sp.filters).enumerate() {
        let on = i == filter_idx;
        s.quads.push(Quad::new(*chip, 14.0,
            Color::hex(0xffffff, if on { 0.14 } else { 0.055 }), QuadKind::Solid));
        s.texts.push(TextItem::new(chip.x, chip.y + 7.0, chip.w, label, 12.5,
            if on { primary() } else { secondary() }).weight(500).center());
    }
    let field = Rect::new(24.0, 68.0, PAGE_W - 48.0, 44.0);
    s.quads.push(Quad::new(field, 14.0, Color::hex(0xffffff, 0.06), QuadKind::Solid));
    s.icons.push(IconItem::new(Rect::new(40.0, 80.0, 20.0, 20.0),
                               owned_icon("launcher-search.svg")).headroom(2.0));
    match prompt {
        Some(HeaderPrompt::Edit(label_prompt, buffer)) => {
            let label = format!("{label_prompt}: {buffer}");
            s.texts.push(TextItem::new(72.0, 80.0, 700.0, &label, 16.0, primary()).weight(500));
        }
        Some(HeaderPrompt::Confirm(msg)) => {
            s.texts.push(TextItem::new(72.0, 80.0, 700.0, msg, 16.0, primary()).weight(500));
        }
        None if query.is_empty() => {
            s.quads.push(Quad::new(Rect::new(72.0, 78.0, 2.0, 24.0), 1.0,
                                   accent(), QuadKind::Solid));
            s.texts.push(TextItem::new(82.0, 80.0, 700.0, sp.placeholder, 16.0,
                                       secondary().with_alpha(0.86)));
        }
        None => {
            s.texts.push(TextItem::new(72.0, 80.0, 760.0, query, 16.0, primary()).weight(500));
        }
    }
    s.quads.push(Quad::new(Rect::new(0.0, 128.0, PAGE_W, 1.0), 0.0,
                           edge_color().with_alpha(matcha_theme::PANEL_HAIRLINE_ALPHA), QuadKind::Hairline));
    // Month module.
    let module_rect = Rect::new(24.0, PAGE_LIST_TOP, 400.0, 336.0);
    module_plain(&mut s, module_rect, 18.0);
    s.texts.push(TextItem::new(44.0, PAGE_LIST_TOP + 16.0, 300.0, month_label, 16.0, primary()).weight(600));
    s.texts.push(TextItem::new(44.0, PAGE_LIST_TOP + 42.0, 360.0, source_label, 12.0, secondary()));
    let grid_x = 44.0;
    let grid_y = PAGE_LIST_TOP + 74.0;
    let cell_w = 360.0 / 7.0;
    for (i, wd) in ["S", "M", "T", "W", "T", "F", "S"].iter().enumerate() {
        s.texts.push(TextItem::new(grid_x + i as f32 * cell_w, grid_y, cell_w, wd, 11.0,
                                   secondary()).weight(600).center());
    }
    for (i, d) in days.iter().take(42).enumerate() {
        let cx = grid_x + (i % 7) as f32 * cell_w;
        let cy = grid_y + 24.0 + (i / 7) as f32 * 38.0;
        if d.is_today {
            s.quads.push(Quad::new(Rect::new(cx + cell_w / 2.0 - 15.0, cy - 3.0, 30.0, 30.0),
                                   15.0, accent(), QuadKind::Dot));
        }
        let color = if d.is_today {
            Color::hex(0x141a10, 1.0)
        } else if d.in_month {
            primary()
        } else {
            secondary().with_alpha(0.45)
        };
        s.texts.push(TextItem::new(cx, cy + 3.0, cell_w, &d.day.to_string(), 13.0, color)
            .weight(if d.is_today { 600 } else { 500 }).center());
        if d.has_event && !d.is_today {
            s.quads.push(Quad::new(
                Rect::new(cx + cell_w / 2.0 - 2.5, cy + 24.0, 5.0, 5.0),
                2.5, accent(), QuadKind::Dot));
        }
    }
    // Agenda rows.
    if rows.is_empty() {
        let cy = PAGE_LIST_TOP + 120.0;
        s.texts.push(TextItem::new(CAL_AGENDA_X, cy, CAL_AGENDA_W, empty.0, 15.0,
                                   primary()).weight(600).center());
        s.texts.push(TextItem::new(CAL_AGENDA_X, cy + 26.0, CAL_AGENDA_W, empty.1, 13.0,
                                   secondary()).center());
    } else {
        let visible = 7usize;
        let start = selected.saturating_sub(visible - 1).min(rows.len().saturating_sub(visible));
        for (vi, row) in rows.iter().skip(start).take(visible).enumerate() {
            let i = start + vi;
            let r = calendar_row_rect(vi);
            if i == selected {
                s.quads.push(Quad::new(r, 12.0,
                    Color::hex(0xffffff, matcha_theme::PANEL_SELECTION_ALPHA), QuadKind::Selection));
            }
            s.icons.push(IconItem::new(Rect::new(r.x + 12.0, r.y + 6.0, 32.0, 32.0),
                                       matcha_shell_ui::favicon::row_icon_path(&row.icon)).headroom(2.0));
            s.texts.push(TextItem::new(r.x + 56.0, r.y + 6.0, r.w - 68.0,
                                       &trunc(&row.title, 36), 14.0, primary()).weight(500));
            s.texts.push(TextItem::new(r.x + 56.0, r.y + 25.0, r.w - 68.0,
                                       &trunc(&row.subtitle, 44), 12.5, secondary()));
        }
    }
    // Footer (shared slim geometry).
    let fy = PAGE_FOOTER_Y;
    let (menu_btn, primary_rect, actions_rect) = matcha_render::scene::footer_rects(PAGE_H, sp.primary_action);
    s.quads.push(Quad::new(Rect::new(0.0, fy, PAGE_W, 1.0), 0.0,
                           edge_color().with_alpha(matcha_theme::PANEL_HAIRLINE_ALPHA), QuadKind::Hairline));
    matcha_render::scene::draw_footer_capsule(&mut s, menu_btn, false);
    s.icons.push(IconItem::new(Rect::new(menu_btn.x + 7.0, menu_btn.y + 7.0, 14.0, 14.0),
                               owned_icon("cc-overview.svg")).tinted(primary().with_alpha(0.90)).headroom(2.0));
    if let Some(msg) = status.filter(|m| !m.is_empty()) {
        let right_edge = if rows.get(selected).is_some() { primary_rect.x } else { actions_rect.x };
        let max_w = right_edge - menu_btn.right() - 20.0;
        let tw = (msg.chars().count() as f32 * 6.8 + 20.0).clamp(100.0, max_w.max(100.0));
        let pill = Rect::new(menu_btn.right() + 10.0, menu_btn.y, tw, matcha_render::scene::FOOTER_PILL_H);
        matcha_render::scene::draw_footer_capsule(&mut s, pill, false);
        s.texts.push(TextItem::new(pill.x + 10.0, pill.y + 7.0, pill.w - 20.0,
                                   &trunc(msg, 64), 11.5, primary().with_alpha(0.92)).weight(500));
    }
    if rows.get(selected).is_some() {
        matcha_render::scene::draw_footer_pill(&mut s, primary_rect, sp.primary_action, "↵", true);
    }
    matcha_render::scene::draw_footer_pill(&mut s, actions_rect, "Actions", "Mod+K", false);
    s
}


// ------------------------------------------------- notification banners
use matcha_shell_ui::notifications::RichNotification;

pub const BANNER_W: f32 = 380.0;
pub const BANNER_CARD_H: f32 = 84.0;
pub const BANNER_ACTION_H: f32 = 36.0;
pub const BANNER_GAP: f32 = 10.0;
pub const BANNER_MAX: usize = 3;
/// History panel card width (380 panel, 16px pads) and body wrap:
/// banners show up to 2 body lines, history up to 3, card height
/// grows from the wrapped line count instead of truncating at
/// one line.
pub const HISTORY_CARD_W: f32 = 348.0;
pub const BANNER_BODY_LINES: usize = 2;
pub const HISTORY_BODY_LINES: usize = 3;
const BODY_LINE_H: f32 = 16.0;

/// Word-wrap a notification body to `max_lines` at the card's text
/// width (12.5px body, ~6px/char). Explicit newlines start a new
/// line; overflow ends the last line with an ellipsis.
pub fn wrap_notification_body(
    body: &str,
    text_w: f32,
    max_lines: usize,
) -> Vec<String> {
    let max_chars = ((text_w / 6.0).floor() as usize).max(8);
    let mut lines: Vec<String> = Vec::new();
    let mut truncated = false;
    'outer: for para in body.split('\n') {
        let mut line = String::new();
        for word in para.split_whitespace() {
            // Hard-split words longer than a whole line.
            let mut rest = word;
            loop {
                let room = max_chars.saturating_sub(
                    line.chars().count() + usize::from(!line.is_empty()));
                if line.is_empty() && rest.chars().count() > max_chars {
                    let cut: String = rest.chars().take(max_chars).collect();
                    rest = &rest[cut.len()..];
                    lines.push(cut);
                    if lines.len() >= max_lines {
                        truncated = true;
                        break 'outer;
                    }
                    continue;
                }
                if rest.chars().count() <= room {
                    if !line.is_empty() {
                        line.push(' ');
                    }
                    line.push_str(rest);
                    break;
                }
                if line.is_empty() {
                    break;
                }
                lines.push(std::mem::take(&mut line));
                if lines.len() >= max_lines {
                    truncated = true;
                    break 'outer;
                }
            }
        }
        if !line.is_empty() {
            lines.push(line);
            if lines.len() >= max_lines {
                // More paragraphs may follow; mark truncated only
                // if unconsumed text remains.
                truncated = body.split('\n').count() > lines.len();
                break;
            }
        }
    }
    if truncated {
        if let Some(last) = lines.last_mut() {
            let keep: String =
                last.chars().take(max_chars.saturating_sub(1)).collect();
            *last = format!("{}…", keep.trim_end());
        }
    }
    lines.truncate(max_lines);
    lines
}

fn notification_card_h(n: &RichNotification, card_w: f32, max_lines: usize) -> f32 {
    let text_w = card_w - 64.0 - 48.0;
    let lines = wrap_notification_body(&n.body, text_w, max_lines).len();
    let content = if lines <= 1 {
        BANNER_CARD_H
    } else {
        52.0 + lines as f32 * BODY_LINE_H + 14.0
    };
    if n.buttons().is_empty() { content } else { content + BANNER_ACTION_H }
}

pub fn banner_card_h(n: &RichNotification) -> f32 {
    notification_card_h(n, BANNER_W, BANNER_BODY_LINES)
}
pub fn history_card_h(n: &RichNotification) -> f32 {
    notification_card_h(n, HISTORY_CARD_W, HISTORY_BODY_LINES)
}
pub fn banner_stack_h(items: &[RichNotification]) -> f32 {
    let shown = items.iter().take(BANNER_MAX);
    let mut h = 0.0;
    for (i, n) in shown.enumerate() {
        if i > 0 { h += BANNER_GAP; }
        h += banner_card_h(n);
    }
    h
}
pub fn banner_card_rect(items: &[RichNotification], idx: usize) -> Option<Rect> {
    let mut y = 0.0;
    for (i, n) in items.iter().take(BANNER_MAX).enumerate() {
        let h = banner_card_h(n);
        if i == idx {
            return Some(Rect::new(0.0, y, BANNER_W, h));
        }
        y += h + BANNER_GAP;
    }
    None
}
/// Action button rects inside a banner card (right-aligned pills).
/// Total width is clamped to the card's inner width (16px pads):
/// three long labels shrink proportionally instead of overflowing
/// the left edge; labels truncate to the shrunk pill in draw.
pub fn banner_button_rects(n: &RichNotification, card: Rect) -> Vec<(String, Rect)> {
    let buttons = n.buttons();
    let mut widths: Vec<f32> = buttons.iter()
        .map(|(_, label)| (label.chars().count() as f32 * 7.0 + 28.0).clamp(72.0, 150.0))
        .collect();
    let gaps = widths.len().saturating_sub(1) as f32 * 8.0;
    let available = (card.w - 32.0 - gaps).max(0.0);
    let sum: f32 = widths.iter().sum();
    if sum > available && sum > 0.0 {
        let scale = available / sum;
        for w in &mut widths {
            *w *= scale;
        }
    }
    let total: f32 = widths.iter().sum::<f32>() + gaps;
    let mut x = card.right() - 16.0 - total;
    let y = card.bottom() - BANNER_ACTION_H + 2.0;
    buttons.iter().zip(widths.drain(..)).map(|((key, _), w)| {
        let r = Rect::new(x, y, w, 28.0);
        x += w + 8.0;
        (key.clone(), r)
    }).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BannerHit {
    Body(u64),
    Action(u64, String),
    Dismiss(u64),
}
pub fn banner_hit(items: &[RichNotification], x: f32, y: f32) -> Option<BannerHit> {
    for (i, n) in items.iter().take(BANNER_MAX).enumerate() {
        let card = banner_card_rect(items, i)?;
        if x < card.x || x > card.right() || y < card.y || y > card.bottom() {
            continue;
        }
        // Close button top-right 24px circle.
        let close = Rect::new(card.right() - 36.0, card.y + 10.0, 24.0, 24.0);
        if x >= close.x && x <= close.right() && y >= close.y && y <= close.bottom() {
            return Some(BannerHit::Dismiss(n.id));
        }
        for (key, r) in banner_button_rects(n, card) {
            if x >= r.x && x <= r.right() && y >= r.y && y <= r.bottom() {
                return Some(BannerHit::Action(n.id, key));
            }
        }
        return Some(BannerHit::Body(n.id));
    }
    None
}

/// Real app icon for a notification: absolute path / file URI as-is,
/// theme name through the system icon roots, else neutral owned glyph.
/// Never a redraw of the app's brand.
pub fn notification_icon_path(app_icon: &str) -> PathBuf {
    let icon = app_icon.trim();
    if let Some(path) = icon.strip_prefix("file://") {
        let p = PathBuf::from(path);
        if p.is_file() { return p; }
    }
    if icon.starts_with('/') {
        let p = PathBuf::from(icon);
        if p.is_file() { return p; }
    }
    if !icon.is_empty() {
        if let Some((p, _)) = matcha_shell_ui::menubar::resolve_themed_icon_in(
            icon, "", &matcha_shell_ui::menubar::default_icon_roots())
        {
            return p;
        }
    }
    owned_icon("settings-notifications.svg")
}

fn draw_notification_card(
    s: &mut Surface,
    n: &RichNotification,
    card: Rect,
    solid: bool,
    selected: bool,
    max_body_lines: usize,
) {
    // Glass 0.68 slab per card (Raycast calibration), rim, shadow-ish
    // contact quad below. Critical gets an accent edge, not a redraw.
    s.quads.push(Quad::new(Rect::new(card.x, card.y + 2.0, card.w, card.h),
                           20.0, Color::hex(0x000000, 0.28), QuadKind::Solid));
    s.quads.push(Quad::new(card, 20.0, glass_color(solid), QuadKind::Glass));
    s.quads.push(Quad::rim(card, 20.0, 1.0,
        Color::hex(0xffffff, matcha_theme::PANEL_RIM_ALPHA)));
    if selected {
        s.quads.push(Quad::new(card, 20.0,
            Color::hex(0xffffff, matcha_theme::PANEL_SELECTION_ALPHA),
            QuadKind::Selection));
    }
    if n.is_critical() {
        s.quads.push(Quad::new(Rect::new(card.x, card.y + 14.0, 3.0, card.h - 28.0),
                               1.5, Color::hex(0xec877d, 0.95), QuadKind::Solid));
    }
    s.icons.push(IconItem::new(
        Rect::new(card.x + 16.0, card.y + 16.0, 36.0, 36.0),
        notification_icon_path(&n.app_icon)).headroom(2.0));
    // App name + relative urgency label, symmetric 16px pads; close
    // circle reserves the right 48px so text never runs under it.
    let text_x = card.x + 64.0;
    let text_w = card.w - 64.0 - 48.0;
    s.texts.push(TextItem::new(text_x, card.y + 13.0, text_w,
                               &trunc(&n.app, (text_w / 6.4) as usize),
                               12.0, secondary()).weight(600));
    s.texts.push(TextItem::new(text_x, card.y + 31.0, text_w,
                               &trunc(&n.title, (text_w / 7.4) as usize),
                               14.0, primary()).weight(600));
    for (i, line) in wrap_notification_body(&n.body, text_w, max_body_lines)
        .iter().enumerate()
    {
        s.texts.push(TextItem::new(
            text_x, card.y + 52.0 + i as f32 * BODY_LINE_H, text_w,
            line, 12.5, secondary()));
    }
    let close = Rect::new(card.right() - 36.0, card.y + 10.0, 24.0, 24.0);
    s.quads.push(Quad::new(close, 12.0, Color::hex(0xffffff, 0.08), QuadKind::Dot));
    s.texts.push(TextItem::new(close.x, close.y + 4.0, close.w, "\u{00d7}",
                               14.0, secondary()).weight(600).center());
    for ((_, label), (_, r)) in n.buttons().iter().zip(banner_button_rects(n, card)) {
        matcha_render::scene::draw_footer_capsule(s, r, false);
        let label_chars = (((r.w - 20.0) / 6.6).floor() as usize).max(3);
        s.texts.push(TextItem::new(r.x, r.y + 7.0, r.w,
                                   &trunc(label, label_chars),
                                   12.0, primary()).weight(600).center());
    }
}

/// Freedesktop banner stack (top-right layer surface in main.rs).
/// Input regions are the cards only; the rest is click-through.
pub fn notification_banners(items: &[RichNotification], solid: bool) -> Surface {
    let h = banner_stack_h(items).max(1.0);
    let mut s = Surface {
        logical_size: (BANNER_W, h),
        exclusive_zone: -1,
        ..Default::default()
    };
    for (i, n) in items.iter().take(BANNER_MAX).enumerate() {
        let card = banner_card_rect(items, i).unwrap();
        if !solid {
            s.blur_regions.push(card);
        }
        s.input_regions.push(card);
        draw_notification_card(&mut s, n, card, solid, false, BANNER_BODY_LINES);
    }
    s
}

/// Rich notifications panel: same cards in the 380x560 history panel,
/// DND pill, footer pills (translucent capsules, symmetric pads).
pub fn notifications_rich(
    items: &[RichNotification],
    dnd: bool,
    selected: usize,
    solid: bool,
    prompt: Option<HeaderPrompt<'_>>,
    status: Option<&str>,
) -> Surface {
    let (w, h) = (380.0, 560.0);
    let mut s = panel_surface(w, h, solid, 24.0);
    header(&mut s, "Notifications", w);
    if dnd {
        let pill = Rect::new(w - 92.0, 18.0, 68.0, 24.0);
        s.quads.push(Quad::new(pill, 12.0, accent().with_alpha(0.85), QuadKind::Solid));
        s.texts.push(TextItem::new(pill.x, pill.y + 5.0, pill.w, "Focus", 11.5,
                                   Color::hex(0x1c2018, 1.0)).weight(600).center());
    }
    let mut y = 60.0;
    if let Some(HeaderPrompt::Confirm(msg)) = prompt {
        let box_r = Rect::new(16.0, y, w - 32.0, 62.0);
        s.quads.push(Quad::new(box_r, 14.0, Color::hex(0xec877d, 0.16), QuadKind::Solid));
        s.texts.push(TextItem::new(box_r.x + 14.0, box_r.y + 10.0, box_r.w - 28.0,
                                   &trunc(msg, 42), 13.0, Color::hex(0xec877d, 1.0)).weight(600));
        s.texts.push(TextItem::new(box_r.x + 14.0, box_r.y + 34.0, box_r.w - 28.0,
                                   "Enter confirms · Esc cancels", 12.0, secondary()));
        y += 74.0;
    } else if let Some(msg) = status.filter(|m| !m.is_empty()) {
        let box_r = Rect::new(16.0, y, w - 32.0, 34.0);
        s.quads.push(Quad::new(box_r, 12.0, Color::hex(0xffffff, 0.08), QuadKind::Solid));
        s.texts.push(TextItem::new(box_r.x + 12.0, box_r.y + 9.0, box_r.w - 24.0,
                                   &trunc(msg, 44), 12.0, primary().with_alpha(0.92)).weight(500));
        y += 44.0;
    }
    if items.is_empty() {
        s.texts.push(TextItem::new(24.0, y + 8.0, w - 48.0, "No notifications", 14.0, secondary()));
        s.texts.push(TextItem::new(24.0, y + 32.0, w - 48.0,
            if dnd { "Focus is on; new ones land here quietly" }
            else { "New notifications land here" }, 12.5, secondary()));
    }
    for (i, n) in items.iter().enumerate() {
        let card_h = history_card_h(n);
        if y + card_h > h - 56.0 { break; }
        let card = Rect::new(16.0, y, w - 32.0, card_h);
        draw_notification_card(&mut s, n, card, solid, i == selected, HISTORY_BODY_LINES);
        y += card_h + 10.0;
    }
    // Footer translucent pills: menu mark left, actions right.
    let fy = h - matcha_render::scene::FOOTER_BAR_H;
    s.quads.push(Quad::new(Rect::new(0.0, fy, w, 1.0), 0.0,
        edge_color().with_alpha(matcha_theme::PANEL_HAIRLINE_ALPHA), QuadKind::Hairline));
    let (menu_btn, primary_rect, actions_rect) =
        matcha_render::scene::footer_rects(h, "Dismiss");
    // footer_rects is page-width based; re-anchor to this panel width.
    let menu_btn = Rect::new(16.0, menu_btn.y, menu_btn.w, menu_btn.h);
    let actions_rect = Rect::new(w - 16.0 - actions_rect.w, actions_rect.y,
                                 actions_rect.w, actions_rect.h);
    let primary_rect = Rect::new(actions_rect.x - 8.0 - primary_rect.w,
                                 primary_rect.y, primary_rect.w, primary_rect.h);
    matcha_render::scene::draw_footer_capsule(&mut s, menu_btn, false);
    s.icons.push(IconItem::new(Rect::new(menu_btn.x + 7.0, menu_btn.y + 7.0, 14.0, 14.0),
        owned_icon("cc-overview.svg")).tinted(primary().with_alpha(0.90)).headroom(2.0));
    if !items.is_empty() {
        matcha_render::scene::draw_footer_pill(&mut s, primary_rect, "Dismiss", "↵", true);
    }
    matcha_render::scene::draw_footer_pill(&mut s, actions_rect, "Actions", "Mod+K", false);
    s
}

// ------------------------------------------------------ screenshot UI
use surfaces_core::screenshot::{
    toolbar_rect, toolbar_segments, CaptureDestination, CaptureMode,
    CaptureOptions, Region,
};
fn rr(r: surfaces_core::geometry::Rect) -> Rect {
    Rect::new(r.x, r.y, r.w, r.h)
}

/// Full-surface screenshot UI: dim + region selection + centered
/// glass toolbar (0.68, footer-pill grammar, symmetric segments).
pub fn screenshot_ui(
    opts: &CaptureOptions,
    region: Option<Region>,
    surf_w: f32,
    surf_h: f32,
    solid: bool,
    status: Option<&str>,
) -> Surface {
    let mut s = Surface {
        logical_size: (surf_w, surf_h),
        exclusive_zone: -1,
        input_regions: vec![Rect::new(0.0, 0.0, surf_w, surf_h)],
        ..Default::default()
    };
    let dim = Color::hex(0x000000, 0.38);
    match region {
        Some(r) => {
            let r = r.clamp_to(surf_w, surf_h);
            // Four dim rects around the selection (hole stays clear).
            for q in [
                Rect::new(0.0, 0.0, surf_w, r.y),
                Rect::new(0.0, r.y + r.h, surf_w, surf_h - r.y - r.h),
                Rect::new(0.0, r.y, r.x, r.h),
                Rect::new(r.x + r.w, r.y, surf_w - r.x - r.w, r.h),
            ] {
                if q.w > 0.0 && q.h > 0.0 {
                    s.quads.push(Quad::new(q, 0.0, dim, QuadKind::Solid));
                }
            }
            s.quads.push(Quad::rim(rr(r.rect()), 2.0, 1.5, primary().with_alpha(0.95)));
            for handle in r.handles() {
                s.quads.push(Quad::new(rr(handle), 3.0, primary(), QuadKind::Solid));
                s.quads.push(Quad::rim(rr(handle), 3.0, 1.0,
                    Color::hex(0x000000, 0.35)));
            }
            // Size pill centered above the selection (below if no room).
            let label = r.size_label();
            let pw = label.chars().count() as f32 * 7.2 + 24.0;
            let px = (r.x + r.w / 2.0 - pw / 2.0).clamp(8.0, (surf_w - pw - 8.0).max(8.0));
            let py = if r.y >= 44.0 { r.y - 40.0 } else { r.y + r.h + 12.0 };
            let pill = Rect::new(px, py, pw, 28.0);
            s.quads.push(Quad::new(pill, 14.0, glass_color(solid), QuadKind::Glass));
            s.quads.push(Quad::rim(pill, 14.0, 1.0,
                Color::hex(0xffffff, matcha_theme::PANEL_RIM_ALPHA)));
            s.texts.push(TextItem::new(pill.x, pill.y + 7.0, pill.w, &label,
                                       12.0, primary()).weight(600).mono().center());
        }
        None => {
            s.quads.push(Quad::new(Rect::new(0.0, 0.0, surf_w, surf_h),
                                   0.0, dim, QuadKind::Solid));
            if opts.mode == CaptureMode::Region {
                let hint = "Drag to select a region";
                let pw = hint.chars().count() as f32 * 7.4 + 32.0;
                let pill = Rect::new((surf_w - pw) / 2.0, 48.0, pw, 32.0);
                s.quads.push(Quad::new(pill, 16.0, glass_color(solid), QuadKind::Glass));
                s.quads.push(Quad::rim(pill, 16.0, 1.0,
                    Color::hex(0xffffff, matcha_theme::PANEL_RIM_ALPHA)));
                s.texts.push(TextItem::new(pill.x, pill.y + 8.0, pill.w, hint,
                                           13.0, primary()).weight(500).center());
            }
        }
    }
    // Toolbar.
    let bar = toolbar_rect(surf_w, surf_h);
    if !solid {
        s.blur_regions.push(rr(bar));
    }
    s.quads.push(Quad::new(Rect::new(bar.x, bar.y + 2.0, bar.w, bar.h),
                           22.0, Color::hex(0x000000, 0.30), QuadKind::Solid));
    s.quads.push(Quad::new(rr(bar), 22.0, glass_color(solid), QuadKind::Glass));
    s.quads.push(Quad::rim(rr(bar), 22.0, 1.0,
        Color::hex(0xffffff, matcha_theme::PANEL_RIM_ALPHA)));
    for (label, r) in toolbar_segments(bar) {
        let r = rr(r);
        let selected = match label {
            "Full Screen" => opts.mode == CaptureMode::FullScreen,
            "Region" => opts.mode == CaptureMode::Region,
            "Window" => opts.mode == CaptureMode::Window,
            "Copy" => opts.destination == CaptureDestination::Copy,
            "Save" => opts.destination == CaptureDestination::Save,
            "Copy + Save" => opts.destination == CaptureDestination::CopyAndSave,
            "Delay" => opts.delay_secs > 0,
            _ => false,
        };
        if label == "Capture" {
            s.quads.push(Quad::new(r, 14.0, accent(), QuadKind::Solid));
            s.texts.push(TextItem::new(r.x, r.y + 13.0, r.w, "Capture",
                                       13.5, Color::hex(0x1c2018, 1.0))
                         .weight(700).center());
            continue;
        }
        if selected {
            s.quads.push(Quad::new(r, 14.0,
                Color::hex(0xffffff, matcha_theme::PANEL_SELECTION_ALPHA + 0.05),
                QuadKind::Selection));
        }
        matcha_render::scene::draw_footer_capsule(&mut s, r, selected);
        let text = if label == "Delay" { opts.delay_label() } else { label.to_string() };
        s.texts.push(TextItem::new(r.x, r.y + 13.0, r.w, &text, 12.5,
            if selected { primary() } else { secondary() }).weight(600).center());
    }
    if let Some(msg) = status.filter(|m| !m.is_empty()) {
        let pw = (msg.chars().count() as f32 * 7.0 + 28.0).min(surf_w - 32.0);
        let pill = Rect::new((surf_w - pw) / 2.0, bar.y - 44.0, pw, 30.0);
        s.quads.push(Quad::new(pill, 15.0, glass_color(solid), QuadKind::Glass));
        s.quads.push(Quad::rim(pill, 15.0, 1.0,
            Color::hex(0xffffff, matcha_theme::PANEL_RIM_ALPHA)));
        s.texts.push(TextItem::new(pill.x, pill.y + 8.0, pill.w,
                                   &trunc(msg, 90), 12.0, primary())
                     .weight(500).center());
    }
    s
}

/// Toolbar segment hit: label of the segment under the point.
pub fn screenshot_toolbar_hit(
    surf_w: f32,
    surf_h: f32,
    x: f32,
    y: f32,
) -> Option<&'static str> {
    let bar = toolbar_rect(surf_w, surf_h);
    toolbar_segments(bar).into_iter()
        .find(|(_, r)| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h)
        .map(|(label, _)| label)
}

#[cfg(test)]
mod page_scene_tests {
    use super::*;
    use matcha_launcher_extras::pages::{rows_for, PageData, PageStore};

    #[test]
    fn menu_scrolls_to_last_action_above_footer() {
        let actions: Vec<_> = (0..12).map(|i| Action::simple("primary", format!("Item {i}"), None)).collect();
        let s = modk_menu(&actions, 11, PAGE_W, PAGE_H, false);
        assert_eq!(s.icons.len(), 8);
        assert!(s.texts.iter().any(|t| t.text == "Item 11"));
        assert!(s.input_regions[0].bottom() <= PAGE_FOOTER_Y - 12.0);
        assert_eq!(s.quads.iter().filter(|q| q.kind == QuadKind::Selection).count(), 1);
    }

    #[test]
    fn menu_shows_exact_eight_and_handles_empty() {
        let actions: Vec<_> = (0..8).map(|i| Action::simple("primary", format!("Act {i}"), None)).collect();
        let s = modk_menu(&actions, 0, PAGE_W, PAGE_H, false);
        assert_eq!(s.icons.len(), 8);
        assert!(s.texts.iter().any(|t| t.text == "Act 0"));
        assert!(s.texts.iter().any(|t| t.text == "Act 7"));
        assert!(s.input_regions[0].bottom() <= PAGE_FOOTER_Y - 12.0);

        let empty = modk_menu(&[], 0, PAGE_W, PAGE_H, false);
        assert_eq!(empty.icons.len(), 0);
    }

    #[test]
    fn composite_overlay_layers_above_base_for_translucent_glass() {
        let store = PageStore::default();
        let today = matcha_launcher_extras::rows::Today { year: 2026, month: 12, day: 24 };
        let rows = rows_for(PageId::Quicklinks, "", "All", &store, &PageData::default(), today);
        let mut base = launcher_page(PageId::Quicklinks, &rows, 0, "", 0, false, None);
        let base_icons = base.icons.len();
        let actions = matcha_launcher_extras::pages::page_actions(PageId::Quicklinks, rows.first(), &store);
        let overlay = modk_menu(&actions, actions.len() - 1, PAGE_W, PAGE_H, false);
        let ov_icons = overlay.icons.len();
        composite_overlay(&mut base, overlay);
        // Base stays intact underneath so translucent Mod+K glass reveals it softly.
        assert_eq!(base.icons.len(), base_icons);
        assert_eq!(base.overlays.len(), 1);
        assert_eq!(base.overlays[0].icons.len(), ov_icons);
        assert!(!base.overlays[0].blur_regions.is_empty());
        // Footer pill stays visible on base surface.
        assert!(base.texts.iter().any(|t| t.text == "Open Link"));
        assert!(base.texts.iter().any(|t| t.text.contains("Mod+K")));
    }

    #[test]
    fn hit_test_excludes_detail_gutters_gaps_and_empty_slots() {
        // Detail pane (x >= 536) never hits a row even at row Y.
        assert_eq!(page_row_hit(PageId::Functions, 7, 0, 620.0, PAGE_LIST_TOP + 10.0), None);
        // Left gutter (x < 12) and gap between rows (y = 144 + 45) never hit.
        assert_eq!(page_row_hit(PageId::Functions, 7, 0, 4.0, PAGE_LIST_TOP + 10.0), None);
        assert_eq!(page_row_hit(PageId::Functions, 7, 0, 100.0, PAGE_LIST_TOP + 45.0), None);
        // Valid hit inside first row.
        assert_eq!(page_row_hit(PageId::Functions, 7, 0, 100.0, PAGE_LIST_TOP + 10.0), Some(0));
        // Empty slot below actual rows (only 2 rows) never hits.
        assert_eq!(page_row_hit(PageId::Functions, 2, 0, 100.0, PAGE_LIST_TOP + 3.0 * PAGE_ROW_PITCH + 10.0), None);
        // Emoji grid gap between col 0 and col 1 never hits.
        assert_eq!(page_row_hit(PageId::Emoji, 20, 0, 24.0 + EMOJI_CELL + 4.0, PAGE_LIST_TOP + 10.0), None);
        assert_eq!(page_row_hit(PageId::Emoji, 20, 0, 24.0 + 10.0, PAGE_LIST_TOP + 10.0), Some(0));
        // Root layout with 0 widgets shifts favorites up and locks hit-test to draw.
        let lay = matcha_render::scene::root_layout(true, false, 2, 5);
        assert!(!lay.has_widgets);
        assert_eq!(root_row_hit(&lay, 100.0, lay.favs_start_y + 10.0), Some(0));
        assert_eq!(root_row_hit(&lay, 4.0, lay.favs_start_y + 10.0), None);
        assert_eq!(root_row_hit(&lay, 100.0, lay.sugg_start_y + lay.row_h + 1.0), None);
        assert_eq!(root_row_hit(&lay, 100.0, lay.sugg_start_y + 10.0), Some(2));
        // Mod+K layout maps exact menu row rects and rejects outside points.
        let acts: Vec<_> = (0..10).map(|i| Action::simple("primary", format!("Act {i}"), None)).collect();
        let ml = modk_layout(&acts, 9, PAGE_W, PAGE_H);
        assert!(ml.can_scroll_up && !ml.can_scroll_down);
        let (last_i, last_r) = ml.row_rects.last().copied().unwrap();
        assert_eq!(last_i, 9);
        assert!(rect_contains(last_r, last_r.x + 10.0, last_r.y + 10.0));
        assert!(!rect_contains(ml.rect, 100.0, 200.0));
    }

    #[test]
    fn every_page_scene_is_symmetric_glass_with_footer() {
        let mut store = PageStore::default();
        store.snippets.push(matcha_launcher_extras::pages::SnippetEntry::new(
            "s1", "Sig", "sig", "Best", false));
        store.calc.record("2 x 2", "4");
        let data = PageData {
            clipboard: vec![matcha_launcher_extras::pages::ClipEntry::text(
                "1".into(), "hello".into(), false)],
            windows: vec![matcha_launcher_extras::pages::WindowEntry {
                handle_id: Some("w1".into()), app_id: "term".into(), title: "shell".into(),
                minimized: false, activated: true, fullscreen: false }],
            calendar: vec![matcha_launcher_extras::pages::CalendarEntry {
                id: "e1".into(), title: "Dentist".into(), when_label: "Today 2:00 PM".into(),
                source: "Local ICS".into(), location: String::new(), days_from_today: 0 }],
            default_apps: vec![("Browser".into(), "Ardia".into(), "ardia.desktop".into(), "Web".into())],
            ..Default::default()
        };
        let today = matcha_launcher_extras::rows::Today { year: 2026, month: 12, day: 24 };
        for sp in matcha_launcher_extras::pages::PAGES.iter().skip(1) {
            let filter = sp.filters.first().copied().unwrap_or("All");
            let rows = rows_for(sp.id, "", filter, &store, &data, today);
            let s = launcher_page(sp.id, &rows, 0, "", 0, false, None);
            let glass = &s.quads[0];
            assert_eq!(glass.kind, QuadKind::Glass, "{}", sp.title);
            // Raycast calibration (polish round): 0.62 glass + full-panel blur + rim.
            assert!((glass.color.3 - matcha_theme::GLASS_OPACITY).abs() < 1e-6,
                    "{} glass {}", sp.title, matcha_theme::GLASS_OPACITY);
            assert_eq!(glass.radius, 24.0);
            assert_eq!(s.blur_regions, vec![Rect::new(0.0, 0.0, PAGE_W, PAGE_H)]);
            // Chips flush to the right 24px pad; footer pill matches root.
            let chips = chip_rects(sp.id);
            assert!((chips.last().unwrap().right() - (PAGE_W - 24.0)).abs() < 0.01,
                    "{} chips symmetric", sp.title);
            assert!(s.texts.iter().any(|t| t.text == sp.title), "{} title", sp.title);
            assert!(s.texts.iter().any(|t| t.text == sp.primary_action),
                    "{} footer primary", sp.title);
            assert!(s.texts.iter().any(|t| t.text.contains("Mod+K")));
            assert!(!s.texts.iter().any(|t| t.text.contains("Ctrl+K")), "never Ctrl+K");
            // Nothing drawn outside the panel.
            assert!(s.texts.iter().all(|t| t.x >= 0.0 && t.x < PAGE_W && t.y < PAGE_H));
        }
    }

    #[test]
    fn empty_page_shows_spec_empty_state() {
        let s = launcher_page(PageId::Snippets, &[], 0, "", 0, false, None);
        assert!(s.texts.iter().any(|t| t.text == "No snippets yet"));
        assert!(s.texts.iter().any(|t| t.text == "Create one for text you type often"));
    }

    #[test]
    fn status_banner_has_no_fake_caret_or_enter_saves_hint() {
        let s = launcher_page_with_prompt(
            PageId::Snippets, &[], 0, "", 0, false, None, Some("Copy failed (wl-copy unavailable)"),
        );
        assert!(s.texts.iter().any(|t| t.text.contains("Copy failed")));
        assert!(!s.texts.iter().any(|t| t.text.contains("Enter saves")));
    }

    #[test]
    fn notifications_renders_confirmation_prompt_visibly() {
        let items = vec![(1, "Matcha".into(), "Hello".into())];
        let s = notifications_with_prompt(
            &items, false, 0, false,
            Some(HeaderPrompt::Confirm("Clear all notifications?")),
            None,
        );
        assert!(s.texts.iter().any(|t| t.text == "Clear all notifications?"));
        assert!(s.texts.iter().any(|t| t.text.contains("Enter confirms")));
        assert!(!s.texts.iter().any(|t| t.text.contains("Enter saves")));
    }

    #[test]
    fn readonly_window_hides_focus_window_footer() {
        let ro = PageRow {
            id: "window-ro:0".into(),
            title: "Docs".into(),
            subtitle: "ardia · Open".into(),
            kind: "Window".into(),
            icon: "launcher-window.svg".into(),
            alias: None,
            copy_text: None,
            pinned: false,
            controllable: false,
            match_tier: 0,
            detail: Vec::new(),
            score: 0,
        };
        let s = launcher_page(PageId::Windows, &[ro], 0, "", 0, false, None);
        assert!(!s.texts.iter().any(|t| t.text == "Focus Window"));
    }

    #[test]
    fn alias_badges_maintain_minimum_gap_and_consistent_column() {
        let store = PageStore::default();
        let today = matcha_launcher_extras::rows::Today { year: 2026, month: 12, day: 24 };
        let rows = rows_for(PageId::Functions, "", "All", &store, &PageData::default(), today);
        let s = launcher_page(PageId::Functions, &rows, 0, "", 0, false, None);
        // All alias pills must share the exact same right edge (content_right = 498).
        let pill_rights: Vec<f32> = s.quads.iter()
            .filter(|q| q.radius == 11.0 && q.rect.h == 22.0) // capsule alias badge
            .map(|q| q.rect.right())
            .collect();
        assert!(!pill_rights.is_empty());
        for r in &pill_rights {
            assert!((r - pill_rights[0]).abs() < 0.01, "alias badges misaligned: {pill_rights:?}");
        }
    }

    #[test]
    fn control_center_wifi_ethernet_and_keyboard_absent_labels() {
        let mut cc = ControlCenter::default();
        cc.wifi = false;
        cc.wifi_known = true;
        cc.network_state = surfaces_core::control_center::NetworkState::Ethernet;
        cc.keyboard_backlight = None;
        cc.keyboard_state = KeyboardState::Absent;
        cc.controls_live = Some(false);
        let s = control_center(&cc, false);
        assert!(s.texts.iter().any(|t| t.text == "Ethernet"), "must surface Ethernet");
        assert!(!s.texts.iter().any(|t| t.text == "Connected"), "must not fake Wi-Fi Connected");
        assert!(s.texts.iter().any(|t| t.text == "No backlight"), "must surface absent keyboard");
        assert!(s.texts.iter().any(|t| t.text == "Dry-run"), "must surface dry-run mode");
        // Unknown brightness/volume must render Unavailable, never fake 72%/55%.
        assert!(s.texts.iter().filter(|t| t.text == "Unavailable").count() >= 2,
                "unknown sliders must render Unavailable");
        assert!(!s.texts.iter().any(|t| t.text == "72%" || t.text == "55%"),
                "defaults must not masquerade as live readings");
        // Single calibrated panel glass slab (no stacked white slab or full-interior black shadow).
        assert_eq!(s.quads[0].kind, QuadKind::Glass);
        assert!((s.quads[0].color.3 - matcha_theme::GLASS_OPACITY).abs() < 1e-6);
        assert!(!s.quads.iter().any(|q| q.kind == QuadKind::Solid
            && q.color.0 == 0.0 && q.color.1 == 0.0 && q.color.2 == 0.0
            && (q.color.3 - 0.16).abs() < 1e-4
            && q.rect.h > 26.0),
            "must not darken card interiors with full-size 0.16 black shadow");
        assert_eq!(control_center(&cc, true).quads[0].color.3, 1.0, "solid toggle 1.0");

        // Unknown Wi-Fi renders "Unknown" rather than "On"/"Off".
        let unknown_cc = ControlCenter::default();
        let su = control_center(&unknown_cc, false);
        assert!(su.texts.iter().any(|t| t.text == "Unknown"));
        assert!(!su.texts.iter().any(|t| t.text == "On"));
        // Mod+K uses elevated layered glass (MODK_GLASS_OPACITY = 0.82) + hollow rim.
        let mk = modk_menu(&[], 0, PAGE_W, PAGE_H, false);
        let mk_glass = mk.quads.iter().find(|q| q.kind == QuadKind::Glass).unwrap();
        assert!((mk_glass.color.3 - matcha_theme::MODK_GLASS_OPACITY).abs() < 1e-6);
        assert!(mk.quads.iter().any(|q| q.kind == QuadKind::Rim && q.color.3 == matcha_theme::MODK_RIM_ALPHA));
        // Edit Controls surfaces Airplane mode toggle cleanly.
        let ed = control_center_with_state(&cc, false, None, true, None);
        assert!(ed.texts.iter().any(|t| t.text == "Airplane Mode"));
        assert!(ed.texts.iter().any(|t| t.text == "Done"));
    }

    #[test]
    fn session_osd_emoji_geometry_contracts() {
        use surfaces_core::osd::{OsdKind, OsdState, OSD_PAD_X, OSD_W};
        // Session: Lock disabled + honest subtitle, no duplicate Esc
        // while armed, long status truncates inside the panel.
        let mut menu = surfaces_core::session::SessionMenu::default();
        menu.select(4);
        let _ = menu.activate(); // armed Shut Down
        let s = session(&menu, "Brayan", None, false);
        assert!(s.texts.iter().any(|t| t.text == "Unavailable until PAM unlock lands"));
        assert!(!s.texts.iter().any(|t| t.text == "Require password to return"));
        assert_eq!(s.texts.iter().filter(|t| t.text.contains("Esc")).count(), 1,
                   "exactly one Esc hint while armed");
        assert!(s.icons[0].path.ends_with("session-mark.svg"), "bare mark, no tile");
        let long = "Dry-run: loginctl terminate-session 1234567890abcdef (MATCHA_CONTROLS=live to enable)";
        let s2 = session(&surfaces_core::session::SessionMenu::default(),
                         "A very long user name that would overflow the header row",
                         Some(long), false);
        assert!(s2.texts.iter().all(|t| t.x + t.w <= SESSION_W + 0.01),
                "no session text overflows: {:?}",
                s2.texts.iter().map(|t| (t.text.clone(), t.x + t.w)).collect::<Vec<_>>());
        assert!(s2.texts.iter().any(|t| t.text.ends_with('…')), "status truncates");
        // OSD: bar + percent end at the right inset, glyph at left.
        let o = osd(OsdState::new(OsdKind::Volume, 0.68, 1), false);
        let segs: Vec<_> = o.quads.iter().filter(|q| q.rect.h == 7.0).collect();
        assert_eq!(segs.len(), 16);
        assert!((segs.last().unwrap().rect.right() - (OSD_W - OSD_PAD_X)).abs() < 0.01);
        let pct = o.texts.iter().find(|t| t.text == "68%").unwrap();
        assert!((pct.x + pct.w - (OSD_W - OSD_PAD_X)).abs() < 0.01);
        // Emoji: 12x4 grid fills content width exactly, pads 24/24.
        assert_eq!(page_visible_rows(PageId::Emoji), 48);
        assert_eq!(emoji_cell_rect(11).right(), PAGE_W - 24.0);
        assert_eq!(emoji_cell_rect(0).x, 24.0);
        assert!(emoji_cell_rect(47).bottom() < PAGE_FOOTER_Y - 40.0,
                "grid clears preview strip");
    }

    fn rich(actions: Vec<(&str, &str)>, body: &str) -> RichNotification {
        RichNotification {
            id: 7, app: "Chat".into(), title: "Ada".into(),
            body: body.into(), app_icon: String::new(),
            urgency: "normal".into(), arrived_at: 0,
            expires_after: Some(8),
            actions: actions.into_iter()
                .map(|(k, l)| (k.to_string(), l.to_string())).collect(),
            category: String::new(),
        }
    }

    #[test]
    fn banner_three_long_buttons_stay_inside_card() {
        let n = rich(vec![
            ("a", "Open in application"),
            ("b", "Reply with a message"),
            ("c", "Mark as read now"),
        ], "hi");
        for card_w in [BANNER_W, HISTORY_CARD_W] {
            let card = Rect::new(16.0, 0.0, card_w, banner_card_h(&n));
            let rects = banner_button_rects(&n, card);
            assert_eq!(rects.len(), 3);
            for (_, r) in &rects {
                assert!(r.x >= card.x + 16.0 - 0.01,
                        "button overflows left pad: {r:?} card {card:?}");
                assert!(r.right() <= card.right() - 16.0 + 0.01);
            }
            assert!((rects.last().unwrap().1.right()
                     - (card.right() - 16.0)).abs() < 0.01,
                    "right-aligned flush");
            for pair in rects.windows(2) {
                assert!(pair[0].1.right() <= pair[1].1.x, "no overlap");
            }
        }
    }

    #[test]
    fn empty_label_default_is_body_hit_not_button() {
        let n = rich(vec![("default", "")], "hi");
        assert!(n.has_default_action());
        assert!(n.buttons().is_empty(), "default renders no button");
        let items = vec![n];
        assert_eq!(banner_hit(&items, 100.0, 40.0),
                   Some(BannerHit::Body(7)));
    }

    #[test]
    fn history_body_wraps_three_lines_and_card_grows() {
        let body = "the quick brown fox jumps over the lazy dog                     and then keeps running through the whole valley                     until the sun goes down behind the mountains";
        let n = rich(vec![], body);
        let text_w = HISTORY_CARD_W - 64.0 - 48.0;
        let lines = wrap_notification_body(body, text_w, HISTORY_BODY_LINES);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines.iter().all(|l| l.chars().count() <= 39), "{lines:?}");
        assert!(lines[2].ends_with('…'), "overflow marked: {lines:?}");
        assert!(history_card_h(&n) > BANNER_CARD_H,
                "history card grows: {}", history_card_h(&n));
        assert!(banner_card_h(&n) < history_card_h(&n),
                "banner caps at 2 lines");
        // Rendered history surface carries all three wrapped lines.
        let s = notifications_rich(&[n], false, 0, false, None, None);
        for line in &lines {
            assert!(s.texts.iter().any(|t| &t.text == line),
                    "missing wrapped line {line:?}");
        }
        // Short body keeps the original 84px card (proof geometry).
        let short = rich(vec![], "the render looks clean, ship the proof");
        assert_eq!(history_card_h(&short), BANNER_CARD_H);
        assert_eq!(banner_card_h(&short), BANNER_CARD_H);
    }
}
