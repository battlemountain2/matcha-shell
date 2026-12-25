//! Pure shell state: panel visibility, Mod+K hint rule, panel geometry,
//! compositor window aggregation. Wayland presentation lives in main.rs;
//! this is unit-testable.
//!
//! Panels are mutually exclusive (daemon enforces, UI mirrors). Every
//! panel is a layer surface in the `matcha-*` namespace, created on
//! show and destroyed on hide, exclusive keyboard, fullscreen input
//! catcher so outside-click dismisses; the visible panel rect inside
//! is the only blur region.

pub mod animation;
pub mod capture;
pub mod favicon;
pub mod notifications;
pub mod live_data;
pub mod menubar;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    None,
    Launcher,
    Clipboard,
    ControlCenter,
    Notifications,
    Settings,
    Wallpaper,
    Lock,
    AppGrid,
    Overview,
    Session,
}

impl Panel {
    pub const ALL: [Panel; 10] = [
        Panel::Launcher, Panel::Clipboard, Panel::ControlCenter,
        Panel::Notifications, Panel::Settings, Panel::Wallpaper,
        Panel::Lock, Panel::AppGrid, Panel::Overview, Panel::Session,
    ];
    /// Daemon verb / `panel=` status value.
    pub fn name(self) -> &'static str {
        match self {
            Panel::None => "none",
            Panel::Launcher => "launcher",
            Panel::Clipboard => "clipboard",
            Panel::ControlCenter => "control-center",
            Panel::Notifications => "notifications",
            Panel::Settings => "settings",
            Panel::Wallpaper => "wallpaper",
            Panel::Lock => "lock",
            Panel::AppGrid => "app-grid",
            Panel::Overview => "overview",
            Panel::Session => "session",
        }
    }
    pub fn from_name(name: &str) -> Option<Panel> {
        Panel::ALL.iter().copied().find(|p| p.name() == name)
    }
    /// Layer-shell namespace. Umbriel blur rule:
    /// `^matcha-(bar|dock|launcher|clipboard|control-center|notifications|settings|wallpaper|lock|app-grid|overview|session|menu|osd)$`
    pub fn namespace(self) -> &'static str {
        match self {
            Panel::None => "matcha-none",
            Panel::Launcher => "matcha-launcher",
            Panel::Clipboard => "matcha-clipboard",
            Panel::ControlCenter => "matcha-control-center",
            Panel::Notifications => "matcha-notifications",
            Panel::Settings => "matcha-settings",
            Panel::Wallpaper => "matcha-wallpaper",
            Panel::Lock => "matcha-lock",
            Panel::AppGrid => "matcha-app-grid",
            Panel::Overview => "matcha-overview",
            Panel::Session => "matcha-session",
        }
    }
    /// Visible panel size in logical px (lock is fullscreen).
    pub fn size(self) -> (f32, f32) {
        match self {
            Panel::Launcher | Panel::Clipboard => (880.0, 560.0),
            Panel::ControlCenter => (420.0, 510.0), // == surfaces-core layout panel
            Panel::Notifications => (380.0, 560.0),
            Panel::Settings => (1060.0, 700.0),
            Panel::Wallpaper => (880.0, 560.0),
            Panel::AppGrid => (880.0, 620.0),
            Panel::Overview => (880.0, 560.0),
            Panel::Session => (400.0, 384.0),
            Panel::Lock | Panel::None => (0.0, 0.0),
        }
    }
    /// Visible panel rect inside the fullscreen catcher surface.
    /// Control center / notifications hug the top-right under the
    /// bar; session anchors top-left under the Diamond mark (the
    /// Apple-menu drop-down spot, x aligned with the mark pill);
    /// the rest center horizontally. Clamped inside small outputs.
    pub fn rect_in(self, surf_w: f32, surf_h: f32) -> (f32, f32, f32, f32) {
        if self == Panel::Lock {
            return (0.0, 0.0, surf_w, surf_h);
        }
        let (w, h) = self.size();
        let w = w.min(surf_w);
        let h = h.min(surf_h);
        let x = match self {
            Panel::ControlCenter | Panel::Notifications => (surf_w - w - 12.0).max(0.0),
            // Anchored menu: left edge aligns with the menu-bar
            // mark pill (x=8), not screen center.
            Panel::Session => 8.0_f32.min((surf_w - w).max(0.0)),
            _ => ((surf_w - w) / 2.0).max(0.0),
        };
        let y = match self {
            // Under the 32px bar + 8px air, like CC/notifications.
            Panel::ControlCenter | Panel::Notifications | Panel::Session => 40.0,
            Panel::Settings => ((surf_h - h) / 2.0).max(40.0),
            _ => 110.0_f32.min((surf_h - h).max(0.0)),
        };
        (x, y.min((surf_h - h).max(0.0)), w, h)
    }
}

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
            Panel::Launcher => Some("Actions  Mod+K"),
            Panel::Clipboard => Some("Mod+K  Pin \u{b7} Remove \u{b7} Clear"),
            Panel::AppGrid => Some("Mod+K  Favorite \u{b7} Open"),
            Panel::Notifications => Some("Mod+K  Dismiss \u{b7} Clear"),
            _ => None,
        }
    }
    pub fn move_selection(&mut self, delta: i32, len: usize) {
        if len == 0 { self.selected = 0; return; }
        let cur = self.selected.min(len - 1) as i32;
        self.selected = (cur + delta).clamp(0, len as i32 - 1) as usize;
    }
}

/// One compositor window, from foreign-toplevel protocols.
/// `minimized`/`activated` are only known from
/// zwlr-foreign-toplevel-management; ext-foreign-toplevel-list
/// carries app_id/title only, so those stay false there (never faked).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowInfo {
    pub app_id: String,
    pub title: String,
    pub minimized: bool,
    pub activated: bool,
    pub fullscreen: bool,
}

