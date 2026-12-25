//! Settings window state: mode, page, sidebar groups, search landing,
//! and the appearance facts the window must never contradict (fixed 0.76
//! frost, Solid toggle instead of a picker, sidebar opacity per mode).

use std::collections::BTreeSet;

use matcha_theme::{GLASS_OPACITY, SIDEBAR_OPACITY_DARK, SIDEBAR_OPACITY_LIGHT};

use crate::registry::{self, Control, CONTROLS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Dark,
    Light,
}

impl Mode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Mode::Dark => "dark",
            Mode::Light => "light",
        }
    }
}

/// Launcher result density. Airy is the default pick; Dense is the
/// single-line option. The preview sample is identical for both so the
/// choice is about rhythm, not content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Density {
    Airy,
    Dense,
}

impl Density {
    /// Rows that fit the shared preview card height.
    pub fn preview_rows(&self) -> usize {
        match self {
            Density::Airy => 4,
            Density::Dense => 6,
        }
    }
    /// Row height in logical px. Airy carries two lines, Dense one.
    pub fn row_height(&self) -> f32 {
        match self {
            Density::Airy => 48.0, // 4 rows x 48 = 6 rows x 32, same card
            Density::Dense => 32.0,
        }
    }
    pub fn lines(&self) -> usize {
        match self {
            Density::Airy => 2,
            Density::Dense => 1,
        }
    }
}

/// Identical sample for both density previews. Existing apps appear as
/// text only; their icons are never redrawn.
pub const DENSITY_SAMPLE: &[(&str, &str)] = &[
    ("Files", "~/Documents"),
    ("Ghostty", "Terminal"),
    ("Ardia", "Browser"),
    ("Obsidian", "Personal vault"),
    ("Calculator", "2 x 2 = 4"),
    ("Translate", "hola, brother"),
];

#[derive(Clone, Debug)]
pub struct SettingsWindow {
    pub mode: Mode,
    /// Current page id.
    pub page: &'static str,
    /// Sidebar groups the user collapsed, by group id.
    pub collapsed_groups: BTreeSet<&'static str>,
    /// Sidebar as icon rail instead of full width.
    pub sidebar_rail: bool,
    /// Solid surfaces instead of frosted glass.
    pub solid_background: bool,
    pub menu_bar_clear: bool,
    pub density: Density,
    /// Control highlighted by a search landing, if any.
    pub highlight: Option<&'static str>,
    /// Control holding keyboard focus after a landing.
    pub focus: Option<&'static str>,
    /// Page More menu open (a landing on a buried control opens it).
    pub more_open: bool,
}

impl Default for SettingsWindow {
    fn default() -> Self {
        SettingsWindow {
            mode: Mode::Dark, // dark first, locked
            page: "appearance",
            collapsed_groups: BTreeSet::new(),
            sidebar_rail: false,
            solid_background: false,
            menu_bar_clear: true,
            density: Density::Airy,
            highlight: None,
            focus: None,
            more_open: false,
        }
    }
}

impl SettingsWindow {
    /// Frosted sidebar opacity over the wallpaper: 0.62 dark, 0.55 light.
    /// Solid background wins over frost everywhere, sidebar included.
    pub fn sidebar_opacity(&self) -> f32 {
        if self.solid_background {
            1.0
        } else {
            match self.mode {
                Mode::Dark => SIDEBAR_OPACITY_DARK,
                Mode::Light => SIDEBAR_OPACITY_LIGHT,
            }
        }
    }

    /// Shell surface opacity: fixed 0.76 frosted, 1.0 solid. There is no
    /// other value and no picker to change it.
    pub fn surface_opacity(&self) -> f32 {
        if self.solid_background {
            1.0
        } else {
            GLASS_OPACITY
        }
    }

    pub fn group_collapsed(&self, group: &str) -> bool {
        self.collapsed_groups.contains(group)
    }

    pub fn toggle_group(&mut self, group: &'static str) {
        if !self.collapsed_groups.remove(group) {
            self.collapsed_groups.insert(group);
        }
    }

