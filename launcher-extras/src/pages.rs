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
    Calendar,
    Extensions,
    Tools,
    Functions,
    InternetSearch,
    DefaultApps,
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
        actions: &["Add to Favorites", "Configure Command", "Reset Alias"],
        empty_title: "No results", empty_subtitle: "Try a fallback command below",
        detail: DetailKind::None, root_cap: 0 },
    PageSpec { id: PageId::Clipboard, title: "Clipboard History", placeholder: "Search clipboard",
        primary_action: "Copy", filters: &["All Types", "Text", "Images", "Files", "Links", "Colors"],
        actions: &["Copy", "Pin", "Save as Snippet", "Delete", "Clear History"],
        empty_title: "No copies yet", empty_subtitle: "Copy something and it lands here",
        detail: DetailKind::Preview, root_cap: 3 },
    PageSpec { id: PageId::Emoji, title: "Emoji & Symbols", placeholder: "Search emoji",
        primary_action: "Copy", filters: &["All", "Smileys", "People", "Nature", "Food", "Objects", "Symbols"],
        actions: &["Copy", "Copy and Keep Open", "Pin", "Set Custom Keyword"],
        empty_title: "No emoji match", empty_subtitle: "Try a name like fire or heart",
        detail: DetailKind::Grid, root_cap: 0 },
    PageSpec { id: PageId::Calculator, title: "Calculator", placeholder: "Calculate or convert",
        primary_action: "Copy Result", filters: &["All", "Math", "Units", "Dates"],
        actions: &["Copy Result", "Copy Expression", "Clear History"],
        empty_title: "No calculations yet", empty_subtitle: "Type 2 x 2 in root search",
        detail: DetailKind::Preview, root_cap: 1 },
    PageSpec { id: PageId::Snippets, title: "Snippets", placeholder: "Search snippets",
        primary_action: "Copy Snippet", filters: &["All", "Pinned"],
        actions: &["Copy Snippet", "Edit", "Duplicate", "Pin", "Delete", "Create Snippet"],
        empty_title: "No snippets yet", empty_subtitle: "Create one for text you type often",
        detail: DetailKind::Preview, root_cap: 3 },
    PageSpec { id: PageId::Quicklinks, title: "Quicklinks", placeholder: "Search quicklinks",
        primary_action: "Open Link", filters: &["All", "Pinned"],
        actions: &["Open Link", "Copy Link", "Edit", "Duplicate", "Pin", "Hide from Root", "Create Quicklink"],
        empty_title: "No quicklinks yet", empty_subtitle: "Save a search URL or path as a shortcut",
        detail: DetailKind::Preview, root_cap: 3 },
    PageSpec { id: PageId::Windows, title: "Switch Windows", placeholder: "Search windows",
        primary_action: "Focus Window", filters: &["All", "Focused", "Minimized"],
        actions: &["Focus Window", "Close Window", "Maximize", "Minimize", "Fullscreen"],
        empty_title: "No windows reported", empty_subtitle: "Windows appear here from the compositor",
        detail: DetailKind::Metadata, root_cap: 3 },
    PageSpec { id: PageId::Calendar, title: "Calendar", placeholder: "Search events",
        primary_action: "Copy Event", filters: &["Agenda", "Today", "Week", "Sources"],
        actions: &["Copy Event", "Refresh", "Set Private ICS URL", "Clear Private ICS URL", "Open ICS Folder"],
        empty_title: "No calendar source", empty_subtitle: "Add .ics files or set a Private ICS URL in Settings",
        detail: DetailKind::Preview, root_cap: 3 },
    PageSpec { id: PageId::Extensions, title: "Extensions", placeholder: "Search commands",
        primary_action: "Set Alias", filters: &["All", "Enabled", "Disabled"],
        actions: &["Set Alias", "Disable", "Reset Alias"],
        empty_title: "No commands match", empty_subtitle: "Built-in commands are listed here",
        detail: DetailKind::Metadata, root_cap: 0 },
    PageSpec { id: PageId::Tools, title: "Tools", placeholder: "Search tools",
        primary_action: "Open", filters: &["All", "Pages", "Panels"],
        actions: &["Open", "Set Alias", "Reset Alias"],
        empty_title: "No tools match", empty_subtitle: "Built-in tools are listed here",
        detail: DetailKind::Metadata, root_cap: 0 },
    PageSpec { id: PageId::InternetSearch, title: "Internet Search", placeholder: "Search the web",
        primary_action: "Search", filters: &["All", "Web", "Video", "Code", "Reference"],
        actions: &["Search", "Copy Search URL"],
        empty_title: "Type a search", empty_subtitle: "Google by default, plus DuckDuckGo, YouTube, GitHub and Wikipedia",
        detail: DetailKind::Preview, root_cap: 1 },
    PageSpec { id: PageId::DefaultApps, title: "Default Apps", placeholder: "Search defaults",
        primary_action: "Open App", filters: &["All", "Web", "Media", "Documents"],
        actions: &["Open App", "Open Settings"],
        empty_title: "No defaults reported", empty_subtitle: "Defaults come from xdg-mime on this system",
        detail: DetailKind::Metadata, root_cap: 0 },
    PageSpec { id: PageId::Functions, title: "Functions", placeholder: "Search functions",
        primary_action: "Run", filters: &["All", "Panels", "System"],
        actions: &["Run", "Set Alias", "Disable", "Reset Alias"],
        empty_title: "No functions match", empty_subtitle: "Shell functions are listed here",
        detail: DetailKind::Metadata, root_cap: 0 },
];

pub fn spec(id: PageId) -> &'static PageSpec {
    PAGES.iter().find(|p| p.id == id).expect("all pages specced")
}

impl PageId {
    /// Stable id used in row ids (`page:emoji`) and the store file.
    pub fn slug(self) -> &'static str {
        match self {
            PageId::Root => "root", PageId::Clipboard => "clipboard",
            PageId::Emoji => "emoji", PageId::Calculator => "calculator",
            PageId::Snippets => "snippets", PageId::Quicklinks => "quicklinks",
            PageId::Windows => "windows", PageId::Calendar => "calendar", PageId::Extensions => "extensions",
            PageId::Tools => "tools", PageId::Functions => "functions",
            PageId::InternetSearch => "internet-search", PageId::DefaultApps => "default-apps",
        }
    }
    pub fn from_slug(s: &str) -> Option<PageId> {
        PAGES.iter().map(|p| p.id).find(|id| id.slug() == s)
    }
    /// Owned grey launcher icon for this page's command row.
    pub fn icon(self) -> &'static str {
        match self {
            PageId::Root => "launcher.svg", PageId::Clipboard => "launcher-clipboard.svg",
            PageId::Emoji => "launcher-emoji.svg", PageId::Calculator => "launcher-calc.svg",
            PageId::Snippets => "launcher-snippet.svg", PageId::Quicklinks => "launcher-quicklink.svg",
            PageId::Windows => "launcher-window.svg", PageId::Calendar => "launcher-calendar.svg", PageId::Extensions => "launcher-command.svg",
            PageId::Tools => "launcher-grid.svg", PageId::Functions => "launcher-command.svg",
            PageId::InternetSearch => "launcher-search.svg", PageId::DefaultApps => "launcher-settings.svg",
        }
    }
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
/// Priority class for ranking: explicit classes guarantee exact alias
/// outranks alias prefix, which outranks fuzzy, regardless of title score.
pub const TIER_FUZZY: u8 = 0;
pub const TIER_ALIAS_PREFIX: u8 = 1;
pub const TIER_ALIAS_EXACT: u8 = 2;
pub const TIER_CALC_CLAIM: u8 = 3;

pub fn alias_tier(query: &str, alias: Option<&str>) -> u8 {
    let (q, a) = (fold(query.trim()), alias.map(fold));
    if q.is_empty() { return TIER_FUZZY; }
    match a {
        Some(a) if a == q => TIER_ALIAS_EXACT,
        Some(a) if a.starts_with(&q) => TIER_ALIAS_PREFIX,
        _ => TIER_FUZZY,
    }
}

/// Exact alias outranks title, alias prefix next (root ranking rule).
pub fn alias_boost(query: &str, alias: Option<&str>) -> i32 {
    match alias_tier(query, alias) {
        TIER_ALIAS_EXACT => 1200,
        TIER_ALIAS_PREFIX => 900,
        _ => 0,
    }
}

// ---------------------------------------------------------------- emoji
#[derive(Clone, Copy, Debug)]
pub struct Emoji { pub glyph: &'static str, pub name: &'static str,
                   pub category: &'static str, pub keywords: &'static str }
