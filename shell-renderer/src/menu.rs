//! Tray / app / window menu panel scene builder (macOS Tahoe language).
//!
//! Pure renderer-side view model: no `matcha-tray` dependency. `shell-ui`
//! adapts `MenuNode` trees and app/window fallback menus into `MenuView`.
//!
//! Glass recipe: locked panel glass (`matcha_theme::GLASS_OPACITY` = 0.76;
//! `solid = true` renders opaque 1.0 with no blur region).
//!
//! Outer margin contract:
//! `menu_panel` leaves a 1px rim ring (`MENU_RIM`) around the panel on all
//! four sides and `MENU_SHADOW_Y` (6px) below for the elevation shadow so
//! neither rim nor shadow clips at surface bounds. The glass panel sits at
//! `(MENU_RIM, MENU_RIM, panel_w, panel_h)`; `blur_regions` covers only
//! the glass panel inset by 1px, and `input_regions` covers only the panel.
//!
//! Submenu anchor math (`menu_with_submenu`):
//! Menus opened from the right-aligned tray cluster expand leftward. The
//! child panel is placed to the LEFT of the parent panel with a 4px gap
//! (`MENU_SUBMENU_GAP`), aligned so the child's first content row lines up
//! with the parent row (`child.y = parent_row.y - MENU_PAD`). If that would
//! push `child.y` above `MENU_RIM`, both panels shift down together so
//! their row alignment is preserved and nothing clips above y = 0.

use crate::scene::{estimate_text_width, BarIcon};
use crate::{glass_color, Color, Quad, QuadKind, Rect, Surface, TextItem};
use matcha_theme::DARK;

pub const MENU_MIN_W: f32 = 220.0;
pub const MENU_MAX_W: f32 = 360.0;
pub const MENU_RADIUS: f32 = 12.0;
pub const MENU_PAD: f32 = 6.0;
pub const MENU_PILL_INSET_X: f32 = 6.0;
pub const MENU_PILL_RADIUS: f32 = 6.0; // concentric: MENU_RADIUS (12) - MENU_PAD (6)
pub const MENU_ROW_H: f32 = 28.0;
pub const MENU_SEP_H: f32 = 9.0;
pub const MENU_SEP_INSET_X: f32 = 12.0;
pub const MENU_SCROLL_H: f32 = 18.0;
pub const MENU_MIN_VISIBLE_ROWS: usize = 4;
pub const MENU_MAX_VISIBLE_ROWS: usize = 24;
pub const MENU_LABEL_SHORTCUT_GAP: f32 = 8.0;
const FALLBACK_W_FACTOR: f32 = 1.12;

/// Compute the maximum visible menu rows that fit within `avail_h` logical px
/// (output height minus menu bar and top/bottom gaps). Clamped to `[4, 24]`.
pub fn max_visible_rows_for_height(avail_h: f32, has_title: bool, has_subtitle: bool, total: usize) -> usize {
    if !avail_h.is_finite() {
        return MENU_MAX_VISIBLE_ROWS;
    }
    let mut overhead = MENU_RIM + MENU_SHADOW_Y + 2.0 * MENU_PAD;
    if has_title || has_subtitle {
        if has_title { overhead += 20.0; }
        if has_subtitle { overhead += 17.0; }
        overhead += 4.0 + MENU_SEP_H;
    }
    // First try without scroll indicators (when everything fits).
    let no_scroll_rows = ((avail_h - overhead).max(0.0) / MENU_ROW_H).floor() as usize;
    if total <= no_scroll_rows {
        return MENU_MAX_VISIBLE_ROWS.max(MENU_MIN_VISIBLE_ROWS);
    }
    // Reserve space for both scroll indicators when scrollable.
    let with_scroll_overhead = overhead + 2.0 * MENU_SCROLL_H;
    let rows = ((avail_h - with_scroll_overhead).max(0.0) / MENU_ROW_H).floor() as usize;
    rows.clamp(MENU_MIN_VISIBLE_ROWS, MENU_MAX_VISIBLE_ROWS)
}

/// Truncate a single line with an ellipsis (`…`) to fit `max_w` logical px
/// using the renderer's width estimate with fallback-font headroom.
pub fn truncate_text(text: &str, max_w: f32, size: f32, weight: u16) -> String {
    let clean = text.trim().replace(['\n', '\r'], " ");
    if clean.is_empty() {
        return clean;
    }
    let w_est = |s: &str| estimate_text_width(s, size, weight) * FALLBACK_W_FACTOR;
    if max_w <= 0.0 {
        return String::new();
    }
    if w_est(&clean) <= max_w {
        return clean;
    }
    let mut out = String::new();
    for ch in clean.chars() {
        let mut next = out.clone();
        next.push(ch);
        next.push('\u{2026}');
        if w_est(&next) > max_w {
            break;
        }
        out.push(ch);
    }
    if out.is_empty() {
        "\u{2026}".to_string()
    } else {
        out.push('\u{2026}');
        out
    }
}
pub const MENU_CHECK_COL: f32 = 20.0;
pub const MENU_ICON_SIZE: f32 = 16.0;
pub const MENU_ICON_GAP: f32 = 6.0;
pub const MENU_RIGHT_COL_GAP: f32 = 20.0;
pub const MENU_CHEVRON_W: f32 = 14.0;
pub const MENU_LABEL_SIZE: f32 = 13.0;
pub const MENU_SHORTCUT_SIZE: f32 = 12.0;
pub const MENU_TITLE_SIZE: f32 = 13.0;
pub const MENU_SUBTITLE_SIZE: f32 = 12.0;
pub const MENU_DISABLED_ALPHA: f32 = 0.45;
pub const MENU_HOVER_ALPHA: f32 = 0.12;
pub const MENU_RIM_ALPHA: f32 = 0.10;
pub const MENU_SHADOW_Y: f32 = 6.0;
pub const MENU_SHADOW_ALPHA: f32 = 0.28;
pub const MENU_RIM: f32 = 1.0;
pub const MENU_SUBMENU_GAP: f32 = 4.0;

fn primary() -> Color { Color::from_rgba(DARK.text_primary) }
fn secondary() -> Color { Color::from_rgba(DARK.text_secondary) }

