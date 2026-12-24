//! `.desktop` parsing + apps/commands/files/clipboard providers.
//!
//! Apps come from the real XDG dirs. Earlier dirs win on duplicate id
//! (user override beats system), matching desktop-entry spec behaviour
//! closely enough for a launcher: `NoDisplay`/`Hidden` skipped, only
//! `Type=Application`, localized keys ignored except plain `Name`,
//! Exec field codes stripped for display/launch argv purposes.

use crate::{fuzzy_score, item_score, Hit, IconRef, Item, Provider, ProviderId, QueryCtx};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct DesktopApp {
    /// File stem, e.g. `vim`, `org.gnome.Settings`. Item id is `app:<id>`.
    pub id: String,
    pub name: String,
    pub generic_name: String,
    pub comment: String,
    pub exec: String,
    pub icon: IconRef,
    pub keywords: Vec<String>,
    pub categories: Vec<String>,
    pub path: PathBuf,
    pub terminal: bool,
}

/// Parse one `.desktop` file's text. Returns `None` for entries a
/// launcher must not show. Pure function: fully unit-testable without
/// touching the filesystem.
pub fn parse_desktop(id: &str, text: &str, path: PathBuf) -> Option<DesktopApp> {
    let mut in_entry = false;
    let mut fields: HashMap<&str, &str> = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry || line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            // Skip localized variants (Name[es]=...); plain key wins.
            if !k.contains('[') {
                fields.entry(k.trim()).or_insert(v.trim());
            }
        }
    }
    if fields.get("Type").copied().unwrap_or("Application") != "Application" {
        return None;
    }
    if let Some(only) = fields.get("OnlyShowIn") {
        if !only.split(';').any(|d| d.trim() == "Matcha") {
            return None;
        }
    }
    if let Some(not) = fields.get("NotShowIn") {
        if not.split(';').any(|d| d.trim() == "Matcha") {
            return None;
        }
    }
    if fields.get("NoDisplay").copied() == Some("true")
        || fields.get("Hidden").copied() == Some("true")
    {
        return None;
    }
    let name = fields.get("Name").filter(|n| !n.is_empty())?.to_string();
    let exec_raw = fields.get("Exec").copied().unwrap_or("");
    let exec = strip_field_codes(exec_raw);
    if exec.is_empty() {
        return None;
    }
    let icon = match fields.get("Icon") {
        Some(p) if p.starts_with('/') => IconRef::Path(p.to_string()),
        Some(name) if !name.is_empty() => IconRef::Theme(name.to_string()),
        _ => IconRef::Generic,
    };
    let split = |key: &str| -> Vec<String> {
        fields
            .get(key)
            .map(|v| {
                v.split(';')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };
    Some(DesktopApp {
        id: id.to_string(),
        name,
        generic_name: fields.get("GenericName").copied().unwrap_or("").into(),
        comment: fields.get("Comment").copied().unwrap_or("").into(),
        exec,
        icon,
        keywords: split("Keywords"),
        categories: split("Categories"),
        path,
        terminal: fields.get("Terminal").copied() == Some("true"),
    })
}

/// Remove `%f %F %u %U %i %c %k` etc. `%%` becomes a literal `%`.
/// (Launch argv splitting with quoting is the daemon's job; the
/// launcher only needs a clean command string + identity.)
pub fn strip_field_codes(exec: &str) -> String {
    let mut out = String::with_capacity(exec.len());
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            match chars.next() {
                Some('%') => out.push('%'),
                Some(_) => {}
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Standard XDG application dirs, highest precedence first.
pub fn default_app_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(xdg_home) = std::env::var("XDG_DATA_HOME") {
        if !xdg_home.is_empty() {
            dirs.push(PathBuf::from(format!("{xdg_home}/applications")));
        }
    } else if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(format!("{home}/.local/share/applications")));
    }
    let xdg_dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    let mut pushed = false;
    for d in xdg_dirs.split(':').filter(|s| !s.is_empty()) {
        dirs.push(PathBuf::from(format!("{d}/applications")));
        pushed = true;
    }
    if !pushed {
        dirs.push(PathBuf::from("/usr/local/share/applications"));
        dirs.push(PathBuf::from("/usr/share/applications"));
    }
    dirs
}

