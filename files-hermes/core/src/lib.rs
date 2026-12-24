//! Matcha Files semantics, Rust port of `model/matcha_files_model.py`.
//! Pure logic, std only, no GTK. Hermes integrator wires these decisions
//! to GtkDropTargetAsync / gdk_drop_status and the glass handshake.
//! Decisions (Brayan 2026-12-23): Details default, Gallery, Columns
//! optional; pin = Favorites shortcut, center-drop on sidebar folder =
//! move into it; glass only with confirmed blur; tags 3 chips + "+N";
//! Quick Look spacebar, one Open + two quiet; Mod+K page actions.

use std::collections::{BTreeMap, HashSet};

// ---------------------------------------------------------------- glass
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GlassMode { Glass, Solid }
impl GlassMode {
    pub fn css_class(self) -> &'static str {
        match self { Self::Glass => "matcha-glass", Self::Solid => "matcha-solid" }
    }
}
pub const SIDEBAR_ALPHA: f32 = 0.62;
pub const HEADER_ALPHA: f32 = 0.88;
pub const LIST_ALPHA: f32 = 1.0; // file list always opaque

#[derive(Clone, Copy, Debug, Default)]
pub struct GlassInputs {
    pub blur_confirmed: bool,
    pub opacity_toggle_solid: bool,
    pub game_mode: bool,
    pub reduce_transparency: bool,
    pub increase_contrast: bool,
}
/// Glass ONLY when Umbriel acked blur regions and nothing forces solid.
/// Default before handshake is Solid: alpha without blur never ships.
pub fn resolve_glass(i: GlassInputs) -> GlassMode {
    if !i.blur_confirmed || i.opacity_toggle_solid || i.game_mode
        || i.reduce_transparency || i.increase_contrast {
        GlassMode::Solid
    } else { GlassMode::Glass }
}
/// (x,y,w,h) ext-background-effect-v1 regions: header + sidebar only.
pub fn blur_regions(win_w: i32, win_h: i32, sidebar_w: i32, header_h: i32,
                    sidebar_visible: bool) -> Vec<(i32, i32, i32, i32)> {
    let mut r = vec![(0, 0, win_w, header_h)];
    if sidebar_visible && sidebar_w > 0 {
        r.push((0, header_h, sidebar_w, (win_h - header_h).max(0)));
    }
    r
}

// ---------------------------------------------------------------- views
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ViewMode {
    #[default] Details, // Hermes Explorer; default
    Gallery,            // Hermes Grid
    Columns,            // Hermes Columns/List; optional, kept first-class
}
impl ViewMode {
    pub fn label(self) -> &'static str {
        match self { Self::Details => "Details", Self::Gallery => "Gallery", Self::Columns => "Columns" }
    }
    pub fn persisted(self) -> &'static str {
        match self { Self::Details => "explorer", Self::Gallery => "grid", Self::Columns => "columns" }
    }
    /// Segmented order Details, Gallery, Columns.
    pub const ORDER: [ViewMode; 3] = [Self::Details, Self::Gallery, Self::Columns];
}
/// Persisted Hermes values keep working; unknown/missing => Details.
/// Existing Columns users keep Columns, fresh installs get Details.
pub fn parse_view_mode(raw: Option<&str>) -> ViewMode {
    match raw.unwrap_or("").trim().to_ascii_lowercase().as_str() {
        "grid" | "gallery" => ViewMode::Gallery,
        "columns" | "list" => ViewMode::Columns,
        _ => ViewMode::Details,
    }
}
#[derive(Clone, Debug, Default)]
pub struct ViewState {
    pub global: ViewMode,
    pub per_folder: BTreeMap<String, ViewMode>,
    pub selection: Vec<String>,
    pub tag_filter: Vec<String>,
    pub sort_key: String,
}
impl ViewState {
    pub fn mode_for(&self, folder: &str) -> ViewMode {
        self.per_folder.get(folder).copied().unwrap_or(self.global)
    }
    /// View switch preserves selection/filter/sort: re-render, not nav.
    pub fn set_mode(&mut self, folder: &str, mode: ViewMode, remember_folder: bool) {
        if remember_folder { self.per_folder.insert(folder.into(), mode); }
        else { self.global = mode; }
    }
}

