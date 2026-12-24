//! Overview placeholder model for Umbriel workspaces/windows.
//! Umbriel (niri-style) owns the real overview; this model mirrors its
//! shape so the shell can render workspace thumbnails, window picks, and
//! the Mod+G gaming workspace without inventing a second window manager.

use crate::geometry::Rect;

pub const GAMING_WORKSPACE: u32 = 9; // Mod+G

#[derive(Clone, Debug)]
pub struct WindowInfo {
    pub id: u64,
    pub app: String,
    pub title: String,
    pub focused: bool,
    pub floating: bool,
}

#[derive(Clone, Debug)]
pub struct Workspace {
    pub id: u32,
    pub name: String,
    pub windows: Vec<WindowInfo>,
}

impl Workspace {
    pub fn is_gaming(&self) -> bool {
        self.id == GAMING_WORKSPACE
    }
    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }
}

#[derive(Clone, Debug)]
pub struct Overview {
    pub open: bool,
    pub workspaces: Vec<Workspace>,
    pub active_workspace: u32,
    /// Keyboard cursor: (workspace index, window index within it).
    pub cursor: (usize, usize),
}

impl Overview {
    pub fn new(workspaces: Vec<Workspace>, active_workspace: u32) -> Self {
        let cursor_ws = workspaces
            .iter()
            .position(|w| w.id == active_workspace)
            .unwrap_or(0);
        Self { open: false, workspaces, active_workspace, cursor: (cursor_ws, 0) }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            if let Some(i) = self.workspaces.iter().position(|w| w.id == self.active_workspace) {
                self.cursor.0 = i;
                self.cursor.1 = self.workspaces[i]
                    .windows
                    .iter()
                    .position(|w| w.focused)
                    .unwrap_or(0);
            }
        }
    }

    /// Mod+G: jump straight to the gaming workspace, overview or not.
    pub fn go_gaming(&mut self) -> bool {
        if self.workspaces.iter().any(|w| w.is_gaming()) {
            self.active_workspace = GAMING_WORKSPACE;
            self.open = false;
            true
        } else {
            false
        }
    }

    pub fn move_cursor(&mut self, d_workspace: i32, d_window: i32) {
        if self.workspaces.is_empty() {
            return;
        }
        let ws = (self.cursor.0 as i32 + d_workspace)
            .clamp(0, self.workspaces.len() as i32 - 1) as usize;
        let max_win = self.workspaces[ws].windows.len().saturating_sub(1);
        let win = (self.cursor.1 as i32 + d_window).clamp(0, max_win as i32) as usize;
        self.cursor = (ws, win);
    }

    /// Confirm the cursor: returns (workspace id, window id if any) for the
    /// daemon/compositor to activate, and closes the overview.
    pub fn confirm(&mut self) -> Option<(u32, Option<u64>)> {
        let ws = self.workspaces.get(self.cursor.0)?;
        let window = ws.windows.get(self.cursor.1).map(|w| w.id);
        self.active_workspace = ws.id;
        self.open = false;
        Some((ws.id, window))
    }

    pub fn cancel(&mut self) {
        self.open = false;
    }
}

/// Thumbnail grid: 16:9 cells, centered as a block in `area`, label strip
/// under each cell included in the cell height.
pub fn thumbnail_grid(area: Rect, count: usize, columns: usize, gap: f32) -> Vec<Rect> {
    if count == 0 || columns == 0 {
        return Vec::new();
    }
    let rows = count.div_ceil(columns);
    let cell_w = (area.w - gap * (columns as f32 - 1.0)) / columns as f32;
    let thumb_h = cell_w * 9.0 / 16.0;
    let cell_h = thumb_h + 24.0; // label strip
    let block_h = rows as f32 * cell_h + gap * (rows as f32 - 1.0);
    let top = area.y + (area.h - block_h) / 2.0;
    (0..count)
        .map(|i| {
            let (col, row) = (i % columns, i / columns);
            Rect::new(
                area.x + col as f32 * (cell_w + gap),
                top + row as f32 * (cell_h + gap),
                cell_w,
                cell_h,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeded() -> Overview {
        let win = |id, app: &str, focused| WindowInfo {
            id,
            app: app.into(),
            title: app.into(),
            focused,
            floating: false,
        };
        Overview::new(
            vec![
                Workspace { id: 1, name: "1".into(), windows: vec![win(10, "Ghostty", true), win(11, "Ardia", false)] },
                Workspace { id: 2, name: "2".into(), windows: vec![] },
                Workspace { id: GAMING_WORKSPACE, name: "Game".into(), windows: vec![win(90, "Steam", false)] },
            ],
            1,
        )
    }

    #[test]
    fn toggle_lands_cursor_on_focused_window() {
        let mut ov = seeded();
        ov.toggle();
        assert!(ov.open);
        assert_eq!(ov.cursor, (0, 0));
        ov.toggle();
        assert!(!ov.open);
    }

    #[test]
    fn mod_g_goes_to_gaming_workspace() {
        let mut ov = seeded();
        ov.open = true;
        assert!(ov.go_gaming());
        assert_eq!(ov.active_workspace, 9);
        assert!(!ov.open);
        assert!(ov.workspaces[2].is_gaming());
    }

    #[test]
    fn cursor_clamps_and_confirm_activates() {
        let mut ov = seeded();
        ov.toggle();
        ov.move_cursor(0, 5); // past last window
        assert_eq!(ov.cursor, (0, 1));
        ov.move_cursor(9, 0); // past last workspace, window clamps to its list
        assert_eq!(ov.cursor, (2, 0));
        ov.move_cursor(-1, 0); // empty workspace
        assert_eq!(ov.cursor, (1, 0));
        assert_eq!(ov.confirm(), Some((2, None)));
        assert_eq!(ov.active_workspace, 2);
        assert!(!ov.open);
    }

    #[test]
    fn thumbnail_grid_centered_16_9() {
        let area = Rect::new(0.0, 0.0, 1280.0, 800.0);
        let cells = thumbnail_grid(area, 3, 3, 24.0);
        assert_eq!(cells.len(), 3);
        // Block horizontally flush with area, vertically centered.
        assert_eq!(cells[0].x, 0.0);
        assert!((cells[2].right() - 1280.0).abs() < 0.001);
        let block_center = cells[0].y + cells[0].h / 2.0;
        assert!((block_center - area.center_y()).abs() < 0.001);
        // Thumbnail part is 16:9 (cell minus 24px label strip).
        let thumb_h = cells[0].h - 24.0;
        assert!((cells[0].w / thumb_h - 16.0 / 9.0).abs() < 0.001);
        assert!(thumbnail_grid(area, 0, 3, 24.0).is_empty());
    }
}
