//! Launcher state: density, favorites, first-run hint, pages + Mod+K
//! action sets, keyboard model, and the selection-stable result list.

use crate::{rank, Frecency, Hit, ProviderId};

// --------------------------------------------------------------- density

/// Airy = two-line rows (default, Brayan's pick). Dense = single-line.
/// Naming kept as Airy/Dense per his call, despite the Comfortable/
/// Compact suggestion in review.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Density {
    Airy,
    Dense,
}

impl Density {
    pub fn row_height_px(self) -> u32 {
        match self {
            Density::Airy => 56,
            Density::Dense => 36,
        }
    }
    pub fn shows_subtitle(self) -> bool {
        self == Density::Airy
    }
    pub fn toggled(self) -> Self {
        match self {
            Density::Airy => Density::Dense,
            Density::Dense => Density::Airy,
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Density::Airy => "airy",
            Density::Dense => "dense",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        match s {
            "airy" => Some(Density::Airy),
            "dense" => Some(Density::Dense),
            _ => None,
        }
    }
}

impl Default for Density {
    fn default() -> Self {
        Density::Airy
    }
}

// ------------------------------------------------------------- favorites

/// Favorites row: exactly up to 6, shown on empty query. Pin/unpin/
/// reorder; order is user order, never re-sorted by frecency.
pub const MAX_FAVORITES: usize = 6;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Favorites {
    ids: Vec<String>,
}

impl Favorites {
    pub fn ids(&self) -> &[String] {
        &self.ids
    }
    pub fn contains(&self, id: &str) -> bool {
        self.ids.iter().any(|f| f == id)
    }
    /// Pin to the end. Fails (returns false) when full or already
    /// pinned: the UI must say so, not silently evict someone's pick.
    pub fn pin(&mut self, id: &str) -> bool {
        if self.contains(id) || self.ids.len() >= MAX_FAVORITES {
            return false;
        }
        self.ids.push(id.to_string());
        true
    }
    pub fn unpin(&mut self, id: &str) -> bool {
        let before = self.ids.len();
        self.ids.retain(|f| f != id);
        self.ids.len() != before
    }
    /// Move within the row (drag or Mod+arrow). Clamped, no wrap.
    pub fn move_by(&mut self, id: &str, delta: i32) -> bool {
        let Some(pos) = self.ids.iter().position(|f| f == id) else {
            return false;
        };
        let target = (pos as i32 + delta).clamp(0, self.ids.len() as i32 - 1) as usize;
        if target == pos {
            return false;
        }
        let item = self.ids.remove(pos);
        self.ids.insert(target, item);
        true
    }
    pub fn reorder(&mut self, from: usize, to: usize) -> bool {
        if from >= self.ids.len() || to >= self.ids.len() || from == to {
            return false;
        }
        let item = self.ids.remove(from);
        self.ids.insert(to, item);
        true
    }
}

// ------------------------------------------------- persisted state file

/// Persisted launcher state. Format v1, line-based, hand-editable,
/// tolerant of unknown lines (forward compatibility) and corruption
/// (bad lines skipped, defaults kept). The daemon writes it atomically
/// (tmp + rename); this module owns only the format.
///
/// ```text
/// # matcha-launcher state v1
/// density=airy
/// hint_retired=0
/// hint_shows=2
/// fav=app:org.mozilla.firefox
/// fav=app:com.mitchellh.ghostty
/// ```
/// Favorite ids are percent-escaped for `%`, `=`, newline, tab.
#[derive(Clone, Debug, PartialEq)]
pub struct PersistedState {
    pub density: Density,
    pub favorites: Favorites,
    pub hint: HintState,
}

impl Default for PersistedState {
    fn default() -> Self {
        PersistedState {
            density: Density::Airy,
            favorites: Favorites::default(),
            hint: HintState::default(),
        }
    }
}

fn escape_id(id: &str) -> String {
    id.replace('%', "%25")
        .replace('=', "%3D")
        .replace('\n', "%0A")
        .replace('\t', "%09")
}

fn unescape_id(s: &str) -> String {
    s.replace("%09", "\t")
        .replace("%0A", "\n")
        .replace("%3D", "=")
        .replace("%25", "%")
}

impl PersistedState {
    pub fn serialize(&self) -> String {
        let mut out = String::from("# matcha-launcher state v1\n");
        out.push_str(&format!("density={}\n", self.density.as_str()));
        out.push_str(&format!(
            "hint_retired={}\n",
            if self.hint.retired { 1 } else { 0 }
        ));
        out.push_str(&format!("hint_shows={}\n", self.hint.shows));
        for id in self.favorites.ids() {
            out.push_str(&format!("fav={}\n", escape_id(id)));
        }
        out
    }

