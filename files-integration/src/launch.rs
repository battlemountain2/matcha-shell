//! Hermes Files launch integration model.
//!
//! Covers how the shell asks for Files (Mod+E, dock, launcher, daemon
//! verb, CLI), what it can ask for (home, a path, `trash:///`, a pinned
//! Favorite, reveal-a-file), single-instance focus vs new window, the
//! pinned Favorites pin-vs-move-into drop contract, and view modes
//! (Details default, Gallery second, Columns kept optional).
//!
//! This is a model. Nothing here spawns a process: every plan carries
//! `executed: false`, matching the daemon's current delegation reply
//! (`delegated=matcha-files executed=false`). The integrator wires the
//! plan to a real spawn later; Hermes is not built by this crate.

/// The shell keybind that opens/focuses Files. Mod, never Cmd.
pub const FILES_KEYBIND: &str = "Mod+E";
/// The daemon verb Mod+E is wired to today.
pub const FILES_DAEMON_VERB: &str = "files open";
/// The delegated executable name the daemon already reports.
pub const FILES_BINARY: &str = "matcha-files";
/// Canonical Trash URI. Sidebar Trash row, launcher, and CLI all use it.
pub const TRASH_URI: &str = "trash:///";

/// Honest status flag: Hermes today returns MOVE for local pin drops
/// (`preferred_pin_drop_action`, window.rs). In GTK4 a negotiated MOVE
/// tells the source `drag-end(delete=true)`, so a pin drop can delete
/// the original. That fix (return LINK, never MOVE, for pin/tag/reorder)
/// is still owed in Hermes and is data-loss-adjacent: do it first,
/// alone, with a test. This model encodes the correct contract; it does
/// not fix Hermes.
pub const HERMES_GTK_LINK_PIN_FIX_OWED: bool = true;

// ------------------------------------------------------------------ views

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewMode {
    /// Hermes Explorer. The default everywhere fresh.
    #[default]
    Details,
    /// Hermes Grid. Second in the segmented control.
    Gallery,
    /// Hermes Columns/List. Kept, optional, never the default.
    Columns,
}

impl ViewMode {
    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Details => "Details",
            ViewMode::Gallery => "Gallery",
            ViewMode::Columns => "Columns",
        }
    }

    /// Segmented control order: Details, Gallery, Columns.
    pub fn segmented_order() -> [ViewMode; 3] {
        [ViewMode::Details, ViewMode::Gallery, ViewMode::Columns]
    }

    /// Columns is the optional one; Details/Gallery are the main pair.
    pub fn is_optional(self) -> bool {
        matches!(self, ViewMode::Columns)
    }

    /// Parse a persisted or Hermes-legacy value. Unknown, corrupt, or
    /// missing resolves to Details so a fresh install never lands in
    /// Columns by accident. A persisted `columns` is honored: existing
    /// Columns users keep Columns, nobody gets yanked out of their mode.
    pub fn parse(raw: Option<&str>) -> ViewMode {
        match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("gallery" | "grid") => ViewMode::Gallery,
            Some("columns" | "list") => ViewMode::Columns,
            _ => ViewMode::Details,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ViewMode::Details => "details",
            ViewMode::Gallery => "gallery",
            ViewMode::Columns => "columns",
        }
    }
}

/// Global view mode plus per-folder overrides. Switching view preserves
/// selection, tag filter, and sort; that state lives in Hermes, this
/// model only decides which mode a folder opens in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewState {
    pub global: ViewMode,
    pub per_folder: Vec<(String, ViewMode)>,
}

impl Default for ViewState {
    fn default() -> Self {
        ViewState { global: ViewMode::Details, per_folder: Vec::new() }
    }
}

impl ViewState {
    pub fn mode_for(&self, folder: &str) -> ViewMode {
        self.per_folder
            .iter()
            .find(|(f, _)| f == folder)
            .map(|(_, m)| *m)
            .unwrap_or(self.global)
    }

