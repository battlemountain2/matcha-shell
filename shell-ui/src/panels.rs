//! Panel scene builders: control center, notifications, settings,
//! wallpaper, lock, app grid, overview, Mod+K menu.
//!
//! Each builder consumes the merged desktop-surfaces models
//! (surfaces-core / settings-ui / launcher-extras) and emits a
//! renderer `Surface` at the panel's logical size. main.rs offsets
//! it inside the fullscreen catcher surface; blur region is the
//! panel rect only, never the catcher. Glass 0.88, Geist/Maple by
//! token, Matcha-owned icons only for shell surfaces.

use matcha_launcher_extras::grid::AppGrid;
use matcha_launcher_extras::modk::Action;
use matcha_launcher_extras::rows::{extra_row, Row, Today};
use matcha_render::scene::{owned_icon, LauncherRow};
use matcha_render::{edge_color, glass_color, Color, IconItem, Quad, QuadKind, Rect, Surface, TextItem};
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
    if !solid { s.blur_regions.push(panel.inset(3.0)); }
    s.quads.push(Quad::new(panel, radius, glass_color(solid), QuadKind::Glass));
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
        Tile::Wifi => if cc.is_on(tile) { "Connected" } else { "Off" },
        Tile::Bluetooth => if cc.is_on(tile) { "On" } else { "Off" },
        Tile::Focus => if cc.is_on(tile) { "Personal" } else { "Off" },
        Tile::Dark => if cc.is_on(tile) { "On" } else { "Off" },
        Tile::Airplane => if cc.is_on(tile) { "On" } else { "Off" },
    }
}
fn module(s: &mut Surface, r: Rect, radius: f32) {
    // Elevation: soft shadow, 1px specular rim, translucent fill.
    // Glass levels (Brayan: CC had no opacity feel): panel 0.70,
    // modules white 0.10 over it, rim white 0.10.
    s.quads.push(Quad::new(Rect::new(r.x, r.y + 2.0, r.w, r.h), radius, Color::hex(0x000000, 0.20), QuadKind::Solid));
    s.quads.push(Quad::new(r, radius, Color::hex(0xffffff, 0.10), QuadKind::Solid));
    s.quads.push(Quad::new(r.inset(1.0), radius - 1.0, Color::hex(0xffffff, 0.085), QuadKind::Solid));
}
fn glyph_circle(s: &mut Surface, cx: f32, cy: f32, d: f32, icon: &str, on: bool) {
    let r = Rect::new(cx - d / 2.0, cy - d / 2.0, d, d);
    s.quads.push(Quad::new(Rect::new(r.x, r.y + 1.5, d, d), d / 2.0, Color::hex(0x000000, 0.25), QuadKind::Dot));
    // On = matcha accent circle + dark glyph (macOS colored-circle
    // grammar, Matcha identity); off = quiet grey + light glyph.
    s.quads.push(Quad::new(r, d / 2.0, if on { Color::hex(0xa9c98b, 1.0) } else { Color::hex(0xffffff, 0.14) }, QuadKind::Dot));
    let g = d * 0.56;
    let tint = if on { Color::hex(0x141a10, 1.0) } else { Color::hex(0xf4f3ee, 0.92) };
    s.icons.push(IconItem::new(Rect::new(cx - g / 2.0, cy - g / 2.0, g, g), owned_icon(icon)).tinted(tint).headroom(2.0));
}