    pub fn parse(text: &str) -> Self {
        let mut state = PersistedState::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            match key.trim() {
                "density" => {
                    if let Some(d) = Density::parse(value.trim()) {
                        state.density = d;
                    }
                }
                "hint_retired" => state.hint.retired = value.trim() == "1",
                "hint_shows" => {
                    state.hint.shows = value.trim().parse().unwrap_or(0);
                }
                "fav" => {
                    // pin() enforces cap + dedup on load too.
                    state.favorites.pin(&unescape_id(value.trim()));
                }
                _ => {} // unknown key: ignore, keep forward-compatible
            }
        }
        state
    }
}

// ------------------------------------------------------------ hint state

/// First-run Mod+K hint. Visible subtle/muted on the first launcher
/// screen only (root page, empty query, menu closed). Retires forever
/// once the user opens Mod+K (they learned it) or after
/// `MAX_HINT_SHOWS` root-screen shows (they don't want it). Persisted;
/// Settings can reset it (`reset`), nothing else un-retires it.
pub const MAX_HINT_SHOWS: u32 = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HintState {
    pub retired: bool,
    pub shows: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HintEvent {
    /// Root screen rendered with empty query.
    RootScreenShown,
    /// User opened the Mod+K menu anywhere.
    ModKOpened,
    /// Settings > show hints again.
    ResetFromSettings,
}

impl HintState {
    pub fn on_event(&mut self, event: HintEvent) {
        match event {
            HintEvent::RootScreenShown => {
                if !self.retired {
                    self.shows += 1;
                    if self.shows >= MAX_HINT_SHOWS {
                        self.retired = true;
                    }
                }
            }
            HintEvent::ModKOpened => self.retired = true,
            HintEvent::ResetFromSettings => {
                self.retired = false;
                self.shows = 0;
            }
        }
    }
    /// The one place the footer may print the Mod+K hint.
    pub fn hint_visible(&self, page: Page, query_empty: bool, menu_open: bool) -> bool {
        !self.retired && page == Page::Root && query_empty && !menu_open
    }
}

// ----------------------------------------------------------------- pages

/// Launcher pages. No tab strip: pages are entered by running a
/// command (Clipboard History, Translate) or a provider row, and left
/// with Esc / Backspace-on-empty. Root is search + favorites.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Root,
    Clipboard,
    Files,
    Translate,
}

impl Page {
    pub fn title(self) -> &'static str {
        match self {
            Page::Root => "",
            Page::Clipboard => "Clipboard History",
            Page::Files => "Files",
            Page::Translate => "Translate",
        }
    }
    pub fn search_placeholder(self) -> &'static str {
        match self {
            Page::Root => "Search",
            Page::Clipboard => "Search clipboard",
            Page::Files => "Search files",
            Page::Translate => "Translate Spanish / English",
        }
    }
}

// --------------------------------------------------------------- actions

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub id: &'static str,
    pub label: String,
    /// Display chord, e.g. "↵", "Ctrl P". Empty = no chord shown.
    /// Mod is Super on Matcha (Umbriel); the footer prints "Mod K",
    /// never a Mac glyph. Lock this before shipping footer text.
    pub chord: &'static str,
    pub destructive: bool,
    pub confirm: bool,
}

fn action(id: &'static str, label: impl Into<String>, chord: &'static str) -> Action {
    Action { id, label: label.into(), chord, destructive: false, confirm: false }
}

/// Mod+K action set for a page + optional selected item. Rules:
/// primary action first (same as Enter), item actions next, page
/// actions last after the caller draws a separator at
/// `page_action_start`. Actions must be truthful: nothing listed that
/// cannot run for this selection (no Pin Favorite when already pinned
/// is shown as Unpin; no Copy Path for non-files; destructive page
/// actions confirm, item deletes get undo instead).
pub struct ActionSet {
    pub actions: Vec<Action>,
    pub page_action_start: usize,
}

