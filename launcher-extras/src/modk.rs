//! Mod+K actions menu: first-screen subtle hint, per-page action sets,
//! keyboard navigation. No tab strip anywhere: pages are reached by
//! command/search, and Mod+K is the one actions surface (Raycast shape).
//!
//! Truthful actions only: an action that cannot run right now is absent,
//! not greyed-out decoration. Destructive actions carry `confirm` or
//! `undo` so the shell never fires them bare.

/// Launcher pages that own an action set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Launcher,
    Clipboard,
    Files,
    Translate,
    Notifications,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Safety {
    Normal,
    /// Shell shows a confirm step first (e.g. Clear History).
    Confirm,
    /// Runs immediately, shell offers undo (e.g. delete one clip).
    Undo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub id: &'static str,
    pub label: String,
    /// Printed shortcut, e.g. `Enter`, `Ctrl C`. `None` = menu-only.
    pub shortcut: Option<&'static str>,
    pub safety: Safety,
    /// Group break before this action (primary / item / page groups).
    pub separator_before: bool,
}

impl Action {
    fn new(id: &'static str, label: impl Into<String>, shortcut: Option<&'static str>) -> Self {
        Action { id, label: label.into(), shortcut, safety: Safety::Normal, separator_before: false }
    }
    /// Constructor for page action sets built outside this module
    /// (pages::page_actions); same truthfulness rules apply.
    pub fn simple(id: &'static str, label: impl Into<String>, shortcut: Option<&'static str>) -> Self {
        Action::new(id, label, shortcut)
    }
    pub fn sep(mut self) -> Self {
        self.separator_before = true;
        self
    }
    pub fn safety(mut self, s: Safety) -> Self {
        self.safety = s;
        self
    }
}

/// What the menu is acting on. Fields gate truthful actions: no pin when
/// favorites are full, no copy on a translate miss, no paste target, etc.
#[derive(Debug, Clone)]
pub struct ActionContext {
    pub item_title: Option<String>,
    pub is_app: bool,
    pub is_favorite: bool,
    pub favorites_full: bool,
    pub has_copy_text: bool,
    pub is_pinned_clip: bool,
    pub has_file_path: bool,
    /// Command ids disabled in `PageStore` (e.g. `page:calculator`, `fn:settings`).
    /// Extensions (`page:extensions`) is never filtered out so recovery stays open.
    pub disabled: Vec<String>,
    /// Usage frecency recording state; gates the Pause/Resume label.
    /// Pause/clear are offered in every root Mod+K set.
    pub usage_enabled: bool,
}
impl Default for ActionContext {
    fn default() -> Self {
        Self {
            item_title: None,
            is_app: false,
            is_favorite: false,
            favorites_full: false,
            has_copy_text: false,
            is_pinned_clip: false,
            has_file_path: false,
            disabled: Vec::new(),
            usage_enabled: true,
        }
    }
}
/// Pause/resume + clear usage history, shared by every Mod+K set
/// that can appear over the launcher root.
pub fn usage_actions(enabled: bool) -> Vec<Action> {
    vec![
        Action::new(
            "toggle-usage",
            if enabled { "Pause Usage History" } else { "Resume Usage History" },
            None,
        )
        .sep(),
        Action::new("clear-usage", "Clear Usage History", None),
    ]
}

fn is_cmd_available(ctx: &ActionContext, id: &str) -> bool {
    if id == "page:extensions" {
        return true;
    }
    let check_id = match id {
        "app-grid" => "tool:app-grid",
        "settings" => "fn:settings",
        other => other,
    };
    !ctx.disabled.iter().any(|d| d == check_id)
}