/// Control center 420x510: macOS pill modules at compact scale,
/// translucent panel glass (0.70 + Umbriel blur) so wallpaper tint
/// actually reads, capsule sliders, media card, Edit Controls.
pub fn control_center(cc: &ControlCenter, solid: bool) -> Surface {
    let l = layout();
    // Custom panel glass: rim + 0.70 alpha (0.88 read as opaque slab).
    let panel = Rect::new(0.0, 0.0, l.panel.w, l.panel.h);
    let mut s = Surface { logical_size: (l.panel.w, l.panel.h),
        exclusive_zone: -1, input_regions: vec![panel], ..Default::default() };
    if !solid { s.blur_regions.push(panel.inset(3.0)); }
    s.quads.push(Quad::new(panel, 28.0, Color::hex(0xffffff, 0.14), QuadKind::Solid));
    let mut glass = glass_color(solid);
    if !solid { glass.3 = 0.70; }
    s.quads.push(Quad::new(panel.inset(1.0), 27.0, glass, QuadKind::Glass));
    for (tile, gr) in &l.tiles {
        let r = Rect::new(gr.x, gr.y, gr.w, gr.h);
        module(&mut s, r, 32.0);
        let on = cc.is_on(*tile);
        glyph_circle(&mut s, r.x + 32.0, r.y + 32.0, 42.0,
                     tile_icon(*tile).file_name().unwrap().to_str().unwrap(), on);
        s.texts.push(TextItem::new(r.x + 64.0, r.y + 14.0, r.w - 72.0, tile.label(), 13.5, primary()).weight(600));
        s.texts.push(TextItem::new(r.x + 64.0, r.y + 35.0, r.w - 72.0, tile_state(cc, *tile), 12.0, secondary()).weight(500));
    }
    // Media card 188x138, transport centers at exact quarters.
    let m = Rect::new(l.media_card.x, l.media_card.y, l.media_card.w, l.media_card.h);
    module(&mut s, m, 24.0);
    s.quads.push(Quad::new(Rect::new(m.x + 14.0, m.y + 14.0, 48.0, 48.0), 12.0, Color::hex(0x8a4a3a, 1.0), QuadKind::Solid));
    s.quads.push(Quad::new(Rect::new(m.x + 14.0, m.y + 38.0, 48.0, 24.0), 12.0, Color::hex(0x2c2f2a, 0.85), QuadKind::Solid));
    s.icons.push(IconItem::new(Rect::new(m.x + 26.0, m.y + 26.0, 24.0, 24.0), owned_icon("cc-media.svg")).tinted(Color::hex(0xf4f3ee, 0.9)).headroom(2.0));
    s.texts.push(TextItem::new(m.x + 74.0, m.y + 22.0, 100.0, "Not Playing", 13.5, primary()).weight(600));
    s.texts.push(TextItem::new(m.x + 74.0, m.y + 42.0, 100.0, &trunc(&cc.sound_output_name, 16), 11.5, secondary()).weight(500));
    for (i, icon) in ["cc-prev.svg", "cc-media.svg", "cc-next.svg"].iter().enumerate() {
        let cx = m.x + 47.0 + i as f32 * 47.0;
        if i == 1 { glyph_circle(&mut s, cx, m.y + 102.0, 38.0, icon, true); }
        else { s.icons.push(IconItem::new(Rect::new(cx - 11.0, m.y + 91.0, 22.0, 22.0), owned_icon(icon)).tinted(secondary()).headroom(2.0)); }
    }
    // Capsule sliders (macOS): label row, 26px capsule, fill + icon
    // inside left, percent inside right. No skinny wire track.
    let slider = |s: &mut Surface, card: surfaces_core::geometry::Rect,
                  track: surfaces_core::geometry::Rect, label: &str, icon: &str, value: f32| {
        let card = Rect::new(card.x, card.y, card.w, card.h);
        module(s, card, 24.0);
        s.texts.push(TextItem::new(card.x + 18.0, card.y + 8.0, 160.0, label, 13.5, primary()).weight(600));
        let track = Rect::new(track.x, track.y, track.w, track.h);
        s.quads.push(Quad::new(track, 13.0, Color::hex(0x000000, 0.28), QuadKind::Solid));
        let fill = slider_fill(surfaces_core::geometry::Rect::new(track.x, track.y, track.w, track.h), value);
        if fill.w > 26.0 {
            s.quads.push(Quad::new(Rect::new(fill.x, fill.y, fill.w, fill.h), 13.0,
                                   Color::hex(0xdfe8d2, 0.95), QuadKind::Solid));
        }
        let icon_tint = if value > 0.08 { Color::hex(0x2a3324, 1.0) } else { primary() };
        s.icons.push(IconItem::new(Rect::new(track.x + 10.0, track.y + 4.0, 18.0, 18.0), owned_icon(icon)).tinted(icon_tint).headroom(2.0));
        let pct = format!("{}%", (value * 100.0).round() as i32);
        let pct_color = if value > 0.88 { Color::hex(0x2a3324, 1.0) } else { secondary() };
        s.texts.push(TextItem::new(track.right() - 56.0, track.y + 6.0, 44.0, &pct, 12.0, pct_color).weight(500).right());
    };
    slider(&mut s, l.brightness_card, l.brightness_track, "Display", "cc-display.svg", cc.brightness);
    slider(&mut s, l.volume_card, l.volume_track, "Sound", "cc-sound.svg", cc.effective_volume());
    // Keyboard + LocalSend pills, same grammar as tiles. Subtitles
    // are real state: backlight level / hardware absence, LocalSend
    // installed or not.
    let keyboard_sub = match (cc.keyboard_state, cc.keyboard_backlight) {
        (KeyboardState::Known, Some(v)) if v > 0.0 =>
            format!("Backlight {}%", (v * 100.0).round() as i32),
        (KeyboardState::Known, Some(_)) => "Backlight off".to_string(),
        (KeyboardState::Absent, _) => "No backlight".to_string(),
        (KeyboardState::Unknown, _) | (KeyboardState::Known, None) => "Unknown".to_string(),
    };
    let localsend_sub = if cc.localsend_available {
        "Share nearby"
    } else {
        "Not installed"
    };
    for (card, icon, title, sub, on) in [
        (l.keyboard_card, "cc-keyboard.svg", "Keyboard", keyboard_sub.as_str(),
         cc.keyboard_backlight.is_some_and(|v| v > 0.0)),
        (l.localsend_card, "cc-localsend.svg", "LocalSend", localsend_sub,
         cc.localsend_available),
    ] {
        let r = Rect::new(card.x, card.y, card.w, card.h);
        module(&mut s, r, 32.0);
        glyph_circle(&mut s, r.x + 32.0, r.y + 32.0, 42.0, icon, on);
        s.texts.push(TextItem::new(r.x + 64.0, r.y + 14.0, 116.0, title, 13.5, primary()).weight(600));
        s.texts.push(TextItem::new(r.x + 64.0, r.y + 35.0, 116.0, sub, 12.0, secondary()).weight(500));
    }
    let e = Rect::new(l.edit_pill.x, l.edit_pill.y, l.edit_pill.w, l.edit_pill.h);
    module(&mut s, e, 17.0);
    s.texts.push(TextItem::new(e.x, e.y + 9.0, e.w, "Edit Controls", 12.5, secondary()).weight(500).center());
    s
}