pub fn action_set(
    page: Page,
    selected: Option<&Hit>,
    favorites: &Favorites,
    density: Density,
) -> ActionSet {
    let mut actions: Vec<Action> = Vec::new();
    if let Some(hit) = selected {
        let item = &hit.item;
        actions.push(action("primary", item.primary_action, "↵"));
        match item.provider {
            ProviderId::Apps => {
                if favorites.contains(&item.id) {
                    actions.push(action("unpin-favorite", "Remove from Favorites", ""));
                } else if favorites.ids().len() < MAX_FAVORITES {
                    actions.push(action("pin-favorite", "Add to Favorites", ""));
                }
                // Full favorites: no pin action at all rather than a
                // dead one; unpinning happens from the row itself.
                actions.push(action("reveal-app", "Reveal in Files", ""));
                actions.push(action("copy-name", "Copy Name", "Ctrl C"));
            }
            ProviderId::Calculator | ProviderId::Translate => {
                // Primary already is Copy Result/Copy Translation.
                // A translate miss offers no copy of the miss text.
                if item.id == "translate-miss" {
                    actions.retain(|a| a.id != "primary");
                }
            }
            ProviderId::Files => {
                actions.push(action("reveal-file", "Reveal in Files", ""));
                actions.push(action("copy-path", "Copy File Path", ""));
            }
            ProviderId::Clipboard => {
                actions.push(action("copy", "Copy", "Ctrl C"));
                let pinned = item.pinned;
                actions.push(action(
                    if pinned { "unpin-clip" } else { "pin-clip" },
                    if pinned { "Unpin" } else { "Pin" },
                    "Ctrl P",
                ));
                let mut del = action("delete-clip", "Delete", "Ctrl ⌫");
                del.destructive = true; // undo toast, no confirm
                actions.push(del);
            }
            ProviderId::Commands => {
                actions.push(action("copy-name", "Copy Name", "Ctrl C"));
            }
        }
    }
    let page_action_start = actions.len();
    match page {
        Page::Root => {
            actions.push(action("open-clipboard", "Clipboard History", ""));
            actions.push(action(
                "toggle-density",
                format!(
                    "Switch to {} Density",
                    if density == Density::Airy { "Dense" } else { "Airy" }
                ),
                "",
            ));
            actions.push(action("open-settings", "Settings", ""));
        }
        Page::Clipboard => {
            actions.push(action("pause-clipboard", "Pause Clipboard History", ""));
            let mut clear = action("clear-clipboard", "Clear History (Keep Pinned)", "");
            clear.destructive = true;
            clear.confirm = true; // affects more than the selection
            actions.push(clear);
        }
        Page::Files => {
            actions.push(action("open-files-app", "Open Files", ""));
        }
        Page::Translate => {
            actions.push(action("swap-direction", "Swap Direction", ""));
        }
    }
    ActionSet { actions, page_action_start }
}

// -------------------------------------------------------------- keyboard

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Enter,
    Escape,
    Backspace,
    Char(char),
    /// Mod+1..Mod+6 favorite activation (empty root only).
    Favorite(usize),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    /// Super/Mod. Mod+K is the action menu chord.
    pub mod_key: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    None,
    QueryChanged(String),
    SelectionMoved,
    Activate(String),       // item id
    OpenActions,
    CloseActions,
    RunAction(&'static str),
    PageChanged(Page),
    CloseLauncher,
    ToggleDensity,
}

/// The live launcher. Owns query, page, ranked hits, selection, menu,
/// and the query generation counter that makes async batches safe.
pub struct Launcher {
    pub page: Page,
    pub query: String,
    pub hits: Vec<Hit>,
    selected_id: Option<String>,
    pub menu_open: bool,
    pub menu_index: usize,
    pub state: PersistedState,
    pub frecency: Frecency,
    generation: u64,
    pub now_day: i64,
}