/// Scan dirs (earlier wins on duplicate id). Unreadable dirs/files are
/// skipped, never fatal: a broken `.desktop` must not break the launcher.
pub fn scan_apps(dirs: &[PathBuf]) -> Vec<DesktopApp> {
    let mut by_id: HashMap<String, DesktopApp> = HashMap::new();
    // Every seen id is reserved, even if the entry is Hidden/NoDisplay:
    // a user override that hides an app must mask the system entry.
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut order: Vec<String> = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().map(|e| e == "desktop").unwrap_or(false))
            .collect();
        paths.sort();
        for path in paths {
            let Some(stem) = path.file_stem().map(|s| s.to_string_lossy().into_owned())
            else {
                continue;
            };
            if !seen.insert(stem.clone()) {
                continue; // higher-precedence dir already claimed this id
            }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            if let Some(app) = parse_desktop(&stem, &text, path) {
                order.push(stem.clone());
                by_id.insert(stem, app);
            }
        }
    }
    order.sort();
    order.into_iter().filter_map(|id| by_id.remove(&id)).collect()
}

impl DesktopApp {
    pub fn to_item(&self) -> Item {
        let mut keywords = self.keywords.clone();
        if !self.generic_name.is_empty() {
            keywords.push(self.generic_name.clone());
        }
        keywords.extend(self.categories.iter().cloned());
        Item {
            id: format!("app:{}", self.id),
            title: self.name.clone(),
            subtitle: if self.comment.is_empty() {
                self.generic_name.clone()
            } else {
                self.comment.clone()
            },
            provider: ProviderId::Apps,
            icon: self.icon.clone(),
            keywords,
            primary_action: "Open",
            pinned: false,
        }
    }
}

pub struct AppsProvider {
    pub apps: Vec<DesktopApp>,
}

impl Provider for AppsProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Apps
    }
    fn query(&self, ctx: &QueryCtx) -> Vec<Hit> {
        let q = ctx.trimmed();
        if q.is_empty() {
            return Vec::new(); // empty state is favorites + suggestions
        }
        self.apps
            .iter()
            .filter_map(|app| {
                let item = app.to_item();
                item_score(q, &item).map(|score| Hit::new(item, score))
            })
            .collect()
    }
}

// ------------------------------------------------------------- commands

#[derive(Clone, Debug)]
pub struct Command {
    pub id: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub keywords: &'static [&'static str],
    /// Matcha-owned icon name, or `None` for generic. Commands are
    /// Matcha surfaces, so custom icons are allowed here.
    pub matcha_icon: Option<&'static str>,
    /// Page this command opens, if any (e.g. clipboard).
    pub opens_page: Option<crate::state::Page>,
}

/// Built-in command registry. Registration is compile-time for v1;
/// plugins register through the same struct later (local only).
pub fn builtin_commands() -> Vec<Command> {
    use crate::state::Page;
    vec![
        Command { id: "clipboard", title: "Clipboard History", subtitle: "", keywords: &["paste", "copy", "history"], matcha_icon: Some("clipboard"), opens_page: Some(Page::Clipboard) },
        Command { id: "settings", title: "Settings", subtitle: "", keywords: &["preferences", "system"], matcha_icon: Some("settings"), opens_page: None },
        Command { id: "density", title: "Toggle Launcher Density", subtitle: "Airy / Dense", keywords: &["airy", "dense", "compact", "comfortable"], matcha_icon: Some("launcher"), opens_page: None },
        Command { id: "translate", title: "Translate", subtitle: "Spanish / English, offline", keywords: &["spanish", "english", "traducir"], matcha_icon: Some("translate"), opens_page: Some(Page::Translate) },
        Command { id: "lock", title: "Lock Screen", subtitle: "", keywords: &["lock", "suspend screen"], matcha_icon: None, opens_page: None },
        Command { id: "sleep", title: "Sleep", subtitle: "", keywords: &["suspend"], matcha_icon: None, opens_page: None },
        Command { id: "restart", title: "Restart", subtitle: "", keywords: &["reboot"], matcha_icon: None, opens_page: None },
        Command { id: "shutdown", title: "Shut Down", subtitle: "", keywords: &["power off"], matcha_icon: None, opens_page: None },
    ]
}

pub struct CommandsProvider {
    pub commands: Vec<Command>,
}

impl CommandsProvider {
    pub fn builtin() -> Self {
        CommandsProvider { commands: builtin_commands() }
    }
}

impl Provider for CommandsProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Commands
    }
    fn query(&self, ctx: &QueryCtx) -> Vec<Hit> {
        let q = ctx.trimmed();
        if q.is_empty() {
            return Vec::new();
        }
        self.commands
            .iter()
            .filter_map(|c| {
                let item = Item {
                    id: format!("cmd:{}", c.id),
                    title: c.title.into(),
                    subtitle: c.subtitle.into(),
                    provider: ProviderId::Commands,
                    icon: c
                        .matcha_icon
                        .map(|n| IconRef::Matcha(n.into()))
                        .unwrap_or(IconRef::Generic),
                    keywords: c.keywords.iter().map(|s| s.to_string()).collect(),
                    primary_action: "Run",
                    pinned: false,
                };
                item_score(q, &item).map(|score| Hit::new(item, score))
            })
            .collect()
    }
}