    /// Pages visible in the sidebar right now (rail shows all as icons;
    /// expanded sidebar hides pages inside collapsed groups).
    pub fn visible_pages(&self) -> Vec<&'static registry::Page> {
        registry::PAGES
            .iter()
            .filter(|p| self.sidebar_rail || !self.group_collapsed(p.group))
            .collect()
    }

    /// Apply a search hit: expand its group if collapsed, open its page,
    /// open the More menu if the control is buried there, then highlight
    /// and focus the exact control. Returns what had to change so the
    /// front end can animate only that.
    pub fn land(&mut self, hit: &SearchHit) -> Landing {
        let expanded_group = if self.collapsed_groups.remove(hit.expand_group) {
            Some(hit.expand_group)
        } else {
            None
        };
        self.page = hit.page;
        self.more_open = hit.open_more;
        self.highlight = Some(hit.control_id);
        self.focus = Some(hit.control_id);
        Landing {
            expanded_group,
            opened_page: hit.page,
            opened_more: hit.open_more,
            highlight_id: hit.control_id,
            focus_id: hit.control_id,
        }
    }

    /// Search and land on the best hit in one step. `None` leaves the
    /// window untouched.
    pub fn search_and_land(&mut self, query: &str) -> Option<Landing> {
        let hits = search(query);
        hits.first().map(|hit| self.land(hit))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Landing {
    pub expanded_group: Option<&'static str>,
    pub opened_page: &'static str,
    pub opened_more: bool,
    pub highlight_id: &'static str,
    pub focus_id: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchHit {
    pub control_id: &'static str,
    pub page: &'static str,
    pub title: &'static str,
    /// "Appearance › Surface"
    pub path: String,
    pub score: i32,
    /// Sidebar group the UI must expand before the page is reachable.
    pub expand_group: &'static str,
    /// True when the control lives in the page More menu.
    pub open_more: bool,
    pub disabled_reason: &'static str,
}

fn normalize(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '+' { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn score(control: &Control, query: &str, tokens: &[&str]) -> Option<i32> {
    let title = normalize(control.title);
    let subtitle = normalize(control.subtitle);
    let page_title = registry::page(control.page)
        .map(|p| normalize(p.title))
        .unwrap_or_default();
    let keywords: Vec<String> = control.keywords.iter().map(|k| normalize(k)).collect();
    let haystack = format!("{title} {subtitle} {page_title} {}", keywords.join(" "));

    // Every token must land somewhere; partial-token matches do not count.
    for token in tokens {
        if !haystack.split_whitespace().any(|w| w.starts_with(token))
            && !haystack.contains(token)
        {
            return None;
        }
    }

    let mut s = 0;
    if title == query {
        s += 1000;
    } else if title.starts_with(query) {
        s += 600;
    } else if title.contains(query) {
        s += 400;
    }
    if keywords.iter().any(|k| k == query) {
        s += 300;
    }
    for token in tokens {
        if title.split_whitespace().any(|w| w == *token) {
            s += 120;
        } else if title.split_whitespace().any(|w| w.starts_with(token)) {
            s += 80;
        } else if keywords.iter().any(|k| k.split_whitespace().any(|w| w.starts_with(token))) {
            s += 50;
        } else if subtitle.contains(token) {
            s += 20;
        } else if page_title.contains(token) {
            s += 10;
        }
    }
    // Main-list controls beat More-menu ones on ties; editable beats locked.
    if control.more {
        s -= 15;
    }
    if !control.disabled_reason.is_empty() {
        // Strong: "opacity" must land on the Solid toggle you can flip,
        // not the locked 88% fact next to it.
        s -= 600;
    }
    Some(s)
}

pub fn search(query: &str) -> Vec<SearchHit> {
    let q = normalize(query);
    if q.is_empty() {
        return Vec::new();
    }
    let tokens: Vec<&str> = q.split_whitespace().collect();
    let mut hits: Vec<SearchHit> = CONTROLS
        .iter()
        .filter_map(|control| {
            let score = score(control, &q, &tokens)?;
            let page = registry::page(control.page)?;
            Some(SearchHit {
                control_id: control.id,
                page: control.page,
                title: control.title,
                path: registry::path_of(control),
                score,
                expand_group: page.group,
                open_more: control.more,
                disabled_reason: control.disabled_reason,
            })
        })
        .collect();
    // Score desc, then registry order for stable ties (sort_by is stable).
    hits.sort_by(|a, b| b.score.cmp(&a.score));
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_locked_decisions() {
        let w = SettingsWindow::default();
        assert_eq!(w.mode, Mode::Dark);
        assert!(!w.solid_background);
        assert_eq!(w.surface_opacity(), 0.68);
        assert_eq!(w.sidebar_opacity(), 0.62);
        assert_eq!(w.density, Density::Airy);
        assert!(w.menu_bar_clear);
    }

    #[test]
    fn sidebar_opacity_dark_062_light_055_solid_wins() {
        let mut w = SettingsWindow::default();
        assert_eq!(w.sidebar_opacity(), 0.62);
        w.mode = Mode::Light;
        assert_eq!(w.sidebar_opacity(), 0.55);
        assert_eq!(w.surface_opacity(), 0.68);
        w.solid_background = true;
        assert_eq!(w.sidebar_opacity(), 1.0);
        assert_eq!(w.surface_opacity(), 1.0);
    }

    #[test]
    fn search_lands_exact_control_expanding_collapsed_group() {
        let mut w = SettingsWindow::default();
        w.collapsed_groups.insert("personal");
        w.page = "plugins";
        assert!(w.visible_pages().iter().all(|p| p.group != "personal"));

        let landing = w.search_and_land("solid background").expect("hit");
        assert_eq!(landing.highlight_id, "appearance.solid_background");
        assert_eq!(landing.focus_id, "appearance.solid_background");
        assert_eq!(landing.opened_page, "appearance");
        assert_eq!(landing.expanded_group, Some("personal"));
        assert!(!landing.opened_more);
        assert!(!w.group_collapsed("personal"));
        assert_eq!(w.page, "appearance");
        assert_eq!(w.highlight, Some("appearance.solid_background"));
    }

    #[test]
    fn opacity_query_prefers_solid_toggle_over_locked_info() {
        // "opacity" must land on the thing you can actually change.
        let hits = search("opacity");
        assert_eq!(hits[0].control_id, "appearance.solid_background");
        assert!(hits.iter().any(|h| h.control_id == "appearance.frosted_opacity"));
    }

    #[test]
    fn buried_control_landing_opens_more() {
        let mut w = SettingsWindow::default();
        let landing = w.search_and_land("reset appearance").expect("hit");
        assert_eq!(landing.highlight_id, "appearance.reset");
        assert!(landing.opened_more);
        assert!(w.more_open);
    }

    #[test]
    fn synonyms_and_empty_queries() {
        assert_eq!(search("compact")[0].control_id, "launcher.density");
        assert_eq!(search("mod+k")[0].control_id, "launcher.shortcut");
        assert_eq!(search("network")[0].control_id, "plugins.local_only");
        assert!(search("").is_empty());
        assert!(search("zzzzqq").is_empty());
    }

    #[test]
    fn gibberish_search_leaves_window_untouched() {
        let mut w = SettingsWindow::default();
        w.page = "wallpaper";
        assert!(w.search_and_land("zzzzqq").is_none());
        assert_eq!(w.page, "wallpaper");
        assert_eq!(w.highlight, None);
    }

    #[test]
    fn density_previews_share_sample_and_card_height() {
        // Same card, Airy fits 4 two-line rows, Dense fits 6 one-line.
        let airy = Density::Airy.preview_rows() as f32 * Density::Airy.row_height();
        let dense = Density::Dense.preview_rows() as f32 * Density::Dense.row_height();
        assert_eq!(airy, dense);
        assert!(DENSITY_SAMPLE.len() >= Density::Dense.preview_rows());
        assert_eq!(Density::Airy.lines(), 2);
        assert_eq!(Density::Dense.lines(), 1);
    }
}