/// Notifications 380x560: daemon items newest first, DND pill.
pub fn notifications(items: &[(u64, String, String)], dnd: bool, selected: usize, solid: bool) -> Surface {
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
        let fill = if i == selected {
            Color::hex(0xffffff, 0.11)
        } else {
            Color::hex(0xffffff, 0.06)
        };
        s.quads.push(Quad::new(card, 18.0, fill, QuadKind::Solid));
        s.icons.push(IconItem::new(Rect::new(card.x + 14.0, card.y + 14.0, 28.0, 28.0),
                                   owned_icon("settings-notifications.svg")).headroom(1.4));
        s.texts.push(TextItem::new(card.x + 54.0, card.y + 12.0, card.w - 70.0,
                                   &trunc(app, 30), 12.0, secondary()).weight(500));
        s.texts.push(TextItem::new(card.x + 54.0, card.y + 32.0, card.w - 70.0,
                                   &trunc(title, 38), 14.0, primary()));
        y += 86.0;
    }
    s.texts.push(TextItem::new(24.0, h - 34.0, 300.0,
                               "Mod+K  Dismiss \u{b7} Clear", 11.0,
                               secondary().with_alpha(0.65)).mono());
    s
}

/// Settings 1060x700: frosted sidebar (0.62 dark) + solid content.
pub fn settings(win: &SettingsWindow, selected: usize, query: &str, solid: bool) -> Surface {
    let (w, h) = (1060.0, 700.0);
    let mut s = panel_surface(w, h, solid, 16.0);
    let sidebar_w = 248.0;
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
    let mut y = 156.0;
    for page in registry::PAGES {
        let row = Rect::new(12.0, y, sidebar_w - 24.0, 40.0);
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
        y += 46.0;
    }
    let cx = sidebar_w + 36.0;
    let cw = w - cx - 36.0;
    let page_title = registry::page(win.page).map(|p| p.title).unwrap_or("Settings");
    s.quads.push(Quad::new(Rect::new(cx - 12.0, 20.0, cw + 24.0, 118.0), 18.0, Color::hex(0xffffff, 0.045), QuadKind::Solid));
    s.icons.push(IconItem::new(Rect::new(cx + cw / 2.0 - 24.0, 32.0, 48.0, 48.0), owned_icon(match win.page { "appearance" => "settings-appearance.svg", "wallpaper" => "settings-displays.svg", "launcher" => "launcher.svg", _ => "settings.svg" })).headroom(2.0));
    s.texts.push(TextItem::new(cx, 86.0, cw, page_title, 22.0, primary()).weight(600).center());
    s.texts.push(TextItem::new(cx, 112.0, cw, "Matcha Shell settings, searchable and grouped", 12.5, secondary()).center());
    // Search field: typing lands on the exact control (model::search).
    s.quads.push(Quad::new(Rect::new(cx, 150.0, cw, 40.0), 12.0,
                           Color::hex(0xffffff, 0.06), QuadKind::Solid));
    if query.is_empty() {
        s.texts.push(TextItem::new(cx + 16.0, 161.0, cw - 32.0, "Search settings", 14.0,
                                   secondary().with_alpha(0.85)));
    } else {
        s.texts.push(TextItem::new(cx + 16.0, 161.0, cw - 32.0, query, 14.0, primary()));
    }
    let controls = registry::controls_on(win.page);
    let mut y = 206.0;
    for (i, c) in controls.iter().enumerate() {
        if y + 54.0 > h - 24.0 { break; }
        let row = Rect::new(cx - 12.0, y, cw + 24.0, 54.0);
        if i == selected || win.highlight == Some(c.id) {
            s.quads.push(Quad::new(row, 12.0, Color::hex(0xffffff, 0.09), QuadKind::Selection));
        }
        s.texts.push(TextItem::new(cx, y + 7.0, cw - 90.0, c.title, 14.5, primary())
            .weight(500));
        s.texts.push(TextItem::new(cx, y + 28.0, cw - 90.0, &trunc(c.subtitle, 72),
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
        y += 56.0;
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
        let fill = if i == selected {
            Color::hex(0xffffff, 0.11)
        } else {
            Color::hex(0xffffff, 0.06)
        };
        s.quads.push(Quad::new(card, 16.0, fill, QuadKind::Solid));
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
                               secondary().with_alpha(0.65)).mono());
    s
}

/// Mod+K actions menu card, drawn over the panel's bottom-right.
/// Coordinates are panel-local; caller composites.
pub fn modk_menu(actions: &[Action], selected: usize, panel_w: f32, panel_h: f32, solid: bool) -> Surface {
    // Layered glass level 2 over launcher: lighter fill, bright edge,
    // context header, action rows with shortcut pills, search footer.
    // Animation spec (shell-ui): spring fade+scale 0.97->1, 160ms,
    // origin bottom-right; selection pill slides 100ms. No bounce.
    let w = 380.0;
    let row_h = 44.0;
    let shown = actions.len().min(5); let h = shown as f32 * row_h + 96.0;
    let mut s = panel_surface(w, h, solid, 20.0);
    // Layered glass level 2 is near-opaque: row type labels behind the
    // menu must not bleed through (Brayan screenshot).
    if let Some(g) = s.quads.first_mut() { g.color.3 = if solid { 1.0 } else { 0.97 }; }
    s.logical_size = (panel_w, panel_h);
    let dx = panel_w - w - 12.0;
    // Bottom-safe: menu sits 8px above the 52px footer zone, never
    // covering the footer action pill (Brayan screenshot overlap).
    let dy = (panel_h - 60.0 - h).max(84.0);
    s.offset(dx, dy);
    s.input_regions = vec![Rect::new(dx, dy, w, h)];
    s.blur_regions = if solid { vec![] } else { vec![Rect::new(dx + 3.0, dy + 3.0, w - 6.0, h - 6.0)] };
    s.quads.push(Quad::new(Rect::new(dx, dy, w, h), 20.0, Color::hex(0xffffff, 0.045), QuadKind::Solid));
    s.texts.push(TextItem::new(dx + 24.0, dy + 16.0, w - 48.0, "Actions", 12.0, secondary()).weight(600));
    let mut y = dy + 42.0;
    for (i, a) in actions.iter().take(5).enumerate() {
        if a.separator_before && i > 0 {
            s.quads.push(Quad::new(Rect::new(dx + 16.0, y - 2.0, w - 32.0, 1.0), 0.0,
                                   edge_color().with_alpha(0.3), QuadKind::Hairline));
        }
        if i == selected {
            s.quads.push(Quad::new(Rect::new(dx + 12.0, y, w - 24.0, row_h - 4.0), 12.0,
                                   Color::hex(0xffffff, 0.11), QuadKind::Selection));
        }
        s.icons.push(IconItem::new(Rect::new(dx + 24.0, y + 10.0, 20.0, 20.0),
                                   owned_icon("launcher-command.svg")).tinted(primary()).headroom(2.0));
        s.texts.push(TextItem::new(dx + 56.0, y + 11.0, w - 170.0,
                                   &trunc(&a.label, 32), 14.0, primary()).weight(500));
        if let Some(shortcut) = a.shortcut {
            let pill = Rect::new(dx + w - 104.0, y + 8.0, 84.0, 24.0);
            s.quads.push(Quad::new(pill, 7.0, Color::hex(0xffffff, 0.07), QuadKind::Solid));
            s.texts.push(TextItem::new(pill.x, pill.y + 5.0, pill.w, shortcut, 11.0,
                                       secondary()).mono().center());
        }
        y += row_h;
    }
    s.quads.push(Quad::new(Rect::new(dx, dy + h - 48.0, w, 1.0), 0.0,
                           edge_color().with_alpha(0.3), QuadKind::Hairline));
    s.texts.push(TextItem::new(dx + 24.0, dy + h - 34.0, w - 48.0,
                               "Search for actions...", 13.0, secondary().with_alpha(0.8)));
    s
}