    pub fn set_mode(&mut self, folder: &str, mode: ViewMode, remember_folder: bool) {
        if remember_folder {
            if let Some(slot) = self.per_folder.iter_mut().find(|(f, _)| f == folder) {
                slot.1 = mode;
            } else {
                self.per_folder.push((folder.to_string(), mode));
            }
        } else {
            self.global = mode;
        }
    }
}

// ---------------------------------------------------------------- targets

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Home,
    /// Absolute filesystem path to a folder (or file: opens its folder
    /// with the file selected; see `Reveal` for the explicit form).
    Path(String),
    /// `trash:///` root, or one item inside it (`trash:///name`).
    Trash { item: Option<String> },
    /// A pinned Favorite, by stable id, resolved against `Favorites`.
    Favorite(String),
    /// Show this file selected inside its parent folder (Quick Look's
    /// "Show in folder", launcher reveal, share sheet reveal).
    Reveal(String),
}

impl Target {
    /// Stable key used to decide "is a window already showing this?".
    pub fn key(&self) -> String {
        match self {
            Target::Home => "home".to_string(),
            Target::Path(p) => format!("path:{p}"),
            Target::Trash { item: None } => TRASH_URI.to_string(),
            Target::Trash { item: Some(name) } => format!("{TRASH_URI}{name}"),
            Target::Favorite(id) => format!("favorite:{id}"),
            Target::Reveal(p) => format!("reveal:{p}"),
        }
    }