/// Curated set with explicit emoji presentation selectors where needed
/// so color emoji fonts render uniformly across codepoints.
pub const EMOJI: &[Emoji] = &[
    // Smileys
    Emoji { glyph: "😀", name: "Grin", category: "Smileys", keywords: "happy smile grinning face" },
    Emoji { glyph: "😂", name: "Joy", category: "Smileys", keywords: "laugh cry lol tears" },
    Emoji { glyph: "😊", name: "Blush", category: "Smileys", keywords: "warm smile happy" },
    Emoji { glyph: "🥹", name: "Touched", category: "Smileys", keywords: "holding back tears cry" },
    Emoji { glyph: "😎", name: "Cool", category: "Smileys", keywords: "sunglasses chill" },
    Emoji { glyph: "🤔", name: "Think", category: "Smileys", keywords: "hmm wonder question" },
    Emoji { glyph: "😴", name: "Sleepy", category: "Smileys", keywords: "tired zzz nap" },
    Emoji { glyph: "🥳", name: "Party", category: "Smileys", keywords: "celebrate birthday yay" },
    // People
    Emoji { glyph: "👍", name: "Thumbs Up", category: "People", keywords: "yes approve like ok" },
    Emoji { glyph: "👎", name: "Thumbs Down", category: "People", keywords: "no dislike bad" },
    Emoji { glyph: "🙏", name: "Thanks", category: "People", keywords: "folded hands please pray" },
    Emoji { glyph: "👋", name: "Wave", category: "People", keywords: "hello hi bye" },
    Emoji { glyph: "👏", name: "Clap", category: "People", keywords: "applause bravo" },
    Emoji { glyph: "🤝", name: "Handshake", category: "People", keywords: "deal agree partner" },
    Emoji { glyph: "💪", name: "Strong", category: "People", keywords: "muscle flex power" },
    // Nature
    Emoji { glyph: "🔥", name: "Fire", category: "Nature", keywords: "hot flame lit" },
    Emoji { glyph: "🌿", name: "Herb", category: "Nature", keywords: "leaf plant green matcha" },
    Emoji { glyph: "🌱", name: "Seedling", category: "Nature", keywords: "sprout grow plant" },
    Emoji { glyph: "🌸", name: "Blossom", category: "Nature", keywords: "flower cherry spring" },
    Emoji { glyph: "☀️", name: "Sun", category: "Nature", keywords: "sunny bright day weather" },
    Emoji { glyph: "🌙", name: "Moon", category: "Nature", keywords: "night crescent sleep" },
    Emoji { glyph: "🌧️", name: "Rain", category: "Nature", keywords: "cloud weather storm" },
    Emoji { glyph: "⚡", name: "Zap", category: "Nature", keywords: "high voltage lightning fast" },
    // Food
    Emoji { glyph: "🍵", name: "Matcha", category: "Food", keywords: "teacup without handle tea green matcha" },
    Emoji { glyph: "☕", name: "Coffee", category: "Food", keywords: "cafe drink espresso" },
    Emoji { glyph: "🍎", name: "Apple", category: "Food", keywords: "fruit red snack" },
    Emoji { glyph: "🍕", name: "Pizza", category: "Food", keywords: "slice cheese food" },
    Emoji { glyph: "🍜", name: "Ramen", category: "Food", keywords: "noodles soup bowl" },
    Emoji { glyph: "🍰", name: "Cake", category: "Food", keywords: "dessert sweet slice" },
    Emoji { glyph: "🥑", name: "Avocado", category: "Food", keywords: "green fruit toast" },
    // Objects
    Emoji { glyph: "💻", name: "Laptop", category: "Objects", keywords: "computer code work" },
    Emoji { glyph: "⌨️", name: "Keyboard", category: "Objects", keywords: "type keys mechanical" },
    Emoji { glyph: "🎧", name: "Headphones", category: "Objects", keywords: "music audio listen" },
    Emoji { glyph: "📸", name: "Camera", category: "Objects", keywords: "photo picture flash" },
    Emoji { glyph: "🗺️", name: "World Map", category: "Objects", keywords: "map geography gis travel" },
    Emoji { glyph: "📌", name: "Pin", category: "Objects", keywords: "pushpin note attach" },
    Emoji { glyph: "📝", name: "Memo", category: "Objects", keywords: "note write pencil" },
    Emoji { glyph: "📦", name: "Package", category: "Objects", keywords: "box ship delivery" },
    Emoji { glyph: "🔒", name: "Lock", category: "Objects", keywords: "secure private key" },
    Emoji { glyph: "⚙️", name: "Gear", category: "Objects", keywords: "settings config cog" },
    // Symbols
    Emoji { glyph: "✨", name: "Sparkles", category: "Symbols", keywords: "star shine magic" },
    Emoji { glyph: "❤️", name: "Red Heart", category: "Symbols", keywords: "love heart" },
    Emoji { glyph: "✅", name: "Check", category: "Symbols", keywords: "check mark button done yes ok" },
    Emoji { glyph: "⚠️", name: "Warning", category: "Symbols", keywords: "alert caution" },
    Emoji { glyph: "❌", name: "Cross", category: "Symbols", keywords: "cancel no error x" },
    Emoji { glyph: "⭐", name: "Star", category: "Symbols", keywords: "favorite rate gold" },
    Emoji { glyph: "💡", name: "Idea", category: "Symbols", keywords: "bulb light tip" },
    Emoji { glyph: "➡️", name: "Arrow Right", category: "Symbols", keywords: "next forward go" },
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
#[derive(Clone, Debug, Default, PartialEq)]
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


// ------------------------------------------------------------- commands
/// One built-in command. `opens` = launcher page it enters; `None`
/// commands are shell functions the UI runs through the daemon (the
/// id is the contract, e.g. `fn:lock`). No extension code executes:
/// Extensions configures these built-ins only (alias/hotkey/enabled).
#[derive(Clone, Copy, Debug)]
pub struct Command {
    pub id: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub alias: &'static str,
    pub keywords: &'static str,
    pub icon: &'static str,
    pub opens: Option<PageId>,
    /// Tools = opens a page/panel; Functions = runs a shell verb.
    pub group: &'static str,
}

pub const COMMANDS: &[Command] = &[
    Command { id: "page:clipboard", title: "Clipboard History", subtitle: "Search and copy past copies", alias: "clip", keywords: "paste history copy", icon: "launcher-clipboard.svg", opens: Some(PageId::Clipboard), group: "Pages" },
    Command { id: "page:emoji", title: "Emoji & Symbols", subtitle: "Search emoji", alias: "emoji", keywords: "smiley symbol kaomoji", icon: "launcher-emoji.svg", opens: Some(PageId::Emoji), group: "Pages" },
    Command { id: "page:calculator", title: "Calculator", subtitle: "Math, units, dates", alias: "calc", keywords: "math convert units", icon: "launcher-calc.svg", opens: Some(PageId::Calculator), group: "Pages" },
    Command { id: "page:snippets", title: "Snippets", subtitle: "Text you type often", alias: "snip", keywords: "text expansion signature", icon: "launcher-snippet.svg", opens: Some(PageId::Snippets), group: "Pages" },
    Command { id: "page:quicklinks", title: "Quicklinks", subtitle: "Saved links and searches", alias: "links", keywords: "url bookmark search", icon: "launcher-quicklink.svg", opens: Some(PageId::Quicklinks), group: "Pages" },
    Command { id: "page:windows", title: "Switch Windows", subtitle: "Focus an open window", alias: "win", keywords: "window switch focus", icon: "launcher-window.svg", opens: Some(PageId::Windows), group: "Pages" },
    Command { id: "page:calendar", title: "Calendar", subtitle: "Agenda, month, private ICS URL", alias: "cal", keywords: "events schedule agenda ics webcal calendar month private", icon: "launcher-calendar.svg", opens: Some(PageId::Calendar), group: "Pages" },
    Command { id: "page:extensions", title: "Extensions", subtitle: "Aliases and enabled commands", alias: "ext", keywords: "configure alias disable", icon: "launcher-command.svg", opens: Some(PageId::Extensions), group: "Pages" },
    Command { id: "page:tools", title: "Tools", subtitle: "Built-in tools", alias: "tools", keywords: "utilities", icon: "launcher-grid.svg", opens: Some(PageId::Tools), group: "Pages" },
    Command { id: "page:internet-search", title: "Internet Search", subtitle: "Google by default, plus DuckDuckGo, YouTube, GitHub, Wikipedia", alias: "web", keywords: "internet google duckduckgo youtube github wikipedia search", icon: "launcher-search.svg", opens: Some(PageId::InternetSearch), group: "Pages" },
    Command { id: "page:default-apps", title: "Default Apps", subtitle: "Browser, mail, files, media defaults", alias: "defaults", keywords: "default browser mail pdf editor mime xdg", icon: "launcher-settings.svg", opens: Some(PageId::DefaultApps), group: "Pages" },
    Command { id: "page:functions", title: "Functions", subtitle: "Shell functions", alias: "fn", keywords: "actions system", icon: "launcher-command.svg", opens: Some(PageId::Functions), group: "Pages" },
    Command { id: "tool:translate", title: "Translate", subtitle: "Spanish / English, offline", alias: "trans", keywords: "spanish english traduce", icon: "launcher-translate.svg", opens: None, group: "Panels" },
    Command { id: "tool:app-grid", title: "App Grid", subtitle: "All applications", alias: "apps", keywords: "grid launchpad applications", icon: "launcher-app-grid.svg", opens: None, group: "Panels" },
    Command { id: "tool:wallpaper", title: "Wallpaper", subtitle: "Pick a wallpaper", alias: "wall", keywords: "background picture", icon: "launcher-wallpaper.svg", opens: None, group: "Panels" },
    Command { id: "tool:screenshot", title: "Screenshot", subtitle: "Region, full screen or window · copy or save", alias: "shot", keywords: "screenshot capture screen snip print", icon: "cc-screenshot.svg", opens: None, group: "Panels" },
    Command { id: "tool:files", title: "Open Home Folder", subtitle: "Open your home folder", alias: "files", keywords: "home documents folder", icon: "launcher-files.svg", opens: None, group: "Panels" },
    Command { id: "fn:settings", title: "Open Settings", subtitle: "Matcha Shell settings", alias: "settings", keywords: "preferences config", icon: "launcher-settings.svg", opens: None, group: "Panels" },
    Command { id: "fn:control-center", title: "Control Center", subtitle: "Wi-Fi, Bluetooth, Focus, sound", alias: "cc", keywords: "toggles wifi bluetooth", icon: "cc-edit.svg", opens: None, group: "Panels" },
    Command { id: "fn:overview", title: "Overview", subtitle: "Workspaces and windows", alias: "overview", keywords: "workspaces mission", icon: "launcher-window.svg", opens: None, group: "Panels" },
    Command { id: "fn:notifications", title: "Notifications", subtitle: "Recent notifications", alias: "notif", keywords: "alerts", icon: "launcher-command.svg", opens: None, group: "Panels" },
    Command { id: "fn:wallpaper-next", title: "Next Wallpaper", subtitle: "Advance the wallpaper", alias: "nextwall", keywords: "background change", icon: "launcher-wallpaper.svg", opens: None, group: "System" },
    Command { id: "fn:focus-toggle", title: "Toggle Focus", subtitle: "Do Not Disturb on or off", alias: "focus", keywords: "dnd quiet notifications", icon: "cc-focus.svg", opens: None, group: "System" },
    Command { id: "fn:dock-toggle", title: "Toggle Dock", subtitle: "Show or hide the dock", alias: "dock", keywords: "dock hide show", icon: "launcher-grid.svg", opens: None, group: "System" },
    Command { id: "fn:clear-notifications", title: "Clear Notifications", subtitle: "Dismiss all notifications", alias: "clearnotif", keywords: "alerts dismiss", icon: "launcher-archive.svg", opens: None, group: "System" },
];

pub fn command(id: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.id == id)
}