// ---------------------------------------------------------------- tags
pub fn normalize_tag(raw: &str) -> Option<String> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    if name.is_empty() || name.chars().count() > 32
        || name.chars().any(|c| "/\\:".contains(c) || (c as u32) < 0x20) {
        None
    } else { Some(name) }
}
/// (shown, overflow). Matched filter tags first, max 3 chips + "+N".
pub fn visible_chips(tags: &[String], active: &[String]) -> (Vec<String>, usize) {
    let mut ordered: Vec<String> = active.iter().filter(|t| tags.contains(t)).cloned().collect();
    let rest: Vec<String> = tags.iter().filter(|t| !ordered.contains(t)).cloned().collect();
    ordered.extend(rest);
    let overflow = ordered.len().saturating_sub(3);
    ordered.truncate(3);
    (ordered, overflow)
}
/// Tags optional (Brayan 2026-12-24): toggle hides sidebar Tags
/// section + row chips + tag drop targets. Default OFF (Brayan
/// 2026-12-24); persisted `show_tags = true|false`, explicit
/// true opts in, missing/garbage stays off.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FilesSettings { pub show_tags: bool }
impl Default for FilesSettings { fn default() -> Self { Self { show_tags: false } } }
impl FilesSettings {
    pub fn serialize(&self) -> String { format!("show_tags = {}\n", self.show_tags) }
    pub fn parse(raw: &str) -> Self {
        for line in raw.lines() {
            if let Some((k, v)) = line.split_once('=') {
                if k.trim() == "show_tags" {
                    return Self { show_tags: v.trim() == "true" };
                }
            }
        }
        Self::default()
    }
    pub fn sidebar_sections(&self) -> Vec<&'static str> {
        if self.show_tags { vec!["Favorites", "Tags", "Locations"] }
        else { vec!["Favorites", "Locations"] }
    }
    pub fn chips(&self, tags: &[String], active: &[String]) -> (Vec<String>, usize) {
        if self.show_tags { visible_chips(tags, active) } else { (Vec::new(), 0) }
    }
    pub fn tag_drops_enabled(&self) -> bool { self.show_tags }
}
pub fn matches_tag_filter(file_tags: &[String], active: &[String]) -> bool {
    active.iter().all(|t| file_tags.contains(t)) // AND semantics
}
pub fn toggle_tag_filter(active: &[String], tag: &str, additive: bool) -> Vec<String> {
    let tag = normalize_tag(tag).unwrap_or_else(|| tag.into());
    if additive {
        if active.contains(&tag) { active.iter().filter(|t| *t != &tag).cloned().collect() }
        else { let mut v = active.to_vec(); v.push(tag); v }
    } else if active == [tag.clone()] { Vec::new() } else { vec![tag] }
}