/// Optically centered top offset for 13px text in a 28px menu row.
/// `line_height = 13.0 * 1.35 = 17.55`, `(28.0 - 17.55) / 2 = 5.225` -> `5.5`.
const ROW_TEXT_Y: f32 = 5.5;
/// Optically centered top offset for 12px secondary text in a 28px menu row.
/// `line_height = 12.0 * 1.35 = 16.2`, `(28.0 - 16.2) / 2 = 5.9` -> `6.0`.
const ROW_SHORTCUT_Y: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuToggle {
    None,
    Check(bool),
    Radio(bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuEntry {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub separator: bool,
    pub icon: Option<BarIcon>,
    pub toggle: MenuToggle,
    pub shortcut: String,
    pub submenu: bool,
}

impl MenuEntry {
    pub fn item(id: i32, label: impl Into<String>) -> Self {
        Self {
            id,
            label: label.into(),
            enabled: true,
            separator: false,
            icon: None,
            toggle: MenuToggle::None,
            shortcut: String::new(),
            submenu: false,
        }
    }
    pub fn separator(id: i32) -> Self {
        Self {
            id,
            label: String::new(),
            enabled: false,
            separator: true,
            icon: None,
            toggle: MenuToggle::None,
            shortcut: String::new(),
            submenu: false,
        }
    }
}

/// Caller passes visible entries only. Keyboard selection maps directly
/// to `hover` (same pill, no separate focus ring — macOS convention).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuView {
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub entries: Vec<MenuEntry>,
    pub hover: Option<i32>,
    pub scroll: usize,
}

/// Distinguishes parent vs child rows inside a combined submenu surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuHit {
    Parent(i32),
    Child(i32),
}

/// Result of `menu_with_submenu`: combined surface ready to place in a
/// fullscreen catcher layer, plus separate hit rects and panel bounds.
#[derive(Clone, Debug)]
pub struct SubmenuLayout {
    pub surface: Surface,
    pub hits: Vec<(Rect, MenuHit)>,
    pub parent_rect: Rect,
    pub child_rect: Rect,
}

fn measure_panel_width(view: &MenuView, entries: &[MenuEntry], has_icons: bool) -> f32 {
    let icon_col = if has_icons { MENU_ICON_SIZE + MENU_ICON_GAP } else { 0.0 };
    // Inside panel: MENU_PAD (6) + 4 left check pad + MENU_CHECK_COL (20) + icon_col
    //             + label + right chrome + 8 pill right pad + MENU_PAD (6).
    let left_chrome = MENU_PAD + 4.0 + MENU_CHECK_COL + icon_col;
    let right_pad = MENU_PAD + 10.0;

    let mut need = MENU_MIN_W;
    // Slight headroom (1.12x) protects against wider system fallback fonts
    // such as Noto Sans when Geist is absent, keeping long labels off the
    // right panel edge.
    let w_est = |s: &str, size: f32, weight: u16| estimate_text_width(s, size, weight) * 1.12;
    if let Some(title) = view.title.as_deref().filter(|s| !s.is_empty()) {
        need = need.max(w_est(title, MENU_TITLE_SIZE, 600) + 28.0);
    }
    if let Some(sub) = view.subtitle.as_deref().filter(|s| !s.is_empty()) {
        need = need.max(w_est(sub, MENU_SUBTITLE_SIZE, 400) + 28.0);
    }
    for e in entries {
        if e.separator { continue; }
        let lw = w_est(&e.label, MENU_LABEL_SIZE, 400);
        let sw = if e.shortcut.is_empty() {
            0.0
        } else {
            w_est(&e.shortcut, MENU_SHORTCUT_SIZE, 400)
        };
        let cw = if e.submenu { MENU_CHEVRON_W } else { 0.0 };
        let mid_gap = if sw > 0.0 || cw > 0.0 { MENU_RIGHT_COL_GAP } else { 0.0 };
        let inner_gap = if sw > 0.0 && cw > 0.0 { 6.0 } else { 0.0 };
        need = need.max(left_chrome + lw + mid_gap + sw + inner_gap + cw + right_pad + 4.0);
    }
    need.clamp(MENU_MIN_W, MENU_MAX_W)
}

fn push_panel_chrome(s: &mut Surface, panel: Rect, solid: bool) {
    // Drop shadow behind panel (never inside blur region). Starts at
    // `panel.y` and extends `MENU_SHADOW_Y` below the bottom edge so the
    // 0.76 translucent glass never shows a lighter horizontal band at the
    // top 6px where a shifted shadow would otherwise be absent.
    s.quads.push(Quad::new(
        Rect::new(panel.x, panel.y, panel.w, panel.h + MENU_SHADOW_Y),
        MENU_RADIUS,
        Color::hex(0x000000, MENU_SHADOW_ALPHA),
        QuadKind::Solid,
    ));
    // 1px rim ring around rounded panel (expanded rounded quad behind glass
    // produces a uniform rounded hairline on CPU and GPU without shader edits).
    s.quads.push(Quad::new(
        Rect::new(
            panel.x - MENU_RIM,
            panel.y - MENU_RIM,
            panel.w + 2.0 * MENU_RIM,
            panel.h + 2.0 * MENU_RIM,
        ),
        MENU_RADIUS + MENU_RIM,
        Color::hex(0xffffff, MENU_RIM_ALPHA),
        QuadKind::Solid,
    ));
    // Translucent glass panel (locked 0.76) or opaque 1.0 when solid.
    s.quads.push(Quad::new(panel, MENU_RADIUS, glass_color(solid), QuadKind::Glass));
    if !solid {
        s.blur_regions.push(panel.inset(1.0));
    }
    s.input_regions.push(panel);
}

fn push_separator(s: &mut Surface, panel: Rect, y: f32) {
    s.quads.push(Quad::new(
        Rect::new(
            panel.x + MENU_SEP_INSET_X,
            y + (MENU_SEP_H - 1.0) * 0.5,
            (panel.w - 2.0 * MENU_SEP_INSET_X).max(0.0),
            1.0,
        ),
        0.0,
        Color::hex(0xffffff, 0.10),
        QuadKind::Hairline,
    ));
}

