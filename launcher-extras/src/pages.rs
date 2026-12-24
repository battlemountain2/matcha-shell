//! Unified launcher page system (Vicinae/Raycast behavior study,
//! clean-room: Vicinae GPL-3.0 behavior only, no code copied).
//! One page vocabulary for root and every sub-page: title, search
//! placeholder, filter chips, primary action, Mod+K actions, empty
//! state, detail pane. Shell-ui renders these specs; models stay
//! pure Rust, local-only, no shell placeholders, no network.

use crate::{fold, fuzzy_score};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageId {
    Root,
    Clipboard,
    Emoji,
    Calculator,
    Snippets,
    Quicklinks,
    Windows,
    Extensions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailKind { None, Preview, Metadata, Grid }

#[derive(Clone, Copy, Debug)]
pub struct PageSpec {
    pub id: PageId,
    pub title: &'static str,
    pub placeholder: &'static str,
    pub primary_action: &'static str,
    pub filters: &'static [&'static str],
    pub actions: &'static [&'static str],
    pub empty_title: &'static str,
    pub empty_subtitle: &'static str,
    pub detail: DetailKind,
    /// Root provider cap when this page's items surface in root search.
    pub root_cap: usize,
}

pub const PAGES: &[PageSpec] = &[
    PageSpec { id: PageId::Root, title: "", placeholder: "Search for apps or commands...",
        primary_action: "Open", filters: &[],
        actions: &["Add to Favorites", "Configure Command", "Reset Ranking"],
        empty_title: "No results", empty_subtitle: "Try a fallback command below",
        detail: DetailKind::None, root_cap: 0 },
    PageSpec { id: PageId::Clipboard, title: "Clipboard History", placeholder: "Search clipboard",
        primary_action: "Paste", filters: &["All Types", "Text", "Images", "Files", "Links", "Colors"],
        actions: &["Paste", "Copy", "Pin", "Rename", "Save as Snippet", "Delete", "Pause History", "Clear History"],
        empty_title: "No copies yet", empty_subtitle: "Copy something and it lands here",
        detail: DetailKind::Preview, root_cap: 3 },
    PageSpec { id: PageId::Emoji, title: "Emoji & Symbols", placeholder: "Search emoji",
        primary_action: "Paste", filters: &["All", "Smileys", "People", "Nature", "Food", "Objects", "Symbols"],
        actions: &["Paste", "Copy", "Paste and Keep Open", "Pin", "Set Custom Keyword"],
        empty_title: "No emoji match", empty_subtitle: "Try a name like fire or heart",
        detail: DetailKind::Grid, root_cap: 0 },
    PageSpec { id: PageId::Calculator, title: "Calculator", placeholder: "Calculate or convert",
        primary_action: "Copy Result", filters: &["All", "Math", "Units", "Dates"],
        actions: &["Copy Result", "Copy Expression", "Paste Result", "Clear History"],
        empty_title: "No calculations yet", empty_subtitle: "Type 2 x 2 in root search",
        detail: DetailKind::Preview, root_cap: 1 },
    PageSpec { id: PageId::Snippets, title: "Snippets", placeholder: "Search snippets",
        primary_action: "Paste Snippet", filters: &["All", "Pinned"],
        actions: &["Paste Snippet", "Copy", "Edit", "Duplicate", "Pin", "Delete", "Create Snippet"],
        empty_title: "No snippets yet", empty_subtitle: "Create one for text you type often",
        detail: DetailKind::Preview, root_cap: 3 },
    PageSpec { id: PageId::Quicklinks, title: "Quicklinks", placeholder: "Search quicklinks",
        primary_action: "Open Link", filters: &["All", "Pinned"],
        actions: &["Open Link", "Copy Link", "Edit", "Duplicate", "Pin", "Hide from Root", "Create Quicklink"],
        empty_title: "No quicklinks yet", empty_subtitle: "Save a search URL or path as a shortcut",
        detail: DetailKind::Preview, root_cap: 3 },
    PageSpec { id: PageId::Windows, title: "Switch Windows", placeholder: "Search windows",
        primary_action: "Focus Window", filters: &["All", "Focused", "Minimized"],
        actions: &["Focus Window", "Close Window", "Tile Left", "Tile Right", "Maximize", "Center"],
        empty_title: "No windows reported", empty_subtitle: "Windows appear here from the compositor",
        detail: DetailKind::Metadata, root_cap: 3 },
    PageSpec { id: PageId::Extensions, title: "Extensions", placeholder: "Search commands",
        primary_action: "Configure", filters: &["All", "Enabled", "Disabled"],
        actions: &["Configure", "Set Alias", "Set Hotkey", "Disable", "Reset Ranking"],
        empty_title: "No commands match", empty_subtitle: "Built-in commands are listed here",
        detail: DetailKind::Metadata, root_cap: 0 },
];