// ---------------------------------------------------------------- drops
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verb { Pin, Move, Copy, Reorder, AddTag, Trash, Noop, Invalid }
/// GTK negotiated action. CRITICAL: Pin/AddTag/Reorder negotiate LINK,
/// never MOVE. A negotiated MOVE tells the source drag-end(delete=true)
/// and the original can be deleted. Drag SOURCES must therefore offer
/// LINK alongside COPY|MOVE or pin/tag drops are rejected outright.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GtkAction { Link, Move, Copy, None }
impl Verb {
    pub fn gtk_action(self) -> GtkAction {
        match self {
            Self::Pin | Self::AddTag | Self::Reorder => GtkAction::Link,
            Self::Move | Self::Trash => GtkAction::Move,
            Self::Copy => GtkAction::Copy,
            Self::Noop | Self::Invalid => GtkAction::None,
        }
    }
}
/// The one-line Hermes fix, as a pure function: pin/tag/reorder targets
/// accept LINK only. `offered` is the source action bitmask
/// (COPY=1, MOVE=2, LINK=4 in gdk DragAction order of declaration here;
/// integrator maps to gtk::gdk::DragAction constants).
pub fn preferred_link_drop_action(offered_link: bool) -> GtkAction {
    if offered_link { GtkAction::Link } else { GtkAction::None }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TargetKind { FavoritesSection, SidebarFolder, SidebarFile, Tag, Trash, ContentFolder }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Zone { Center, Edge } // Edge = top/bottom 25% of a Favorites row
#[derive(Clone, Debug)]
pub struct Target {
    pub kind: TargetKind,
    pub path: Option<String>,
    pub name: Option<String>,
    pub zone: Zone,
    pub exists: bool,
}
impl Target {
    pub fn new(kind: TargetKind) -> Self {
        Self { kind, path: None, name: None, zone: Zone::Center, exists: true }
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Decision { pub verb: Verb, pub label: String, pub reason: String }
impl Decision {
    fn new(verb: Verb, label: impl Into<String>) -> Self {
        Self { verb, label: label.into(), reason: String::new() }
    }
    fn why(verb: Verb, label: impl Into<String>, reason: &str) -> Self {
        Self { verb, label: label.into(), reason: reason.into() }
    }
    pub fn gtk_action(&self) -> GtkAction { self.verb.gtk_action() }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct DropContext {
    pub ctrl: bool,
    pub source_is_pin_row: bool,
    pub same_volume: bool,
}
fn basename(p: &str) -> &str { p.trim_end_matches('/').rsplit('/').next().unwrap_or(p) }
fn dirname(p: &str) -> &str {
    let p = p.trim_end_matches('/');
    p.rfind('/').map_or("", |i| &p[..i])
}

/// One function decides every sidebar/content drop. State table in
/// PIN_MOVE.md; tests mirror it row for row. Ghost label names the verb.
pub fn resolve_drop(sources: &[String], target: &Target, ctx: DropContext,
                    pinned: &HashSet<String>, standard: &HashSet<String>) -> Decision {
    let n = sources.len();
    if n == 0 { return Decision::why(Verb::Invalid, "", "empty drag"); }
    if ctx.source_is_pin_row {
        // Pinned rows only reorder; never move/nest. Unpin is right-click.
        if target.kind == TargetKind::FavoritesSection || target.zone == Zone::Edge {
            return Decision::new(Verb::Reorder, "Reorder Favorites");
        }
        return Decision::why(Verb::Invalid, "", "pinned rows only reorder");
    }
    if target.kind == TargetKind::FavoritesSection
        || (target.zone == Zone::Edge
            && matches!(target.kind, TargetKind::SidebarFolder | TargetKind::SidebarFile)) {
        let fresh: Vec<_> = sources.iter()
            .filter(|s| !pinned.contains(*s) && !standard.contains(*s)).collect();
        if fresh.is_empty() {
            return Decision::why(Verb::Noop, "Already in Favorites", "dedupe: pulse existing row");
        }
        return Decision::new(Verb::Pin, if fresh.len() == 1 {
            "Pin to Favorites".into()
        } else { format!("Pin {} to Favorites", fresh.len()) });
    }
    match target.kind {
        TargetKind::Tag => {
            let Some(tag) = target.name.as_deref().and_then(normalize_tag) else {
                return Decision::why(Verb::Invalid, "", "bad tag name");
            };
            Decision::new(Verb::AddTag,
                if n == 1 { format!("Tag \u{201c}{tag}\u{201d}") }
                else { format!("Tag {n} \u{201c}{tag}\u{201d}") })
        }
        TargetKind::Trash => Decision::new(Verb::Trash,
            if n == 1 { "Move to Trash".into() } else { format!("Move {n} to Trash") }),
        TargetKind::SidebarFile =>
            Decision::why(Verb::Invalid, "", "a pinned file is not a container"),
        TargetKind::SidebarFolder | TargetKind::ContentFolder => {
            let dest = target.path.clone().unwrap_or_default();
            let name = target.name.clone().unwrap_or_else(|| basename(&dest).into());
            if !target.exists {
                return Decision::why(Verb::Invalid, "", "destination not found (broken pin/unmounted)");
            }
            for s in sources {
                if s == &dest || dest.starts_with(&format!("{}/", s.trim_end_matches('/'))) {
                    return Decision::why(Verb::Invalid, "", "cannot move a folder into itself/descendant");
                }
            }
            if sources.iter().all(|s| dirname(s) == dest.trim_end_matches('/')) {
                return Decision::new(Verb::Noop, format!("Already in {name}"));
            }
            // Default MOVE (Brayan). Ctrl copies. Cross-volume defaults
            // Copy (Explorer rule); ghost label always says which.
            if ctx.ctrl || !ctx.same_volume {
                Decision::why(Verb::Copy,
                    if n == 1 { format!("Copy into {name}") } else { format!("Copy {n} into {name}") },
                    if ctx.ctrl { "" } else { "cross-volume default" })
            } else {
                Decision::new(Verb::Move,
                    if n == 1 { format!("Move into {name}") } else { format!("Move {n} into {name}") })
            }
        }
        TargetKind::FavoritesSection => unreachable!(),
    }
}

// ------------------------------------------------------- quick look + keys
pub const AUDIO_EXTS: [&str; 6] = ["flac", "mp3", "wav", "ogg", "m4a", "opus"];
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuickLook {
    pub primary: String,            // one Open, naming default app
    pub secondaries: Vec<String>,   // at most two quiet
    pub audio_preview: bool,        // in-panel; Open = default player
    pub overflow: &'static str,     // everything else behind Mod+K
    pub zoom_from_file_ms: u32,     // FLIP from file rect
}
pub fn quicklook_actions(path: &str, default_app: Option<&str>, localsend: bool) -> QuickLook {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let mut secondaries = Vec::new();
    if localsend { secondaries.push("Share via LocalSend".into()); }
    secondaries.push("Reveal in folder".into());
    secondaries.truncate(2);
    QuickLook {
        primary: default_app.map_or("Open".into(), |a| format!("Open in {a}")),
        secondaries,
        audio_preview: AUDIO_EXTS.contains(&ext.as_str()),
        overflow: "Mod+K actions",
        zoom_from_file_ms: 220,
    }
}
/// Mod+K page actions (Ctrl+K in-app alias, Super may be eaten by
/// Umbriel); search Ctrl+Shift+F; spacebar Quick Look; music parked.
pub const KEYMAP: &[(&str, &[&str])] = &[
    ("page_actions", &["<Super>k", "<Control>k"]),
    ("search", &["<Control><Shift>f"]),
    ("quicklook", &["space"]),
    ("undo", &["<Control>z"]),
    ("search_music", &[]),
    ("music_player", &[]),
];

// ------------------------------------------------- folder icons + picker
// Brayan 2026-12-24: NO Breeze, NO rainbow folders. Hermes line
// icons (Lucide geometry, one accent, files-hermes/icons/).
// Hermes identity/featureset kept and expanded. Resolution:
// per-folder override > standard place > Matcha default folder.
pub const DEFAULT_FOLDER_ICON: &str = "matcha-folder";
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IconCategory { Places, Folders, Work, Media }
#[derive(Clone, Copy, Debug)]
pub struct FolderIconChoice { pub icon: &'static str, pub label: &'static str,
                              pub category: IconCategory }
const fn c(icon: &'static str, label: &'static str, category: IconCategory)
    -> FolderIconChoice { FolderIconChoice { icon, label, category } }
use IconCategory::*;
/// Picker catalog: plain Hermes line glyphs themselves, NO
/// glyph-inside-folder container (Brayan 2026-12-24). Chosen
/// glyph replaces folder row icon; default row = plain folder.
/// One accent stroke,
/// Lucide geometry (Hermes strata), NO color/rainbow variants
/// (Brayan 2026-12-24). Every name ships at
/// files-hermes/icons/<name>.svg, 24 viewBox stroke 2.
pub const FOLDER_ICON_CATALOG: &[FolderIconChoice] = &[
    c("matcha-place-home", "Home", Places), c("matcha-place-trash", "Trash", Places),
    c("matcha-place-desktop", "Desktop", Places),
    c("matcha-place-documents", "Documents", Places),
    c("matcha-place-downloads", "Downloads", Places),
    c("matcha-place-music", "Music", Places),
    c("matcha-place-pictures", "Pictures", Places),
    c("matcha-place-videos", "Videos", Places),
    c("matcha-place-storage", "Storage", Places),
    c("matcha-place-favorites", "Favorites", Places),
    c("matcha-place-recent", "Recent", Places), c("matcha-place-cloud", "Cloud", Places),
    c("matcha-folder", "Folder", Folders),
    c("matcha-icon-development", "Development", Work),
    c("matcha-icon-terminal", "Terminal", Work),
    c("matcha-icon-git", "Git", Work), c("matcha-icon-database", "Database", Work),
    c("matcha-icon-design", "Design", Work), c("matcha-icon-notes", "Notes", Work),
    c("matcha-icon-books", "Books", Work), c("matcha-icon-charts", "Charts", Work),
    c("matcha-icon-important", "Important", Work),
    c("matcha-icon-gis", "GIS", Work), c("matcha-icon-school", "School", Work),
    c("matcha-icon-archive", "Archive", Work),
    c("matcha-icon-images", "Images", Media), c("matcha-icon-audio", "Audio", Media),
    c("matcha-icon-games", "Games", Media), c("matcha-icon-podcasts", "Podcasts", Media),
    c("matcha-icon-slides", "Slides", Media), c("matcha-icon-text", "Text", Media),
];
pub fn catalog_icon(name: &str) -> Option<&'static FolderIconChoice> {
    FOLDER_ICON_CATALOG.iter().find(|x| x.icon == name)
}
pub fn search_folder_icons(query: &str) -> Vec<&'static FolderIconChoice> {
    let q = query.trim().to_ascii_lowercase();
    FOLDER_ICON_CATALOG.iter()
        .filter(|x| q.is_empty() || x.label.to_ascii_lowercase().contains(&q)
                    || x.icon.contains(&q)).collect()
}
/// Standard places use custom Matcha place SVGs, never Breeze.
pub fn standard_place_icon(folder_name: &str) -> Option<&'static str> {
    match folder_name {
        "Home" => Some("matcha-place-home"), "Desktop" => Some("matcha-place-desktop"),
        "Documents" => Some("matcha-place-documents"),
        "Downloads" => Some("matcha-place-downloads"),
        "Pictures" => Some("matcha-place-pictures"),
        "Music" => Some("matcha-place-music"), "Videos" => Some("matcha-place-videos"),
        "Trash" => Some("matcha-place-trash"), _ => None,
    }
}
/// Migrate pre-2026-12-24 Breeze names in saved config to custom
/// equivalents so old picks survive the no-Breeze switch.
pub fn migrate_legacy_icon(name: &str) -> Option<&'static str> {
    Some(match name {
        "user-home" => "matcha-place-home", "user-desktop" => "matcha-place-desktop",
        "folder-documents" => "matcha-place-documents",
        "folder-downloads" => "matcha-place-downloads",
        "folder-pictures" => "matcha-place-pictures",
        "folder-music" => "matcha-place-music", "folder-video" => "matcha-place-videos",
        "user-trash" => "matcha-place-trash",
        "folder-green" | "folder-blue" | "folder-cyan" | "folder-magenta"
        | "folder-orange" | "folder-red" | "folder-grey" | "folder-black"
        | "matcha-folder-matcha" | "matcha-folder-sage" | "matcha-folder-blue"
        | "matcha-folder-cyan" | "matcha-folder-magenta" | "matcha-folder-orange"
        | "matcha-folder-red" | "matcha-folder-grey" | "matcha-folder-graphite"
        | "matcha-folder-sand" | "matcha-folder-clay" => DEFAULT_FOLDER_ICON,
        "folder-development" => "matcha-icon-development",
        "folder-git" => "matcha-icon-git", "folder-database" => "matcha-icon-database",
        "folder-design" => "matcha-icon-design", "folder-notes" => "matcha-icon-notes",
        "folder-book" => "matcha-icon-books", "folder-chart" => "matcha-icon-charts",
        "folder-important" => "matcha-icon-important",
        "folder-image" => "matcha-icon-images", "folder-sound" => "matcha-icon-audio",
        "folder-games" => "matcha-icon-games", "folder-podcast" => "matcha-icon-podcasts",
        "folder-presentation" => "matcha-icon-slides",
        "folder-text" => "matcha-icon-text",
        "folder-favorites" => "matcha-place-favorites",
        "folder-recent" => "matcha-place-recent", "folder-cloud" => "matcha-place-cloud",
        // Retired glyph-inside-folder picks -> plain glyph itself.
        "matcha-folder-lines" => DEFAULT_FOLDER_ICON,
        "matcha-folder-development" => "matcha-icon-development",
        "matcha-folder-terminal" => "matcha-icon-terminal",
        "matcha-folder-git" => "matcha-icon-git",
        "matcha-folder-database" => "matcha-icon-database",
        "matcha-folder-design" => "matcha-icon-design",
        "matcha-folder-notes" => "matcha-icon-notes",
        "matcha-folder-books" => "matcha-icon-books",
        "matcha-folder-charts" => "matcha-icon-charts",
        "matcha-folder-important" => "matcha-icon-important",
        "matcha-folder-gis" => "matcha-icon-gis",
        "matcha-folder-school" => "matcha-icon-school",
        "matcha-folder-archive" => "matcha-icon-archive",
        "matcha-folder-images" => "matcha-icon-images",
        "matcha-folder-audio" => "matcha-icon-audio",
        "matcha-folder-games" => "matcha-icon-games",
        "matcha-folder-podcasts" => "matcha-icon-podcasts",
        "matcha-folder-slides" => "matcha-icon-slides",
        "matcha-folder-text" => "matcha-icon-text",
        _ => return catalog_icon(name).map(|x| x.icon),
    })
}
#[derive(Clone, Debug, Default)]
pub struct FolderIcons { pub overrides: BTreeMap<String, String> }
impl FolderIcons {
    pub fn icon_for(&self, path: &str, folder_name: &str) -> &str {
        if let Some(i) = self.overrides.get(path) { return i; }
        standard_place_icon(folder_name).unwrap_or(DEFAULT_FOLDER_ICON)
    }
    pub fn set(&mut self, path: &str, icon: &str) -> bool {
        let Some(icon) = migrate_legacy_icon(icon) else { return false };
        self.overrides.insert(path.into(), icon.into()); true
    }
    pub fn reset(&mut self, path: &str) { self.overrides.remove(path); }
    pub fn serialize(&self) -> String {
        self.overrides.iter().map(|(p, i)| format!("{p} = {i}\n")).collect()
    }
    pub fn parse(raw: &str) -> Self {
        let mut overrides = BTreeMap::new();
        for line in raw.lines() {
            if let Some((p, i)) = line.split_once('=') {
                let (p, i) = (p.trim(), i.trim());
                if !p.is_empty() {
                    if let Some(icon) = migrate_legacy_icon(i) {
                        overrides.insert(p.into(), icon.into());
                    }
                }
            }
        }
        Self { overrides }
    }
}
pub const SIDEBAR_ICON_PX: u32 = 22;
pub const SIDEBAR_ICON_BOX_PX: u32 = 28;
pub const PICKER_TILE_PX: u32 = 56;
pub const PICKER_ICON_PX: u32 = 40;
/// Optical raster sizes checked in render4 icon sheet.
pub const ICON_OPTICAL_SIZES: [u32; 5] = [16, 24, 32, 48, 64];