/// Build a single menu panel surface, returning `(surface, hitboxes, panel_width)`.
pub fn menu_panel(view: &MenuView, solid: bool) -> (Surface, Vec<(Rect, i32)>, f32) {
    menu_panel_fit(view, solid, f32::INFINITY)
}

/// Build a single menu panel surface constrained to `avail_h` logical px.
/// Visible rows derive from `avail_h` (clamped `[4, 24]`). Long labels and
/// headers are ellipsis-truncated so they never overlap shortcuts/chevrons
/// or escape the panel.
pub fn menu_panel_fit(view: &MenuView, solid: bool, avail_h: f32) -> (Surface, Vec<(Rect, i32)>, f32) {
    let total = view.entries.len();
    let title = view.title.as_deref().filter(|t| !t.is_empty());
    let subtitle = view.subtitle.as_deref().filter(|t| !t.is_empty());
    let has_header = title.is_some() || subtitle.is_some();

    let max_rows = max_visible_rows_for_height(avail_h, title.is_some(), subtitle.is_some(), total);
    let max_scroll = total.saturating_sub(max_rows);
    let start = view.scroll.min(max_scroll);
    let end = (start + max_rows).min(total);
    let slice = &view.entries[start..end];
    let has_more_above = start > 0;
    let has_more_below = end < total;
    let has_icons = slice.iter().any(|e| !e.separator && e.icon.is_some());

    let panel_w = measure_panel_width(view, slice, has_icons);

    let mut content_h = 0.0;
    if has_header {
        if title.is_some() { content_h += 20.0; }
        if subtitle.is_some() { content_h += 17.0; }
        content_h += 4.0 + MENU_SEP_H;
    }
    if has_more_above { content_h += MENU_SCROLL_H; }
    for e in slice {
        content_h += if e.separator { MENU_SEP_H } else { MENU_ROW_H };
    }
    if has_more_below { content_h += MENU_SCROLL_H; }

    let panel_h = (content_h + 2.0 * MENU_PAD).max(MENU_ROW_H + 2.0 * MENU_PAD);
    let panel = Rect::new(MENU_RIM, MENU_RIM, panel_w, panel_h);
    let surf_w = panel_w + 2.0 * MENU_RIM;
    let surf_h = panel_h + MENU_RIM + MENU_SHADOW_Y;

    let mut s = Surface {
        logical_size: (surf_w, surf_h),
        exclusive_zone: -1,
        ..Default::default()
    };
    push_panel_chrome(&mut s, panel, solid);

    let mut hits = Vec::new();
    let mut y = panel.y + MENU_PAD;

    // Row label column: pill inset + check column + optional icons.
    // Header aligns to it (Sound menu: title over row labels, not
    // floating 18px left of them).
    let label_col_x = panel.x + MENU_PILL_INSET_X + 4.0 + MENU_CHECK_COL
        + if has_icons { MENU_ICON_SIZE + MENU_ICON_GAP } else { 0.0 };
    // Optional tray-style header (title 13/600, subtitle 12 secondary).
    if has_header {
        let hx = label_col_x;
        let hw = (panel.x + panel.w - 12.0 - hx).max(0.0);
        if let Some(t) = title {
            let clamped = truncate_text(t, hw, MENU_TITLE_SIZE, 600);
            s.texts.push(
                TextItem::new(hx, y + 2.0, hw, &clamped, MENU_TITLE_SIZE, primary())
                    .weight(600)
                    .clip(Rect::new(hx, y, hw, 20.0)),
            );
            y += 20.0;
        }
        if let Some(sub) = subtitle {
            let clamped = truncate_text(sub, hw, MENU_SUBTITLE_SIZE, 400);
            s.texts.push(
                TextItem::new(hx, y + 1.0, hw, &clamped, MENU_SUBTITLE_SIZE, secondary())
                    .clip(Rect::new(hx, y, hw, 18.0)),
            );
            y += 17.0;
        }
        y += 4.0;
        push_separator(&mut s, panel, y);
        y += MENU_SEP_H;
    }

    if has_more_above {
        s.texts.push(
            TextItem::new(panel.x, y + 1.0, panel.w, "\u{2303}", 12.0, secondary())
                .weight(500)
                .center()
                .clip(Rect::new(panel.x, y, panel.w, MENU_SCROLL_H)),
        );
        y += MENU_SCROLL_H;
    }

    let pill_x = panel.x + MENU_PILL_INSET_X;
    let pill_w = (panel.w - 2.0 * MENU_PILL_INSET_X).max(0.0);
    let check_x = pill_x + 4.0;
    let icon_x = check_x + MENU_CHECK_COL;
    let label_x = label_col_x;
    let right_edge = pill_x + pill_w - 8.0;

    for e in slice {
        if e.separator {
            push_separator(&mut s, panel, y);
            y += MENU_SEP_H;
            continue;
        }

        let pill = Rect::new(pill_x, y, pill_w, MENU_ROW_H);
        let hovered = e.enabled && view.hover == Some(e.id);
        if hovered {
            s.quads.push(Quad::new(
                pill,
                MENU_PILL_RADIUS,
                Color::hex(0xffffff, MENU_HOVER_ALPHA),
                QuadKind::Selection,
            ));
        }

        let fg = if e.enabled { primary() } else { secondary().with_alpha(MENU_DISABLED_ALPHA) };
        let sec = if e.enabled { secondary() } else { secondary().with_alpha(MENU_DISABLED_ALPHA) };

        // Toggle column (20px): checkmark text glyph or filled radio dot.
        match e.toggle {
            MenuToggle::Check(true) => {
                s.texts.push(
                    TextItem::new(check_x, y + ROW_TEXT_Y, MENU_CHECK_COL, "\u{2713}", 12.5, fg)
                        .weight(600)
                        .center()
                        .clip(Rect::new(check_x, y, MENU_CHECK_COL, MENU_ROW_H)),
                );
            }
            MenuToggle::Radio(true) => {
                let d = 6.0;
                s.quads.push(Quad::new(
                    Rect::new(
                        check_x + (MENU_CHECK_COL - d) * 0.5,
                        y + (MENU_ROW_H - d) * 0.5,
                        d,
                        d,
                    ),
                    d * 0.5,
                    fg,
                    QuadKind::Dot,
                ));
            }
            MenuToggle::Check(false) | MenuToggle::Radio(false) | MenuToggle::None => {}
        }

        // Optional 16px icon after toggle column.
        if let Some(ref icon) = e.icon {
            let mut item = icon.to_icon_item(
                Rect::new(icon_x, y + (MENU_ROW_H - MENU_ICON_SIZE) * 0.5, MENU_ICON_SIZE, MENU_ICON_SIZE),
                fg,
                1.4,
            );
            if !e.enabled {
                item = item.opacity(MENU_DISABLED_ALPHA);
            }
            s.icons.push(item);
        }

        // Right-aligned chevron and shortcut.
        let mut content_right = right_edge;
        if e.submenu {
            let cx = content_right - MENU_CHEVRON_W;
            s.texts.push(
                TextItem::new(cx, y + ROW_TEXT_Y - 2.0, MENU_CHEVRON_W, "\u{203a}", 14.0, sec)
                    .weight(500)
                    .center()
                    .clip(Rect::new(cx, y, MENU_CHEVRON_W, MENU_ROW_H)),
            );
            content_right = cx - 4.0;
        }
        if !e.shortcut.is_empty() {
            let max_sw = ((content_right - label_x) * 0.45).max(24.0);
            let sc_text = truncate_text(&e.shortcut, max_sw, MENU_SHORTCUT_SIZE, 400);
            let sw = (estimate_text_width(&sc_text, MENU_SHORTCUT_SIZE, 400) * FALLBACK_W_FACTOR + 4.0)
                .min((content_right - label_x - 24.0).max(0.0));
            let sx = (content_right - sw).max(label_x + 24.0);
            let sc_w = (content_right - sx).max(0.0);
            s.texts.push(
                TextItem::new(sx, y + ROW_SHORTCUT_Y, sc_w, &sc_text, MENU_SHORTCUT_SIZE, sec)
                    .right()
                    .clip(Rect::new(sx, y, sc_w, MENU_ROW_H)),
            );
            content_right = sx - MENU_LABEL_SHORTCUT_GAP;
        }

        // Label (stays weight 400 on hover — pill carries state).
        // Truncate with ellipsis as the first line, and clip to the label
        // area so wide glyphs (e.g. full-width CJK) can never overlap the
        // shortcut/chevron column or escape the panel on CPU or GPU.
        let label_w = (content_right - label_x).max(0.0);
        let label_text = truncate_text(&e.label, label_w, MENU_LABEL_SIZE, 400);
        s.texts.push(
            TextItem::new(label_x, y + ROW_TEXT_Y, label_w, &label_text, MENU_LABEL_SIZE, fg)
                .weight(400)
                .clip(Rect::new(label_x, y, label_w, MENU_ROW_H)),
        );

        hits.push((pill, e.id));
        y += MENU_ROW_H;
    }

    if has_more_below {
        s.texts.push(
            TextItem::new(panel.x, y + 1.0, panel.w, "\u{2304}", 12.0, secondary())
                .weight(500)
                .center()
                .clip(Rect::new(panel.x, y, panel.w, MENU_SCROLL_H)),
        );
    }

    (s, hits, panel_w)
}

