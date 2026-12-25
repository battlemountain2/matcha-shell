//! Stable control-ID registry: the single list search, rendering, and the
//! future GTK front end all read. IDs never change once shipped; titles may.
//!
//! Icon rule: `icon` names a Matcha-owned tile in `assets/icons/` and exists
//! only for Matcha-owned surfaces. Existing apps keep their real/Breeze icons
//! resolved by the shell; nothing here redraws them.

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

impl Kind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Kind::Toggle => "toggle",
            Kind::Segmented => "segmented",
            Kind::Select => "select",
            Kind::Stepper => "stepper",
            Kind::Checklist => "checklist",
            Kind::Action => "action",
            Kind::Info => "info",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Page {
    pub id: &'static str,
    pub title: &'static str,
    /// Sidebar group id (see config::SIDEBAR_GROUPS).
    pub group: &'static str,
    pub group_title: &'static str,
    /// Matcha-owned tile name in assets/icons/.
    pub icon: &'static str,
}

pub const PAGES: &[Page] = &[
    Page { id: "appearance", title: "Appearance", group: "personal", group_title: "Personal", icon: "appearance" },
    Page { id: "wallpaper", title: "Wallpaper", group: "personal", group_title: "Personal", icon: "wallpaper" },
    Page { id: "launcher", title: "Launcher", group: "shell", group_title: "Shell", icon: "launcher" },
    Page { id: "plugins", title: "Plugins", group: "extensions", group_title: "Extensions", icon: "plugins" },
];

pub fn page(id: &str) -> Option<&'static Page> {
    PAGES.iter().find(|p| p.id == id)
}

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
    /// Config key this control writes, e.g. "appearance.solid_background".
    /// Empty for actions/info that write nothing.
    pub config_key: &'static str,
    /// Lives in the page More menu instead of the main list. Still searchable;
    /// landing on it opens the More menu first.
    pub more: bool,
    pub destructive: bool,
    /// Non-empty when the control is visible but not editable, with the reason
    /// shown under it. Search still finds it.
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
    config_key: &'static str,
) -> Control {
    Control {
        id,
        page,
        section,
        title,
        subtitle,
        keywords,
        kind,
        config_key,
        more: false,
        destructive: false,
        disabled_reason: "",
    }
}