/// Action set for a page + selection. Primary action first (Enter),
/// then item actions, then page actions after a separator.
pub fn actions_for(page: Page, ctx: &ActionContext) -> Vec<Action> {
    let mut out: Vec<Action> = Vec::new();
    match page {
        Page::Launcher => {
            if ctx.is_app {
                let name = ctx.item_title.as_deref().unwrap_or("App");
                out.push(Action::new("open", format!("Open {name}"), Some("Enter")));
                if ctx.is_favorite {
                    out.push(Action::new("unfavorite", "Remove from Favorites", Some("Ctrl P")));
                } else if !ctx.favorites_full {
                    out.push(Action::new("favorite", "Add to Favorites", Some("Ctrl P")));
                }
                // Favorites full + not a favorite: no dead pin row.
            } else if ctx.has_copy_text {
                // Calculator / translate answer row (copy-only; no real paste).
                out.push(Action::new("copy", "Copy Answer", Some("Enter")));
                out.push(Action::new("copy-keep-open", "Copy and Keep Open", Some("Ctrl Enter")));
            }
            let page_items = [
                ("app-grid", "Open App Grid"),
                ("page:clipboard", "Clipboard History"),
                ("page:emoji", "Emoji & Symbols"),
                ("page:calculator", "Calculator"),
                ("page:snippets", "Snippets"),
                ("page:quicklinks", "Quicklinks"),
                ("page:windows", "Switch Windows"),
                ("page:calendar", "Calendar"),
                ("page:extensions", "Extensions"),
                ("page:tools", "Tools"),
                ("page:functions", "Functions"),
                ("page:internet-search", "Internet Search"),
                ("page:default-apps", "Default Apps"),
                ("settings", "Open Settings"),
            ];
            let mut first_sep = true;
            for (id, label) in page_items {
                if !is_cmd_available(ctx, id) {
                    continue;
                }
                let a = Action::new(id, label, None);
                out.push(if first_sep { first_sep = false; a.sep() } else { a });
            }
            out.extend(usage_actions(ctx.usage_enabled));
        }
        Page::Clipboard => {
            out.push(Action::new("copy", "Copy", Some("Enter")));
            if ctx.is_pinned_clip {
                out.push(Action::new("unpin", "Unpin", Some("Ctrl P")));
            } else {
                out.push(Action::new("pin", "Pin", Some("Ctrl P")));
            }
            out.push(
                Action::new("delete-clip", "Delete", Some("Ctrl ⌫")).safety(Safety::Undo),
            );
            out.push(Action::new("clear-history", "Clear History", None).sep().safety(Safety::Confirm));
        }
        Page::Files => {
            let name = ctx.item_title.as_deref().unwrap_or("File");
            out.push(Action::new("open", format!("Open {name}"), Some("Enter")));
            out.push(Action::new("quick-look", "Quick Look", Some("Space")));
            if ctx.has_file_path {
                out.push(Action::new("copy-path", "Copy Path", Some("Ctrl C")));
            }
        }
        Page::Translate => {
            if ctx.has_copy_text {
                out.push(Action::new("copy", "Copy Translation", Some("Enter")));
                out.push(Action::new("copy-keep-open", "Copy and Keep Open", Some("Ctrl Enter")));
            }
            // Translate miss: no copy rows at all.
            out.push(Action::new("swap", "Swap Languages", Some("Ctrl S")).sep());
            out.extend(usage_actions(ctx.usage_enabled));
        }
        Page::Notifications => {
            if ctx.has_copy_text {
                out.push(Action::new("copy-notification", "Copy", Some("Ctrl C")));
                out.push(Action::new("dismiss-notification", "Dismiss", Some("Delete")));
            }
            if ctx.has_file_path || ctx.has_copy_text {
                out.push(
                    Action::new("clear-notifications", "Clear All", None)
                        .sep()
                        .safety(Safety::Confirm),
                );
            }
        }
    }
    out
}

/// Supported keyboard shortcut chords mapped to menu action IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutChord {
    CtrlP,
    CtrlC,
    CtrlS,
    CtrlEnter,
    CtrlBackspace,
    Delete,
}

impl ShortcutChord {
    pub fn label(self) -> &'static str {
        match self {
            ShortcutChord::CtrlP => "Ctrl P",
            ShortcutChord::CtrlC => "Ctrl C",
            ShortcutChord::CtrlS => "Ctrl S",
            ShortcutChord::CtrlEnter => "Ctrl Enter",
            ShortcutChord::CtrlBackspace => "Ctrl ⌫",
            ShortcutChord::Delete => "Delete",
        }
    }
}