pub fn spec(id: PageId) -> &'static PageSpec {
    PAGES.iter().find(|p| p.id == id).expect("all pages specced")
}

/// Command overlay: per-command alias/hotkey/enabled, the Vicinae/
/// Raycast configuration pattern. Local TOML data, conflict-checked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommandOverlay {
    pub command_id: String,
    pub alias: Option<String>,
    pub hotkey: Option<String>,
    pub enabled: bool,
}
impl CommandOverlay {
    pub fn new(id: &str) -> Self {
        Self { command_id: id.into(), alias: None, hotkey: None, enabled: true }
    }
}
pub fn hotkey_conflicts(overlays: &[CommandOverlay]) -> Vec<String> {
    let mut seen: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for o in overlays.iter().filter(|o| o.enabled) {
        if let Some(h) = &o.hotkey {
            if seen.contains(&h.as_str()) { out.push(h.clone()); } else { seen.push(h); }
        }
    }
    out
}
/// Exact alias outranks title, alias prefix next (root ranking rule).
pub fn alias_boost(query: &str, alias: Option<&str>) -> i32 {
    let (q, a) = (fold(query.trim()), alias.map(fold));
    match a {
        Some(a) if a == q && !q.is_empty() => 1200,
        Some(a) if a.starts_with(&q) && !q.is_empty() => 900,
        _ => 0,
    }
}

// ---------------------------------------------------------------- emoji
#[derive(Clone, Copy, Debug)]
pub struct Emoji { pub glyph: &'static str, pub name: &'static str,
                   pub category: &'static str, pub keywords: &'static str }
/// Small curated set; full Unicode dataset is a licensing-checked
/// vendoring decision (see research report), not a copy-paste.
pub const EMOJI: &[Emoji] = &[
    Emoji { glyph: "😀", name: "grinning face", category: "Smileys", keywords: "happy smile grin" },
    Emoji { glyph: "😂", name: "face with tears of joy", category: "Smileys", keywords: "laugh cry lol" },
    Emoji { glyph: "🥹", name: "holding back tears", category: "Smileys", keywords: "cry touched" },
    Emoji { glyph: "🔥", name: "fire", category: "Nature", keywords: "hot flame lit" },
    Emoji { glyph: "✨", name: "sparkles", category: "Symbols", keywords: "star shine magic" },
    Emoji { glyph: "❤️", name: "red heart", category: "Symbols", keywords: "love heart" },
    Emoji { glyph: "👍", name: "thumbs up", category: "People", keywords: "yes approve like" },
    Emoji { glyph: "🙏", name: "folded hands", category: "People", keywords: "please thanks pray" },
    Emoji { glyph: "🍵", name: "teacup without handle", category: "Food", keywords: "matcha tea green" },
    Emoji { glyph: "🌿", name: "herb", category: "Nature", keywords: "leaf plant green" },
    Emoji { glyph: "💻", name: "laptop", category: "Objects", keywords: "computer code work" },
    Emoji { glyph: "🎧", name: "headphone", category: "Objects", keywords: "music audio listen" },
    Emoji { glyph: "📸", name: "camera with flash", category: "Objects", keywords: "photo picture" },
    Emoji { glyph: "🗺️", name: "world map", category: "Objects", keywords: "map geography gis" },
    Emoji { glyph: "⚡", name: "high voltage", category: "Nature", keywords: "zap lightning fast" },
    Emoji { glyph: "✅", name: "check mark button", category: "Symbols", keywords: "done yes ok" },
];
pub fn search_emoji(query: &str, category: &str) -> Vec<&'static Emoji> {
    let q = fold(query.trim());
    let mut hits: Vec<(i32, &Emoji)> = EMOJI.iter()
        .filter(|e| category == "All" || e.category == category)
        .filter_map(|e| {
            if q.is_empty() { return Some((0, e)); }
            let s = fuzzy_score(&q, &fold(e.name))
                .into_iter().chain(fuzzy_score(&q, &fold(e.keywords))).max()?;
            Some((s, e))
        }).collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0));
    hits.into_iter().map(|(_, e)| e).collect()
}

// ------------------------------------------------------- tiling geometry
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileRect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tile { LeftHalf, RightHalf, LeftThird, CenterThird, RightThird,
                TopHalf, BottomHalf, Maximize, Center }