impl Launcher {
    pub fn new(state: PersistedState) -> Self {
        Launcher {
            page: Page::Root,
            query: String::new(),
            hits: Vec::new(),
            selected_id: None,
            menu_open: false,
            menu_index: 0,
            state,
            frecency: Frecency::default(),
            generation: 0,
            now_day: 0,
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn selected(&self) -> Option<&Hit> {
        let id = self.selected_id.as_ref()?;
        self.hits.iter().find(|h| &h.item.id == id)
    }

    pub fn selected_index(&self) -> Option<usize> {
        let id = self.selected_id.as_ref()?;
        self.hits.iter().position(|h| &h.item.id == id)
    }

    /// New query text (typing). Bumps generation so in-flight async
    /// batches for the old text are dropped, and resets selection to
    /// the top sync result: typing is the one moment selection may move
    /// on its own, because the user just changed the question.
    pub fn set_query(&mut self, query: String, sync_hits: Vec<Hit>) -> u64 {
        self.query = query;
        self.generation += 1;
        self.menu_open = false;
        self.hits = sync_hits;
        rank(&mut self.hits, &self.frecency, self.now_day);
        self.selected_id = self.hits.first().map(|h| h.item.id.clone());
        self.generation
    }

    /// Merge an async batch (files/clipboard) for `generation`.
    /// Stale generations are ignored. Selection NEVER jumps: if the
    /// selected item still exists it stays selected wherever it now
    /// ranks; only if it vanished does selection fall to the nearest
    /// row. New higher-scoring rows appear above without stealing Enter.
    pub fn apply_batch(&mut self, generation: u64, batch: Vec<Hit>) -> bool {
        if generation != self.generation {
            return false;
        }
        let prev_index = self.selected_index();
        let prev_id = self.selected_id.clone();
        self.hits.extend(batch);
        rank(&mut self.hits, &self.frecency, self.now_day);
        self.selected_id = match prev_id {
            Some(id) if self.hits.iter().any(|h| h.item.id == id) => Some(id),
            _ => {
                let idx = prev_index
                    .unwrap_or(0)
                    .min(self.hits.len().saturating_sub(1));
                self.hits.get(idx).map(|h| h.item.id.clone())
            }
        };
        if self.menu_open {
            let n = self.current_actions().actions.len();
            self.menu_index = self.menu_index.min(n.saturating_sub(1));
        }
        true
    }

    /// Page switch invalidates in-flight async work and clears the
    /// old page's rows: batches for the previous page must not land.
    pub fn set_page(&mut self, page: Page) {
        self.page = page;
        self.generation += 1;
        self.hits.clear();
        self.selected_id = None;
        self.menu_open = false;
    }

    /// Call once per launcher open (not per frame): drives hint shows.
    pub fn on_open(&mut self) {
        if self.page == Page::Root && self.query.trim().is_empty() {
            self.state.hint.on_event(HintEvent::RootScreenShown);
        }
    }

    fn move_selection(&mut self, delta: i32) {
        if self.hits.is_empty() {
            return;
        }
        let len = self.hits.len() as i32;
        let next = match self.selected_index() {
            // No selection yet: Down lands on first, Up on last.
            None => if delta >= 0 { 0 } else { len - 1 },
            // Wrap: Raycast behaviour, fast to reach the bottom row.
            Some(cur) => (cur as i32 + delta).rem_euclid(len),
        } as usize;
        self.selected_id = Some(self.hits[next].item.id.clone());
    }

    fn move_selection_clamped(&mut self, delta: i32) {
        if self.hits.is_empty() {
            return;
        }
        let cur = self.selected_index().unwrap_or(0) as i32;
        let next = (cur + delta).clamp(0, self.hits.len() as i32 - 1) as usize;
        self.selected_id = Some(self.hits[next].item.id.clone());
    }

    pub fn footer_hint_visible(&self) -> bool {
        self.state
            .hint
            .hint_visible(self.page, self.query.trim().is_empty(), self.menu_open)
    }

    pub fn current_actions(&self) -> ActionSet {
        action_set(self.page, self.selected(), &self.state.favorites, self.state.density)
    }

    /// Keyboard model. Returns an effect for the shell to perform;
    /// query text changes are returned so the caller re-runs providers
    /// and calls `set_query` (keeps provider wiring out of state).
    pub fn handle_key(&mut self, key: Key, mods: Mods) -> Effect {
        // Mod+K toggles the action menu from anywhere.
        if mods.mod_key && matches!(key, Key::Char('k') | Key::Char('K')) {
            self.menu_open = !self.menu_open;
            if self.menu_open {
                self.menu_index = 0;
                self.state.hint.on_event(HintEvent::ModKOpened);
                return Effect::OpenActions;
            }
            return Effect::CloseActions;
        }
        if self.menu_open {
            let set = self.current_actions();
            return match key {
                Key::Up => {
                    self.menu_index = self.menu_index.saturating_sub(1);
                    Effect::SelectionMoved
                }
                Key::Down => {
                    if self.menu_index + 1 < set.actions.len() {
                        self.menu_index += 1;
                    }
                    Effect::SelectionMoved
                }
                Key::Enter => {
                    let id = set.actions.get(self.menu_index).map(|a| a.id);
                    self.menu_open = false;
                    match id {
                        Some("toggle-density") => {
                            self.state.density = self.state.density.toggled();
                            Effect::ToggleDensity
                        }
                        Some("open-clipboard") => {
                            self.set_page(Page::Clipboard);
                            Effect::PageChanged(Page::Clipboard)
                        }
                        Some(other) => Effect::RunAction(other),
                        None => Effect::None,
                    }
                }
                Key::Escape => {
                    self.menu_open = false;
                    Effect::CloseActions
                }
                _ => Effect::None,
            };
        }
        match key {
            Key::Down => {
                self.move_selection(1);
                Effect::SelectionMoved
            }
            Key::Up => {
                self.move_selection(-1);
                Effect::SelectionMoved
            }
            Key::Char('n') if mods.ctrl => {
                self.move_selection(1);
                Effect::SelectionMoved
            }
            Key::Char('p') if mods.ctrl && self.page == Page::Clipboard => {
                // On the clipboard page Ctrl+P is Pin/Unpin (its menu
                // chord); everywhere else it moves selection up.
                match self.selected() {
                    Some(h) if h.item.pinned => Effect::RunAction("unpin-clip"),
                    Some(_) => Effect::RunAction("pin-clip"),
                    None => Effect::None,
                }
            }
            Key::Char('p') if mods.ctrl => {
                self.move_selection(-1);
                Effect::SelectionMoved
            }
            Key::Char('c') if mods.ctrl => match self.selected() {
                Some(h) if h.item.provider == ProviderId::Clipboard => Effect::RunAction("copy"),
                Some(h) if matches!(h.item.provider, ProviderId::Calculator | ProviderId::Translate) => {
                    Effect::RunAction("copy-result")
                }
                Some(_) => Effect::RunAction("copy-name"),
                None => Effect::None,
            },
            Key::PageDown => {
                self.move_selection_clamped(8);
                Effect::SelectionMoved
            }
            Key::PageUp => {
                self.move_selection_clamped(-8);
                Effect::SelectionMoved
            }
            Key::Home => {
                if let Some(first) = self.hits.first() {
                    self.selected_id = Some(first.item.id.clone());
                }
                Effect::SelectionMoved
            }
            Key::End => {
                if let Some(last) = self.hits.last() {
                    self.selected_id = Some(last.item.id.clone());
                }
                Effect::SelectionMoved
            }
            Key::Enter => match self.selected_id.clone() {
                Some(id) => {
                    self.frecency.record(&id, self.now_day);
                    Effect::Activate(id)
                }
                None => Effect::None,
            },
            Key::Escape => {
                if self.page != Page::Root {
                    self.query.clear();
                    self.set_page(Page::Root);
                    Effect::PageChanged(Page::Root)
                } else {
                    Effect::CloseLauncher
                }
            }
            Key::Backspace if mods.ctrl && self.page == Page::Clipboard => {
                if self.selected().is_some() {
                    Effect::RunAction("delete-clip")
                } else {
                    Effect::None
                }
            }
            Key::Backspace => {
                if self.query.is_empty() && self.page != Page::Root {
                    self.set_page(Page::Root);
                    Effect::PageChanged(Page::Root)
                } else if self.query.pop().is_some() {
                    self.generation += 1; // stale batches die now, not at set_query
                    Effect::QueryChanged(self.query.clone())
                } else {
                    Effect::None
                }
            }
            Key::Favorite(n) => {
                if self.page == Page::Root && self.query.trim().is_empty() {
                    if let Some(id) = self.state.favorites.ids().get(n).cloned() {
                        self.frecency.record(&id, self.now_day);
                        return Effect::Activate(id);
                    }
                }
                Effect::None
            }
            Key::Char(c) if !mods.ctrl && !mods.mod_key => {
                self.query.push(c);
                self.generation += 1;
                Effect::QueryChanged(self.query.clone())
            }
            _ => Effect::None,
        }
    }
}
