//! Layout geometry in logical pixels (1x). The proof renderer draws at
//! these sizes and screenshots at 2x, so what tests assert is what the
//! renders show. 4pt grid, air between groups, nothing touching.

use crate::model::{Density, SettingsWindow};
use crate::registry::{self, Kind};

pub const CANVAS_W: f32 = 1200.0;
pub const CANVAS_H: f32 = 750.0;
pub const WINDOW_W: f32 = 1060.0;
pub const WINDOW_H: f32 = 700.0;
pub const WINDOW_RADIUS: f32 = 16.0;
pub const SIDEBAR_W: f32 = 248.0;
pub const RAIL_W: f32 = 64.0;
pub const CONTENT_PAD: f32 = 36.0;
pub const TILE_PX: f32 = 28.0;
pub const SIDEBAR_ROW_H: f32 = 36.0;
pub const GROUP_HEADER_H: f32 = 30.0;
pub const CONTROL_ROW_H: f32 = 54.0;
pub const SECTION_HEADER_H: f32 = 34.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn contains(&self, other: &Rect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right() + 0.01
            && other.bottom() <= self.bottom() + 0.01
    }
    pub fn overlaps(&self, other: &Rect) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }
    pub fn inset(&self, pad: f32) -> Rect {
        Rect::new(self.x + pad, self.y + pad, self.w - 2.0 * pad, self.h - 2.0 * pad)
    }
}

pub fn window_rect() -> Rect {
    Rect::new(
        (CANVAS_W - WINDOW_W) / 2.0,
        (CANVAS_H - WINDOW_H) / 2.0,
        WINDOW_W,
        WINDOW_H,
    )
}

pub fn sidebar_rect(window: &SettingsWindow) -> Rect {
    let win = window_rect();
    let w = if window.sidebar_rail { RAIL_W } else { SIDEBAR_W };
    Rect::new(win.x, win.y, w, win.h)
}