/// Pure tiling geometry (Raycast window commands). Actual move/resize
/// waits on Umbriel IPC; geometry is unit-tested before it exists.
pub fn tile_rect(tile: Tile, area: TileRect, gap: f32) -> TileRect {
    let (x, y, w, h) = (area.x, area.y, area.w, area.h);
    let g = gap;
    match tile {
        Tile::LeftHalf => TileRect { x: x + g, y: y + g, w: w / 2.0 - g * 1.5, h: h - g * 2.0 },
        Tile::RightHalf => TileRect { x: x + w / 2.0 + g / 2.0, y: y + g, w: w / 2.0 - g * 1.5, h: h - g * 2.0 },
        Tile::LeftThird => TileRect { x: x + g, y: y + g, w: w / 3.0 - g * 4.0 / 3.0, h: h - g * 2.0 },
        Tile::CenterThird => TileRect { x: x + w / 3.0 + g / 3.0, y: y + g, w: w / 3.0 - g * 4.0 / 3.0, h: h - g * 2.0 },
        Tile::RightThird => TileRect { x: x + 2.0 * w / 3.0 + g / 3.0, y: y + g, w: w / 3.0 - g * 4.0 / 3.0, h: h - g * 2.0 },
        Tile::TopHalf => TileRect { x: x + g, y: y + g, w: w - g * 2.0, h: h / 2.0 - g * 1.5 },
        Tile::BottomHalf => TileRect { x: x + g, y: y + h / 2.0 + g / 2.0, w: w - g * 2.0, h: h / 2.0 - g * 1.5 },
        Tile::Maximize => TileRect { x: x + g, y: y + g, w: w - g * 2.0, h: h - g * 2.0 },
        Tile::Center => TileRect { x: x + w * 0.2, y: y + h * 0.15, w: w * 0.6, h: h * 0.7 },
    }
}

/// Calculator history: record on copy, searchable, clearable.
#[derive(Clone, Debug, Default)]
pub struct CalcHistory { pub entries: Vec<(String, String)> }
impl CalcHistory {
    pub fn record(&mut self, expr: &str, result: &str) {
        self.entries.retain(|(e, _)| e != expr);
        self.entries.insert(0, (expr.into(), result.into()));
        self.entries.truncate(50);
    }
    pub fn search(&self, q: &str) -> Vec<&(String, String)> {
        let q = fold(q.trim());
        self.entries.iter().filter(|(e, r)| q.is_empty()
            || fold(e).contains(&q) || fold(r).contains(&q)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_page_has_spec_actions_and_empty_state() {
        assert_eq!(PAGES.len(), 8);
        for p in PAGES {
            assert!(!p.primary_action.is_empty() && !p.actions.is_empty());
            assert!(!p.empty_title.is_empty());
            assert_eq!(spec(p.id).id, p.id);
        }
    }
    #[test]
    fn alias_exact_beats_prefix_beats_none() {
        assert!(alias_boost("clip", Some("clip")) > alias_boost("cl", Some("clip")));
        assert_eq!(alias_boost("x", Some("clip")), 0);
    }
    #[test]
    fn emoji_search_by_keyword_and_category() {
        assert_eq!(search_emoji("matcha", "All")[0].glyph, "🍵");
        assert!(search_emoji("", "Food").iter().all(|e| e.category == "Food"));
        assert!(search_emoji("zzzz", "All").is_empty());
    }
    #[test]
    fn tiling_halves_are_symmetric_with_gap() {
        let area = TileRect { x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 };
        let l = tile_rect(Tile::LeftHalf, area, 12.0);
        let r = tile_rect(Tile::RightHalf, area, 12.0);
        assert_eq!(l.w, r.w);
        assert!((l.x - (1920.0 - (r.x + r.w))).abs() < 0.01, "outer margins equal");
        assert!((r.x - (l.x + l.w) - 12.0).abs() < 0.01, "inner gap exact");
        let c = tile_rect(Tile::Center, area, 12.0);
        assert!((c.x - (1920.0 - c.x - c.w)).abs() < 0.01);
    }
    #[test]
    fn hotkey_conflicts_and_calc_history() {
        let mut a = CommandOverlay::new("a"); a.hotkey = Some("Mod+E".into());
        let mut b = CommandOverlay::new("b"); b.hotkey = Some("Mod+E".into());
        assert_eq!(hotkey_conflicts(&[a, b]), vec!["Mod+E".to_string()]);
        let mut h = CalcHistory::default();
        h.record("2 x 2", "4"); h.record("3 x 3", "9"); h.record("2 x 2", "4");
        assert_eq!(h.entries.len(), 2);
        assert_eq!(h.search("2")[0].1, "4");
    }
}
