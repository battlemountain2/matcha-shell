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
use surfaces_core::control_center::{layout, slider_fill, ControlCenter, Tile};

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
        owned_icon("clipboard.svg"),
    );
    lr.action = "matcha-extra-row".into();
    Some((lr, row))
}

fn tile_icon(tile: Tile) -> PathBuf {
    owned_icon(match tile {
        Tile::Wifi => "settings-wi-fi.svg",
        Tile::Bluetooth => "settings-bluetooth.svg",
        Tile::Focus => "settings-focus.svg",
        Tile::Dark => "settings-appearance.svg",
        Tile::Airplane => "settings-network.svg",
    })
}

/// Control center 420x428, layout straight from surfaces-core.
pub fn control_center(cc: &ControlCenter, solid: bool) -> Surface {
    let l = layout();
    let mut s = panel_surface(l.panel.w, l.panel.h, solid, 24.0);
    for ((tile, r), icon_r) in l.tiles.iter().zip(&l.tile_icons) {
        let r = Rect::new(r.x, r.y, r.w, r.h);
        let on = cc.is_on(*tile);
        let fill = if on {
            accent().with_alpha(0.85)
        } else {
            Color::hex(0xffffff, 0.06)
        };
        s.quads.push(Quad::new(r, 18.0, fill, QuadKind::Solid));
        let icon = Rect::new(icon_r.x, icon_r.y, icon_r.w, icon_r.h);
        s.icons.push(IconItem::new(icon, tile_icon(*tile)).headroom(1.4));
        let label_color = if on { Color::hex(0x1c2018, 1.0) } else { primary() };
        s.texts.push(TextItem::new(r.x, r.y + 54.0, r.w, tile.label(), 12.5, label_color)
            .weight(500).center());
    }
    let slider = |s: &mut Surface, card: surfaces_core::geometry::Rect,
                  track: surfaces_core::geometry::Rect, label: &str, value: f32| {
        let card = Rect::new(card.x, card.y, card.w, card.h);
        s.quads.push(Quad::new(card, 18.0, Color::hex(0xffffff, 0.06), QuadKind::Solid));
        s.texts.push(TextItem::new(card.x + 16.0, card.y + 10.0, 160.0, label, 12.5,
                                   secondary()).weight(500));
        let track = Rect::new(track.x, track.y + 8.0, track.w, track.h);
        s.quads.push(Quad::new(track, 3.0, Color::hex(0xffffff, 0.14), QuadKind::Solid));
        let fill = slider_fill(
            surfaces_core::geometry::Rect::new(track.x, track.y, track.w, track.h), value);
        if fill.w > 0.0 {
            s.quads.push(Quad::new(Rect::new(fill.x, fill.y, fill.w, fill.h), 3.0,
                                   accent(), QuadKind::Solid));
        }
        let pct = format!("{}%", (value * 100.0).round() as i32);
        s.texts.push(TextItem::new(card.right() - 64.0, card.y + 24.0, 48.0, &pct, 13.0,
                                   primary()).mono().right());
    };
    slider(&mut s, l.brightness_card, l.brightness_track, "Brightness", cc.brightness);
    slider(&mut s, l.volume_card, l.volume_track, "Volume", cc.effective_volume());
    let row = Rect::new(l.sound_row.x, l.sound_row.y, l.sound_row.w, l.sound_row.h);
    s.quads.push(Quad::new(row, 18.0, Color::hex(0xffffff, 0.06), QuadKind::Solid));
    s.icons.push(IconItem::new(Rect::new(row.x + 14.0, row.y + 14.0, 28.0, 28.0),
                               owned_icon("settings-sound.svg")).headroom(1.4));
    s.texts.push(TextItem::new(row.x + 54.0, row.y + 10.0, 200.0, "Sound", 14.0, primary())
        .weight(500));
    s.texts.push(TextItem::new(row.x + 54.0, row.y + 30.0, 260.0,
                               &trunc(&cc.sound_output_name, 34), 12.0, secondary()));
    s.texts.push(TextItem::new(row.right() - 36.0, row.y + 16.0, 20.0, "›", 18.0, secondary())
        .center());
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
    s.texts.push(TextItem::new(20.0, 20.0, 200.0, "Settings", 17.0, primary()).weight(600));
    let mut y = 64.0;
    for page in registry::PAGES {
        let row = Rect::new(12.0, y, sidebar_w - 24.0, 40.0);
        if page.id == win.page {
            s.quads.push(Quad::new(row, 10.0, Color::hex(0xffffff, 0.10), QuadKind::Selection));
        }
        let icon = match page.tile {
            "appearance" => owned_icon("settings-appearance.svg"),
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
    s.texts.push(TextItem::new(cx, 24.0, cw, page_title, 20.0, primary()).weight(600));
    // Search field: typing lands on the exact control (model::search).
    s.quads.push(Quad::new(Rect::new(cx, 60.0, cw, 40.0), 12.0,
                           Color::hex(0xffffff, 0.06), QuadKind::Solid));
    if query.is_empty() {
        s.texts.push(TextItem::new(cx + 16.0, 71.0, cw - 32.0, "Search settings", 14.0,
                                   secondary().with_alpha(0.85)));
    } else {
        s.texts.push(TextItem::new(cx + 16.0, 71.0, cw - 32.0, query, 14.0, primary()));
    }
    let controls = registry::controls_on(win.page);
    let mut y = 120.0;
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
    let w = 340.0;
    let row_h = 38.0;
    let h = actions.len() as f32 * row_h + 16.0;
    let mut s = panel_surface(w, h, solid, 16.0);
    s.logical_size = (panel_w, panel_h);
    // Re-anchor: panel_surface drew at origin; shift everything.
    let dx = panel_w - w - 16.0;
    let dy = panel_h - h - 52.0;
    s.offset(dx, dy);
    s.input_regions = vec![Rect::new(dx, dy, w, h)];
    s.blur_regions = if solid { vec![] } else { vec![Rect::new(dx + 3.0, dy + 3.0, w - 6.0, h - 6.0)] };
    let mut y = dy + 8.0;
    for (i, a) in actions.iter().enumerate() {
        if a.separator_before && i > 0 {
            s.quads.push(Quad::new(Rect::new(dx + 12.0, y - 1.0, w - 24.0, 1.0), 0.0,
                                   edge_color().with_alpha(0.35), QuadKind::Hairline));
        }
        if i == selected {
            s.quads.push(Quad::new(Rect::new(dx + 8.0, y, w - 16.0, row_h - 4.0), 10.0,
                                   Color::hex(0xffffff, 0.10), QuadKind::Selection));
        }
        s.texts.push(TextItem::new(dx + 20.0, y + 9.0, w - 130.0,
                                   &trunc(&a.label, 34), 13.5, primary()));
        if let Some(shortcut) = a.shortcut {
            s.texts.push(TextItem::new(dx + w - 124.0, y + 10.0, 104.0, shortcut, 11.5,
                                       secondary()).mono().right());
        }
        y += row_h;
    }
    s
}
