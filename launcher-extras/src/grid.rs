//! Mac-style app grid (Launchpad shape): search on top, paged icon grid,
//! favorites first on the empty query, page dots, arrow-key navigation.
//!
//! Existing apps keep their real/Breeze icons ([`IconRef::Theme`]); only
//! Matcha-owned surfaces use [`IconRef::Matcha`]. This crate never redraws
//! a third-party icon: the shell resolves the reference.

use crate::{fold, fuzzy_score};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IconRef {
    /// Real app icon from the icon theme (Breeze first). Never re-plated.
    Theme(String),
    /// Matcha-owned surface icon from the owned set.
    Matcha(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    pub id: String,
    pub name: String,
    pub icon: IconRef,
}

impl AppEntry {
    pub fn theme(id: &str, name: &str, icon: &str) -> Self {
        AppEntry { id: id.into(), name: name.into(), icon: IconRef::Theme(icon.into()) }
    }
    pub fn owned(id: &str, name: &str, icon: &str) -> Self {
        AppEntry { id: id.into(), name: name.into(), icon: IconRef::Matcha(icon.into()) }
    }
}

/// Seed catalog with real app names (model/fixtures + render). The daemon
/// replaces this with the scanned `.desktop` set; names stay as installed.
pub fn seed_catalog() -> Vec<AppEntry> {
    vec![
        AppEntry::theme("ghostty", "Ghostty", "ghostty"),
        AppEntry::theme("ardia", "Ardia", "ardia"),
        AppEntry::theme("obsidian", "Obsidian", "obsidian"),
        AppEntry::theme("zed", "Zed", "zed"),
        AppEntry::owned("files", "Files", "matcha-files"),
        AppEntry::owned("settings", "Settings", "matcha-settings"),
        AppEntry::owned("launcher", "Launcher", "matcha-launcher"),
        AppEntry::owned("clipboard", "Clipboard", "matcha-clipboard"),
        AppEntry::theme("libreoffice-writer", "LibreOffice Writer", "libreoffice-writer"),
        AppEntry::theme("libreoffice-calc", "LibreOffice Calc", "libreoffice-calc"),
        AppEntry::theme("firefox", "Firefox", "firefox"),
        AppEntry::theme("steam", "Steam", "steam"),
        AppEntry::theme("discord", "Discord", "discord"),
        AppEntry::theme("spotify", "Spotify", "spotify"),
        AppEntry::theme("vlc", "VLC", "vlc"),
        AppEntry::theme("gimp", "GIMP", "gimp"),
        AppEntry::theme("blender", "Blender", "blender"),
        AppEntry::theme("code", "Visual Studio Code", "code"),
        AppEntry::theme("thunderbird", "Thunderbird", "thunderbird"),
        AppEntry::theme("signal", "Signal", "signal"),
        AppEntry::theme("dolphin", "Dolphin", "dolphin"),
        AppEntry::theme("kate", "Kate", "kate"),
        AppEntry::theme("konsole", "Konsole", "konsole"),
        AppEntry::theme("ark", "Ark", "ark"),
        AppEntry::theme("okular", "Okular", "okular"),
        AppEntry::theme("spectacle", "Spectacle", "spectacle"),
        AppEntry::theme("fl-studio", "FL Studio", "fl-studio"),
        AppEntry::theme("obs", "OBS Studio", "obs"),
        AppEntry::theme("qgis", "QGIS", "qgis"),
        AppEntry::theme("zotero", "Zotero", "zotero"),
        AppEntry::theme("anki", "Anki", "anki"),
        AppEntry::theme("keepassxc", "KeePassXC", "keepassxc"),
    ]
}

pub const DEFAULT_COLS: usize = 7;
pub const DEFAULT_ROWS: usize = 4;
pub const MAX_FAVORITES: usize = 14;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GridKey {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Enter,
    Escape,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GridEffect {
    None,
    Launch(String),
    Close,
}

/// Paged grid state. Selection is an index into the *filtered* list;
/// `page` is derived, never stored separately, so they cannot disagree.
#[derive(Debug, Clone)]
pub struct AppGrid {
    apps: Vec<AppEntry>,
    favorites: Vec<String>, // ids, in pinned order
    max_favorites: usize,
    query: String,
    filtered: Vec<usize>, // indices into apps, ranked
    selected: usize,      // index into filtered
    pub cols: usize,
    pub rows: usize,
}

impl AppGrid {
    pub fn new(apps: Vec<AppEntry>, favorites: Vec<String>) -> Self {
        Self::with_capacity(apps, favorites, MAX_FAVORITES)
    }
    pub fn with_capacity(apps: Vec<AppEntry>, favorites: Vec<String>, max_favorites: usize) -> Self {
        let mut g = AppGrid {
            apps,
            favorites: Vec::new(),
            max_favorites,
            query: String::new(),
            filtered: Vec::new(),
            selected: 0,
            cols: DEFAULT_COLS,
            rows: DEFAULT_ROWS,
        };
        for id in favorites {
            let _ = g.pin(&id);
        }
        g.refilter();
        g
    }
    pub fn max_favorites(&self) -> usize {
        self.max_favorites
    }
    pub fn set_favorites(&mut self, favorites: Vec<String>) {
        self.favorites.clear();
        for id in favorites {
            if self.apps.iter().any(|a| a.id == id)
                && !self.favorites.contains(&id)
                && self.favorites.len() < self.max_favorites
            {
                self.favorites.push(id);
            }
        }
        self.refilter_keep_selection();
    }

    pub fn query(&self) -> &str {
        &self.query
    }
    pub fn favorites(&self) -> &[String] {
        &self.favorites
    }
    pub fn is_favorite(&self, id: &str) -> bool {
        self.favorites.iter().any(|f| f == id)
    }
    pub fn page_size(&self) -> usize {
        self.cols.max(1) * self.rows.max(1)
    }
    pub fn page_count(&self) -> usize {
        self.filtered.len().div_ceil(self.page_size()).max(1)
    }
    pub fn page(&self) -> usize {
        if self.filtered.is_empty() {
            0
        } else {
            self.selected / self.page_size()
        }
    }
    pub fn selected_app(&self) -> Option<&AppEntry> {
        self.filtered.get(self.selected).map(|&i| &self.apps[i])
    }
    /// Apps on the current page, in grid order (row-major).
    pub fn page_apps(&self) -> Vec<&AppEntry> {
        let start = self.page() * self.page_size();
        self.filtered
            .iter()
            .skip(start)
            .take(self.page_size())
            .map(|&i| &self.apps[i])
            .collect()
    }
    /// Selection position within the page, for the focus ring.
    pub fn selected_in_page(&self) -> Option<usize> {
        if self.filtered.is_empty() {
            None
        } else {
            Some(self.selected % self.page_size())
        }
    }
    pub fn result_count(&self) -> usize {
        self.filtered.len()
    }

    /// Pin to favorites. Fails loudly at the cap or for unknown ids;
    /// never evicts silently.
    pub fn pin(&mut self, id: &str) -> Result<(), PinError> {
        if !self.apps.iter().any(|a| a.id == id) {
            return Err(PinError::UnknownApp);
        }
        if self.is_favorite(id) {
            return Ok(());
        }
        if self.favorites.len() >= self.max_favorites {
            return Err(PinError::Full);
        }
        self.favorites.push(id.to_string());
        self.refilter_keep_selection();
        Ok(())
    }
    pub fn unpin(&mut self, id: &str) {
        self.favorites.retain(|f| f != id);
        self.refilter_keep_selection();
    }
    pub fn toggle_favorite(&mut self, id: &str) -> Result<bool, PinError> {
        if self.is_favorite(id) {
            self.unpin(id);
            Ok(false)
        } else {
            self.pin(id)?;
            Ok(true)
        }
    }

    pub fn set_query(&mut self, query: &str) {
        self.query = query.to_string();
        self.selected = 0; // typing resets to the top hit
        self.refilter();
    }

    fn refilter(&mut self) {
        let q = fold(self.query.trim());
        if q.is_empty() {
            // Empty search: favorites first (pinned order), then the rest
            // alphabetically. Stable and predictable, like Launchpad.
            let mut out: Vec<usize> = Vec::new();
            for fav in &self.favorites {
                if let Some(i) = self.apps.iter().position(|a| &a.id == fav) {
                    out.push(i);
                }
            }
            let mut rest: Vec<usize> = (0..self.apps.len())
                .filter(|&i| !self.is_favorite(&self.apps[i].id))
                .collect();
            rest.sort_by(|&a, &b| fold(&self.apps[a].name).cmp(&fold(&self.apps[b].name)));
            out.extend(rest);
            self.filtered = out;
        } else {
            let mut scored: Vec<(i32, usize)> = self
                .apps
                .iter()
                .enumerate()
                .filter_map(|(i, a)| {
                    // Favorites get a small tie-break boost, never enough
                    // to bury an exact match (tiers are >=100 apart).
                    let boost = if self.is_favorite(&a.id) { 25 } else { 0 };
                    fuzzy_score(&q, &fold(&a.name)).map(|s| (s + boost, i))
                })
                .collect();
            scored.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| fold(&self.apps[a.1].name).cmp(&fold(&self.apps[b.1].name)))
                    .then_with(|| self.apps[a.1].id.cmp(&self.apps[b.1].id))
            });
            self.filtered = scored.into_iter().map(|(_, i)| i).collect();
        }
        if self.selected >= self.filtered.len() {
            self.selected = self.filtered.len().saturating_sub(1);
        }
    }

    fn refilter_keep_selection(&mut self) {
        let keep = self.selected_app().map(|a| a.id.clone());
        self.refilter();
        if let Some(id) = keep {
            if let Some(pos) = self.filtered.iter().position(|&i| self.apps[i].id == id) {
                self.selected = pos;
            }
        }
    }

    pub fn go_to_page(&mut self, page: usize) {
        if self.filtered.is_empty() {
            return;
        }
        let page = page.min(self.page_count() - 1);
        let in_page = self.selected_in_page().unwrap_or(0);
        self.selected = (page * self.page_size() + in_page).min(self.filtered.len() - 1);
    }

    pub fn handle_key(&mut self, key: GridKey) -> GridEffect {
        let n = self.filtered.len();
        match key {
            GridKey::Escape => {
                if self.query.is_empty() {
                    GridEffect::Close
                } else {
                    self.set_query("");
                    GridEffect::None
                }
            }
            GridKey::Enter => match self.selected_app() {
                Some(app) => GridEffect::Launch(app.id.clone()),
                None => GridEffect::None,
            },
            _ if n == 0 => GridEffect::None,
            GridKey::Left => {
                // Left at a page edge flips to the previous page's last cell.
                self.selected = self.selected.saturating_sub(1);
                GridEffect::None
            }
            GridKey::Right => {
                self.selected = (self.selected + 1).min(n - 1);
                GridEffect::None
            }
            GridKey::Up => {
                self.selected = self.selected.saturating_sub(self.cols.max(1));
                GridEffect::None
            }
            GridKey::Down => {
                self.selected = (self.selected + self.cols.max(1)).min(n - 1);
                GridEffect::None
            }
            GridKey::PageDown => {
                self.go_to_page(self.page() + 1);
                GridEffect::None
            }
            GridKey::PageUp => {
                self.go_to_page(self.page().saturating_sub(1));
                GridEffect::None
            }
            GridKey::Home => {
                self.selected = 0;
                GridEffect::None
            }
            GridKey::End => {
                self.selected = n - 1;
                GridEffect::None
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinError {
    UnknownApp,
    Full,
}