// ---------------------------------------------------------------- store
#[derive(Clone, Debug, PartialEq)]
pub struct SnippetEntry {
    pub id: String,
    pub name: String,
    pub keyword: String,
    pub body: String,
    pub pinned: bool,
}
impl SnippetEntry {
    pub fn new(id: impl Into<String>, name: impl Into<String>, keyword: impl Into<String>,
               body: impl Into<String>, pinned: bool) -> Self {
        Self { id: id.into(), name: name.into(), keyword: keyword.into(), body: body.into(), pinned }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct QuicklinkEntry {
    pub id: String,
    pub name: String,
    pub template: String,
    pub pinned: bool,
    pub hidden_root: bool,
}
impl QuicklinkEntry {
    pub fn new(id: impl Into<String>, name: impl Into<String>, template: impl Into<String>,
               pinned: bool, hidden_root: bool) -> Self {
        Self { id: id.into(), name: name.into(), template: template.into(), pinned, hidden_root }
    }
}

pub const STORE_HEADER: &str = "# matcha launcher pages v1";
pub const MAX_FAVORITES: usize = 6;

/// Everything the launcher pages persist, in one hand-editable file
/// (`~/.config/matcha/launcher-pages.txt`, shell owns the path and
/// atomic write; this module owns the format). Line-based, tab
/// separated, `%`-escaped; unknown lines skipped with warnings so a newer
/// file never breaks an older shell. Snippet bodies are data only:
/// `{date}`/`{clipboard}`/`{cursor}` expand, nothing executes.
#[derive(Clone, Debug, PartialEq)]
pub struct PageStore {
    pub snippets: Vec<SnippetEntry>,
    pub quicklinks: Vec<QuicklinkEntry>,
    pub overlays: Vec<CommandOverlay>,
    pub pinned_emoji: Vec<String>,
    pub favorites: Vec<String>,
    /// True once favorites have been explicitly persisted (distinguishes
    /// intentional empty favorites from a legacy store without favorites).
    pub favorites_initialized: bool,
    /// True once the Google quicklink seed/migration has run.
    /// Existing stores (written before Google became the default)
    /// lack the marker and get q0 inserted once on load; after
    /// that, deleting it is respected forever.
    pub google_quicklink_seeded: bool,
    pub calc: CalcHistory,
}

impl Default for PageStore {
    fn default() -> Self {
        // Raycast-style seeded quicklinks; deletable, never re-seeded
        // once a store file exists (parse replaces this wholesale).
        let q = |id: &str, name: &str, template: &str| QuicklinkEntry {
            id: id.into(), name: name.into(), template: template.into(),
            pinned: false, hidden_root: false,
        };
        PageStore {
            snippets: Vec::new(),
            quicklinks: vec![
                q("q0", "Search Google", "https://www.google.com/search?q={query}"),
                q("q1", "Search GitHub", "https://github.com/search?q={query}"),
                q("q2", "Search Wikipedia", "https://en.wikipedia.org/w/index.php?search={query}"),
                q("q3", "Maps", "https://www.openstreetmap.org/search?query={query}"),
            ],
            overlays: Vec::new(),
            pinned_emoji: Vec::new(),
            favorites: Vec::new(),
            favorites_initialized: false,
            google_quicklink_seeded: true, // q0 seeded above
            calc: CalcHistory::default(),
        }
    }
}

fn esc(s: &str) -> String {
    s.replace('%', "%25").replace('\t', "%09").replace('\n', "%0A").replace('\r', "%0D")
}
fn unesc(s: &str) -> String {
    s.replace("%0D", "\r").replace("%0A", "\n").replace("%09", "\t").replace("%25", "%")
}
fn next_prefixed_id(prefix: char, existing: impl Iterator<Item = String>) -> String {
    let mut max_n = 0u64;
    let mut used: Vec<String> = Vec::new();
    for id in existing {
        if let Some(rest) = id.strip_prefix(prefix) {
            if let Ok(n) = rest.parse::<u64>() {
                max_n = max_n.max(n);
            }
        }
        used.push(id);
    }
    let mut n = max_n + 1;
    loop {
        let cand = format!("{prefix}{n}");
        if !used.iter().any(|x| x == &cand) {
            return cand;
        }
        n += 1;
    }
}
fn parse_bool_flag(raw: &str, line_no: usize, field: &str, warnings: &mut Vec<String>) -> Option<bool> {
    match raw {
        "0" => Some(false),
        "1" => Some(true),
        _ => {
            warnings.push(format!("line {line_no}: invalid boolean '{raw}' for {field}"));
            None
        }
    }
}

impl PageStore {
    pub fn overlay(&self, command_id: &str) -> Option<&CommandOverlay> {
        self.overlays.iter().find(|o| o.command_id == command_id)
    }
    pub fn overlay_mut(&mut self, command_id: &str) -> &mut CommandOverlay {
        if let Some(i) = self.overlays.iter().position(|o| o.command_id == command_id) {
            return &mut self.overlays[i];
        }
        self.overlays.push(CommandOverlay::new(command_id));
        self.overlays.last_mut().unwrap()
    }
    pub fn is_enabled(&self, command_id: &str) -> bool {
        // Extensions stays reachable as the recovery path.
        if command_id == "page:extensions" {
            return true;
        }
        self.overlay(command_id).map(|o| o.enabled).unwrap_or(true)
    }
    pub fn disabled_commands(&self) -> Vec<String> {
        COMMANDS.iter()
            .filter(|c| !self.is_enabled(c.id))
            .map(|c| c.id.to_string())
            .collect()
    }
    /// Effective alias: user overlay wins over the built-in alias.
    pub fn alias_of(&self, cmd: &Command) -> Option<String> {
        match self.overlay(cmd.id).and_then(|o| o.alias.clone()) {
            Some(a) if !a.is_empty() => Some(a),
            _ if !cmd.alias.is_empty() => Some(cmd.alias.to_string()),
            _ => None,
        }
    }
    /// Check if `alias` collides with another command's effective alias
    /// or another custom overlay alias (normalized folded match).
    pub fn alias_conflict(&self, target_id: &str, alias: &str) -> Option<String> {
        let needle = fold(alias.trim());
        if needle.is_empty() { return None; }
        for cmd in COMMANDS {
            if cmd.id == target_id { continue; }
            if let Some(eff) = self.alias_of(cmd) {
                if fold(&eff) == needle {
                    return Some(cmd.title.to_string());
                }
            }
        }
        for o in &self.overlays {
            if o.command_id == target_id { continue; }
            if let Some(a) = &o.alias {
                if fold(a) == needle {
                    return Some(o.command_id.clone());
                }
            }
        }
        None
    }
    pub fn next_snippet_id(&self) -> String {
        next_prefixed_id('s', self.snippets.iter().map(|s| s.id.clone()))
    }
    pub fn next_quicklink_id(&self) -> String {
        next_prefixed_id('q', self.quicklinks.iter().map(|q| q.id.clone()))
    }
    pub fn snippet(&self, id: &str) -> Option<&SnippetEntry> {
        self.snippets.iter().find(|s| s.id == id)
    }
    pub fn snippet_mut(&mut self, id: &str) -> Option<&mut SnippetEntry> {
        self.snippets.iter_mut().find(|s| s.id == id)
    }
    pub fn quicklink(&self, id: &str) -> Option<&QuicklinkEntry> {
        self.quicklinks.iter().find(|q| q.id == id)
    }
    pub fn quicklink_mut(&mut self, id: &str) -> Option<&mut QuicklinkEntry> {
        self.quicklinks.iter_mut().find(|q| q.id == id)
    }
    /// Check whether clearing the user's alias overlay on `command_id` would
    /// restore a built-in alias that another command currently owns.
    pub fn alias_conflict_if_cleared(&self, command_id: &str) -> Option<(String, String)> {
        let builtin = command(command_id)?.alias;
        if builtin.is_empty() { return None; }
        self.alias_conflict(command_id, builtin).map(|owner| (builtin.to_string(), owner))
    }
    /// Reset only alias (and dormant hotkey); preserve enabled state.
    /// Fails loudly without modifying the overlay if restoring the built-in
    /// alias would collide with another command's effective alias.
    pub fn reset_alias(&mut self, command_id: &str) -> Result<(), String> {
        if let Some((builtin, owner)) = self.alias_conflict_if_cleared(command_id) {
            return Err(format!("Cannot reset: '{builtin}' is used by {owner}"));
        }
        if let Some(o) = self.overlays.iter_mut().find(|o| o.command_id == command_id) {
            o.alias = None;
            o.hotkey = None;
        }
        self.overlays.retain(|o| o.alias.is_some() || o.hotkey.is_some() || !o.enabled);
        Ok(())
    }
    pub fn is_favorite(&self, desktop_id: &str) -> bool {
        self.favorites.iter().any(|id| id == desktop_id)
    }
    pub fn favorites_full(&self) -> bool {
        self.favorites.len() >= MAX_FAVORITES
    }
    /// Capacity check counting only currently installed applications so
    /// unavailable/stale IDs never exhaust user-accessible slots.
    pub fn favorites_full_in(&self, installed: &[String]) -> bool {
        self.favorites.iter()
            .filter(|id| installed.iter().any(|i| i == *id))
            .count() >= MAX_FAVORITES
    }
    pub fn seed_favorites_if_uninitialized(&mut self, ids: &[&str]) -> bool {
        if self.favorites_initialized { return false; }
        self.favorites = ids.iter().take(MAX_FAVORITES).map(|s| s.to_string()).collect();
        self.favorites_initialized = true;
        true
    }
    /// Seed only resolved installed applications, preserving default order
    /// without letting missing apps consume favorite capacity.
    pub fn seed_installed_favorites(&mut self, defaults: &[&str], installed: &[String]) -> bool {
        if self.favorites_initialized { return false; }
        let mut seeded = Vec::new();
        for id in defaults {
            if installed.iter().any(|inst| inst == id) && !seeded.iter().any(|s: &String| s == id) {
                seeded.push((*id).to_string());
                if seeded.len() >= MAX_FAVORITES {
                    break;
                }
            }
        }
        self.favorites = seeded;
        self.favorites_initialized = true;
        true
    }
    pub fn toggle_favorite(&mut self, desktop_id: &str) -> Result<bool, &'static str> {
        self.favorites_initialized = true;
        if let Some(pos) = self.favorites.iter().position(|id| id == desktop_id) {
            self.favorites.remove(pos);
            return Ok(false);
        }
        if self.favorites_full() {
            return Err("Favorites full");
        }
        self.favorites.push(desktop_id.to_string());
        Ok(true)
    }
    pub fn toggle_favorite_in(&mut self, desktop_id: &str, installed: &[String]) -> Result<bool, &'static str> {
        self.favorites_initialized = true;
        if let Some(pos) = self.favorites.iter().position(|id| id == desktop_id) {
            self.favorites.remove(pos);
            return Ok(false);
        }
        if self.favorites_full_in(installed) {
            return Err("Favorites full");
        }
        self.favorites.push(desktop_id.to_string());
        Ok(true)
    }
    /// One-time Google-default migration for stores written before
    /// q0 existed: insert "Search Google" at the front unless a
    /// Google-host quicklink already exists (user's own counts).
    /// The persisted marker makes deletion stick after this runs.
    pub fn migrate_google_quicklink(&mut self) -> bool {
        if self.google_quicklink_seeded {
            return false;
        }
        self.google_quicklink_seeded = true;
        let has_google = self.quicklinks.iter()
            .any(|q| search_provider_for_template(&q.template).map(|p| p.id) == Some("google"));
        if has_google {
            return false;
        }
        let id = if self.quicklinks.iter().any(|q| q.id == "q0") {
            self.next_quicklink_id()
        } else {
            "q0".to_string()
        };
        self.quicklinks.insert(0, QuicklinkEntry {
            id,
            name: "Search Google".into(),
            template: "https://www.google.com/search?q={query}".into(),
            pinned: false,
            hidden_root: false,
        });
        true
    }
    pub fn serialize(&self) -> String {
        let mut out = String::from(STORE_HEADER);
        out.push('\n');
        for s in &self.snippets {
            out.push_str(&format!("snippet\t{}\t{}\t{}\t{}\t{}\n",
                esc(&s.id), esc(&s.name), esc(&s.keyword), esc(&s.body), s.pinned as u8));
        }
        for q in &self.quicklinks {
            out.push_str(&format!("quicklink\t{}\t{}\t{}\t{}\t{}\n",
                esc(&q.id), esc(&q.name), esc(&q.template), q.pinned as u8, q.hidden_root as u8));
        }
        for o in &self.overlays {
            out.push_str(&format!("overlay\t{}\t{}\t{}\t{}\n", esc(&o.command_id),
                esc(o.alias.as_deref().unwrap_or("")), esc(o.hotkey.as_deref().unwrap_or("")),
                o.enabled as u8));
        }
        for g in &self.pinned_emoji {
            out.push_str(&format!("emoji-pin\t{}\n", esc(g)));
        }
        if self.favorites_initialized {
            out.push_str("favorites-set\t1\n");
        }
        if self.google_quicklink_seeded {
            out.push_str("google-seed\t1\n");
        }
        for id in &self.favorites {
            out.push_str(&format!("favorite\t{}\n", esc(id)));
        }
        for (expr, result) in &self.calc.entries {
            out.push_str(&format!("calc\t{}\t{}\n", esc(expr), esc(result)));
        }
        out
    }
    /// Strict parse: validates the version header, validates boolean fields,
    /// migrates legacy snippet/quicklink lines without IDs, and returns warnings
    /// for skipped unknown/corrupt or discarded records so callers can protect
    /// the file.
    pub fn parse_checked(text: &str) -> Result<(PageStore, Vec<String>), String> {
        let mut lines = text.lines();
        let Some(first) = lines.next() else {
            return Err("empty launcher pages store".into());
        };
        if first != STORE_HEADER {
            return Err(format!("unsupported launcher pages header: {first}"));
        }
        let mut store = PageStore {
            snippets: Vec::new(), quicklinks: Vec::new(), overlays: Vec::new(),
            pinned_emoji: Vec::new(), favorites: Vec::new(),
            favorites_initialized: false, google_quicklink_seeded: false,
            calc: CalcHistory::default(),
        };
        let mut warnings = Vec::new();
        for (idx, line) in lines.enumerate() {
            let line_no = idx + 2;
            if line.trim().is_empty() || line.starts_with('#') { continue; }
            let f: Vec<&str> = line.split('\t').collect();
            match f.as_slice() {
                ["snippet", id, name, keyword, body, pinned] => {
                    let Some(pinned) = parse_bool_flag(pinned, line_no, "snippet.pinned", &mut warnings) else {
                        continue;
                    };
                    let mut sid = unesc(id);
                    if sid.is_empty() || store.snippets.iter().any(|s| s.id == sid) {
                        let fixed = store.next_snippet_id();
                        warnings.push(format!("line {line_no}: reassigned missing/duplicate snippet id '{sid}' to '{fixed}'"));
                        sid = fixed;
                    }
                    store.snippets.push(SnippetEntry {
                        id: sid, name: unesc(name), keyword: unesc(keyword), body: unesc(body), pinned,
                    });
                }
                ["snippet", name, keyword, body, pinned] => {
                    let Some(pinned) = parse_bool_flag(pinned, line_no, "snippet.pinned", &mut warnings) else {
                        continue;
                    };
                    let sid = store.next_snippet_id();
                    store.snippets.push(SnippetEntry {
                        id: sid, name: unesc(name), keyword: unesc(keyword), body: unesc(body), pinned,
                    });
                }
                ["quicklink", id, name, template, pinned, hidden] => {
                    let Some(pinned) = parse_bool_flag(pinned, line_no, "quicklink.pinned", &mut warnings) else {
                        continue;
                    };
                    let Some(hidden_root) = parse_bool_flag(hidden, line_no, "quicklink.hidden_root", &mut warnings) else {
                        continue;
                    };
                    let mut qid = unesc(id);
                    if qid.is_empty() || store.quicklinks.iter().any(|q| q.id == qid) {
                        let fixed = store.next_quicklink_id();
                        warnings.push(format!("line {line_no}: reassigned missing/duplicate quicklink id '{qid}' to '{fixed}'"));
                        qid = fixed;
                    }
                    store.quicklinks.push(QuicklinkEntry {
                        id: qid, name: unesc(name), template: unesc(template), pinned, hidden_root,
                    });
                }
                ["quicklink", name, template, pinned, hidden] => {
                    let Some(pinned) = parse_bool_flag(pinned, line_no, "quicklink.pinned", &mut warnings) else {
                        continue;
                    };
                    let Some(hidden_root) = parse_bool_flag(hidden, line_no, "quicklink.hidden_root", &mut warnings) else {
                        continue;
                    };
                    let qid = store.next_quicklink_id();
                    store.quicklinks.push(QuicklinkEntry {
                        id: qid, name: unesc(name), template: unesc(template), pinned, hidden_root,
                    });
                }
                ["overlay", id, alias, hotkey, enabled] => {
                    let Some(enabled) = parse_bool_flag(enabled, line_no, "overlay.enabled", &mut warnings) else {
                        continue;
                    };
                    store.overlays.push(CommandOverlay {
                        command_id: unesc(id),
                        alias: Some(unesc(alias)).filter(|a| !a.is_empty()),
                        hotkey: Some(unesc(hotkey)).filter(|h| !h.is_empty()),
                        enabled,
                    });
                }
                ["emoji-pin", glyph] => store.pinned_emoji.push(unesc(glyph)),
                ["favorites-set", flag] => {
                    if parse_bool_flag(flag, line_no, "favorites-set", &mut warnings).is_some() {
                        store.favorites_initialized = true;
                    }
                }
                ["favorite", id] => {
                    store.favorites_initialized = true;
                    let did = unesc(id);
                    if did.is_empty() {
                        warnings.push(format!("line {line_no}: discarded empty favorite id"));
                    } else if store.favorites.contains(&did) {
                        warnings.push(format!("line {line_no}: discarded duplicate favorite '{did}'"));
                    } else if store.favorites.len() >= MAX_FAVORITES {
                        warnings.push(format!("line {line_no}: discarded excess favorite '{did}' (cap {MAX_FAVORITES})"));
                    } else {
                        store.favorites.push(did);
                    }
                }
                ["google-seed", flag] => {
                    if parse_bool_flag(flag, line_no, "google-seed", &mut warnings).is_some() {
                        store.google_quicklink_seeded = true;
                    }
                }
                ["calc", expr, result] => store.calc.entries.push((unesc(expr), unesc(result))),
                _ => warnings.push(format!("line {line_no}: skipped unrecognized record")),
            }
        }
        store.calc.entries.truncate(50);
        store.migrate_google_quicklink();
        Ok((store, warnings))
    }
    pub fn parse(text: &str) -> PageStore {
        Self::parse_checked(text).map(|(s, _)| s).unwrap_or_default()
    }
}

