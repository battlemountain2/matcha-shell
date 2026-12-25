//! Control registry for the Settings window: 37 controls on 4 pages.
//!
//! IDs, titles, and keywords intentionally match `settings/src/registry.rs`
//! (the config core) so search landings and saved state mean the same thing
//! in both crates. This crate mirrors the concepts instead of depending on
//! the config core while the two pieces are built in parallel; the
//! integrator should dedupe to one registry (see README). IDs are stable:
//! titles may change, IDs never do.
//!
//! Icon rule: `tile` names a Matcha-owned tile in [`crate::tiles`] and
//! exists only for Matcha-owned surfaces. Existing apps keep their real
//! icons resolved by the shell; nothing here redraws them.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Toggle,
    Segmented,
    Select,
    Stepper,
    Checklist,
    Action,
    Info,
}

#[derive(Clone, Copy, Debug)]
pub struct Page {
    pub id: &'static str,
    pub title: &'static str,
    /// Sidebar group id.
    pub group: &'static str,
    pub group_title: &'static str,
    /// Matcha-owned tile id (see `tiles::TILES`).
    pub tile: &'static str,
}

pub const PAGES: &[Page] = &[
    Page { id: "appearance", title: "Appearance", group: "personal", group_title: "Personal", tile: "appearance" },
    Page { id: "wallpaper", title: "Wallpaper", group: "personal", group_title: "Personal", tile: "wallpaper" },
    Page { id: "launcher", title: "Launcher", group: "shell", group_title: "Shell", tile: "launcher" },
    Page { id: "plugins", title: "Plugins", group: "extensions", group_title: "Extensions", tile: "plugins" },
];

pub fn page(id: &str) -> Option<&'static Page> {
    PAGES.iter().find(|p| p.id == id)
}

/// Sidebar groups in display order: (id, title).
pub const GROUPS: &[(&str, &str)] = &[
    ("personal", "Personal"),
    ("shell", "Shell"),
    ("extensions", "Extensions"),
];

#[derive(Clone, Copy, Debug)]
pub struct Control {
    /// Stable ID, e.g. "appearance.solid_background". Never rename.
    pub id: &'static str,
    pub page: &'static str,
    /// Section heading on the page, e.g. "Surface".
    pub section: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    /// Extra search terms (synonyms people actually type).
    pub keywords: &'static [&'static str],
    pub kind: Kind,
    /// Lives in the page More menu instead of the main list. Still
    /// searchable; landing on it opens the More menu first.
    pub more: bool,
    pub destructive: bool,
    /// Non-empty when visible but not editable, with the reason shown
    /// under it. Search still finds it.
    pub disabled_reason: &'static str,
}

const fn c(
    id: &'static str,
    page: &'static str,
    section: &'static str,
    title: &'static str,
    subtitle: &'static str,
    keywords: &'static [&'static str],
    kind: Kind,
) -> Control {
    Control {
        id,
        page,
        section,
        title,
        subtitle,
        keywords,
        kind,
        more: false,
        destructive: false,
        disabled_reason: "",
    }
}