/// Compose a parent menu with a submenu flyout placed to its LEFT
/// (tray/right-edge anchored menus open leftward). The child panel aligns
/// vertically to `parent_row` minus `MENU_PAD`; if that would rise above
/// the top rim margin, both panels shift down together so alignment holds.
pub fn menu_with_submenu(
    parent: &MenuView,
    child: &MenuView,
    parent_row: i32,
    solid: bool,
) -> SubmenuLayout {
    menu_with_submenu_fit(parent, child, parent_row, solid, f32::INFINITY)
}

/// Compose a parent menu with a submenu flyout placed to its LEFT,
/// constrained to `avail_h` logical px. Both panels derive their visible
/// rows from `avail_h`, and the flyout repositions independently vertically
/// so neither panel clips past top or bottom of the output.
pub fn menu_with_submenu_fit(
    parent: &MenuView,
    child: &MenuView,
    parent_row: i32,
    solid: bool,
    avail_h: f32,
) -> SubmenuLayout {
    let (mut parent_surf, parent_hits, parent_w) = menu_panel_fit(parent, solid, avail_h);
    let (mut child_surf, child_hits, child_w) = menu_panel_fit(child, solid, avail_h);

    let parent_panel_h = parent_surf.logical_size.1 - MENU_RIM - MENU_SHADOW_Y;
    let child_panel_h = child_surf.logical_size.1 - MENU_RIM - MENU_SHADOW_Y;

    let row_y = parent_hits
        .iter()
        .find(|(_, id)| *id == parent_row)
        .map(|(r, _)| r.y)
        .unwrap_or(MENU_RIM + MENU_PAD);

    let parent_dx = child_w + MENU_SUBMENU_GAP;
    let parent_dy = 0.0;
    let child_dx = 0.0;
    // Align child top row with parent row, then clamp independently within
    // `[MENU_RIM, avail_h - MENU_SHADOW_Y - child_panel_h]`.
    let child_y_raw = row_y - MENU_PAD;
    let child_y = if avail_h.is_finite() {
        let max_child_y = (avail_h - MENU_SHADOW_Y - child_panel_h).max(MENU_RIM);
        child_y_raw.clamp(MENU_RIM, max_child_y)
    } else {
        child_y_raw
    };
    let (parent_dy, child_y) = if child_y < MENU_RIM {
        // When unbounded, shift both down together to preserve row alignment.
        (MENU_RIM - child_y, MENU_RIM)
    } else {
        (parent_dy, child_y)
    };
    let child_dy = child_y - MENU_RIM;

    parent_surf.offset(parent_dx, parent_dy);
    child_surf.offset(child_dx, child_dy);

    let parent_rect = Rect::new(parent_dx + MENU_RIM, parent_dy + MENU_RIM, parent_w, parent_panel_h);
    let child_rect = Rect::new(child_dx + MENU_RIM, child_dy + MENU_RIM, child_w, child_panel_h);

    let total_w = parent_rect.right() + MENU_RIM;
    let total_h = (parent_rect.bottom().max(child_rect.bottom())) + MENU_SHADOW_Y;

    let mut surface = Surface {
        logical_size: (total_w, total_h),
        exclusive_zone: -1,
        ..Default::default()
    };
    // Paint parent first, then child on top.
    surface.quads.extend(parent_surf.quads);
    surface.texts.extend(parent_surf.texts);
    surface.icons.extend(parent_surf.icons);
    surface.blur_regions.extend(parent_surf.blur_regions);
    surface.input_regions.extend(parent_surf.input_regions);

    surface.quads.extend(child_surf.quads);
    surface.texts.extend(child_surf.texts);
    surface.icons.extend(child_surf.icons);
    surface.blur_regions.extend(child_surf.blur_regions);
    surface.input_regions.extend(child_surf.input_regions);

    let mut hits = Vec::with_capacity(parent_hits.len() + child_hits.len());
    for (mut r, id) in parent_hits {
        r.x += parent_dx;
        r.y += parent_dy;
        hits.push((r, MenuHit::Parent(id)));
    }
    for (mut r, id) in child_hits {
        r.x += child_dx;
        r.y += child_dy;
        hits.push((r, MenuHit::Child(id)));
    }

    SubmenuLayout { surface, hits, parent_rect, child_rect }
}