pub fn content_rect(window: &SettingsWindow) -> Rect {
    let win = window_rect();
    let side = sidebar_rect(window);
    Rect::new(side.right(), win.y, win.right() - side.right(), win.h)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarRowKind {
    Search,
    GroupHeader,
    Page,
    UserChip,
}

#[derive(Clone, Debug)]
pub struct SidebarRow {
    pub kind: SidebarRowKind,
    /// Page id, group id, or "" for search/user.
    pub id: &'static str,
    pub rect: Rect,
    pub selected: bool,
}

/// Sidebar rows top to bottom. Collapsed groups keep their header and
/// hide their pages; the rail keeps every page as an icon and drops
/// headers and labels. The user chip is pinned to the bottom.
pub fn sidebar_rows(window: &SettingsWindow) -> Vec<SidebarRow> {
    let side = sidebar_rect(window);
    let pad = if window.sidebar_rail { 10.0 } else { 14.0 };
    let mut rows = Vec::new();
    let mut y = side.y + 52.0; // traffic lights live above

    rows.push(SidebarRow {
        kind: SidebarRowKind::Search,
        id: "",
        rect: Rect::new(side.x + pad, y, side.w - 2.0 * pad, 34.0),
        selected: false,
    });
    y += 34.0 + 18.0;

    for (group, _title) in registry::GROUPS {
        if !window.sidebar_rail {
            rows.push(SidebarRow {
                kind: SidebarRowKind::GroupHeader,
                id: group,
                rect: Rect::new(side.x + pad + 6.0, y, side.w - 2.0 * pad - 6.0, GROUP_HEADER_H),
                selected: false,
            });
            y += GROUP_HEADER_H;
        }
        if window.sidebar_rail || !window.group_collapsed(group) {
            for page in registry::PAGES.iter().filter(|p| p.group == *group) {
                rows.push(SidebarRow {
                    kind: SidebarRowKind::Page,
                    id: page.id,
                    rect: Rect::new(side.x + pad, y, side.w - 2.0 * pad, SIDEBAR_ROW_H),
                    selected: page.id == window.page,
                });
                y += SIDEBAR_ROW_H + 2.0;
            }
        }
        y += 10.0;
    }

    rows.push(SidebarRow {
        kind: SidebarRowKind::UserChip,
        id: "",
        rect: Rect::new(side.x + pad, side.bottom() - 18.0 - 40.0, side.w - 2.0 * pad, 40.0),
        selected: false,
    });
    rows
}

/// Tile rect inside a sidebar page row: optically centered vertically,
/// label starts after a fixed gap. Rail centers the tile horizontally.
pub fn sidebar_tile_rect(window: &SettingsWindow, row: &Rect) -> Rect {
    let y = row.y + (row.h - TILE_PX) / 2.0;
    let x = if window.sidebar_rail {
        row.x + (row.w - TILE_PX) / 2.0
    } else {
        row.x + 8.0
    };
    Rect::new(x, y, TILE_PX, TILE_PX)
}

#[derive(Clone, Debug)]
pub struct ControlRow {
    pub control_id: &'static str,
    pub section: &'static str,
    pub rect: Rect,
    pub highlighted: bool,
}

/// Control rows for the current page inside `area`, section by section.
/// More-menu controls appear only when the menu is open (a search
/// landing on one opens it). Rows never overlap and stay in the area
/// width; height may exceed the area for scrolling pages.
pub fn control_rows(window: &SettingsWindow, area: Rect) -> Vec<ControlRow> {
    let mut rows = Vec::new();
    let mut y = area.y;
    let mut last_section = "";
    for control in registry::controls_on(window.page) {
        if control.more && !window.more_open {
            continue;
        }
        if control.section != last_section {
            y += if last_section.is_empty() { 0.0 } else { 14.0 } + SECTION_HEADER_H;
            last_section = control.section;
        }
        let h = match control.kind {
            Kind::Action => 46.0,
            _ => CONTROL_ROW_H,
        };
        rows.push(ControlRow {
            control_id: control.id,
            section: control.section,
            rect: Rect::new(area.x, y, area.w, h),
            highlighted: window.highlight == Some(control.id),
        });
        y += h;
    }
    rows
}

/// Airy and Dense preview cards side by side in `area`, identical width
/// and height, with their row rects. Same sample, same card: only the
/// rhythm changes.
pub fn density_previews(area: Rect) -> (Rect, Vec<Rect>, Rect, Vec<Rect>) {
    let gap = 16.0;
    let card_w = (area.w - gap) / 2.0;
    let header_h = 40.0;
    let rows_h = Density::Airy.preview_rows() as f32 * Density::Airy.row_height();
    let card_h = header_h + rows_h + 16.0;
    let airy_card = Rect::new(area.x, area.y, card_w, card_h);
    let dense_card = Rect::new(area.x + card_w + gap, area.y, card_w, card_h);
    let rows = |card: Rect, density: Density| -> Vec<Rect> {
        (0..density.preview_rows())
            .map(|i| {
                Rect::new(
                    card.x + 12.0,
                    card.y + header_h + i as f32 * density.row_height(),
                    card.w - 24.0,
                    density.row_height(),
                )
            })
            .collect()
    };
    (
        airy_card,
        rows(airy_card, Density::Airy),
        dense_card,
        rows(dense_card, Density::Dense),
    )
}

/// Wallpaper grid cells: fixed columns, 16:10 thumbs, even gaps, names
/// under each thumb inside the cell.
pub fn wallpaper_grid(area: Rect, count: usize, cols: usize) -> Vec<Rect> {
    let gap = 16.0;
    let cell_w = (area.w - gap * (cols - 1) as f32) / cols as f32;
    let thumb_h = cell_w * 10.0 / 16.0;
    let cell_h = thumb_h + 26.0; // name line
    (0..count)
        .map(|i| {
            let col = (i % cols) as f32;
            let row = (i / cols) as f32;
            Rect::new(
                area.x + col * (cell_w + gap),
                area.y + row * (cell_h + gap),
                cell_w,
                cell_h,
            )
        })
        .collect()
}

#[derive(Clone, Copy, Debug)]
pub struct LockLayout {
    pub date: Rect,
    pub clock: Rect,
    pub avatar: Rect,
    pub name: Rect,
    pub field: Rect,
    pub power_row: Rect,
}

/// Lock stack, optically centered: clock high, identity and field in the
/// lower-middle where a hand expects them, power actions at the bottom.
/// Every element is centered on the canvas axis.
pub fn lock_layout() -> LockLayout {
    let cx = CANVAS_W / 2.0;
    let centered = |w: f32, y: f32, h: f32| Rect::new(cx - w / 2.0, y, w, h);
    LockLayout {
        date: centered(420.0, 118.0, 28.0),
        clock: centered(560.0, 146.0, 132.0),
        avatar: centered(84.0, 404.0, 84.0),
        name: centered(320.0, 500.0, 30.0),
        field: centered(280.0, 544.0, 44.0),
        power_row: centered(216.0, CANVAS_H - 76.0, 44.0),
    }
}