pub const CONTROLS: &[Control] = &[
    // ---- Appearance ----
    c("appearance.mode", "appearance", "Theme", "Mode",
      "Dark first; light follows once dark is stable",
      &["dark", "light", "theme", "night"], Kind::Segmented),
    c("appearance.accent", "appearance", "Theme", "Accent color",
      "Used for selection, toggles, and focus",
      &["color", "highlight", "tint"], Kind::Select),
    c("appearance.solid_background", "appearance", "Surface", "Solid background",
      "Opaque surfaces instead of frosted glass",
      &["opacity", "transparent", "transparency", "blur", "frosted", "glass", "opaque"],
      Kind::Toggle),
    Control {
        disabled_reason: "Fixed at 68%. Turn on Solid background for opaque surfaces.",
        ..c("appearance.frosted_opacity", "appearance", "Surface", "Frosted opacity",
            "How much wallpaper shows through shell surfaces",
            &["opacity", "transparent", "transparency", "blur", "68", "glass"],
            Kind::Info)
    },
    c("appearance.menu_bar", "appearance", "Surface", "Menu bar",
      "Clear shows the wallpaper through the top bar",
      &["top bar", "transparent", "panel", "header"], Kind::Segmented),
    Control {
        more: true,
        destructive: true,
        ..c("appearance.reset", "appearance", "More", "Reset Appearance…",
            "Back to dark, frosted 68%, clear menu bar, matcha accent",
            &["default", "restore", "undo"], Kind::Action)
    },
    Control {
        more: true,
        ..c("appearance.export", "appearance", "More", "Export settings…",
            "Save the current settings.toml to a file",
            &["backup", "save", "share"], Kind::Action)
    },
    // ---- Wallpaper ----
    c("wallpaper.tint_shell_first", "wallpaper", "Tint", "Tint shell from wallpaper",
      "Shell surfaces take their color from the wallpaper first",
      &["color", "theme", "accent", "match"], Kind::Toggle),
    c("wallpaper.auto_apply_templates", "wallpaper", "App templates", "Apply templates automatically",
      "Per-app templates below re-apply when the wallpaper changes",
      &["auto", "theme", "apps"], Kind::Toggle),
    c("wallpaper.template.files", "wallpaper", "App templates", "Files template",
      "Tint Files from the wallpaper",
      &["files", "finder", "hermes"], Kind::Toggle),
    c("wallpaper.template.settings", "wallpaper", "App templates", "Settings template",
      "Tint Settings from the wallpaper",
      &["settings"], Kind::Toggle),
    c("wallpaper.template.launcher", "wallpaper", "App templates", "Launcher template",
      "Tint the launcher from the wallpaper",
      &["launcher"], Kind::Toggle),
    c("wallpaper.template.control_center", "wallpaper", "App templates", "Control Center template",
      "Tint Control Center from the wallpaper",
      &["control center", "toggles"], Kind::Toggle),
    c("wallpaper.template.artcraft", "wallpaper", "App templates", "ArtCraft template",
      "Tint ArtCraft apps from the wallpaper",
      &["artcraft", "wordcraft", "pdfcraft"], Kind::Toggle),
    Control {
        more: true,
        destructive: true,
        ..c("wallpaper.reset", "wallpaper", "More", "Reset Wallpaper…",
            "Shell tint on, templates back to defaults",
            &["default", "restore"], Kind::Action)
    },
    // ---- Launcher ----
    c("launcher.density", "launcher", "Layout", "Density",
      "Airy shows two lines per result; Dense fits more on screen",
      &["airy", "dense", "compact", "comfortable", "rows", "spacing"],
      Kind::Segmented),
    c("launcher.favorites", "launcher", "Layout", "Show favorites",
      "Pinned apps at the top of the launcher",
      &["pinned", "pins", "favorite apps"], Kind::Toggle),
    c("launcher.favorites_limit", "launcher", "Layout", "Favorites shown",
      "How many pinned apps fit in the row",
      &["pinned", "count", "limit"], Kind::Stepper),
    c("launcher.sensitivity", "launcher", "Search", "Root Search Sensitivity",
      "High shows fewer, tighter results; Low shows more matches",
      &["sensitivity", "results", "matching", "fuzzy"], Kind::Segmented),
    c("launcher.widgets", "launcher", "Layout", "Show widgets",
      "CPU, calendar, weather, and media cards on the root screen",
      &["widgets", "cpu", "weather", "calendar", "media"], Kind::Toggle),
    c("launcher.calendar_private_url", "launcher", "Calendar", "Private ICS URL",
      "Paste a secret https:// or webcal:// calendar URL (stored 0600, redacted)",
      &["calendar", "ics", "ical", "webcal", "url", "private", "feed", "subscribe", "paste"],
      Kind::Action),
    c("launcher.calendar_private_url_clear", "launcher", "Calendar", "Remove Private ICS URL",
      "Delete the stored private calendar URL and its local cache",
      &["calendar", "ics", "remove", "clear", "disconnect", "delete"],
      Kind::Action),
    c("launcher.include_files", "launcher", "Customize Search", "Include Files in Root Search",
      "Files appear beside apps and commands",
      &["files", "search", "root"], Kind::Toggle),
    c("launcher.include_file_content", "launcher", "Customize Search", "Include File Content in Root Search",
      "Search inside documents; Personal is always excluded",
      &["content", "full text", "documents"], Kind::Toggle),
    c("launcher.include_contacts", "launcher", "Customize Search", "Include Contacts in Root Search",
      "People appear beside apps and commands",
      &["contacts", "people"], Kind::Toggle),
    c("launcher.history_reset", "launcher", "Search", "Search History",
      "Clear recent searches restored with the up arrow",
      &["history", "reset", "clear", "recent"], Kind::Action),
    c("launcher.fallbacks", "launcher", "Fallback Commands", "Fallback Commands",
      "Add, remove, and reorder fallback commands",
      &["fallback", "web search", "define", "snippets"], Kind::Action),
    c("launcher.shortcut", "launcher", "Keyboard", "Open launcher",
      "Mod is the Super key",
      &["shortcut", "hotkey", "mod+k", "keybind", "super"], Kind::Info),
    c("launcher.shortcut_hint", "launcher", "Keyboard", "Shortcut hint",
      "Quiet Mod+K hint on the launcher first screen only",
      &["hint", "ctrl+k", "footer"], Kind::Toggle),
    Control {
        more: true,
        ..c("launcher.reorder_providers", "launcher", "More", "Reorder result providers…",
            "Apps, files, calculator, translate, plugins",
            &["order", "providers", "results"], Kind::Action)
    },
    Control {
        more: true,
        ..c("launcher.clear_recents", "launcher", "More", "Clear recents…",
            "Forget recently opened apps and files",
            &["history", "recent", "forget"], Kind::Action)
    },
    Control {
        more: true,
        destructive: true,
        ..c("launcher.reset", "launcher", "More", "Reset Launcher…",
            "Airy density, favorites on, Mod+K",
            &["default", "restore"], Kind::Action)
    },
    // ---- Plugins ----
    Control {
        disabled_reason: "Locked on. Plugins run on this machine only.",
        ..c("plugins.local_only", "plugins", "Safety", "Local only",
            "No plugin can reach the network, files, or a shell",
            &["network", "sandbox", "permissions", "safety", "offline"],
            Kind::Toggle)
    },
    c("plugins.clipboard_history.enabled", "plugins", "Installed", "Clipboard History",
      "Search past copies from the launcher",
      &["clipboard", "history", "paste"], Kind::Toggle),
    c("plugins.clipboard_history.permissions", "plugins", "Installed", "Clipboard History permissions",
      "What this plugin is allowed to touch",
      &["clipboard", "permissions", "allow", "access"], Kind::Checklist),
    Control {
        more: true,
        ..c("plugins.open_folder", "plugins", "More", "Open plugins folder…",
            "Local plugin packages live here",
            &["folder", "install", "files"], Kind::Action)
    },
    Control {
        more: true,
        destructive: true,
        ..c("plugins.reset", "plugins", "More", "Reset Plugins…",
            "Disable every plugin and clear granted permissions",
            &["default", "restore", "disable all"], Kind::Action)
    },
];