/// Where the dock's running set came from, in preference order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowSource {
    /// zwlr-foreign-toplevel-management-v1: state included.
    WlrForeignToplevel,
    /// ext-foreign-toplevel-list-v1: app_id/title only.
    ExtForeignToplevelList,
    /// No toplevel global: /proc scan with background filtering.
    ProcFallback,
}
impl WindowSource {
    pub fn label(self) -> &'static str {
        match self {
            WindowSource::WlrForeignToplevel => "wlr-foreign-toplevel",
            WindowSource::ExtForeignToplevelList => "ext-foreign-toplevel-list",
            WindowSource::ProcFallback => "proc-fallback",
        }
    }
}

/// Per-app window rollup for the dock: count, all-minimized, any-focused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppWindows {
    pub app_id: String, // lowercased
    pub count: u32,
    pub all_minimized: bool,
    pub any_activated: bool,
}

pub fn aggregate_windows(windows: &[WindowInfo]) -> Vec<AppWindows> {
    let mut out: Vec<AppWindows> = Vec::new();
    for w in windows {
        let id = w.app_id.to_lowercase();
        if id.is_empty() { continue; }
        match out.iter_mut().find(|a| a.app_id == id) {
            Some(a) => {
                a.count += 1;
                a.all_minimized &= w.minimized;
                a.any_activated |= w.activated;
            }
            None => out.push(AppWindows {
                app_id: id, count: 1,
                all_minimized: w.minimized, any_activated: w.activated,
            }),
        }
    }
    out
}

/// Does a compositor app_id refer to this desktop entry? Matches the
/// desktop id, its last dotted segment, the exec basename, or the
/// app name, all case-insensitive. (app_id "com.mitchellh.ghostty"
/// vs desktop id "com.mitchellh.ghostty"; "steam" vs "steam".)
pub fn app_id_matches(app_id: &str, desktop_id: &str, exec_base: &str, name: &str) -> bool {
    let app = app_id.to_lowercase();
    let desk = desktop_id.to_lowercase();
    app == desk
        || desk.rsplit('.').next() == Some(app.as_str())
        || app.rsplit('.').next() == Some(desk.as_str())
        || app == exec_base.to_lowercase()
        || app == name.to_lowercase()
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
        assert_eq!(s.modk_label(), Some("Actions  Mod+K"));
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
    #[test]
    fn panels_exclusive_names_namespaces() {
        let mut s = ShellState::default();
        for p in Panel::ALL {
            s.set_panel(p);
            assert_eq!(s.panel, p);
            assert_eq!(Panel::from_name(p.name()), Some(p));
            assert!(p.namespace().starts_with("matcha-"), "{}", p.namespace());
        }
        assert_eq!(Panel::from_name("bogus"), None);
        // Namespaces unique.
        let mut ns: Vec<&str> = Panel::ALL.iter().map(|p| p.namespace()).collect();
        ns.sort(); ns.dedup();
        assert_eq!(ns.len(), Panel::ALL.len());
    }
    #[test]
    fn panel_rects_inside_output() {
        for p in Panel::ALL {
            let (x, y, w, h) = p.rect_in(1920.0, 1080.0);
            assert!(x >= 0.0 && y >= 0.0 && x + w <= 1920.0 && y + h <= 1080.0,
                    "{p:?} {x} {y} {w} {h}");
            let (x, y, w, h) = p.rect_in(1280.0, 720.0);
            assert!(x >= 0.0 && y >= 0.0 && x + w <= 1280.0 && y + h <= 720.0,
                    "small {p:?} {x} {y} {w} {h}");
        }
        // Control center hugs top-right, launcher centers.
        assert_eq!(Panel::ControlCenter.rect_in(1920.0, 1080.0).0, 1920.0 - 420.0 - 12.0);
        assert_eq!(Panel::Launcher.rect_in(1920.0, 1080.0).0, (1920.0 - 880.0) / 2.0);
        assert_eq!(Panel::Lock.rect_in(1920.0, 1080.0), (0.0, 0.0, 1920.0, 1080.0));
        // Session is an anchored menu under the mark, never centered.
        assert_eq!(Panel::Session.rect_in(1920.0, 1080.0), (8.0, 40.0, 400.0, 384.0));
        assert_eq!(Panel::Session.rect_in(1280.0, 720.0).0, 8.0);
    }
    #[test]
    fn window_aggregation_and_matching() {
        let wins = vec![
            WindowInfo { app_id: "com.mitchellh.ghostty".into(), title: "a".into(),
                         minimized: false, activated: true, fullscreen: false },
            WindowInfo { app_id: "com.mitchellh.ghostty".into(), title: "b".into(),
                         minimized: true, activated: false, fullscreen: false },
            WindowInfo { app_id: "steam".into(), title: "Steam".into(),
                         minimized: true, activated: false, fullscreen: false },
            WindowInfo::default(),
        ];
        let agg = aggregate_windows(&wins);
        assert_eq!(agg.len(), 2);
        assert_eq!(agg[0].count, 2);
        assert!(!agg[0].all_minimized && agg[0].any_activated);
        assert!(agg[1].all_minimized);
        assert!(app_id_matches("com.mitchellh.ghostty", "com.mitchellh.ghostty", "ghostty", "Ghostty"));
        assert!(app_id_matches("ghostty", "com.mitchellh.ghostty", "ghostty", "Ghostty"));
        assert!(app_id_matches("steam", "steam", "steam", "Steam"));
        assert!(!app_id_matches("vesktop", "steam", "steam", "Steam"));
    }
}