pub const CONTROLS: &[Control] = &[
    // ---- Appearance ----
    c("appearance.mode", "appearance", "Theme", "Mode",
      "Dark first; light follows once dark is stable",
      &["dark", "light", "theme", "night"], Kind::Segmented, "appearance.mode"),
    c("appearance.accent", "appearance", "Theme", "Accent color",
      "Used for selection, toggles, and focus",
      &["color", "highlight", "tint"], Kind::Select, "appearance.accent"),
    c("appearance.solid_background", "appearance", "Surface", "Solid background",
      "Opaque surfaces instead of frosted glass",
      &["opacity", "transparent", "transparency", "blur", "frosted", "glass", "opaque"],
      Kind::Toggle, "appearance.solid_background"),
    Control {
        disabled_reason: "Fixed at 68%. Turn on Solid background for opaque surfaces.",
        ..c("appearance.frosted_opacity", "appearance", "Surface", "Frosted opacity",
            "How much wallpaper shows through shell surfaces",
            &["opacity", "transparent", "transparency", "blur", "68", "glass"],
            Kind::Info, "appearance.frosted_opacity")
    },
    c("appearance.menu_bar", "appearance", "Surface", "Menu bar",
      "Clear shows the wallpaper through the top bar",
      &["top bar", "transparent", "panel", "header"], Kind::Segmented, "appearance.menu_bar"),
    Control {
        more: true,
        destructive: true,
        ..c("appearance.reset", "appearance", "More", "Reset Appearance…",
            "Back to dark, frosted 68%, clear menu bar, matcha accent",
            &["default", "restore", "undo"], Kind::Action, "")
    },
    Control {
        more: true,
        ..c("appearance.export", "appearance", "More", "Export settings…",
            "Save the current settings.toml to a file",
            &["backup", "save", "share"], Kind::Action, "")
    },
    // ---- Wallpaper ----
    c("wallpaper.tint_shell_first", "wallpaper", "Tint", "Tint shell from wallpaper",
      "Shell surfaces take their color from the wallpaper first",
      &["color", "theme", "accent", "match"], Kind::Toggle, "wallpaper.tint_shell_first"),
    c("wallpaper.auto_apply_templates", "wallpaper", "App templates", "Apply templates automatically",
      "Per-app templates below re-apply when the wallpaper changes",
      &["auto", "theme", "apps"], Kind::Toggle, "wallpaper.auto_apply_templates"),
    c("wallpaper.template.files", "wallpaper", "App templates", "Files template",
      "Tint Files from the wallpaper",
      &["files", "finder", "hermes"], Kind::Toggle, "wallpaper.templates.files"),
    c("wallpaper.template.settings", "wallpaper", "App templates", "Settings template",
      "Tint Settings from the wallpaper",
      &["settings"], Kind::Toggle, "wallpaper.templates.settings"),
    c("wallpaper.template.launcher", "wallpaper", "App templates", "Launcher template",
      "Tint the launcher from the wallpaper",
      &["launcher"], Kind::Toggle, "wallpaper.templates.launcher"),
    c("wallpaper.template.control_center", "wallpaper", "App templates", "Control Center template",
      "Tint Control Center from the wallpaper",
      &["control center", "toggles"], Kind::Toggle, "wallpaper.templates.control-center"),
    c("wallpaper.template.artcraft", "wallpaper", "App templates", "ArtCraft template",
      "Tint ArtCraft apps from the wallpaper",
      &["artcraft", "wordcraft", "pdfcraft"], Kind::Toggle, "wallpaper.templates.artcraft"),
    Control {
        more: true,
        destructive: true,
        ..c("wallpaper.reset", "wallpaper", "More", "Reset Wallpaper…",
            "Shell tint on, templates back to defaults",
            &["default", "restore"], Kind::Action, "")
    },
    // ---- Launcher ----
    c("launcher.density", "launcher", "Layout", "Density",
      "Airy shows two lines per result; Dense fits more on screen",
      &["airy", "dense", "compact", "comfortable", "rows", "spacing"],
      Kind::Segmented, "launcher.density"),
    c("launcher.favorites", "launcher", "Layout", "Show favorites",
      "Pinned apps at the top of the launcher",
      &["pinned", "pins", "favorite apps"], Kind::Toggle, "launcher.favorites"),
    c("launcher.favorites_limit", "launcher", "Layout", "Favorites shown",
      "How many pinned apps fit in the row",
      &["pinned", "count", "limit"], Kind::Stepper, "launcher.favorites_limit"),
    c("launcher.shortcut", "launcher", "Keyboard", "Open launcher",
      "Mod is the Super key",
      &["shortcut", "hotkey", "mod+k", "keybind", "super"], Kind::Info, "launcher.shortcut"),
    c("launcher.shortcut_hint", "launcher", "Keyboard", "Shortcut hint",
      "Quiet Mod+K hint on the launcher first screen only",
      &["hint", "ctrl+k", "footer"], Kind::Toggle, "launcher.shortcut_hint"),
    Control {
        more: true,
        ..c("launcher.reorder_providers", "launcher", "More", "Reorder result providers…",
            "Apps, files, calculator, translate, plugins",
            &["order", "providers", "results"], Kind::Action, "")
    },
    Control {
        more: true,
        ..c("launcher.clear_recents", "launcher", "More", "Clear recents…",
            "Forget recently opened apps and files",
            &["history", "recent", "forget"], Kind::Action, "")
    },
    Control {
        more: true,
        destructive: true,
        ..c("launcher.reset", "launcher", "More", "Reset Launcher…",
            "Airy density, favorites on, Mod+K",
            &["default", "restore"], Kind::Action, "")
    },
    // ---- Plugins ----
    Control {
        disabled_reason: "Locked on. Plugins run on this machine only.",
        ..c("plugins.local_only", "plugins", "Safety", "Local only",
            "No plugin can reach the network, files, or a shell",
            &["network", "sandbox", "permissions", "safety", "offline"],
            Kind::Toggle, "plugins.local_only")
    },
    c("plugins.clipboard_history.enabled", "plugins", "Installed", "Clipboard History",
      "Search past copies from the launcher",
      &["clipboard", "history", "paste"], Kind::Toggle, "plugins.clipboard-history.enabled"),
    c("plugins.clipboard_history.permissions", "plugins", "Installed", "Clipboard History permissions",
      "What this plugin is allowed to touch",
      &["clipboard", "permissions", "allow", "access"], Kind::Checklist,
      "plugins.clipboard-history.permissions"),
    Control {
        more: true,
        ..c("plugins.open_folder", "plugins", "More", "Open plugins folder…",
            "Local plugin packages live here",
            &["folder", "install", "files"], Kind::Action, "")
    },
    Control {
        more: true,
        destructive: true,
        ..c("plugins.reset", "plugins", "More", "Reset Plugins…",
            "Disable every plugin and clear granted permissions",
            &["default", "restore", "disable all"], Kind::Action, "")
    },
];

pub fn control(id: &str) -> Option<&'static Control> {
    CONTROLS.iter().find(|c| c.id == id)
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