pub fn control(id: &str) -> Option<&'static Control> {
    CONTROLS.iter().find(|c| c.id == id)
}

pub fn controls_on(page_id: &str) -> Vec<&'static Control> {
    CONTROLS.iter().filter(|c| c.page == page_id).collect()
}

/// "Appearance › Surface" path shown under search results.
pub fn path_of(control: &Control) -> String {
    let page_title = page(control.page).map(|p| p.title).unwrap_or(control.page);
    if control.more {
        format!("{page_title} › More")
    } else {
        format!("{page_title} › {}", control.section)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn exactly_37_controls_unique_ids() {
        assert_eq!(CONTROLS.len(), 37);
        let ids: HashSet<_> = CONTROLS.iter().map(|c| c.id).collect();
        assert_eq!(ids.len(), 37);
    }

    #[test]
    fn every_control_page_and_tile_resolves() {
        for c in CONTROLS {
            assert!(page(c.page).is_some(), "{}", c.id);
        }
        for p in PAGES {
            assert!(crate::tiles::tile(p.tile).is_some(), "{}", p.id);
            assert!(GROUPS.iter().any(|(g, _)| *g == p.group));
            assert!(!controls_on(p.id).is_empty());
        }
    }

    #[test]
    fn opacity_is_info_only_no_picker_control() {
        // The 0.62 frost is a fact, not a slider: its control is Info and
        // disabled with the reason pointing at the Solid toggle.
        let c = control("appearance.frosted_opacity").unwrap();
        assert_eq!(c.kind, Kind::Info);
        assert!(c.disabled_reason.contains("68%"));
        assert!(c.disabled_reason.contains("Solid"));
        // No control anywhere is a free-form opacity picker.
        assert!(CONTROLS.iter().all(|c| !c.title.to_lowercase().contains("slider")));
    }
}