/// Snippet expansion: `{date}` `{clipboard}` `{cursor}` only.
pub fn expand_snippet(body: &str, date: &str, clipboard: &str) -> String {
    body.replace("{date}", date).replace("{clipboard}", clipboard).replace("{cursor}", "")
}
/// Host of a search template URL: scheme, userinfo, port, path,
/// query and trailing dot stripped, lowercased. Query text is
/// data, never part of the host.
pub fn template_host(template: &str) -> String {
    let rest = template.split("://").nth(1).unwrap_or(template);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or("");
    let host = host_port.split(':').next().unwrap_or("");
    host.trim_end_matches('.').to_ascii_lowercase()
}

/// Real web-search provider. Icons are the provider's own favicon,
/// fetched at runtime from `favicon_url` (the provider's domain) into
/// the user's cache by shell-ui, or resolved from a system icon theme.
/// Brand artwork is never vendored, redrawn, or recolored in this repo;
/// a cache miss shows the neutral owned search glyph until fetch lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchProvider {
    pub id: &'static str,
    pub name: &'static str,
    pub group: &'static str,
    pub template: &'static str,
    pub subtitle: &'static str,
    pub host: &'static str,
    pub favicon_url: &'static str,
    /// Icon-theme names to try before fetching (system-installed real
    /// brand icons only, e.g. a distro-packaged GitHub icon).
    pub theme_names: &'static [&'static str],
}
pub const SEARCH_PROVIDERS: &[SearchProvider] = &[
    SearchProvider { id: "google", name: "Google", group: "Web",
        template: "https://www.google.com/search?q={query}",
        subtitle: "Default web search", host: "www.google.com",
        favicon_url: "https://www.google.com/favicon.ico",
        theme_names: &["google"] },
    SearchProvider { id: "duckduckgo", name: "DuckDuckGo", group: "Web",
        template: "https://duckduckgo.com/?q={query}",
        subtitle: "Private web search", host: "duckduckgo.com",
        favicon_url: "https://duckduckgo.com/favicon.ico",
        theme_names: &["duckduckgo"] },
    SearchProvider { id: "youtube", name: "YouTube", group: "Video",
        template: "https://www.youtube.com/results?search_query={query}",
        subtitle: "Video search", host: "www.youtube.com",
        favicon_url: "https://www.youtube.com/favicon.ico",
        theme_names: &["youtube", "com.google.Chrome.youtube"] },
    SearchProvider { id: "github", name: "GitHub", group: "Code",
        template: "https://github.com/search?q={query}",
        subtitle: "Code and repositories", host: "github.com",
        favicon_url: "https://github.com/favicon.ico",
        theme_names: &["github", "com.github.GitHub"] },
    SearchProvider { id: "wikipedia", name: "Wikipedia", group: "Reference",
        template: "https://en.wikipedia.org/w/index.php?search={query}",
        subtitle: "Reference search", host: "en.wikipedia.org",
        favicon_url: "https://en.wikipedia.org/favicon.ico",
        theme_names: &["wikipedia", "org.wikipedia.Wikipedia"] },
];
fn host_is(domain: &str, host: &str) -> bool {
    host == domain
        || host.strip_suffix(domain).is_some_and(|p| p.ends_with('.'))
}
/// Provider for a template host. Subdomains match with a dot boundary,
/// so evilgoogle.com / google.com.evil.example never claim a provider.
pub fn search_provider_for_template(template: &str) -> Option<&'static SearchProvider> {
    let host = template_host(template);
    SEARCH_PROVIDERS.iter().find(|p| {
        // Registrable domain: www.google.com -> google.com,
        // en.wikipedia.org -> wikipedia.org (de.wikipedia matches too).
        let labels: Vec<&str> = p.host.split('.').collect();
        let base = labels[labels.len().saturating_sub(2)..].join(".");
        let base = base.as_str();
        host_is(base, &host) || (p.id == "youtube" && host == "youtu.be")
    })
}
/// Public DNS host safe to fetch a favicon from: labels only, no IPs,
/// localhost, .local/.internal, or single-label intranet names. This
/// keeps quicklink favicon fetch from becoming an SSRF/LAN probe.
pub fn favicon_host_ok(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.len() < 4 || host.len() > 253 || !host.contains('.') { return false; }
    if host == "localhost" || host.ends_with(".localhost")
        || host.ends_with(".local") || host.ends_with(".internal")
        || host.ends_with(".home") || host.ends_with(".lan") { return false; }
    if host.parse::<std::net::IpAddr>().is_ok() { return false; }
    host.split('.').all(|label| {
        !label.is_empty() && label.len() <= 63
            && !label.starts_with('-') && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    }) && host.rsplit('.').next().is_some_and(|tld| {
        tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic())
    })
}
/// Favicon URL for any template: known providers use their canonical
/// favicon endpoint; other public hosts use https://HOST/favicon.ico
/// (the web convention Vicinae/Raycast-style quicklinks rely on).
pub fn favicon_url_for_template(template: &str) -> Option<String> {
    if let Some(p) = search_provider_for_template(template) {
        return Some(p.favicon_url.to_string());
    }
    let host = template_host(template);
    favicon_host_ok(&host).then(|| format!("https://{host}/favicon.ico"))
}
/// Row icon marker consumed by shell-ui: `favicon:<host>` resolves to
/// the cached real favicon (or neutral glyph on miss). Never an owned
/// redraw of a third-party brand.
pub fn search_icon_for_template(template: &str) -> String {
    match search_provider_for_template(template) {
        Some(p) => format!("favicon:{}", p.host),
        None => {
            let host = template_host(template);
            if favicon_host_ok(&host) {
                format!("favicon:{host}")
            } else {
                "launcher-quicklink.svg".to_string()
            }
        }
    }
}

/// Quicklink expansion: `{query}` percent-encoded, query is data.
pub fn expand_quicklink(template: &str, arg: &str) -> String {
    let mut enc = String::new();
    for b in arg.trim().bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => enc.push(b as char),
            _ => enc.push_str(&format!("%{b:02X}")),
        }
    }
    template.replace("{query}", &enc)
}

// ----------------------------------------------------------------- rows
/// Live data the shell injects per page (daemon clipboard, compositor
/// windows). Everything else comes from the store.
#[derive(Clone, Debug, Default)]
pub struct ClipEntry {
    pub id: String,
    pub text: String,
    pub pinned: bool,
    /// Image history: local cache file (0600 dir) + mime + dimensions.
    /// `text` stays empty for images; never put image bytes in rows.
    pub image_path: Option<String>,
    pub image_mime: Option<String>,
    pub image_w: u32,
    pub image_h: u32,
    pub image_bytes: u64,
}
impl ClipEntry {
    pub fn text(id: String, text: String, pinned: bool) -> Self {
        Self { id, text, pinned, image_path: None, image_mime: None,
               image_w: 0, image_h: 0, image_bytes: 0 }
    }
    pub fn is_image(&self) -> bool { self.image_path.is_some() }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowEntry {
    /// Stable compositor handle id when backed by controllable wlr handle.
    /// `None` for read-only ext-toplevel / proc entries (no window ops).
    pub handle_id: Option<String>,
    pub app_id: String, pub title: String,
    pub minimized: bool, pub activated: bool, pub fullscreen: bool,
}
/// One upcoming calendar event for the Calendar page / root search.
/// Shell owns ICS parsing + private ICS URL sync; this is display truth only.
#[derive(Clone, Debug, PartialEq)]
pub struct CalendarEntry {
    pub id: String,
    pub title: String,
    /// e.g. "Today 2:00 PM", "Fri Dec 26 · All day"
    pub when_label: String,
    pub source: String,
    pub location: String,
    /// Days from today (0 = today); drives Today/Week filters.
    pub days_from_today: i32,
}

#[derive(Clone, Debug, Default)]
pub struct PageData {
    pub clipboard: Vec<ClipEntry>,
    pub windows: Vec<WindowEntry>,
    pub calendar: Vec<CalendarEntry>,
    /// (source label, honest redacted status) e.g. ("Private ICS URL", "Not configured").
    pub calendar_sources: Vec<(String, String)>,
    /// (category, app name, desktop id, group) from xdg-mime, shell-injected.
    pub default_apps: Vec<(String, String, String, String)>,
}

/// One rendered row on any page. `id` is the activation contract:
/// `page:emoji`, `clip:<daemon-id>`, `emoji:<glyph>`, `calc:<expr>`,
/// `snippet:<index>`, `quicklink:<index>`, `window:<handle-id>`,
/// `window-ro:<index>`, `tool:*`/`fn:*` command ids.
#[derive(Clone, Debug, PartialEq)]
pub struct PageRow {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub kind: String,
    pub icon: String,
    pub alias: Option<String>,
    pub copy_text: Option<String>,
    pub pinned: bool,
    pub controllable: bool,
    pub match_tier: u8,
    pub detail: Vec<(String, String)>,
    pub score: i32,
}
impl PageRow {
    /// Clipboard image row (icon carries the cache file for the
    /// thumb/preview; copy must use the image, never the path).
    pub fn is_clip_image(&self) -> bool {
        self.id.starts_with("clip:") && self.icon.starts_with("image-file:")
    }
    fn new(id: String, title: String, subtitle: String, kind: &str, icon: &str) -> Self {
        PageRow { id, title, subtitle, kind: kind.into(), icon: icon.into(),
                  alias: None, copy_text: None, pinned: false, controllable: false,
                  match_tier: TIER_FUZZY, detail: Vec::new(), score: 0 }
    }
}

fn score(query: &str, title: &str, extra: &str) -> Option<i32> {
    if query.trim().is_empty() { return Some(0); }
    let q = fold(query.trim());
    fuzzy_score(&q, &fold(title))
        .into_iter().chain(fuzzy_score(&q, &fold(extra)).map(|s| s - 40)).max()
}
fn sort_rows(rows: &mut Vec<PageRow>, query: &str) {
    if query.trim().is_empty() {
        rows.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(a.title.cmp(&b.title)).then(a.id.cmp(&b.id)));
    } else {
        rows.sort_by(|a, b| b.match_tier.cmp(&a.match_tier)
            .then(b.score.cmp(&a.score))
            .then(a.title.cmp(&b.title))
            .then(a.id.cmp(&b.id)));
    }
}

pub fn clip_kind(text: &str) -> &'static str {
    let t = text.trim();
    if t.starts_with("http://") || t.starts_with("https://") { "Links" }
    else if t.len() == 7 && t.starts_with('#')
        && t[1..].chars().all(|c| c.is_ascii_hexdigit()) { "Colors" }
    else if t.starts_with('/') || t.starts_with("~/") { "Files" }
    else { "Text" }
}

fn command_row(cmd: &Command, store: &PageStore, query: &str) -> Option<PageRow> {
    let alias = store.alias_of(cmd);
    let tier = alias_tier(query, alias.as_deref());
    let boost = alias_boost(query, alias.as_deref());
    let extra = match &alias {
        Some(a) => format!("{} {}", cmd.keywords, a),
        None => cmd.keywords.to_string(),
    };
    let s = if tier > TIER_FUZZY {
        score(query, cmd.title, &extra).unwrap_or(0)
    } else {
        score(query, cmd.title, &extra)?
    };
    let enabled = store.is_enabled(cmd.id);
    let mut sub = cmd.subtitle.to_string();
    if !enabled { sub = format!("{sub} · Disabled"); }
    let mut row = PageRow::new(cmd.id.into(), cmd.title.into(), sub,
        if cmd.opens.is_some() { "Command" } else if cmd.id.starts_with("tool:") { "Tool" } else { "Function" },
        cmd.icon);
    row.alias = alias;
    row.match_tier = tier;
    row.score = s + boost;
    row.detail = vec![
        ("Alias".into(), row.alias.clone().unwrap_or_else(|| "None".into())),
        ("Group".into(), cmd.group.into()),
        ("State".into(), if enabled { "Enabled".into() } else { "Disabled".into() }),
    ];
    Some(row)
}