pub const TOOLTIP_RADIUS: f32 = 8.0;
pub const TOOLTIP_MAX_W: f32 = 320.0;
pub const TOOLTIP_PAD_X: f32 = 10.0;
pub const TOOLTIP_PAD_Y: f32 = 6.0;
pub const TOOLTIP_TEXT_SIZE: f32 = 12.0;
pub const TOOLTIP_LINE_H: f32 = 16.0;
pub const TOOLTIP_SHADOW_Y: f32 = 4.0;

/// Truncate a single line to fit approximately `max_w` px using the
/// renderer's width estimate (delegates to `truncate_text`).
fn clamp_line(text: &str, max_w: f32, weight: u16) -> String {
    truncate_text(text, max_w, TOOLTIP_TEXT_SIZE, weight)
}

/// Build a click-through macOS-style tray tooltip pill (radius 8, glass
/// 0.76, 12px text: title 600 + optional body 400, two lines max, width
/// clamped to 320px). Emits an EMPTY `input_regions` so pointer events
/// pass straight through.
pub fn tooltip_pill(title: &str, body: Option<&str>, solid: bool) -> Surface {
    let t = title.trim();
    let b = body.map(str::trim).filter(|s| !s.is_empty() && *s != t);
    let max_text_w = TOOLTIP_MAX_W - 2.0 * TOOLTIP_PAD_X;
    let title_line = (!t.is_empty()).then(|| clamp_line(t, max_text_w, 600));
    let body_line = b.map(|s| clamp_line(s, max_text_w, 400));

    let mut lines: Vec<(String, u16)> = Vec::with_capacity(2);
    if let Some(tl) = title_line {
        lines.push((tl, 600));
    }
    if let Some(bl) = body_line {
        lines.push((bl, 400));
    }
    if lines.is_empty() {
        return Surface::default();
    }

    let w_est = |s: &str, weight: u16| estimate_text_width(s, TOOLTIP_TEXT_SIZE, weight) * 1.12;
    let content_w = lines
        .iter()
        .map(|(s, w)| w_est(s, *w))
        .fold(0.0f32, f32::max);
    let pill_w = (content_w + 2.0 * TOOLTIP_PAD_X).clamp(48.0, TOOLTIP_MAX_W);
    let pill_h = lines.len() as f32 * TOOLTIP_LINE_H + 2.0 * TOOLTIP_PAD_Y;

    let panel = Rect::new(MENU_RIM, MENU_RIM, pill_w, pill_h);
    let mut s = Surface {
        logical_size: (pill_w + 2.0 * MENU_RIM, pill_h + MENU_RIM + TOOLTIP_SHADOW_Y),
        exclusive_zone: -1,
        input_regions: Vec::new(), // click-through
        ..Default::default()
    };
    // Full-height shadow starting at panel.y to avoid top translucent band.
    s.quads.push(Quad::new(
        Rect::new(panel.x, panel.y, panel.w, panel.h + TOOLTIP_SHADOW_Y),
        TOOLTIP_RADIUS,
        Color::hex(0x000000, MENU_SHADOW_ALPHA),
        QuadKind::Solid,
    ));
    s.quads.push(Quad::new(
        Rect::new(
            panel.x - MENU_RIM,
            panel.y - MENU_RIM,
            panel.w + 2.0 * MENU_RIM,
            panel.h + 2.0 * MENU_RIM,
        ),
        TOOLTIP_RADIUS + MENU_RIM,
        Color::hex(0xffffff, MENU_RIM_ALPHA),
        QuadKind::Solid,
    ));
    s.quads.push(Quad::new(panel, TOOLTIP_RADIUS, glass_color(solid), QuadKind::Glass));
    if !solid {
        s.blur_regions.push(panel.inset(1.0));
    }

    let text_w = (pill_w - 2.0 * TOOLTIP_PAD_X).max(0.0);
    for (i, (line, weight)) in lines.iter().enumerate() {
        let color = if i == 0 { primary() } else { secondary() };
        let y = panel.y + TOOLTIP_PAD_Y + i as f32 * TOOLTIP_LINE_H;
        s.texts.push(
            TextItem::new(panel.x + TOOLTIP_PAD_X, y, text_w, line, TOOLTIP_TEXT_SIZE, color)
                .weight(*weight)
                .clip(Rect::new(panel.x + TOOLTIP_PAD_X, panel.y, text_w, panel.h)),
        );
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::breeze_icon;

    fn sample_entries(n: usize) -> Vec<MenuEntry> {
        (0..n).map(|i| MenuEntry::item(i as i32 + 1, format!("Item {}", i + 1))).collect()
    }

    #[test]
    fn menu_panel_width_clamps_to_220_and_360() {
        let short = MenuView { entries: vec![MenuEntry::item(1, "Quit")], ..Default::default() };
        let (_, _, w_short) = menu_panel(&short, false);
        assert_eq!(w_short, MENU_MIN_W);

        let long = MenuView {
            entries: vec![MenuEntry {
                id: 1,
                label: "An extremely long menu item label that definitely exceeds maximum panel width".into(),
                shortcut: "Ctrl+Shift+Alt+K".into(),
                submenu: true,
                ..MenuEntry::item(1, "")
            }],
            ..Default::default()
        };
        let (_, _, w_long) = menu_panel(&long, false);
        assert_eq!(w_long, MENU_MAX_W);
    }

    #[test]
    fn menu_panel_rows_separators_header_and_glass() {
        let mut e_icon = MenuEntry::item(4, "Open");
        e_icon.icon = Some(BarIcon::Themed {
            path: breeze_icon("status/22/audio-volume-high-symbolic.svg"),
            symbolic: true,
        });
        let mut e_disabled = MenuEntry::item(5, "Disabled");
        e_disabled.enabled = false;
        let view = MenuView {
            title: Some("Audio".into()),
            subtitle: Some("Output: Speakers".into()),
            entries: vec![
                MenuEntry { toggle: MenuToggle::Check(true), ..MenuEntry::item(1, "Muted") },
                MenuEntry { toggle: MenuToggle::Radio(true), ..MenuEntry::item(2, "Speakers") },
                MenuEntry::separator(3),
                e_icon,
                e_disabled,
                MenuEntry { shortcut: "Ctrl+Q".into(), submenu: true, ..MenuEntry::item(6, "More") },
            ],
            hover: Some(1),
            scroll: 0,
        };
        let (s, hits, pw) = menu_panel(&view, false);
        assert!(pw >= MENU_MIN_W && pw <= MENU_MAX_W);
        // Calibrated glass alpha (Brayan 2026-12-24: 0.88 too opaque vs Raycast), radius 12, blur region set, shadow behind.
        let glass = s.quads.iter().find(|q| q.kind == QuadKind::Glass).unwrap();
        assert!((glass.color.3 - matcha_theme::GLASS_OPACITY).abs() < 1e-6);
        assert_eq!(glass.radius, MENU_RADIUS);
        assert_eq!(s.blur_regions.len(), 1);
        assert!(s.quads.iter().any(|q| q.kind == QuadKind::Solid && q.color.3 == MENU_SHADOW_ALPHA && q.rect.bottom() > glass.rect.bottom()));
        // Hover pill: white 0.12, radius 6 (concentric), inset x 6.
        let sel = s.quads.iter().find(|q| q.kind == QuadKind::Selection).unwrap();
        assert!((sel.color.3 - MENU_HOVER_ALPHA).abs() < 1e-6);
        assert_eq!(sel.radius, MENU_PILL_RADIUS);
        assert_eq!(sel.rect.x, glass.rect.x + MENU_PILL_INSET_X);
        assert_eq!(sel.rect.h, MENU_ROW_H);
        // Checkmark text, radio dot, icon, shortcut, chevron present.
        assert!(s.texts.iter().any(|t| t.text == "\u{2713}"));
        assert!(s.quads.iter().any(|q| q.kind == QuadKind::Dot));
        assert_eq!(s.icons.len(), 1);
        assert!(s.icons[0].tint.is_some());
        assert!(s.texts.iter().any(|t| t.text == "Ctrl+Q" && t.align_right && t.size == MENU_SHORTCUT_SIZE));
        assert!(s.texts.iter().any(|t| t.text == "\u{203a}"));
        // Header title 600, subtitle 12.
        assert!(s.texts.iter().any(|t| t.text == "Audio" && t.weight == 600));
        assert!(s.texts.iter().any(|t| t.text == "Output: Speakers" && t.size == MENU_SUBTITLE_SIZE));
        // Disabled entry dimmed at 0.45 alpha.
        let disabled_t = s.texts.iter().find(|t| t.text == "Disabled").unwrap();
        assert!((disabled_t.color.3 - MENU_DISABLED_ALPHA).abs() < 1e-6);
        // Non-separator rows produce hits; separators do not.
        assert_eq!(hits.len(), 5);
        assert!(!hits.iter().any(|(_, id)| *id == 3));
        // Weight stays 400 even on hovered row.
        let hovered_t = s.texts.iter().find(|t| t.text == "Muted").unwrap();
        assert_eq!(hovered_t.weight, 400);
        // Two hairlines: under header + entry separator.
        assert_eq!(s.quads.iter().filter(|q| q.kind == QuadKind::Hairline).count(), 2);
        // Solid menu has no blur and opaque glass.
        let (solid_s, _, _) = menu_panel(&view, true);
        assert!(solid_s.blur_regions.is_empty());
        assert_eq!(solid_s.quads.iter().find(|q| q.kind == QuadKind::Glass).unwrap().color.3, 1.0);
    }

    #[test]
    fn menu_panel_hover_on_disabled_does_not_draw_pill() {
        let mut e = MenuEntry::item(1, "Unavailable");
        e.enabled = false;
        let view = MenuView { entries: vec![e], hover: Some(1), ..Default::default() };
        let (s, _, _) = menu_panel(&view, false);
        assert!(!s.quads.iter().any(|q| q.kind == QuadKind::Selection));
    }

    #[test]
    fn menu_panel_scroll_caps_at_24_and_shows_indicators() {
        let entries = sample_entries(32);
        let top = MenuView { entries: entries.clone(), scroll: 0, ..Default::default() };
        let (s_top, h_top, _) = menu_panel(&top, false);
        assert_eq!(h_top.len(), MENU_MAX_VISIBLE_ROWS);
        assert_eq!(h_top[0].1, 1);
        assert!(!s_top.texts.iter().any(|t| t.text == "\u{2303}"));
        assert!(s_top.texts.iter().any(|t| t.text == "\u{2304}"));

        let mid = MenuView { entries: entries.clone(), scroll: 4, ..Default::default() };
        let (s_mid, h_mid, _) = menu_panel(&mid, false);
        assert_eq!(h_mid.len(), MENU_MAX_VISIBLE_ROWS);
        assert_eq!(h_mid[0].1, 5);
        assert!(s_mid.texts.iter().any(|t| t.text == "\u{2303}"));
        assert!(s_mid.texts.iter().any(|t| t.text == "\u{2304}"));

        let end = MenuView { entries, scroll: 99, ..Default::default() };
        let (s_end, h_end, _) = menu_panel(&end, false);
        assert_eq!(h_end.len(), MENU_MAX_VISIBLE_ROWS);
        assert_eq!(h_end.last().unwrap().1, 32);
        assert!(s_end.texts.iter().any(|t| t.text == "\u{2303}"));
        assert!(!s_end.texts.iter().any(|t| t.text == "\u{2304}"));
    }

    #[test]
    fn submenu_flyout_places_child_left_and_separates_hits() {
        let parent = MenuView {
            entries: vec![
                MenuEntry::item(10, "Open"),
                MenuEntry { submenu: true, ..MenuEntry::item(20, "Output Device") },
                MenuEntry::item(30, "Quit"),
            ],
            hover: Some(20),
            ..Default::default()
        };
        let child = MenuView {
            entries: vec![
                MenuEntry { toggle: MenuToggle::Radio(true), ..MenuEntry::item(100, "Speakers") },
                MenuEntry { toggle: MenuToggle::Radio(false), ..MenuEntry::item(101, "Headphones") },
            ],
            hover: Some(100),
            ..Default::default()
        };
        let layout = menu_with_submenu(&parent, &child, 20, false);
        assert!(layout.child_rect.right() < layout.parent_rect.x, "child sits LEFT of parent");
        assert!((layout.parent_rect.x - layout.child_rect.right() - MENU_SUBMENU_GAP).abs() < 1e-4);
        let p_row = layout.hits.iter().find(|(_, h)| *h == MenuHit::Parent(20)).unwrap().0;
        let c_row = layout.hits.iter().find(|(_, h)| *h == MenuHit::Child(100)).unwrap().0;
        assert!((c_row.y - p_row.y).abs() < 1e-4, "first child row aligns with parent row");
        assert!(layout.child_rect.y >= MENU_RIM && layout.parent_rect.y >= MENU_RIM);
        assert!(layout.parent_rect.right() <= layout.surface.logical_size.0);
        assert!(layout.hits.iter().any(|(_, h)| *h == MenuHit::Parent(10)));
        assert!(layout.hits.iter().any(|(_, h)| *h == MenuHit::Child(101)));
        assert_eq!(layout.surface.blur_regions.len(), 2);
    }

    #[test]
    fn tooltip_pill_is_click_through_two_lines_clamped() {
        let s = tooltip_pill(
            "Network Manager",
            Some("Connected to Matcha-WiFi with a very long status string that should truncate gracefully inside the maximum tooltip pill width"),
            false,
        );
        assert!(s.input_regions.is_empty(), "tooltip must be click-through");
        assert_eq!(s.blur_regions.len(), 1);
        assert!(s.logical_size.0 <= TOOLTIP_MAX_W + 2.0 * MENU_RIM);
        let glass = s.quads.iter().find(|q| q.kind == QuadKind::Glass).unwrap();
        assert_eq!(glass.radius, TOOLTIP_RADIUS);
        // Brayan 2026-12-24: 0.88 too opaque vs Raycast; calibrated to GLASS_OPACITY (0.76).
        assert!((glass.color.3 - matcha_theme::GLASS_OPACITY).abs() < 1e-6);
        assert_eq!(s.texts.len(), 2);
        assert_eq!(s.texts[0].weight, 600);
        assert_eq!(s.texts[0].size, TOOLTIP_TEXT_SIZE);
        assert_eq!(s.texts[1].weight, 400);
        assert!(s.texts[1].text.ends_with('\u{2026}'));

        // Same title and body collapses to a single line.
        let one = tooltip_pill("Audio", Some("Audio"), false);
        assert_eq!(one.texts.len(), 1);
        assert!(one.input_regions.is_empty());

        // Solid tooltip disables blur.
        let solid = tooltip_pill("Audio", None, true);
        assert!(solid.blur_regions.is_empty());
        assert_eq!(solid.quads.iter().find(|q| q.kind == QuadKind::Glass).unwrap().color.3, 1.0);
    }

    #[test]
    fn long_menu_and_bottom_flyout_fit_720p_output() {
        // 720p logical output minus bar (32) + gaps (4 + 8) = 676px available.
        let avail_h = 720.0 - 36.0 - 8.0;
        let mut entries = sample_entries(35);
        entries[34].submenu = true;
        let parent = MenuView {
            title: Some("Very Long Tray Menu".into()),
            subtitle: Some("Subtitle line".into()),
            entries,
            scroll: 35, // scrolled to very bottom
            ..Default::default()
        };
        let child = MenuView { entries: sample_entries(10), ..Default::default() };

        let layout = menu_with_submenu_fit(&parent, &child, 35, false, avail_h);
        assert!(
            layout.parent_rect.bottom() + MENU_SHADOW_Y <= avail_h + 0.5,
            "parent bottom {} exceeded avail_h {avail_h}",
            layout.parent_rect.bottom() + MENU_SHADOW_Y
        );
        assert!(layout.child_rect.y >= MENU_RIM, "child clipped above top");
        assert!(
            layout.child_rect.bottom() + MENU_SHADOW_Y <= avail_h + 0.5,
            "child bottom {} exceeded avail_h {avail_h}",
            layout.child_rect.bottom() + MENU_SHADOW_Y
        );
        // Very last parent row (35) is reachable.
        assert!(layout.hits.iter().any(|(_, h)| *h == MenuHit::Parent(35)));
        // All 10 child rows fit cleanly inside the independently repositioned flyout.
        assert!(layout.hits.iter().any(|(_, h)| *h == MenuHit::Child(10)));
        // Child shifted up above the bottom parent row to stay on output.
        let p_row = layout.hits.iter().find(|(_, h)| *h == MenuHit::Parent(35)).unwrap().0;
        assert!(layout.child_rect.y < p_row.y - MENU_PAD);
    }

    #[test]
    fn long_label_and_shortcut_truncate_without_overlap_and_stay_in_panel() {
        let view = MenuView {
            title: Some("An absurdly long tray menu header title that must truncate cleanly".into()),
            entries: vec![MenuEntry {
                id: 1,
                label: "An extremely long menu item label that definitely exceeds maximum panel width".into(),
                shortcut: "Ctrl+Shift+Alt+K".into(),
                submenu: true,
                ..MenuEntry::item(1, "")
            }],
            ..Default::default()
        };
        let (s, _, pw) = menu_panel(&view, false);
        assert_eq!(pw, MENU_MAX_W);
        let glass = s.quads.iter().find(|q| q.kind == QuadKind::Glass).unwrap().rect;

        // Header truncated with ellipsis.
        let title_t = &s.texts[0];
        assert!(title_t.text.ends_with('\u{2026}'), "title not truncated: {}", title_t.text);

        // Find shortcut and label text items.
        let sc_t = s.texts.iter().find(|t| t.align_right).expect("shortcut text");
        let label_t = s
            .texts
            .iter()
            .find(|t| t.text.ends_with('\u{2026}') && t.y > title_t.y && !t.align_right)
            .expect("truncated label text");
        let label_est_right =
            label_t.x + estimate_text_width(&label_t.text, MENU_LABEL_SIZE, 400) * FALLBACK_W_FACTOR;
        assert!(
            label_est_right <= sc_t.x + 0.5,
            "label right {label_est_right} overlapped shortcut x {}",
            sc_t.x
        );

        // Cheap CPU render check: zero opaque pixels leak outside the panel shadow/rim bounds.
        let mut icons = crate::icons::IconCache::default();
        let mut text = crate::text::TextEngine::new();
        let img = crate::cpu::render_transparent(&s, 1.0, &mut icons, &mut text);
        let left_lim = (glass.x - MENU_RIM - 1.0).max(0.0) as u32;
        let right_lim = (glass.right() + MENU_RIM + 1.0).ceil() as u32;
        let top_lim = (glass.y - MENU_RIM - 1.0).max(0.0) as u32;
        let bot_lim = (glass.bottom() + MENU_SHADOW_Y + 1.0).ceil() as u32;
        for y in 0..img.h {
            for x in 0..img.w {
                let outside = x < left_lim || x >= right_lim || y < top_lim || y >= bot_lim;
                if outside {
                    let a = img.rgba[((y * img.w + x) * 4 + 3) as usize];
                    assert_eq!(a, 0, "pixel leaked outside panel bounds at ({x}, {y}), alpha={a}");
                }
            }
        }
    }

    #[test]
    fn wide_cjk_label_and_shortcut_contained_by_clip_on_cpu() {
        // Full-width CJK glyphs exceed the ASCII-biased width estimate, so
        // ellipsis truncation alone can overflow without per-item clipping.
        let cjk_label = "日本語メニュー項目テスト全角文字列が非常に長いラベル";
        let view = MenuView {
            entries: vec![MenuEntry {
                id: 1,
                label: cjk_label.into(),
                shortcut: "Ctrl+Shift+K".into(),
                submenu: true,
                ..MenuEntry::item(1, "")
            }],
            ..Default::default()
        };
        let (s, _, pw) = menu_panel(&view, false);
        assert_eq!(pw, MENU_MAX_W);
        let glass = s.quads.iter().find(|q| q.kind == QuadKind::Glass).unwrap().rect;
        let sc_t = s.texts.iter().find(|t| t.align_right).expect("shortcut text");
        let label_t = s
            .texts
            .iter()
            .find(|t| !t.align_right && !t.align_center)
            .expect("label text");
        let label_clip = label_t.clip.expect("label must carry clip rect");
        let sc_clip = sc_t.clip.expect("shortcut must carry clip rect");

        // Label clip must stay inside panel and reserve gap before shortcut.
        assert!(label_clip.x >= glass.x);
        assert!(label_clip.right() <= sc_clip.x - MENU_LABEL_SHORTCUT_GAP + 0.5);
        assert!(sc_clip.right() <= glass.right());

        let mut icons = crate::icons::IconCache::default();
        let mut text = crate::text::TextEngine::new();

        // 1. Full panel transparent CPU render: zero pixels leak outside panel bounds.
        let img = crate::cpu::render_transparent(&s, 1.0, &mut icons, &mut text);
        let left_lim = (glass.x - MENU_RIM - 1.0).max(0.0) as u32;
        let right_lim = (glass.right() + MENU_RIM + 1.0).ceil() as u32;
        let top_lim = (glass.y - MENU_RIM - 1.0).max(0.0) as u32;
        let bot_lim = (glass.bottom() + MENU_SHADOW_Y + 1.0).ceil() as u32;
        for y in 0..img.h {
            for x in 0..img.w {
                if x < left_lim || x >= right_lim || y < top_lim || y >= bot_lim {
                    let a = img.rgba[((y * img.w + x) * 4 + 3) as usize];
                    assert_eq!(a, 0, "CJK panel pixel leaked at ({x}, {y}), alpha={a}");
                }
            }
        }

        // 2. Render only the label TextItem onto a transparent canvas: strictly
        //    zero pixels outside label_clip (guaranteed even if CJK glyphs exceed
        //    estimated width).
        let (bw, bh) = s.buffer_size(1.0);
        let mut label_buf = vec![0u8; (bw * bh * 4) as usize];
        text.draw_cpu(label_t, 1.0, bw, bh, &mut label_buf);
        let (cx0, cy0, cx1, cy1) = crate::text_clip_bounds(Some(label_clip), 1.0, bw, bh);
        for y in 0..bh as i32 {
            for x in 0..bw as i32 {
                if x < cx0 || x >= cx1 || y < cy0 || y >= cy1 {
                    let a = label_buf[((y as u32 * bw + x as u32) * 4 + 3) as usize];
                    assert_eq!(
                        a, 0,
                        "CJK label leaked outside label clip ({cx0},{cy0})-({cx1},{cy1}) at ({x}, {y}), alpha={a}"
                    );
                }
            }
        }
        // Sanity: the label actually drew glyphs inside the clip (or if no CJK
        // font is installed, at least tofu/ellipsis glyphs).
        let lit = label_buf.chunks_exact(4).filter(|p| p[3] > 0).count();
        assert!(lit > 0, "expected label glyphs rendered inside clip");
    }
}
