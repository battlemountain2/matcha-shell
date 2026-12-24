//! Pure shell state: panel visibility, Mod+K hint rule, dock merge.
//! Wayland presentation lives in main.rs; this is unit-testable.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel { None, Launcher, Clipboard }

#[derive(Clone, Debug)]
pub struct ShellState {
    pub panel: Panel,
    pub query: String,
    pub selected: usize,
    pub launcher_opens: u32,
    pub modk_used: bool,
    pub dock_visible: bool,
    pub dock_pointer: Option<f32>,
}
impl Default for ShellState {
    fn default() -> Self {
        Self { panel: Panel::None, query: String::new(), selected: 0,
               launcher_opens: 0, modk_used: false, dock_visible: true, dock_pointer: None }
    }
}
impl ShellState {
    pub fn toggle(&mut self, panel: Panel) {
        if self.panel == panel {
            self.panel = Panel::None;
        } else {
            self.panel = panel;
            self.query.clear();
            self.selected = 0;
            if panel == Panel::Launcher { self.launcher_opens += 1; }
        }
    }
    pub fn set_panel(&mut self, panel: Panel) {
        if self.panel != panel { self.toggle(panel); }
    }
    /// Mod+K subtle on first launcher screen only; per-page label after.
    pub fn modk_label(&self) -> Option<&'static str> {
        match self.panel {
            Panel::Launcher if self.query.is_empty() && !self.modk_used
                && self.launcher_opens <= 5 => Some("Mod+K"),
            Panel::Launcher => Some("Mod+K  Actions"),
            Panel::Clipboard => Some("Mod+K  Pin \u{b7} Remove \u{b7} Clear"),
            Panel::None => None,
        }
    }
    pub fn move_selection(&mut self, delta: i32, len: usize) {
        if len == 0 { self.selected = 0; return; }
        let cur = self.selected.min(len - 1) as i32;
        self.selected = (cur + delta).clamp(0, len as i32 - 1) as usize;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn modk_first_screen_then_per_page() {
        let mut s = ShellState::default();
        s.toggle(Panel::Launcher);
        assert_eq!(s.modk_label(), Some("Mod+K"));
        s.query = "steam".into();
        assert_eq!(s.modk_label(), Some("Mod+K  Actions"));
        s.toggle(Panel::Clipboard);
        assert!(s.modk_label().unwrap().contains("Pin"));
        s.toggle(Panel::Clipboard);
        assert_eq!(s.panel, Panel::None);
    }
    #[test]
    fn selection_clamps() {
        let mut s = ShellState::default();
        s.move_selection(5, 3); assert_eq!(s.selected, 2);
        s.move_selection(-9, 3); assert_eq!(s.selected, 0);
    }
}