    /// The URI/path argument handed to the Files process.
    pub fn argument(&self) -> String {
        match self {
            Target::Home => "~".to_string(),
            Target::Path(p) | Target::Reveal(p) => p.clone(),
            Target::Trash { .. } => self.key(),
            // Favorites resolve to their real target before argv is
            // built; the id itself never reaches the process.
            Target::Favorite(id) => format!("favorite:{id}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchError {
    Empty,
    RelativePath(String),
    BadTrashUri(String),
    UnknownFavorite(String),
}

/// Parse a user/CLI/launcher supplied target string.
///
/// Accepts `~`, `home`, absolute paths, `file://` URIs, and the Trash
/// URI in its common spellings (`trash://`, `trash:///`,
/// `trash:///name`). Rejects relative paths and a Trash URI with a
/// host (`trash://elsewhere/`): Trash is always the local trash.
pub fn parse_target(raw: &str) -> Result<Target, LaunchError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(LaunchError::Empty);
    }
    if raw == "~" || raw.eq_ignore_ascii_case("home") {
        return Ok(Target::Home);
    }
    if let Some(rest) = raw.strip_prefix("trash:") {
        // rest is "//", "///", or "///name". A non-empty host is wrong.
        let after_slashes = rest.trim_start_matches('/');
        let slashes = rest.len() - after_slashes.len();
        if slashes < 2 {
            return Err(LaunchError::BadTrashUri(raw.to_string()));
        }
        if slashes == 2 && !after_slashes.is_empty() {
            return Err(LaunchError::BadTrashUri(raw.to_string()));
        }
        let item = if after_slashes.is_empty() {
            None
        } else {
            Some(after_slashes.to_string())
        };
        return Ok(Target::Trash { item });
    }
    if let Some(rest) = raw.strip_prefix("file://") {
        let path = percent_decode(rest.strip_prefix("localhost").unwrap_or(rest));
        if path.starts_with('/') {
            return Ok(Target::Path(path));
        }
        return Err(LaunchError::RelativePath(raw.to_string()));
    }
    if raw.starts_with('/') {
        return Ok(Target::Path(raw.to_string()));
    }
    Err(LaunchError::RelativePath(raw.to_string()))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// --------------------------------------------------------------- favorites

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FavoriteKind {
    /// Standard place (Home, Pictures, ...). Already in Favorites.
    Place,
    Folder,
    /// Files can be pinned, not just folders.
    File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Favorite {
    pub id: String,
    pub label: String,
    pub target: Target,
    pub kind: FavoriteKind,
}

/// Finder-style Favorites: pinning makes a shortcut, the file stays put.
/// Removing a pin removes the shortcut only, never the file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Favorites {
    pub items: Vec<Favorite>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinOutcome {
    Pinned { index: usize },
    /// Already pinned (or a standard place): no-op, pulse the row.
    AlreadyPinned { index: usize },
}

impl Favorites {
    pub fn get(&self, id: &str) -> Option<&Favorite> {
        self.items.iter().find(|f| f.id == id)
    }

    pub fn pin(&mut self, favorite: Favorite) -> PinOutcome {
        if let Some(index) = self
            .items
            .iter()
            .position(|f| f.id == favorite.id || f.target.key() == favorite.target.key())
        {
            return PinOutcome::AlreadyPinned { index };
        }
        self.items.push(favorite);
        PinOutcome::Pinned { index: self.items.len() - 1 }
    }

    /// Unpin removes the shortcut. The target is returned untouched so
    /// callers (and tests) can see nothing was deleted or moved.
    pub fn unpin(&mut self, id: &str) -> Option<Favorite> {
        let index = self.items.iter().position(|f| f.id == id)?;
        Some(self.items.remove(index))
    }

    /// Pinned rows reorder among themselves; they never nest into a
    /// folder by being dragged (see `resolve_drop`).
    pub fn reorder(&mut self, id: &str, to_index: usize) -> bool {
        let Some(from) = self.items.iter().position(|f| f.id == id) else {
            return false;
        };
        let item = self.items.remove(from);
        let to = to_index.min(self.items.len());
        self.items.insert(to, item);
        true
    }
}

// ------------------------------------------------------------ drop contract

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropSource {
    Files,
    /// Dragging a pinned Favorites row itself.
    PinnedRow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropTarget {
    FavoritesSection,
    FavoriteFolder,
    FavoriteFile,
    SidebarFolder,
    TagRow,
    TrashRow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropZone {
    /// Top/bottom 25% of a Favorites row, or an insertion gap: pin.
    /// The edge zones are the anti-overshoot fix: aiming to pin and
    /// landing slightly high still pins, it does not silently move.
    Edge,
    /// Center of a folder row: move into it.
    Center,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropVerb {
    Pin,
    MoveInto,
    CopyInto,
    AddTag,
    Trash,
    Reorder,
    NoOp,
    Invalid,
}

/// The GTK drag action to negotiate. Pin/tag/reorder are LINK, never
/// MOVE: a negotiated MOVE tells the source to delete the original.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GtkAction {
    Link,
    Move,
    Copy,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropDecision {
    pub verb: DropVerb,
    pub gtk_action: GtkAction,
    /// The drag ghost always names the armed verb.
    pub ghost_label: String,
}

fn decide(verb: DropVerb, gtk_action: GtkAction, ghost_label: String) -> DropDecision {
    DropDecision { verb, gtk_action, ghost_label }
}

/// Resolve a sidebar drop. `label` is the target row's display name,
/// `count` the number of dragged items, `ctrl` the copy modifier,
/// `cross_volume` whether source and target are on different volumes
/// (cross-volume defaults to Copy with an honest label, Explorer rule;
/// open question for Brayan in files-hermes/PIN_MOVE.md).
pub fn resolve_drop(
    source: DropSource,
    target: DropTarget,
    zone: DropZone,
    ctrl: bool,
    cross_volume: bool,
    label: &str,
    count: usize,
) -> DropDecision {
    let invalid = || decide(DropVerb::Invalid, GtkAction::None, String::new());
    match source {
        DropSource::PinnedRow => match (target, zone) {
            (DropTarget::FavoritesSection, _) | (_, DropZone::Edge) => {
                decide(DropVerb::Reorder, GtkAction::Link, "Reorder Favorites".into())
            }
            // Pinned rows never nest or move into a folder by dragging.
            _ => invalid(),
        },
        DropSource::Files => match target {
            DropTarget::FavoritesSection => decide(
                DropVerb::Pin,
                GtkAction::Link,
                if count == 1 { "Pin to Favorites".into() } else { format!("Pin {count} to Favorites") },
            ),
            DropTarget::TagRow => {
                decide(DropVerb::AddTag, GtkAction::Link, format!("Tag \u{201c}{label}\u{201d}"))
            }
            DropTarget::TrashRow => decide(
                DropVerb::Trash,
                GtkAction::Move,
                if count == 1 { "Move to Trash".into() } else { format!("Move {count} to Trash") },
            ),
            DropTarget::FavoriteFile => match zone {
                DropZone::Edge => {
                    decide(DropVerb::Pin, GtkAction::Link, "Pin to Favorites".into())
                }
                // You cannot move a file into another file.
                DropZone::Center => invalid(),
            },
            DropTarget::FavoriteFolder | DropTarget::SidebarFolder => match zone {
                DropZone::Edge if target == DropTarget::FavoriteFolder => {
                    decide(DropVerb::Pin, GtkAction::Link, "Pin to Favorites".into())
                }
                _ if ctrl || cross_volume => decide(
                    DropVerb::CopyInto,
                    GtkAction::Copy,
                    format!("Copy into {label}"),
                ),
                _ => decide(DropVerb::MoveInto, GtkAction::Move, format!("Move into {label}")),
            },
        },
    }
}

// ------------------------------------------------------------------ launch

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// Mod+E. Focuses Files if it is already open; never navigates the
    /// existing window away from the folder the user left it in.
    ModE,
    DockIcon,
    LauncherResult,
    /// `matcha-shell msg files open` from the daemon registry.
    DaemonVerb,
    Cli,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowState {
    pub id: u64,
    pub target_key: String,
    pub focused: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunningState {
    pub windows: Vec<WindowState>,
}

impl RunningState {
    pub fn is_running(&self) -> bool {
        !self.windows.is_empty()
    }
    fn window_for(&self, key: &str) -> Option<&WindowState> {
        self.windows.iter().find(|w| w.target_key == key)
    }
    fn focused_or_first(&self) -> Option<&WindowState> {
        self.windows.iter().find(|w| w.focused).or_else(|| self.windows.first())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchRequest {
    pub trigger: Trigger,
    pub target: Target,
    pub new_window: bool,
    /// Explicit view override; `None` means the folder's remembered
    /// mode (Details unless the user changed it).
    pub view: Option<ViewMode>,
}

impl LaunchRequest {
    /// The plain Mod+E press: home, focus-if-open.
    pub fn mod_e() -> LaunchRequest {
        LaunchRequest { trigger: Trigger::ModE, target: Target::Home, new_window: false, view: None }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchAction {
    /// No Files process yet: spawn it with this argv.
    Spawn { argv: Vec<String> },
    /// Already showing the target (or plain Mod+E): raise that window.
    Focus { window_id: u64 },
    /// Process exists, target is new: open a window in it.
    OpenWindow { argv: Vec<String> },
    /// Reveal a file in the window already showing its folder.
    Reveal { window_id: u64, path: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchPlan {
    pub action: LaunchAction,
    /// Resolved target (Favorites already dereferenced).
    pub target: Target,
    pub view: ViewMode,
    /// Always false in this model: no real launch happens here.
    pub executed: bool,
}

fn argv_for(target: &Target, view: Option<ViewMode>, new_window: bool) -> Vec<String> {
    let mut argv = vec![FILES_BINARY.to_string()];
    if new_window {
        argv.push("--new-window".to_string());
    }
    if let Some(mode) = view {
        argv.push(format!("--view={}", mode.as_str()));
    }
    match target {
        Target::Reveal(path) => {
            argv.push("--reveal".to_string());
            argv.push(path.clone());
        }
        other => argv.push(other.argument()),
    }
    argv
}

/// Decide what a launch request does against the current windows.
pub fn plan_launch(
    request: &LaunchRequest,
    running: &RunningState,
    favorites: &Favorites,
    views: &ViewState,
) -> Result<LaunchPlan, LaunchError> {
    let target = match &request.target {
        Target::Favorite(id) => favorites
            .get(id)
            .map(|f| f.target.clone())
            .ok_or_else(|| LaunchError::UnknownFavorite(id.clone()))?,
        other => other.clone(),
    };
    let folder_key = match &target {
        Target::Path(p) => p.clone(),
        Target::Home => "~".to_string(),
        Target::Trash { .. } => TRASH_URI.to_string(),
        Target::Reveal(p) => parent_of(p),
        Target::Favorite(_) => unreachable!("favorites resolved above"),
    };
    let view = request.view.unwrap_or_else(|| views.mode_for(&folder_key));
    let plan = |action| LaunchPlan { action, target: target.clone(), view, executed: false };

    if !running.is_running() {
        return Ok(plan(LaunchAction::Spawn {
            argv: argv_for(&target, request.view, false),
        }));
    }
    if request.new_window {
        return Ok(plan(LaunchAction::OpenWindow {
            argv: argv_for(&target, request.view, true),
        }));
    }
    // Plain Mod+E / dock click with no explicit destination: focus what
    // is open, do not navigate it home.
    if matches!(request.trigger, Trigger::ModE | Trigger::DockIcon)
        && target == Target::Home
    {
        if let Some(window) = running.focused_or_first() {
            return Ok(plan(LaunchAction::Focus { window_id: window.id }));
        }
    }
    if let Target::Reveal(path) = &target {
        let parent_key = Target::Path(parent_of(path)).key();
        if let Some(window) = running.window_for(&parent_key) {
            return Ok(plan(LaunchAction::Reveal {
                window_id: window.id,
                path: path.clone(),
            }));
        }
    }
    if let Some(window) = running.window_for(&target.key()) {
        return Ok(plan(LaunchAction::Focus { window_id: window.id }));
    }
    Ok(plan(LaunchAction::OpenWindow {
        argv: argv_for(&target, request.view, false),
    }))
}

pub fn parent_of(path: &str) -> String {
    match path.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(i) => path[..i].to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn favorites() -> Favorites {
        let mut f = Favorites::default();
        f.pin(Favorite {
            id: "pictures".into(),
            label: "Pictures".into(),
            target: Target::Path("/home/bry/Pictures".into()),
            kind: FavoriteKind::Place,
        });
        f.pin(Favorite {
            id: "gis".into(),
            label: "GIS".into(),
            target: Target::Path("/home/bry/GIS".into()),
            kind: FavoriteKind::Folder,
        });
        f
    }

    #[test]
    fn details_is_default_columns_is_optional_last() {
        assert_eq!(ViewMode::default(), ViewMode::Details);
        assert_eq!(
            ViewMode::segmented_order(),
            [ViewMode::Details, ViewMode::Gallery, ViewMode::Columns]
        );
        assert!(ViewMode::Columns.is_optional());
        assert!(!ViewMode::Details.is_optional());
    }

    #[test]
    fn view_parse_honors_persisted_columns_and_defaults_unknown() {
        assert_eq!(ViewMode::parse(Some("columns")), ViewMode::Columns);
        assert_eq!(ViewMode::parse(Some("list")), ViewMode::Columns);
        assert_eq!(ViewMode::parse(Some("grid")), ViewMode::Gallery);
        assert_eq!(ViewMode::parse(Some("explorer")), ViewMode::Details);
        assert_eq!(ViewMode::parse(Some("garbage")), ViewMode::Details);
        assert_eq!(ViewMode::parse(None), ViewMode::Details);
    }

    #[test]
    fn per_folder_view_override_beats_global() {
        let mut views = ViewState::default();
        assert_eq!(views.mode_for("/home/bry/GIS"), ViewMode::Details);
        views.set_mode("/home/bry/GIS", ViewMode::Columns, true);
        assert_eq!(views.mode_for("/home/bry/GIS"), ViewMode::Columns);
        assert_eq!(views.mode_for("/home/bry/Pictures"), ViewMode::Details);
    }

    #[test]
    fn trash_uri_spellings_normalize_to_canonical() {
        for raw in ["trash://", "trash:///", " trash:/// "] {
            let target = parse_target(raw).unwrap();
            assert_eq!(target.key(), "trash:///");
            assert_eq!(target.argument(), "trash:///");
        }
        let item = parse_target("trash:///old-notes.txt").unwrap();
        assert_eq!(item, Target::Trash { item: Some("old-notes.txt".into()) });
        assert!(parse_target("trash://elsewhere/").is_err());
        assert!(parse_target("trash:/").is_err());
    }

    #[test]
    fn target_parsing_paths_and_rejections() {
        assert_eq!(parse_target("~").unwrap(), Target::Home);
        assert_eq!(parse_target("/home/bry/GIS").unwrap(), Target::Path("/home/bry/GIS".into()));
        assert_eq!(
            parse_target("file:///home/bry/My%20Files").unwrap(),
            Target::Path("/home/bry/My Files".into())
        );
        assert!(parse_target("relative/path").is_err());
        assert!(parse_target("").is_err());
    }

    #[test]
    fn mod_e_spawns_when_not_running_and_never_executes_in_model() {
        let plan = plan_launch(
            &LaunchRequest::mod_e(),
            &RunningState::default(),
            &favorites(),
            &ViewState::default(),
        )
        .unwrap();
        assert_eq!(
            plan.action,
            LaunchAction::Spawn { argv: vec!["matcha-files".into(), "~".into()] }
        );
        assert_eq!(plan.view, ViewMode::Details);
        assert!(!plan.executed);
    }

    #[test]
    fn mod_e_focuses_existing_window_without_navigating_it() {
        let running = RunningState {
            windows: vec![WindowState {
                id: 7,
                target_key: Target::Path("/home/bry/GIS".into()).key(),
                focused: false,
            }],
        };
        let plan = plan_launch(&LaunchRequest::mod_e(), &running, &favorites(), &ViewState::default())
            .unwrap();
        assert_eq!(plan.action, LaunchAction::Focus { window_id: 7 });
    }

    #[test]
    fn explicit_trash_target_opens_window_then_focuses_it() {
        let request = LaunchRequest {
            trigger: Trigger::LauncherResult,
            target: parse_target("trash:///").unwrap(),
            new_window: false,
            view: None,
        };
        let running = RunningState {
            windows: vec![WindowState { id: 1, target_key: Target::Home.key(), focused: true }],
        };
        let plan = plan_launch(&request, &running, &favorites(), &ViewState::default()).unwrap();
        assert_eq!(
            plan.action,
            LaunchAction::OpenWindow { argv: vec!["matcha-files".into(), "trash:///".into()] }
        );
        let running = RunningState {
            windows: vec![WindowState { id: 2, target_key: "trash:///".into(), focused: false }],
        };
        let plan = plan_launch(&request, &running, &favorites(), &ViewState::default()).unwrap();
        assert_eq!(plan.action, LaunchAction::Focus { window_id: 2 });
    }

    #[test]
    fn favorite_target_resolves_before_argv_and_unknown_favorite_errors() {
        let request = LaunchRequest {
            trigger: Trigger::DockIcon,
            target: Target::Favorite("gis".into()),
            new_window: true,
            view: Some(ViewMode::Columns),
        };
        let plan = plan_launch(&request, &RunningState::default(), &favorites(), &ViewState::default())
            .unwrap();
        assert_eq!(plan.target, Target::Path("/home/bry/GIS".into()));
        assert_eq!(
            plan.action,
            LaunchAction::Spawn {
                argv: vec![
                    "matcha-files".into(),
                    "--view=columns".into(),
                    "/home/bry/GIS".into()
                ]
            }
        );
        let bad = LaunchRequest { target: Target::Favorite("nope".into()), ..request };
        assert_eq!(
            plan_launch(&bad, &RunningState::default(), &favorites(), &ViewState::default()),
            Err(LaunchError::UnknownFavorite("nope".into()))
        );
    }

    #[test]
    fn reveal_reuses_parent_window() {
        let running = RunningState {
            windows: vec![WindowState {
                id: 3,
                target_key: Target::Path("/home/bry/GIS".into()).key(),
                focused: true,
            }],
        };
        let request = LaunchRequest {
            trigger: Trigger::Cli,
            target: Target::Reveal("/home/bry/GIS/survey.geojson".into()),
            new_window: false,
            view: None,
        };
        let plan = plan_launch(&request, &running, &favorites(), &ViewState::default()).unwrap();
        assert_eq!(
            plan.action,
            LaunchAction::Reveal { window_id: 3, path: "/home/bry/GIS/survey.geojson".into() }
        );
    }

    #[test]
    fn pin_is_shortcut_dedupe_and_unpin_never_touches_file() {
        let mut favs = favorites();
        let again = favs.pin(Favorite {
            id: "pictures-2".into(),
            label: "Pictures".into(),
            target: Target::Path("/home/bry/Pictures".into()),
            kind: FavoriteKind::Folder,
        });
        assert_eq!(again, PinOutcome::AlreadyPinned { index: 0 });
        let removed = favs.unpin("gis").unwrap();
        assert_eq!(removed.target, Target::Path("/home/bry/GIS".into()));
        assert!(favs.get("gis").is_none());
        assert!(favs.reorder("pictures", 0));
    }

    #[test]
    fn drop_geometry_is_the_verb_pin_edge_move_center() {
        let pin = resolve_drop(
            DropSource::Files, DropTarget::FavoriteFolder, DropZone::Edge,
            false, false, "GIS", 1,
        );
        assert_eq!(pin.verb, DropVerb::Pin);
        assert_eq!(pin.gtk_action, GtkAction::Link);
        assert_eq!(pin.ghost_label, "Pin to Favorites");

        let mv = resolve_drop(
            DropSource::Files, DropTarget::FavoriteFolder, DropZone::Center,
            false, false, "GIS", 1,
        );
        assert_eq!(mv.verb, DropVerb::MoveInto);
        assert_eq!(mv.gtk_action, GtkAction::Move);
        assert_eq!(mv.ghost_label, "Move into GIS");

        let copy = resolve_drop(
            DropSource::Files, DropTarget::SidebarFolder, DropZone::Center,
            true, false, "Pictures", 2,
        );
        assert_eq!(copy.verb, DropVerb::CopyInto);
        assert_eq!(copy.ghost_label, "Copy into Pictures");
    }

    #[test]
    fn pin_tag_reorder_never_negotiate_move_in_any_combination() {
        // The Hermes GTK LINK fix, encoded: if this ever fails, a pin
        // drop can delete the original file.
        assert!(HERMES_GTK_LINK_PIN_FIX_OWED);
        for source in [DropSource::Files, DropSource::PinnedRow] {
            for target in [
                DropTarget::FavoritesSection,
                DropTarget::FavoriteFolder,
                DropTarget::FavoriteFile,
                DropTarget::SidebarFolder,
                DropTarget::TagRow,
                DropTarget::TrashRow,
            ] {
                for zone in [DropZone::Edge, DropZone::Center] {
                    for ctrl in [false, true] {
                        for cross in [false, true] {
                            let d = resolve_drop(source, target, zone, ctrl, cross, "GIS", 1);
                            if matches!(d.verb, DropVerb::Pin | DropVerb::AddTag | DropVerb::Reorder) {
                                assert_eq!(d.gtk_action, GtkAction::Link, "{source:?} {target:?} {zone:?}");
                            }
                            if d.verb == DropVerb::Invalid {
                                assert_eq!(d.gtk_action, GtkAction::None);
                                assert!(d.ghost_label.is_empty());
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn pinned_rows_only_reorder_and_files_cannot_move_into_files() {
        let nest = resolve_drop(
            DropSource::PinnedRow, DropTarget::SidebarFolder, DropZone::Center,
            false, false, "Documents", 1,
        );
        assert_eq!(nest.verb, DropVerb::Invalid);
        let into_file = resolve_drop(
            DropSource::Files, DropTarget::FavoriteFile, DropZone::Center,
            false, false, "notes.txt", 1,
        );
        assert_eq!(into_file.verb, DropVerb::Invalid);
        let trash = resolve_drop(
            DropSource::Files, DropTarget::TrashRow, DropZone::Center,
            false, false, "Trash", 3,
        );
        assert_eq!(trash.ghost_label, "Move 3 to Trash");
    }
}