/// Root-search command rows: enabled commands only, alias-exact first.
/// The shell merges these with apps + the calc/translate claim row.
pub fn root_command_rows(query: &str, store: &PageStore) -> Vec<PageRow> {
    let mut rows: Vec<PageRow> = COMMANDS.iter()
        .filter(|c| store.is_enabled(c.id))
        .filter_map(|c| command_row(c, store, query)).collect();
    sort_rows(&mut rows, query);
    rows
}

/// Rows for one sub-page. `filter` is a spec filter label; `today`
/// feeds the calculator claim row. Pure: same inputs, same rows.
pub fn rows_for(page: PageId, query: &str, filter: &str,
                store: &PageStore, data: &PageData,
                today: crate::rows::Today) -> Vec<PageRow> {
    let mut rows: Vec<PageRow> = Vec::new();
    match page {
        PageId::Root => return root_command_rows(query, store),
        PageId::Clipboard => {
            for e in &data.clipboard {
                if e.is_image() {
                    let kind = "Images";
                    if filter != "All Types" && filter != kind { continue; }
                    let dims = if e.image_w > 0 {
                        format!("{}×{}", e.image_w, e.image_h)
                    } else { "Image".to_string() };
                    let mime = e.image_mime.as_deref().unwrap_or("image/png");
                    let title = format!("Image {dims}");
                    let Some(sc) = score(query, &title, &format!("{kind} {mime} screenshot picture")) else { continue };
                    let size = if e.image_bytes >= 1_000_000 {
                        format!("{:.1} MB", e.image_bytes as f64 / 1_000_000.0)
                    } else if e.image_bytes >= 1_000 {
                        format!("{:.0} KB", e.image_bytes as f64 / 1_000.0)
                    } else { format!("{} B", e.image_bytes) };
                    let path = e.image_path.clone().unwrap_or_default();
                    let mut row = PageRow::new(format!("clip:{}", e.id), title,
                        if e.pinned { format!("Pinned · {mime} · {size}") }
                        else { format!("{mime} · {size}") },
                        "Clipboard", &format!("image-file:{path}"));
                    // copy_text stays None: the file path is not the
                    // copy payload. Copy routes through the image
                    // entry (real MIME) in shell-ui; a generic text
                    // copy of the path was the Mod+K bug.
                    row.pinned = e.pinned;
                    row.score = sc;
                    row.detail = vec![("Type".into(), kind.into()),
                        ("Format".into(), mime.to_string()),
                        ("Size".into(), dims),
                        ("Bytes".into(), size),
                        ("Pinned".into(), if e.pinned { "Yes".into() } else { "No".into() })];
                    rows.push(row);
                    continue;
                }
                let kind = clip_kind(&e.text);
                if filter != "All Types" && filter != kind { continue; }
                let Some(sc) = score(query, &e.text, kind) else { continue };
                let title: String = e.text.chars().take(64).collect();
                let mut row = PageRow::new(format!("clip:{}", e.id), title,
                    if e.pinned { format!("Pinned · {kind}") } else { kind.into() },
                    "Clipboard", "launcher-clipboard.svg");
                row.copy_text = Some(e.text.clone());
                row.pinned = e.pinned;
                row.score = sc;
                row.detail = vec![("Type".into(), kind.into()),
                    ("Characters".into(), e.text.chars().count().to_string()),
                    ("Pinned".into(), if e.pinned { "Yes".into() } else { "No".into() })];
                rows.push(row);
            }
            if query.trim().is_empty() {
                rows.sort_by_key(|r| !r.pinned);
            } else {
                rows.sort_by(|a, b| b.score.cmp(&a.score));
            }
            return rows;
        }
        PageId::Emoji => {
            let cat = if filter.is_empty() { "All" } else { filter };
            let q = query.trim();
            for e in EMOJI.iter().filter(|e| cat == "All" || e.category == cat) {
                let keyword = store.overlay(&format!("emoji:{}", e.glyph))
                    .and_then(|o| o.alias.clone());
                let tier = alias_tier(q, keyword.as_deref());
                let boost = alias_boost(q, keyword.as_deref());
                let base_score = if q.is_empty() {
                    Some(0)
                } else {
                    let qf = fold(q);
                    fuzzy_score(&qf, &fold(e.name))
                        .into_iter()
                        .chain(fuzzy_score(&qf, &fold(e.keywords)))
                        .chain(keyword.as_deref().and_then(|k| fuzzy_score(&qf, &fold(k))))
                        .max()
                };
                let Some(s) = base_score.or(if tier > TIER_FUZZY { Some(0) } else { None }) else { continue };
                let mut row = PageRow::new(format!("emoji:{}", e.glyph),
                    format!("{}  {}", e.glyph, e.name), e.keywords.into(),
                    "Emoji", "launcher-emoji.svg");
                row.alias = keyword;
                row.match_tier = tier;
                row.copy_text = Some(e.glyph.into());
                row.pinned = store.pinned_emoji.iter().any(|g| g == e.glyph);
                row.score = s + boost;
                row.detail = vec![("Name".into(), e.name.into()),
                    ("Category".into(), e.category.into())];
                rows.push(row);
            }
            if q.is_empty() {
                rows.sort_by_key(|r| !r.pinned);
            } else {
                rows.sort_by(|a, b| b.match_tier.cmp(&a.match_tier)
                    .then(b.score.cmp(&a.score))
                    .then(b.pinned.cmp(&a.pinned)));
            }
            return rows;
        }
        PageId::Calculator => {
            use crate::rows::RowKind;
            let matches_filter = |kind: RowKind| match filter {
                "Math" => kind == RowKind::Calculator,
                "Units" => kind == RowKind::Unit,
                "Dates" => kind == RowKind::Date,
                _ => matches!(kind, RowKind::Calculator | RowKind::Unit | RowKind::Date),
            };
            let kind_label = |kind: RowKind| match kind {
                RowKind::Calculator => "Math",
                RowKind::Unit => "Unit conversion",
                RowKind::Date => "Date",
                RowKind::Translate | RowKind::TranslateMiss => unreachable!("filtered out"),
            };
            if let Some(extra) = crate::rows::extra_row(query, today) {
                if matches_filter(extra.kind) {
                    let mut row = PageRow::new(format!("calc:{}", extra.subtitle),
                        extra.title.clone(), extra.subtitle.clone(),
                        "Calculator", "launcher-calc.svg");
                    row.copy_text = extra.copy_text.clone();
                    row.match_tier = TIER_CALC_CLAIM;
                    row.score = extra.score;
                    row.detail = vec![
                        ("Expression".into(), extra.subtitle),
                        ("Type".into(), kind_label(extra.kind).into()),
                    ];
                    rows.push(row);
                }
            }
            for (expr, result) in store.calc.search(query) {
                if rows.iter().any(|r| r.id == format!("calc:{expr}")) { continue; }
                let kind = crate::rows::extra_row(expr, today)
                    .map(|r| r.kind)
                    .unwrap_or(RowKind::Calculator);
                if !matches_filter(kind) { continue; }
                let mut row = PageRow::new(format!("calc:{expr}"), result.clone(),
                    expr.clone(), "History", "launcher-calc.svg");
                row.copy_text = Some(result.clone());
                row.detail = vec![
                    ("Expression".into(), expr.clone()),
                    ("Type".into(), kind_label(kind).into()),
                ];
                rows.push(row);
            }
            return rows;
        }
        PageId::Snippets => {
            for sn in &store.snippets {
                if filter == "Pinned" && !sn.pinned { continue; }
                let tier = alias_tier(query, Some(&sn.keyword));
                let s = if tier > TIER_FUZZY {
                    score(query, &sn.name, &format!("{} {}", sn.keyword, sn.body)).unwrap_or(0)
                } else {
                    let Some(s) = score(query, &sn.name, &format!("{} {}", sn.keyword, sn.body))
                        else { continue };
                    s
                };
                let mut expands = Vec::new();
                if sn.body.contains("{date}") { expands.push("{date}"); }
                if sn.body.contains("{clipboard}") { expands.push("{clipboard}"); }
                if sn.body.contains("{cursor}") { expands.push("{cursor}"); }
                let mut row = PageRow::new(format!("snippet:{}", sn.id), sn.name.clone(),
                    sn.body.replace('\n', " ").chars().take(64).collect(), "Snippet", "launcher-snippet.svg");
                row.alias = Some(sn.keyword.clone()).filter(|k| !k.is_empty());
                row.match_tier = tier;
                row.copy_text = Some(sn.body.clone());
                row.pinned = sn.pinned;
                row.score = s + alias_boost(query, Some(&sn.keyword));
                row.detail = vec![
                    ("Keyword".into(), if sn.keyword.is_empty() { "None".into() } else { sn.keyword.clone() }),
                    ("Characters".into(), sn.body.chars().count().to_string()),
                    ("Expands".into(), if expands.is_empty() { "Plain text".into() } else { expands.join(", ") }),
                ];
                rows.push(row);
            }
        }
        PageId::Quicklinks => {
            for q in &store.quicklinks {
                if filter == "Pinned" && !q.pinned { continue; }
                let Some(s) = score(query, &q.name, &q.template) else { continue };
                let mut row = PageRow::new(format!("quicklink:{}", q.id), q.name.clone(),
                    q.template.clone(), "Quicklink", &search_icon_for_template(&q.template));
                row.pinned = q.pinned;
                row.copy_text = Some(q.template.clone());
                row.score = s;
                row.detail = vec![
                    ("Type".into(), if q.template.contains("{query}") { "Search template".into() } else { "Direct link".into() }),
                    ("Root search".into(), if q.hidden_root { "Hidden".into() } else { "Shown".into() }),
                ];
                rows.push(row);
            }
        }
        PageId::Windows => {
            for (i, w) in data.windows.iter().enumerate() {
                if filter == "Focused" && !w.activated { continue; }
                if filter == "Minimized" && !w.minimized { continue; }
                let Some(s) = score(query, &w.title, &w.app_id) else { continue };
                let state = if w.activated { "Focused" } else if w.minimized { "Minimized" }
                    else if w.fullscreen { "Fullscreen" } else { "Open" };
                let controllable = w.handle_id.is_some();
                let id = match &w.handle_id {
                    Some(hid) => format!("window:{hid}"),
                    None => format!("window-ro:{i}"),
                };
                let mut row = PageRow::new(id,
                    if w.title.is_empty() { w.app_id.clone() } else { w.title.clone() },
                    format!("{} · {state}", w.app_id), "Window", "launcher-window.svg");
                row.controllable = controllable;
                row.score = s;
                row.detail = vec![
                    ("App".into(), w.app_id.clone()),
                    ("State".into(), state.into()),
                    ("Controls".into(), if controllable { "Focus / Size / Close".into() } else { "Read-only".into() }),
                ];
                rows.push(row);
            }
            if query.trim().is_empty() {
                rows.sort_by(|a, b| a.title.cmp(&b.title).then(a.id.cmp(&b.id)));
                return rows;
            }
        }
        PageId::Calendar => {
            if filter == "Sources" {
                // Source management rows are always present and honest:
                // not-connected never renders as connected.
                let mut sources = data.calendar_sources.clone();
                if sources.is_empty() {
                    sources = vec![
                        ("Private ICS URL".into(), "Not configured".into()),
                        ("Local ICS".into(), "No .ics files found".into()),
                    ];
                }
                for (name, status) in sources {
                    let id = if name.starts_with("Private ICS") { "cal:private" } else { "cal:ics" };
                    let Some(sc) = score(query, &name, &status) else { continue };
                    let mut row = PageRow::new(id.into(), name.clone(), status.clone(),
                        "Source", "launcher-calendar.svg");
                    row.score = sc;
                    row.detail = vec![
                        ("Source".into(), name),
                        ("Status".into(), status),
                        ("Access".into(), "Read-only".into()),
                    ];
                    rows.push(row);
                }
                return rows;
            }
            for e in &data.calendar {
                match filter {
                    "Today" if e.days_from_today != 0 => continue,
                    "Week" if !(0..7).contains(&e.days_from_today) => continue,
                    _ => {}
                }
                let Some(sc) = score(query, &e.title, &format!("{} {}", e.when_label, e.source))
                    else { continue };
                let mut row = PageRow::new(format!("event:{}", e.id), e.title.clone(),
                    e.when_label.clone(), "Event", "launcher-calendar.svg");
                row.copy_text = Some(format!("{} · {}", e.title, e.when_label));
                row.score = sc;
                row.detail = vec![
                    ("When".into(), e.when_label.clone()),
                    ("Source".into(), e.source.clone()),
                    ("Location".into(),
                     if e.location.is_empty() { "None".into() } else { e.location.clone() }),
                ];
                rows.push(row);
            }
            // Agenda order is chronological (shell-sorted); search re-ranks.
            if query.trim().is_empty() { return rows; }
        }
        PageId::InternetSearch => {
            // Google first/default (root fallback + seeded q0 agree).
            // Icons are real provider favicons (see SEARCH_PROVIDERS):
            // fetched from the provider domain into cache, never
            // vendored or redrawn brand artwork.
            for p in SEARCH_PROVIDERS {
                if filter != "All" && filter != p.group { continue; }
                let q = query.trim();
                let title = if q.is_empty() { p.name.to_string() }
                    else { format!("Search {} for \"{q}\"", p.name) };
                let mut row = PageRow::new(format!("web:{}", p.id), title,
                    if q.is_empty() { p.subtitle.to_string() } else { p.host.to_string() },
                    "Internet", &format!("favicon:{}", p.host));
                row.copy_text = Some(expand_quicklink(p.template, q));
                row.detail = vec![
                    ("Engine".into(), p.name.to_string()),
                    ("Group".into(), p.group.to_string()),
                    ("Icon".into(), format!("{} favicon", p.host)),
                    ("Query".into(), if q.is_empty() { "—".into() } else { q.to_string() }),
                    ("Opens".into(), "Default browser".into()),
                ];
                if p.id == "google" {
                    row.detail.insert(2, ("Default".into(), "Yes — root fallback".into()));
                }
                rows.push(row);
            }
            return rows;
        }
        PageId::DefaultApps => {
            for (cat, app, desktop, group) in &data.default_apps {
                if filter != "All" && filter != group { continue; }
                let Some(sc) = score(query, cat, &format!("{app} {desktop}")) else { continue };
                let mut row = PageRow::new(format!("default:{desktop}"), cat.clone(),
                    app.clone(), "Default App", "launcher-settings.svg");
                row.copy_text = Some(desktop.clone()); row.score = sc;
                row.detail = vec![("Category".into(), cat.clone()), ("App".into(), app.clone()), ("Desktop ID".into(), desktop.clone())];
                rows.push(row);
            }
            if query.trim().is_empty() { return rows; }
        }
        PageId::Extensions => {
            for cmd in COMMANDS {
                let enabled = store.is_enabled(cmd.id);
                if filter == "Enabled" && !enabled { continue; }
                if filter == "Disabled" && enabled { continue; }
                if let Some(row) = command_row(cmd, store, query) { rows.push(row); }
            }
        }
        PageId::Tools => {
            for cmd in COMMANDS.iter().filter(|c| c.opens.is_some() || c.id.starts_with("tool:")) {
                if filter == "Pages" && cmd.opens.is_none() { continue; }
                if filter == "Panels" && cmd.opens.is_some() { continue; }
                if !store.is_enabled(cmd.id) { continue; }
                if let Some(row) = command_row(cmd, store, query) { rows.push(row); }
            }
        }
        PageId::Functions => {
            for cmd in COMMANDS.iter().filter(|c| c.id.starts_with("fn:")) {
                if filter != "All" && filter != cmd.group { continue; }
                if !store.is_enabled(cmd.id) { continue; }
                if let Some(row) = command_row(cmd, store, query) { rows.push(row); }
            }
        }
    }
    sort_rows(&mut rows, query);
    rows
}

