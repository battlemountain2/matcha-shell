//! Layout tests: geometry the renders are built from. Nothing overlaps,
//! nothing touches the window edge, centered things are centered.

use matcha_settings_ui::layout::*;
use matcha_settings_ui::model::{Density, Mode, SettingsWindow};
use matcha_settings_ui::registry::PAGES;

fn assert_no_overlaps(rects: &[Rect], what: &str) {
    for i in 0..rects.len() {
        for j in (i + 1)..rects.len() {
            assert!(!rects[i].overlaps(&rects[j]), "{what}: {i} overlaps {j}");
        }
    }
}

#[test]
fn window_centered_on_canvas_with_wallpaper_margin() {
    let win = window_rect();
    assert_eq!(win.center(), (CANVAS_W / 2.0, CANVAS_H / 2.0));
    assert!(win.x >= 48.0 && win.y >= 20.0, "wallpaper must show around the window");
}

#[test]
fn sidebar_and_content_tile_the_window() {
    for rail in [false, true] {
        let window = SettingsWindow { sidebar_rail: rail, ..Default::default() };
        let side = sidebar_rect(&window);
        let content = content_rect(&window);
        let win = window_rect();
        assert_eq!(side.x, win.x);
        assert_eq!(content.right(), win.right());
        assert_eq!(side.right(), content.x);
        assert!(!side.overlaps(&content));
        assert_eq!(side.w, if rail { RAIL_W } else { SIDEBAR_W });
    }
}

#[test]
fn sidebar_rows_inside_sidebar_and_never_overlap() {
    for mode in [Mode::Dark, Mode::Light] {
        for rail in [false, true] {
            let window = SettingsWindow { mode, sidebar_rail: rail, ..Default::default() };
            let side = sidebar_rect(&window);
            let rows = sidebar_rows(&window);
            for row in &rows {
                assert!(side.contains(&row.rect), "{:?} {} escapes sidebar", row.kind, row.id);
            }
            let rects: Vec<_> = rows.iter().map(|r| r.rect).collect();
            assert_no_overlaps(&rects, "sidebar rows");
            // Every page reachable; exactly one selected.
            let pages: Vec<_> = rows.iter().filter(|r| r.kind == SidebarRowKind::Page).collect();
            assert_eq!(pages.len(), PAGES.len());
            assert_eq!(pages.iter().filter(|r| r.selected).count(), 1);
        }
    }
}

#[test]
fn collapsed_group_hides_pages_but_keeps_header() {
    let mut window = SettingsWindow::default();
    window.collapsed_groups.insert("personal");
    let rows = sidebar_rows(&window);
    assert!(rows.iter().any(|r| r.kind == SidebarRowKind::GroupHeader && r.id == "personal"));
    assert!(rows.iter().all(|r| !(r.kind == SidebarRowKind::Page
        && (r.id == "appearance" || r.id == "wallpaper"))));
    // Search landing re-expands it and the pages come back.
    window.search_and_land("solid background").unwrap();
    let rows = sidebar_rows(&window);
    assert!(rows.iter().any(|r| r.kind == SidebarRowKind::Page && r.id == "appearance"));
}

#[test]
fn sidebar_tiles_vertically_centered_in_rows() {
    let window = SettingsWindow::default();
    for row in sidebar_rows(&window).iter().filter(|r| r.kind == SidebarRowKind::Page) {
        let tile = sidebar_tile_rect(&window, &row.rect);
        assert_eq!(tile.center().1, row.rect.center().1);
        assert_eq!((tile.w, tile.h), (TILE_PX, TILE_PX));
        assert!(row.rect.contains(&tile));
    }
    // Rail: tile also horizontally centered.
    let rail = SettingsWindow { sidebar_rail: true, ..Default::default() };
    for row in sidebar_rows(&rail).iter().filter(|r| r.kind == SidebarRowKind::Page) {
        let tile = sidebar_tile_rect(&rail, &row.rect);
        assert_eq!(tile.center().0, row.rect.center().0);
    }
}

#[test]
fn control_rows_ordered_non_overlapping_highlight_exact() {
    let mut window = SettingsWindow::default();
    window.search_and_land("solid background").unwrap();
    let area = Rect::new(0.0, 0.0, 660.0, 2000.0);
    let rows = control_rows(&window, area);
    let rects: Vec<_> = rows.iter().map(|r| r.rect).collect();
    assert_no_overlaps(&rects, "control rows");
    for pair in rows.windows(2) {
        assert!(pair[1].rect.y >= pair[0].rect.bottom());
    }
    let highlighted: Vec<_> = rows.iter().filter(|r| r.highlighted).collect();
    assert_eq!(highlighted.len(), 1);
    assert_eq!(highlighted[0].control_id, "appearance.solid_background");
    // More-menu controls hidden until a landing opens the menu.
    assert!(rows.iter().all(|r| r.control_id != "appearance.reset"));
    window.search_and_land("reset appearance").unwrap();
    let rows = control_rows(&window, area);
    assert!(rows.iter().any(|r| r.control_id == "appearance.reset" && r.highlighted));
}

#[test]
fn density_cards_equal_size_rows_inside() {
    let area = Rect::new(0.0, 0.0, 740.0, 400.0);
    let (airy_card, airy_rows, dense_card, dense_rows) = density_previews(area);
    assert_eq!(airy_card.w, dense_card.w);
    assert_eq!(airy_card.h, dense_card.h);
    assert!(!airy_card.overlaps(&dense_card));
    assert_eq!(airy_rows.len(), Density::Airy.preview_rows());
    assert_eq!(dense_rows.len(), Density::Dense.preview_rows());
    for row in &airy_rows {
        assert!(airy_card.contains(row));
        assert_eq!(row.h, Density::Airy.row_height());
    }
    for row in &dense_rows {
        assert!(dense_card.contains(row));
        assert_eq!(row.h, Density::Dense.row_height());
    }
    assert_no_overlaps(&airy_rows, "airy rows");
    assert_no_overlaps(&dense_rows, "dense rows");
}

#[test]
fn wallpaper_grid_even_cells_inside_area() {
    let area = Rect::new(0.0, 0.0, 740.0, 400.0);
    let cells = wallpaper_grid(area, 6, 3);
    assert_eq!(cells.len(), 6);
    for cell in &cells {
        assert_eq!(cell.w, cells[0].w);
        assert_eq!(cell.h, cells[0].h);
        assert!(cell.x >= area.x && cell.right() <= area.right() + 0.01);
    }
    assert_no_overlaps(&cells, "wallpaper cells");
    // Thumb aspect inside the cell is 16:10.
    let thumb_h = cells[0].h - 26.0;
    assert!((cells[0].w / thumb_h - 1.6).abs() < 0.01);
}

#[test]
fn lock_stack_centered_and_ordered() {
    let lock = lock_layout();
    for rect in [lock.date, lock.clock, lock.avatar, lock.name, lock.field, lock.power_row] {
        assert_eq!(rect.center().0, CANVAS_W / 2.0);
        assert!(rect.x >= 0.0 && rect.right() <= CANVAS_W);
        assert!(rect.y >= 0.0 && rect.bottom() <= CANVAS_H);
    }
    assert!(lock.date.bottom() <= lock.clock.y + 8.0);
    assert!(lock.clock.bottom() < lock.avatar.y);
    assert!(lock.avatar.bottom() <= lock.name.y + 8.0);
    assert!(lock.name.bottom() <= lock.field.y + 8.0);
    assert!(lock.field.bottom() < lock.power_row.y);
    assert_eq!(lock.avatar.w, lock.avatar.h);
}