// ---------------------------------------------------------------- files

/// Files provider stub: searches an in-memory path index by basename.
/// The real one is fed by the daemon's indexer (async batches); the
/// ranking/identity contract here is what the indexer must satisfy.
/// Root hits are capped so files never flood app results.
pub struct FilesProvider {
    pub paths: Vec<PathBuf>,
    pub root_cap: usize,
}

impl FilesProvider {
    pub fn new(paths: Vec<PathBuf>) -> Self {
        FilesProvider { paths, root_cap: 5 }
    }
}

impl Provider for FilesProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Files
    }
    fn is_async(&self) -> bool {
        true
    }
    fn query(&self, ctx: &QueryCtx) -> Vec<Hit> {
        let q = ctx.trimmed();
        if q.len() < 2 {
            return Vec::new(); // 1-char file search is noise
        }
        let mut hits: Vec<Hit> = self
            .paths
            .iter()
            .filter_map(|p| {
                let name = p.file_name()?.to_string_lossy().into_owned();
                let score = fuzzy_score(q, &name)?;
                Some(Hit::new(
                    Item {
                        id: format!("file:{}", p.display()),
                        title: name,
                        subtitle: p.parent().map(|d| d.display().to_string()).unwrap_or_default(),
                        provider: ProviderId::Files,
                        icon: IconRef::Generic,
                        keywords: vec![],
                        primary_action: "Open",
                        pinned: false,
                    },
                    score,
                ))
            })
            .collect();
        hits.sort_by(|a, b| b.score.cmp(&a.score));
        hits.truncate(self.root_cap);
        hits
    }
}

// ------------------------------------------------------------ clipboard

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipKind {
    Text,
    Link,
    Email,
    Color,
    Code,
    File,
    Image,
}

#[derive(Clone, Debug)]
pub struct ClipEntry {
    pub id: String,
    pub text: String,
    pub kind: ClipKind,
    pub pinned: bool,
    pub copied_day: i64,
}

/// Clipboard provider: root search surfaces a few matches; the full
/// history lives on its page (see `state::Page::Clipboard`), pinned
/// first. Storage/history rules belong to the clipboard module
/// (`~/workspace/swarm-clipboard`); this is the launcher-side contract.
pub struct ClipboardProvider {
    pub entries: Vec<ClipEntry>,
    pub root_cap: usize,
}

impl ClipboardProvider {
    pub fn new(entries: Vec<ClipEntry>) -> Self {
        ClipboardProvider { entries, root_cap: 3 }
    }
    fn to_item(e: &ClipEntry) -> Item {
        let first = e.text.lines().next().unwrap_or("").trim();
        let title: String = first.chars().take(72).collect();
        Item {
            id: format!("clip:{}", e.id),
            title,
            subtitle: if e.pinned { "Pinned".into() } else { String::new() },
            provider: ProviderId::Clipboard,
            icon: IconRef::Matcha("clipboard".into()),
            keywords: vec![],
            primary_action: "Paste",
            pinned: e.pinned,
        }
    }
    /// Page listing: pinned first, then most recent. Filtered by query.
    pub fn page_hits(&self, query: &str) -> Vec<Hit> {
        let mut entries: Vec<&ClipEntry> = self.entries.iter().collect();
        entries.sort_by(|a, b| {
            b.pinned.cmp(&a.pinned).then(b.copied_day.cmp(&a.copied_day))
        });
        let n = entries.len();
        entries
            .into_iter()
            .enumerate()
            .filter_map(|(idx, e)| {
                let score = if query.trim().is_empty() {
                    Some(0)
                } else {
                    fuzzy_score(query, &e.text)
                }?;
                // Small order bonus so rank() preserves pinned-first /
                // recency order instead of flattening it to title sort.
                let order_bonus = (n - idx).min(50) as i32;
                Some(Hit::new(Self::to_item(e), score + order_bonus))
            })
            .collect()
    }
}

impl Provider for ClipboardProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Clipboard
    }
    fn is_async(&self) -> bool {
        true
    }
    fn query(&self, ctx: &QueryCtx) -> Vec<Hit> {
        let q = ctx.trimmed();
        if q.len() < 3 {
            return Vec::new(); // clipboard text matches too eagerly
        }
        let mut hits = self.page_hits(q);
        // Best match first before capping: a weak pinned match must
        // not hide an exact unpinned one from root search.
        hits.sort_by(|a, b| b.base_score.cmp(&a.base_score));
        hits.truncate(self.root_cap);
        hits
    }
}

/// Helper for tests/demo: does `path` look like an app dir with entries?
pub fn dir_has_desktop_files(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|mut it| {
            it.any(|e| {
                e.map(|e| e.path().extension().map(|x| x == "desktop").unwrap_or(false))
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false)
}