/// Resolve a pressed shortcut chord against the currently available action set.
/// Ensures keyboard shortcuts obey the exact same gating as the Mod+K menu.
pub fn shortcut_action_id(actions: &[Action], chord: ShortcutChord) -> Option<&'static str> {
    let want = chord.label();
    actions.iter().find(|a| a.shortcut == Some(want)).map(|a| a.id)
}

/// First-screen hint state. The `Mod K` hint shows only on the first
/// launcher screen (root page, empty query, menu closed), retires on the
/// first Mod+K open or after [`HINT_MAX_SHOWS`] root shows, and only
/// Settings resets it. Quiet by design: one footer hint, no labels.
pub const HINT_MAX_SHOWS: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HintState {
    pub shows: u32,
    pub retired: bool,
}

impl HintState {
    /// Call once per launcher open.
    pub fn on_open(&mut self) {
        if !self.retired {
            self.shows += 1;
            if self.shows > HINT_MAX_SHOWS {
                self.retired = true;
            }
        }
    }
    pub fn on_modk_open(&mut self) {
        self.retired = true;
    }
    /// Only Settings calls this.
    pub fn reset_from_settings(&mut self) {
        self.shows = 0;
        self.retired = false;
    }
    /// Visible only on the first screen: root, empty query, menu closed.
    pub fn visible(&self, page: Page, query_empty: bool, menu_open: bool) -> bool {
        !self.retired && page == Page::Launcher && query_empty && !menu_open
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuKey {
    Up,
    Down,
    Home,
    End,
    Enter,
    Escape,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEffect {
    None,
    Run(&'static str),
    Close,
}

/// Open Mod+K menu. Selection wraps; Esc closes the menu only (the
/// launcher underneath stays open — layered Esc).
#[derive(Debug, Clone)]
pub struct ActionsMenu {
    pub page: Page,
    pub actions: Vec<Action>,
    pub selected: usize,
}

impl ActionsMenu {
    pub fn open(page: Page, ctx: &ActionContext, hint: &mut HintState) -> Self {
        hint.on_modk_open();
        ActionsMenu { page, actions: actions_for(page, ctx), selected: 0 }
    }
    /// Open with a caller-built action set (launcher pages). The
    /// legacy `page` field stays Launcher; refresh() is not used for
    /// these menus, the shell rebuilds actions on every Mod+K open.
    pub fn open_actions(actions: Vec<Action>, hint: &mut HintState) -> Self {
        hint.on_modk_open();
        ActionsMenu { page: Page::Launcher, actions, selected: 0 }
    }
    pub fn selected_action(&self) -> Option<&Action> {
        self.actions.get(self.selected)
    }
    /// Rebuild after the underlying selection changed; clamp, never panic.
    pub fn refresh(&mut self, ctx: &ActionContext) {
        self.actions = actions_for(self.page, ctx);
        if self.selected >= self.actions.len() {
            self.selected = self.actions.len().saturating_sub(1);
        }
    }
    pub fn handle_key(&mut self, key: MenuKey) -> MenuEffect {
        let n = self.actions.len();
        match key {
            MenuKey::Escape => MenuEffect::Close,
            MenuKey::Enter => match self.selected_action() {
                Some(a) => MenuEffect::Run(a.id),
                None => MenuEffect::None,
            },
            _ if n == 0 => MenuEffect::None,
            MenuKey::Down => {
                self.selected = (self.selected + 1) % n;
                MenuEffect::None
            }
            MenuKey::Up => {
                self.selected = (self.selected + n - 1) % n;
                MenuEffect::None
            }
            MenuKey::Home => {
                self.selected = 0;
                MenuEffect::None
            }
            MenuKey::End => {
                self.selected = n - 1;
                MenuEffect::None
            }
        }
    }
    /// Typeahead: jump to the next action starting with `c` (folded).
    pub fn typeahead(&mut self, c: char) {
        let needle = crate::fold(&c.to_string());
        let n = self.actions.len();
        for step in 1..=n {
            let i = (self.selected + step) % n.max(1);
            if crate::fold(&self.actions[i].label).starts_with(&needle) {
                self.selected = i;
                return;
            }
        }
    }
}