// -------------------------------------------------------------- actions
/// Mod+K action set for a page + selected row. Truthful only: every
/// id here is handled by shell-ui; destructive page actions confirm,
/// item deletes are undoable in-model where the store allows it.
pub fn page_actions(page: PageId, row: Option<&PageRow>, store: &PageStore)
    -> Vec<crate::modk::Action>
{
    page_actions_with_usage(page, row, store, true)
}

/// `page_actions` with the real usage-recording state so the
/// Pause/Resume label is truthful in root/calculator Mod+K.
pub fn page_actions_with_usage(
    page: PageId,
    row: Option<&PageRow>,
    store: &PageStore,
    usage_enabled: bool,
) -> Vec<crate::modk::Action>
{
    use crate::modk::{Action, Safety};
    let mut out: Vec<Action> = Vec::new();
    let primary = spec(page).primary_action;
    match page {
        PageId::Root => {
            if let Some(r) = row {
                out.push(Action::simple("primary", format!("{primary} {}", r.title), Some("Enter")));
                if r.copy_text.is_some() {
                    out.push(Action::simple("copy", "Copy", Some("Ctrl C")));
                }
                if r.id.starts_with("page:") || r.id.starts_with("tool:") || r.id.starts_with("fn:") {
                    out.push(Action::simple("configure", "Configure Command", None));
                }
            }
            let page_entries = [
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
                ("fn:settings", "Open Settings"),
            ];
            out.extend(crate::modk::usage_actions(usage_enabled));
            let mut first_sep = true;
            for (id, label) in page_entries {
                if !store.is_enabled(id) { continue; }
                let a = Action::simple(id, label, None);
                out.push(if first_sep { first_sep = false; a.sep() } else { a });
            }
        }
        PageId::Clipboard => {
            if let Some(r) = row {
                out.push(Action::simple("primary", "Copy", Some("Enter")));
                out.push(Action::simple(if r.pinned { "unpin" } else { "pin" },
                    if r.pinned { "Unpin" } else { "Pin" }, Some("Ctrl P")));
                if !r.is_clip_image() {
                    out.push(Action::simple("save-snippet", "Save as Snippet", None));
                }
                out.push(Action::simple("delete", "Delete", Some("Ctrl ⌫")).safety(Safety::Undo));
            }
            out.push(Action::simple("clear-history", "Clear History", None).sep().safety(Safety::Confirm));
        }
        PageId::Emoji => {
            if let Some(r) = row {
                out.push(Action::simple("primary", "Copy", Some("Enter")));
                out.push(Action::simple("copy-keep-open", "Copy and Keep Open", Some("Ctrl Enter")));
                out.push(Action::simple(if r.pinned { "unpin" } else { "pin" },
                    if r.pinned { "Unpin" } else { "Pin" }, Some("Ctrl P")));
                out.push(Action::simple("set-alias", "Set Custom Keyword", None));
            }
        }
        PageId::Calculator => {
            if let Some(r) = row {
                if r.copy_text.is_some() {
                    out.push(Action::simple("primary", "Copy Result", Some("Enter")));
                    out.push(Action::simple("copy-expression", "Copy Expression", None));
                }
            }
            out.push(Action::simple("clear-calc", "Clear History", None).sep().safety(Safety::Confirm));
            out.extend(crate::modk::usage_actions(usage_enabled));
        }
        PageId::Snippets => {
            if let Some(r) = row {
                out.push(Action::simple("primary", "Copy Snippet", Some("Enter")));
                out.push(Action::simple("copy", "Copy Expanded", Some("Ctrl C")));
                out.push(Action::simple("edit", "Edit", None));
                out.push(Action::simple("duplicate", "Duplicate", None));
                out.push(Action::simple(if r.pinned { "unpin" } else { "pin" },
                    if r.pinned { "Unpin" } else { "Pin" }, Some("Ctrl P")));
                out.push(Action::simple("delete", "Delete", Some("Ctrl ⌫")).safety(Safety::Undo));
            }
            out.push(Action::simple("create", "Create Snippet", None).sep());
        }
        PageId::Quicklinks => {
            if let Some(r) = row {
                out.push(Action::simple("primary", "Open Link", Some("Enter")));
                out.push(Action::simple("copy-link", "Copy Link", Some("Ctrl C")));
                out.push(Action::simple("edit", "Edit", None));
                out.push(Action::simple("duplicate", "Duplicate", None));
                out.push(Action::simple(if r.pinned { "unpin" } else { "pin" },
                    if r.pinned { "Unpin" } else { "Pin" }, Some("Ctrl P")));
                let qid = r.id.trim_start_matches("quicklink:");
                let hidden = store.quicklink(qid).map(|q| q.hidden_root).unwrap_or(false);
                out.push(Action::simple(if hidden { "show-root" } else { "hide-root" },
                    if hidden { "Show in Root" } else { "Hide from Root" }, None));
                out.push(Action::simple("delete", "Delete", Some("Ctrl ⌫")).safety(Safety::Undo));
            }
            out.push(Action::simple("create", "Create Quicklink", None).sep());
        }
        PageId::Windows => {
            if let Some(r) = row {
                if r.controllable {
                    out.push(Action::simple("primary", "Focus Window", Some("Enter")));
                    out.push(Action::simple("maximize", "Maximize", None));
                    out.push(Action::simple("minimize", "Minimize", None));
                    out.push(Action::simple("fullscreen", "Fullscreen", None));
                    out.push(Action::simple("close-window", "Close Window", Some("Ctrl ⌫"))
                        .safety(Safety::Confirm));
                }
            }
        }
        PageId::Calendar => {
            let row_id = row.map(|r| r.id.as_str());
            let is_private_row = row_id == Some("cal:private");
            let is_local_row = row_id == Some("cal:ics");
            if let Some(r) = row {
                if r.id.starts_with("event:") {
                    out.push(Action::simple("primary", "Copy Event", Some("Enter")));
                } else if r.id == "cal:private" {
                    out.push(Action::simple("primary", "Set Private ICS URL", Some("Enter")));
                    out.push(Action::simple("clear-private-ics", "Clear Private ICS URL", None)
                        .safety(Safety::Confirm));
                } else if r.id == "cal:ics" {
                    out.push(Action::simple("primary", "Open ICS Folder", Some("Enter")));
                }
            }
            out.push(Action::simple("refresh-calendar", "Refresh", None).sep());
            if !is_private_row {
                out.push(Action::simple("set-private-ics", "Set Private ICS URL", None));
                out.push(Action::simple("clear-private-ics", "Clear Private ICS URL", None)
                    .safety(Safety::Confirm));
            }
            if !is_local_row {
                out.push(Action::simple("open-ics-folder", "Open ICS Folder", None));
            }
        }
        PageId::InternetSearch => {
            if row.is_some() {
                out.push(Action::simple("primary", "Search", Some("Enter")));
                out.push(Action::simple("copy-link", "Copy Search URL", Some("Ctrl C")));
            }
        }
        PageId::DefaultApps => {
            if row.is_some() {
                out.push(Action::simple("primary", "Open App", Some("Enter")));
                out.push(Action::simple("fn:settings", "Open Settings", None));
            }
        }
        PageId::Extensions | PageId::Tools | PageId::Functions => {
            if let Some(r) = row {
                if page == PageId::Extensions {
                    out.push(Action::simple("primary", format!("Set Alias for {}", r.title), Some("Enter")));
                } else {
                    out.push(Action::simple("primary",
                        format!("{} {}", primary, r.title), Some("Enter")));
                    out.push(Action::simple("set-alias", "Set Alias", None));
                }
                if page != PageId::Tools && r.id != "page:extensions" {
                    let enabled = store.is_enabled(&r.id);
                    out.push(Action::simple(if enabled { "disable" } else { "enable" },
                        if enabled { "Disable" } else { "Enable" }, None));
                }
                out.push(Action::simple("reset-overlay", "Reset Alias", None));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_page_has_spec_actions_and_empty_state() {
        assert_eq!(PAGES.len(), 13);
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

#[cfg(test)]
mod page_model_tests {
    use super::*;
    fn today() -> crate::rows::Today { crate::rows::Today { year: 2026, month: 12, day: 24 } }

    #[test]
    fn store_roundtrips_and_skips_corrupt_lines() {
        let mut store = PageStore::default();
        store.snippets.push(SnippetEntry::new("s1", "Sig\t%", "sig",
            "Brayan\nUNM {date}", true));
        store.overlay_mut("page:emoji").alias = Some("emo".into());
        store.overlay_mut("fn:lock").enabled = false;
        store.pinned_emoji.push("🍵".into());
        store.calc.record("2 x 2", "4");
        let text = store.serialize() + "bogus\tline\nsnippet\tbroken\n";
        assert_eq!(PageStore::parse(&text), store);
    }

    #[test]
    fn store_migrates_legacy_lines_validates_booleans_and_warns_excess_favorites() {
        let legacy = format!(
            "{STORE_HEADER}\n\
             snippet\tLegacy\tleg\tHello %0AWorld\t1\n\
             quicklink\tDocs\thttps://example.com/?q={{query}}\t0\t1\n\
             snippet\tBadBool\tbb\tbody\tmaybe\n\
             quicklink\tBadBoolQ\thttps://bad\t2\t0\n\
             overlay\tpage:emoji\temo\t\tyes\n\
             favorites-set\tnotbool\n\
             favorite\ta\n\
             favorite\tb\n\
             favorite\tc\n\
             favorite\td\n\
             favorite\te\n\
             favorite\tf\n\
             favorite\tg\n\
             favorite\ta\n"
        );
        let (parsed, warnings) = PageStore::parse_checked(&legacy).expect("valid header");
        assert_eq!(parsed.snippets.len(), 1);
        assert_eq!(parsed.snippets[0].id, "s1");
        assert_eq!(parsed.snippets[0].body, "Hello \nWorld");
        // Legacy quicklink kept (now second): the one-time Google
        // migration inserts q0 at the front of pre-Google stores.
        assert_eq!(parsed.quicklinks.len(), 2);
        assert_eq!(parsed.quicklinks[0].id, "q0");
        assert_eq!(parsed.quicklinks[0].name, "Search Google");
        assert_eq!(parsed.quicklinks[1].id, "q1");
        assert!(parsed.quicklinks[1].hidden_root);
        assert!(parsed.overlays.is_empty(), "invalid bool overlay skipped");
        assert_eq!(parsed.favorites.len(), MAX_FAVORITES);
        // 3 bad bools + favorites-set bad bool + excess 'g' + duplicate 'a' = 6 warnings.
        assert_eq!(warnings.len(), 6, "warnings: {warnings:?}");
    }

    #[test]
    fn every_page_rows_and_actions_are_wired() {
        let mut store = PageStore::default();
        store.snippets.push(SnippetEntry::new("s1", "Meeting", "meet",
            "{date} notes", false));
        store.calc.record("3 x 3", "9");
        let data = PageData {
            clipboard: vec![
                ClipEntry::text("2".into(), "https://example.com".into(), false),
                ClipEntry::text("1".into(), "hello".into(), true),
            ],
            windows: vec![WindowEntry { handle_id: Some("w1".into()),
                app_id: "ghostty".into(), title: "matcha".into(),
                minimized: false, activated: true, fullscreen: false }],
            calendar: vec![CalendarEntry { id: "e1".into(), title: "Dentist".into(),
                when_label: "Today 2:00 PM".into(), source: "Local ICS".into(),
                location: String::new(), days_from_today: 0 }],
            default_apps: vec![("Browser".into(),"Ardia".into(),"ardia.desktop".into(),"Web".into())],
            ..Default::default()
        };
        for spec in PAGES {
            let filter = spec.filters.first().copied().unwrap_or("All");
            let rows = rows_for(spec.id, "", filter, &store, &data, today());
            assert!(!rows.is_empty(), "{} has rows", spec.title);
            let actions = page_actions(spec.id, rows.first(), &store);
            assert!(!actions.is_empty(), "{} has Mod+K actions", spec.title);
            assert_eq!(actions[0].id, "primary", "{} primary first", spec.title);
        }
        // Clipboard pinned first, link filter classifies, Images is real now.
        assert!(spec(PageId::Clipboard).filters.contains(&"Images"));
        let rows = rows_for(PageId::Clipboard, "", "All Types", &store, &data, today());
        assert_eq!(rows[0].id, "clip:1");
        let links = rows_for(PageId::Clipboard, "", "Links", &store, &data, today());
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].id, "clip:2");
        // Calculator claim row above history.
        let rows = rows_for(PageId::Calculator, "2 x 2", "All", &store, &data, today());
        assert_eq!(rows[0].title, "4");
        assert_eq!(rows[0].copy_text.as_deref(), Some("4"));
    }

    #[test]
    fn clip_image_row_never_copies_path_as_text() {
        let store = PageStore::default();
        let data = PageData {
            clipboard: vec![ClipEntry {
                id: "9".into(), text: String::new(), pinned: false,
                image_path: Some("/home/u/.cache/matcha/clipboard/clip-x.jpg".into()),
                image_mime: Some("image/jpeg".into()),
                image_w: 800, image_h: 600, image_bytes: 12345,
            }],
            ..Default::default()
        };
        let rows = rows_for(PageId::Clipboard, "", "Images", &store, &data, today());
        assert_eq!(rows.len(), 1);
        assert!(rows[0].is_clip_image());
        assert_eq!(rows[0].copy_text, None,
                   "path must not leak as copy text");
        let actions = page_actions(PageId::Clipboard, Some(&rows[0]), &store);
        assert_eq!(actions[0].id, "primary", "Copy still offered");
        assert!(!actions.iter().any(|a| a.id == "save-snippet"),
                "image cannot become a text snippet");
    }

    #[test]
    fn duplicate_and_readonly_windows_are_distinct_and_gated() {
        let store = PageStore::default();
        let data = PageData {
            clipboard: Vec::new(),
            windows: vec![
                WindowEntry { handle_id: Some("h-10".into()), app_id: "ghostty".into(),
                    title: "shell".into(), minimized: false, activated: true, fullscreen: false },
                WindowEntry { handle_id: Some("h-20".into()), app_id: "ghostty".into(),
                    title: "shell".into(), minimized: false, activated: false, fullscreen: false },
                WindowEntry { handle_id: None, app_id: "ardia".into(),
                    title: "docs".into(), minimized: false, activated: false, fullscreen: false },
            ],
            ..Default::default()
        };
        let rows = rows_for(PageId::Windows, "", "All", &store, &data, today());
        assert_eq!(rows.len(), 3);
        let wlr: Vec<_> = rows.iter().filter(|r| r.controllable).collect();
        let ro: Vec<_> = rows.iter().filter(|r| !r.controllable).collect();
        assert_eq!(wlr.len(), 2);
        assert_ne!(wlr[0].id, wlr[1].id);
        assert!(wlr[0].id.starts_with("window:h-"));
        assert!(!page_actions(PageId::Windows, Some(wlr[0]), &store).is_empty());
        assert_eq!(ro.len(), 1);
        assert!(page_actions(PageId::Windows, Some(ro[0]), &store).is_empty());
    }

    #[test]
    fn lock_command_removed_and_disabled_commands_gated_everywhere() {
        assert!(command("fn:lock").is_none(), "fn:lock must not be user-facing");
        let mut store = PageStore::default();
        store.overlay_mut("page:calculator").enabled = false;
        store.overlay_mut("fn:settings").enabled = false;
        assert!(!page_actions(PageId::Root, None, &store)
            .iter().any(|a| a.id == "page:calculator" || a.id == "fn:settings"));
        let ctx = crate::modk::ActionContext {
            is_app: true,
            disabled: store.disabled_commands(),
            ..Default::default()
        };
        let app_menu = crate::modk::actions_for(crate::modk::Page::Launcher, &ctx);
        assert!(!app_menu.iter().any(|a| a.id == "page:calculator" || a.id == "settings"));
        assert!(app_menu.iter().any(|a| a.id == "page:extensions"), "recovery path stays");
        // Reset alias preserves enabled=false!
        store.overlay_mut("page:calculator").alias = Some("mycalc".into());
        assert!(store.reset_alias("page:calculator").is_ok());
        assert!(!store.is_enabled("page:calculator"));
        assert!(store.overlay("page:calculator").unwrap().alias.is_none());
        // Extensions itself cannot be disabled as a lockout guard.
        store.overlay_mut("page:extensions").enabled = false;
        assert!(store.is_enabled("page:extensions"));
    }

    #[test]
    fn reset_alias_rejects_restored_conflict_and_preserves_overlay() {
        let mut store = PageStore::default();
        // Move Calculator off "calc" and give Emoji "calc".
        store.overlay_mut("page:calculator").alias = Some("math".into());
        store.overlay_mut("page:emoji").alias = Some("calc".into());
        assert!(store.alias_conflict_if_cleared("page:calculator").is_some());
        assert!(store.reset_alias("page:calculator").is_err());
        assert_eq!(store.overlay("page:calculator").and_then(|o| o.alias.as_deref()),
                   Some("math"), "conflicting reset must preserve existing overlay");
        // Clearing Emoji frees "calc" so Calculator can reset cleanly.
        assert!(store.reset_alias("page:emoji").is_ok());
        assert!(store.reset_alias("page:calculator").is_ok());
        assert_eq!(store.alias_of(command("page:calculator").unwrap()).as_deref(), Some("calc"));
    }

    #[test]
    fn seed_installed_favorites_skips_missing_defaults() {
        let mut store = PageStore::default();
        let installed: Vec<String> = vec!["ghostty", "steam", "ardia"]
            .into_iter().map(String::from).collect();
        let defaults = ["missing1", "missing2", "missing3", "missing4",
                        "missing5", "missing6", "ghostty", "steam"];
        assert!(store.seed_installed_favorites(&defaults, &installed));
        assert_eq!(store.favorites, vec!["ghostty".to_string(), "steam".to_string()]);
        assert!(!store.favorites_full_in(&installed));
        assert_eq!(store.toggle_favorite_in("ardia", &installed), Ok(true));
        // Even if stale unavailable IDs occupy raw Vec slots, installed cap still allows user pins.
        let mut stale = PageStore::default();
        stale.favorites_initialized = true;
        stale.favorites = (0..MAX_FAVORITES).map(|i| format!("gone-{i}")).collect();
        assert!(!stale.favorites_full_in(&installed));
        assert_eq!(stale.toggle_favorite_in("ghostty", &installed), Ok(true));
    }

    #[test]
    fn alias_priority_class_and_conflict_detection() {
        let mut store = PageStore::default();
        // Give a weak-title command an exact alias "go", and check another with prefix "go2".
        store.overlay_mut("fn:dock-toggle").alias = Some("go".into());
        store.overlay_mut("page:quicklinks").alias = Some("go2".into());
        let rows = root_command_rows("go", &store);
        assert_eq!(rows[0].id, "fn:dock-toggle");
        assert_eq!(rows[0].match_tier, TIER_ALIAS_EXACT);
        assert_eq!(rows[1].match_tier, TIER_ALIAS_PREFIX);
        assert!(store.alias_conflict("page:emoji", "go").is_some());
        assert!(store.alias_conflict("page:emoji", "CLIP").is_some());
        assert!(store.alias_conflict("page:clipboard", "clip").is_none());
    }

    #[test]
    fn store_parse_checked_validates_header_and_preserves_whitespace() {
        assert!(PageStore::parse_checked("garbage without header\n").is_err());
        let mut store = PageStore::default();
        store.snippets.push(SnippetEntry::new(
            "s1",
            "Indented",
            "ind",
            "  leading\n\tindented  ",
            false,
        ));
        assert!(store.seed_favorites_if_uninitialized(&["a.desktop", "b.desktop"]));
        assert!(!store.seed_favorites_if_uninitialized(&["c.desktop"]));
        assert_eq!(store.toggle_favorite("a.desktop"), Ok(false));
        let raw = store.serialize() + "unknown-v2\tfield\n";
        let (parsed, warnings) = PageStore::parse_checked(&raw).expect("valid header");
        assert_eq!(warnings.len(), 1);
        assert_eq!(parsed.snippets[0].body, "  leading\n\tindented  ");
        assert_eq!(parsed.favorites, vec!["b.desktop".to_string()]);
        assert!(parsed.favorites_initialized);
        // Removing last favorite persists empty initialized list.
        let mut empty_favs = parsed;
        assert_eq!(empty_favs.toggle_favorite("b.desktop"), Ok(false));
        let (reparsed, _) = PageStore::parse_checked(&empty_favs.serialize()).expect("valid");
        assert!(reparsed.favorites.is_empty());
        assert!(reparsed.favorites_initialized);
        // Cap enforced loudly.
        for i in 0..MAX_FAVORITES {
            assert_eq!(empty_favs.toggle_favorite(&format!("app-{i}.desktop")), Ok(true));
        }
        assert!(empty_favs.favorites_full());
        assert!(empty_favs.toggle_favorite("overflow.desktop").is_err());
    }

    #[test]
    fn truthful_action_labels_have_no_fake_paste_or_hotkey() {
        let store = PageStore::default();
        for p in PAGES {
            let row = PageRow::new("page:emoji".into(), "Test".into(), "".into(), "Command", "launcher.svg");
            for a in page_actions(p.id, Some(&row), &store) {
                assert!(!a.label.contains("Paste"), "fake paste in {:?}: {}", p.id, a.label);
                assert_ne!(a.id, "set-hotkey", "dead hotkey in {:?}", p.id);
                assert!(!a.label.contains("Launcher Settings"), "inaccurate label in {:?}", p.id);
            }
        }
        let app_ctx = crate::modk::ActionContext { is_app: true, ..Default::default() };
        for a in crate::modk::actions_for(crate::modk::Page::Launcher, &app_ctx) {
            assert_ne!(a.id, "reveal", "unimplemented reveal");
            assert_ne!(a.id, "density", "unimplemented density");
            assert!(!a.label.contains("Paste"), "fake paste: {}", a.label);
        }
        assert!(EMOJI.len() >= 40, "expanded emoji catalog");
    }

    #[test]
    fn root_alias_exact_and_disabled_hidden() {
        let mut store = PageStore::default();
        let rows = root_command_rows("clip", &store);
        assert_eq!(rows[0].id, "page:clipboard", "alias exact wins root");
        store.overlay_mut("page:clipboard").enabled = false;
        assert!(root_command_rows("clip", &store).iter().all(|r| r.id != "page:clipboard"));
        // Disabled still visible (and re-enableable) in Extensions.
        let rows = rows_for(PageId::Extensions, "clipboard", "Disabled", &store,
                            &PageData::default(), today());
        assert!(rows.iter().any(|r| r.id == "page:clipboard"));
        let actions = page_actions(PageId::Extensions, rows.first(), &store);
        assert!(actions.iter().any(|a| a.id == "enable"));
    }

    #[test]
    fn expansion_is_data_only() {
        assert_eq!(expand_snippet("Hi {date} {clipboard}{cursor}!", "Dec 24", "x"),
                   "Hi Dec 24 x!");
        assert_eq!(expand_quicklink("https://e.example/?q={query}", "a b&c"),
                   "https://e.example/?q=a%20b%26c");
    }

    #[test]
    fn custom_and_builtin_aliases_find_commands_and_emoji() {
        let mut store = PageStore::default();
        assert_eq!(root_command_rows("nextwall", &store)[0].id, "fn:wallpaper-next");
        assert_eq!(root_command_rows("clearnotif", &store)[0].id, "fn:clear-notifications");
        store.overlay_mut("page:windows").alias = Some("zzwin".into());
        assert_eq!(root_command_rows("zzwin", &store)[0].id, "page:windows");
        store.overlay_mut("emoji:🍵").alias = Some("brew".into());
        let emoji = rows_for(PageId::Emoji, "brew", "All", &store, &PageData::default(), today());
        assert_eq!(emoji[0].id, "emoji:🍵");
    }

    #[test]
    fn calculator_filters_by_kind() {
        let mut store = PageStore::default();
        store.calc.record("2 x 2", "4");
        store.calc.record("5 km in miles", "3.11 miles");
        store.calc.record("days until christmas", "1 day until Christmas");
        let math = rows_for(PageId::Calculator, "", "Math", &store, &PageData::default(), today());
        assert_eq!(math.len(), 1);
        assert_eq!(math[0].subtitle, "2 x 2");
        let units = rows_for(PageId::Calculator, "", "Units", &store, &PageData::default(), today());
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].subtitle, "5 km in miles");
        let dates = rows_for(PageId::Calculator, "", "Dates", &store, &PageData::default(), today());
        assert_eq!(dates.len(), 1);
        assert_eq!(dates[0].subtitle, "days until christmas");
        // Translation hits and misses must NEVER appear inside Calculator.
        let tr_hit = rows_for(PageId::Calculator, "thank you in spanish", "All", &store, &PageData::default(), today());
        assert!(tr_hit.is_empty(), "translate hit leaked into Calculator: {tr_hit:?}");
        let tr_miss = rows_for(PageId::Calculator, "quantum entanglement in spanish", "All", &store, &PageData::default(), today());
        assert!(tr_miss.is_empty(), "translate miss leaked into Calculator: {tr_miss:?}");
    }

    #[test]
    fn snippet_and_quicklink_ids_stay_stable_across_insert_and_reorder() {
        let mut store = PageStore::default();
        store.snippets.push(SnippetEntry::new("s1", "Zebra", "zeb", "last", false));
        store.snippets.insert(0, SnippetEntry::new("s2", "Alpha", "alp", "first", false));
        let rows = rows_for(PageId::Snippets, "", "All", &store, &PageData::default(), today());
        assert_eq!(rows[0].id, "snippet:s2");
        assert_eq!(rows[1].id, "snippet:s1");
        assert_eq!(store.next_snippet_id(), "s3");
    }

    #[test]
    fn shortcut_parity_and_notification_actions() {
        use crate::modk::{actions_for, shortcut_action_id, ActionContext, Page, ShortcutChord};
        let store = PageStore::default();
        let wlr = PageRow {
            controllable: true,
            ..PageRow::new("window:42".into(), "Term".into(), "term".into(), "Window", "launcher-window.svg")
        };
        let win_actions = page_actions(PageId::Windows, Some(&wlr), &store);
        assert_eq!(shortcut_action_id(&win_actions, ShortcutChord::CtrlBackspace), Some("close-window"));
        let snip = PageRow {
            copy_text: Some("hi {date}".into()),
            ..PageRow::new("snippet:s1".into(), "Hi".into(), "hi".into(), "Snippet", "launcher-snippet.svg")
        };
        let snip_actions = page_actions(PageId::Snippets, Some(&snip), &store);
        assert_eq!(shortcut_action_id(&snip_actions, ShortcutChord::CtrlC), Some("copy"));
        assert_eq!(shortcut_action_id(&snip_actions, ShortcutChord::CtrlP), Some("pin"));
        let notif_actions = actions_for(Page::Notifications, &ActionContext {
            has_copy_text: true, ..Default::default()
        });
        assert!(notif_actions.iter().any(|a| a.id == "copy-notification"));
        assert!(notif_actions.iter().any(|a| a.id == "dismiss-notification"));
        assert!(notif_actions.iter().any(|a| a.id == "clear-notifications" && a.safety == crate::modk::Safety::Confirm));
        assert!(!notif_actions.iter().any(|a| a.id == "pin" || a.id == "unpin" || a.id == "copy"));
        assert_eq!(shortcut_action_id(&notif_actions, ShortcutChord::CtrlC), Some("copy-notification"));
        assert_eq!(shortcut_action_id(&notif_actions, ShortcutChord::Delete), Some("dismiss-notification"));
        assert_eq!(shortcut_action_id(&notif_actions, ShortcutChord::CtrlP), None);
    }

    #[test]
    fn all_subpages_reachable_from_root_suggestions_and_modk() {
        let store = PageStore::default();
        let sugg_ids: Vec<String> = root_command_rows("", &store).into_iter().map(|r| r.id).collect();
        let root_modk_ids: Vec<&str> = page_actions(PageId::Root, None, &store).into_iter().map(|a| a.id).collect();
        let app_modk_ids: Vec<&str> = crate::modk::actions_for(
            crate::modk::Page::Launcher,
            &crate::modk::ActionContext { is_app: true, ..Default::default() },
        ).into_iter().map(|a| a.id).collect();
        for sp in PAGES.iter().skip(1) {
            let id = format!("page:{}", sp.id.slug());
            assert!(sugg_ids.contains(&id), "missing from root suggestions: {id}");
            assert!(root_modk_ids.contains(&id.as_str()), "missing from root page_actions: {id}");
            assert!(app_modk_ids.contains(&id.as_str()), "missing from launcher actions_for: {id}");
        }
    }
    #[test]
    fn calendar_page_agenda_sources_and_alias() {
        let store = PageStore::default();
        let today = crate::rows::Today { year: 2026, month: 12, day: 24 };
        let mut data = PageData::default();
        // No source: Agenda empty, Sources honest not-configured.
        assert!(rows_for(PageId::Calendar, "", "Agenda", &store, &data, today).is_empty());
        let src = rows_for(PageId::Calendar, "", "Sources", &store, &data, today);
        assert_eq!(src.len(), 2);
        assert_eq!(src[0].id, "cal:private");
        assert!(src[0].subtitle.contains("Not configured"));
        // Actions on cal:private and cal:ics must never duplicate Set/Clear/Open,
        // and Clear Private ICS URL must require confirmation.
        let priv_acts = page_actions_with_usage(PageId::Calendar, Some(&src[0]), &store, true);
        let priv_labels: Vec<&str> = priv_acts.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(priv_labels.iter().filter(|l| **l == "Set Private ICS URL").count(), 1, "{priv_labels:?}");
        assert_eq!(priv_labels.iter().filter(|l| **l == "Clear Private ICS URL").count(), 1, "{priv_labels:?}");
        let clear_act = priv_acts.iter().find(|a| a.id == "clear-private-ics").unwrap();
        assert_eq!(clear_act.safety, crate::modk::Safety::Confirm);
        let ics_acts = page_actions_with_usage(PageId::Calendar, Some(&src[1]), &store, true);
        let ics_labels: Vec<&str> = ics_acts.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(ics_labels.iter().filter(|l| **l == "Open ICS Folder").count(), 1, "{ics_labels:?}");
        data.calendar = vec![
            CalendarEntry { id: "a".into(), title: "Dentist".into(),
                when_label: "Today 2:00 PM".into(), source: "Local ICS".into(),
                location: String::new(), days_from_today: 0 },
            CalendarEntry { id: "b".into(), title: "Flight".into(),
                when_label: "Sun Dec 27".into(), source: "Private ICS".into(),
                location: "ABQ".into(), days_from_today: 3 },
        ];
        assert_eq!(rows_for(PageId::Calendar, "", "Agenda", &store, &data, today).len(), 2);
        assert_eq!(rows_for(PageId::Calendar, "", "Today", &store, &data, today).len(), 1);
        assert_eq!(rows_for(PageId::Calendar, "flight", "Agenda", &store, &data, today)[0].id, "event:b");
        // Root alias cal -> Calendar command first.
        assert_eq!(root_command_rows("cal", &store)[0].id, "page:calendar");
        assert_eq!(PageId::from_slug("calendar"), Some(PageId::Calendar));
    }

    #[test]
    fn internet_search_google_default_with_real_favicons() {
        let store = PageStore::default();
        let today = crate::rows::Today { year: 2026, month: 12, day: 24 };
        let rows = rows_for(PageId::InternetSearch, "matcha", "All", &store, &PageData::default(), today);
        assert_eq!(rows.len(), 5);
        // Google first/default, every provider its own tile.
        assert_eq!(rows[0].id, "web:google");
        assert_eq!(rows[0].icon, "favicon:www.google.com");
        assert!(rows[0].detail.iter().any(|(k, _)| k == "Default"));
        let icons: Vec<&str> = rows.iter().map(|r| r.icon.as_str()).collect();
        assert_eq!(icons, ["favicon:www.google.com", "favicon:duckduckgo.com",
                           "favicon:www.youtube.com", "favicon:github.com", "favicon:en.wikipedia.org"]);
        // Seeded quicklink q0 is Google; template hosts map to tiles.
        assert_eq!(store.quicklinks[0].name, "Search Google");
        assert_eq!(search_icon_for_template("https://github.com/search?q={query}"), "favicon:github.com");
        assert_eq!(search_icon_for_template("https://example.com/?q={query}"), "favicon:example.com");
        assert_eq!(search_icon_for_template("https://127.0.0.1/?q={query}"), "launcher-quicklink.svg");
        assert!(favicon_url_for_template("https://localhost:8080/?q={query}").is_none());
        // Subdomains claim their provider tile (dot boundary only).
        for (tpl, icon) in [
            ("https://scholar.google.com/scholar?q={query}", "favicon:www.google.com"),
            ("https://html.duckduckgo.com/html/?q={query}", "favicon:duckduckgo.com"),
            ("https://music.youtube.com/search?q={query}", "favicon:www.youtube.com"),
            ("https://gist.github.com/search?q={query}", "favicon:github.com"),
            ("https://de.wikipedia.org/w/index.php?search={query}", "favicon:en.wikipedia.org"),
            ("https://WWW.GOOGLE.COM.:443/search?q={query}", "favicon:www.google.com"),
            ("https://evilgoogle.com/?q={query}", "favicon:evilgoogle.com"), // own favicon, never Google's
            ("https://google.com.evil.example/?q={query}", "favicon:google.com.evil.example"),
            ("https://user@github.com@evil.example/?q={query}", "favicon:evil.example"),
        ] {
            assert_eq!(search_icon_for_template(tpl), icon, "{tpl}");
        }
        // Existing store without the marker migrates once; deleting
        // q0 afterwards sticks (marker persisted).
        let old = format!("{STORE_HEADER}\nquicklink\tq1\tSearch GitHub\thttps://github.com/search?q={{query}}\t0\t0\n");
        let (mut migrated, _) = PageStore::parse_checked(&old).unwrap();
        assert_eq!(migrated.quicklinks[0].id, "q0");
        assert!(migrated.google_quicklink_seeded);
        migrated.quicklinks.retain(|q| q.id != "q0");
        let (reparsed, _) = PageStore::parse_checked(&migrated.serialize()).unwrap();
        assert!(reparsed.quicklinks.iter().all(|q| q.id != "q0"),
                "deleted Google quicklink must not re-seed");
        // A user's own Google quicklink counts; no duplicate q0.
        let own = format!("{STORE_HEADER}\nquicklink\tq7\tMy Google\thttps://scholar.google.com/scholar?q={{query}}\t0\t0\n");
        let (own_parsed, _) = PageStore::parse_checked(&own).unwrap();
        assert_eq!(own_parsed.quicklinks.len(), 1);
        let qrows = rows_for(PageId::Quicklinks, "", "All", &store, &PageData::default(), today);
        let g = qrows.iter().find(|r| r.id == "quicklink:q0").unwrap();
        assert_eq!(g.icon, "favicon:www.google.com");
    }
}