#[cfg(test)]
mod tests {
    use super::*;
    fn t(kind: TargetKind, path: &str, name: &str) -> Target {
        Target { kind, path: Some(path.into()), name: Some(name.into()),
                 zone: Zone::Center, exists: true }
    }
    fn ctx() -> DropContext { DropContext { same_volume: true, ..Default::default() } }
    fn src(p: &str) -> Vec<String> { vec![p.into()] }

    #[test] fn glass_solid_until_blur_acked() {
        assert_eq!(resolve_glass(GlassInputs::default()), GlassMode::Solid);
        let ok = GlassInputs { blur_confirmed: true, ..Default::default() };
        assert_eq!(resolve_glass(ok), GlassMode::Glass);
        for f in [GlassInputs { blur_confirmed: true, game_mode: true, ..Default::default() },
                  GlassInputs { blur_confirmed: true, opacity_toggle_solid: true, ..Default::default() },
                  GlassInputs { blur_confirmed: true, reduce_transparency: true, ..Default::default() }] {
            assert_eq!(resolve_glass(f), GlassMode::Solid);
        }
        assert_eq!(SIDEBAR_ALPHA, 0.62); assert_eq!(HEADER_ALPHA, 0.88);
        assert_eq!(blur_regions(1200, 800, 240, 48, true),
                   vec![(0, 0, 1200, 48), (0, 48, 240, 752)]);
    }
    #[test] fn details_default_columns_kept() {
        assert_eq!(ViewMode::default(), ViewMode::Details);
        assert_eq!(parse_view_mode(None), ViewMode::Details);
        assert_eq!(parse_view_mode(Some("columns")), ViewMode::Columns);
        assert_eq!(parse_view_mode(Some("grid")), ViewMode::Gallery);
        assert_eq!(ViewMode::ORDER.map(|m| m.label()), ["Details", "Gallery", "Columns"]);
        let mut v = ViewState { selection: vec!["/a".into()], ..Default::default() };
        v.set_mode("/home", ViewMode::Columns, true);
        assert_eq!(v.mode_for("/home"), ViewMode::Columns);
        assert_eq!(v.mode_for("/else"), ViewMode::Details);
        assert_eq!(v.selection, vec!["/a".to_string()]); // switch keeps selection
    }
    #[test] fn pin_and_tag_negotiate_link_never_move() {
        let pin = resolve_drop(&src("/home/a.txt"), &Target::new(TargetKind::FavoritesSection),
                               ctx(), &HashSet::new(), &HashSet::new());
        assert_eq!((pin.verb, pin.gtk_action()), (Verb::Pin, GtkAction::Link));
        let tag = resolve_drop(&src("/home/a.txt"), &t(TargetKind::Tag, "", "GIS"),
                               ctx(), &HashSet::new(), &HashSet::new());
        assert_eq!((tag.verb, tag.gtk_action()), (Verb::AddTag, GtkAction::Link));
        assert_eq!(preferred_link_drop_action(true), GtkAction::Link);
        assert_eq!(preferred_link_drop_action(false), GtkAction::None);
        // Edge of a Favorites folder row pins; center moves into it.
        let mut edge = t(TargetKind::SidebarFolder, "/home/Pictures", "Pictures");
        edge.zone = Zone::Edge;
        assert_eq!(resolve_drop(&src("/home/a.png"), &edge, ctx(),
                                &HashSet::new(), &HashSet::new()).verb, Verb::Pin);
        let center = t(TargetKind::SidebarFolder, "/home/Pictures", "Pictures");
        let mv = resolve_drop(&src("/home/a.png"), &center, ctx(),
                              &HashSet::new(), &HashSet::new());
        assert_eq!((mv.verb, mv.gtk_action(), mv.label.as_str()),
                   (Verb::Move, GtkAction::Move, "Move into Pictures"));
    }
    #[test] fn drop_table_edges() {
        let pics = t(TargetKind::SidebarFolder, "/home/Pictures", "Pictures");
        let ctrl = DropContext { ctrl: true, ..ctx() };
        assert_eq!(resolve_drop(&src("/home/a.png"), &pics, ctrl,
                                &HashSet::new(), &HashSet::new()).verb, Verb::Copy);
        let xvol = DropContext { same_volume: false, ..ctx() };
        assert_eq!(resolve_drop(&src("/home/a.png"), &pics, xvol,
                                &HashSet::new(), &HashSet::new()).verb, Verb::Copy);
        assert_eq!(resolve_drop(&src("/home/Pictures/a.png"), &pics, ctx(),
                                &HashSet::new(), &HashSet::new()).verb, Verb::Noop);
        assert_eq!(resolve_drop(&src("/home/Pictures"), &pics, ctx(),
                                &HashSet::new(), &HashSet::new()).verb, Verb::Invalid);
        let pin_row = DropContext { source_is_pin_row: true, ..ctx() };
        assert_eq!(resolve_drop(&src("/home/GIS"), &pics, pin_row,
                                &HashSet::new(), &HashSet::new()).verb, Verb::Invalid);
        assert_eq!(resolve_drop(&src("/home/GIS"),
                                &Target::new(TargetKind::FavoritesSection), pin_row,
                                &HashSet::new(), &HashSet::new()).gtk_action(), GtkAction::Link);
        let pinned: HashSet<String> = ["/home/a.txt".into()].into();
        assert_eq!(resolve_drop(&src("/home/a.txt"),
                                &Target::new(TargetKind::FavoritesSection), ctx(),
                                &pinned, &HashSet::new()).verb, Verb::Noop);
    }
    #[test] fn tags_chips_and_filter() {
        assert_eq!(normalize_tag("  GIS  Maps ").as_deref(), Some("gis maps"));
        assert_eq!(normalize_tag("a/b"), None);
        let tags: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
        let (shown, over) = visible_chips(&tags, &["c".into()]);
        assert_eq!((shown, over), (vec!["c".into(), "a".into(), "b".into()], 1));
        assert!(matches_tag_filter(&tags, &["a".into(), "b".into()]));
        assert!(!matches_tag_filter(&tags, &["a".into(), "z".into()]));
    }
    #[test] fn quicklook_one_open_two_quiet() {
        let q = quicklook_actions("/home/song.flac", Some("limusic"), true);
        assert_eq!(q.primary, "Open in limusic");
        assert_eq!(q.secondaries, vec!["Share via LocalSend", "Reveal in folder"]);
        assert!(q.audio_preview);
        let q2 = quicklook_actions("/home/a.pdf", Some("PdfCraft"), false);
        assert_eq!(q2.secondaries, vec!["Reveal in folder"]); // no dead buttons
        assert!(KEYMAP.iter().any(|(k, v)| *k == "quicklook" && *v == ["space"]));
    }
    #[test] fn sidebar_places_custom_no_breeze() {
        let f = FolderIcons::default();
        assert_eq!(f.icon_for("/home/bry", "Home"), "matcha-place-home");
        assert_eq!(f.icon_for("/home/bry/Pictures", "Pictures"), "matcha-place-pictures");
        assert_eq!(f.icon_for("/home/bry/Downloads", "Downloads"), "matcha-place-downloads");
        assert_eq!(f.icon_for("/home/bry/GIS", "GIS"), DEFAULT_FOLDER_ICON);
        assert!(FOLDER_ICON_CATALOG.iter().all(|x| x.icon.starts_with("matcha-")));
        assert_eq!(search_folder_icons("pic").len(), 1);
        assert!(search_folder_icons("").len() >= 31);
        assert!(FOLDER_ICON_CATALOG.iter().all(|x| !x.icon.starts_with("matcha-folder-")));
    }
    #[test] fn folder_icon_picker_override_persist_reset() {
        let mut f = FolderIcons::default();
        assert!(f.set("/home/bry/GIS", "matcha-icon-gis"));
        assert!(f.set("/home/bry/GIS", "matcha-folder-gis")); // legacy migrates to plain glyph
        assert!(!f.set("/home/bry/GIS", "not-a-real-icon"));
        assert_eq!(f.icon_for("/home/bry/GIS", "GIS"), "matcha-icon-gis");
        let back = FolderIcons::parse(&f.serialize());
        assert_eq!(back.icon_for("/home/bry/GIS", "GIS"), "matcha-icon-gis");
        // Stale/unknown config lines dropped, row never blanks.
        let stale = FolderIcons::parse("/x = nope\n/y = folder-blue\n"); // legacy migrates
        assert_eq!(stale.icon_for("/x", "X"), DEFAULT_FOLDER_ICON);
        assert_eq!(stale.icon_for("/y", "Y"), DEFAULT_FOLDER_ICON); // rainbow retired
        f.reset("/home/bry/GIS");
        assert_eq!(f.icon_for("/home/bry/GIS", "GIS"), DEFAULT_FOLDER_ICON);
    }
    #[test] fn tags_optional_default_off_persist() {
        let off = FilesSettings::default(); // Brayan: default off
        assert!(!off.show_tags && !off.tag_drops_enabled());
        assert_eq!(off.sidebar_sections(), vec!["Favorites", "Locations"]);
        assert_eq!(FilesSettings::parse("garbage"), off);
        let on = FilesSettings::parse("show_tags = true\n");
        assert!(on.show_tags && on.tag_drops_enabled());
        assert_eq!(on.sidebar_sections(), vec!["Favorites", "Tags", "Locations"]);
        let tags: Vec<String> = vec!["gis".into()];
        assert_eq!(off.chips(&tags, &[]), (Vec::<String>::new(), 0));
        assert_eq!(FilesSettings::parse(&on.serialize()), on);
        assert_eq!(FilesSettings::parse(&off.serialize()), off);
    }
}
