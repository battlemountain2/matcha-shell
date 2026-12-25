//! Config schema, locked defaults, validation, TOML persistence.
//!
//! Locked product decisions encoded here (changing one is a product call,
//! not a refactor):
//! - Frosted surfaces are fixed at 0.62 opacity (Raycast calibration, polish round; was 0.76 / 0.88). There is no opacity picker;
//!   the escape hatch is the Solid background toggle. A hand-edited opacity
//!   other than 0.62 is rejected (legacy 0.88 / 0.76 normalize to 0.62), not clamped.
//! - Menu bar is clear by default. Launcher density is Airy by default.
//! - Dark first; light is accepted by the schema but unproven in the shell.
//! - Plugins are local-only. `local_only = false` is rejected outright.
//! - Launcher shortcut is Mod+K by default (Mod = Super on Umbriel).

use crate::toml::{self, Document, Value};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

pub const SCHEMA_VERSION: i64 = 1;
pub const FROSTED_OPACITY: f64 = 0.68;
/// Pre-calibration values; accepted on load and normalized.
pub const LEGACY_FROSTED_OPACITY: f64 = 0.88;
pub const LEGACY_FROSTED_OPACITY_76: f64 = 0.76;
pub const TEMPLATE_APPS: &[&str] = &["files", "settings", "launcher", "control-center", "artcraft"];
pub const SIDEBAR_GROUPS: &[&str] = &["personal", "shell", "extensions"];
/// The complete plugin permission allowlist. Anything else (network,
/// filesystem, shell, ...) is rejected at load time, not at runtime.
pub const PLUGIN_PERMISSIONS: &[&str] = &[
    "launcher.results",
    "clipboard.read",
    "clipboard.write",
    "notifications.send",
    "menu-bar.extra",
    "control-center.tile",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Dark,
    Light,
}
impl Mode {
    pub fn as_str(&self) -> &'static str {
        match self { Mode::Dark => "dark", Mode::Light => "light" }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuBar {
    Clear,
    Frosted,
    Solid,
}
impl MenuBar {
    pub fn as_str(&self) -> &'static str {
        match self { MenuBar::Clear => "clear", MenuBar::Frosted => "frosted", MenuBar::Solid => "solid" }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Density {
    Airy,
    Dense,
}
impl Density {
    pub fn as_str(&self) -> &'static str {
        match self { Density::Airy => "airy", Density::Dense => "dense" }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accent {
    Matcha,
    Blue,
    Purple,
    Orange,
    Pink,
    Graphite,
}
impl Accent {
    pub fn as_str(&self) -> &'static str {
        match self {
            Accent::Matcha => "matcha",
            Accent::Blue => "blue",
            Accent::Purple => "purple",
            Accent::Orange => "orange",
            Accent::Pink => "pink",
            Accent::Graphite => "graphite",
        }
    }
    pub fn hex(&self) -> &'static str {
        match self {
            Accent::Matcha => "#7fb069",
            Accent::Blue => "#5b8def",
            Accent::Purple => "#9b7ede",
            Accent::Orange => "#e08a4c",
            Accent::Pink => "#e07a9b",
            Accent::Graphite => "#9a9a9a",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plugin {
    pub enabled: bool,
    pub permissions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub version: i64,
    // appearance
    pub mode: Mode,
    pub solid_background: bool,
    pub frosted_opacity: f64,
    pub menu_bar: MenuBar,
    pub accent: Accent,
    // launcher
    pub density: Density,
    pub favorites: bool,
    pub favorites_limit: i64,
    pub shortcut: String,
    pub shortcut_hint: bool,
    // wallpaper
    pub tint_shell_first: bool,
    pub auto_apply_templates: bool,
    pub templates: BTreeMap<String, bool>,
    // plugins
    pub local_only: bool,
    pub plugins: BTreeMap<String, Plugin>,
    // ui state (persisted so the window reopens as left)
    pub sidebar_collapsed: bool,
    pub collapsed_groups: Vec<String>,
    pub last_page: String,
}

impl Default for Config {
    fn default() -> Self {
        let mut templates = BTreeMap::new();
        for app in TEMPLATE_APPS {
            templates.insert(app.to_string(), *app != "artcraft");
        }
        let mut plugins = BTreeMap::new();
        plugins.insert(
            "clipboard-history".to_string(),
            Plugin {
                enabled: false,
                permissions: vec!["clipboard.read".into(), "launcher.results".into()],
            },
        );
        Config {
            version: SCHEMA_VERSION,
            mode: Mode::Dark,
            solid_background: false,
            frosted_opacity: FROSTED_OPACITY,
            menu_bar: MenuBar::Clear,
            accent: Accent::Matcha,
            density: Density::Airy,
            favorites: true,
            favorites_limit: 6,
            shortcut: "mod+k".into(),
            shortcut_hint: true,
            tint_shell_first: true,
            auto_apply_templates: true,
            templates,
            local_only: true,
            plugins,
            sidebar_collapsed: false,
            collapsed_groups: Vec::new(),
            last_page: "appearance".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConfigError(pub String);
impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
impl std::error::Error for ConfigError {}

fn bad(msg: impl Into<String>) -> ConfigError {
    ConfigError(msg.into())
}

/// Default config location the daemon/shell must read:
/// `$XDG_CONFIG_HOME/matcha/settings.toml`, falling back to
/// `~/.config/matcha/settings.toml`.
pub fn default_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("matcha/settings.toml");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".config/matcha/settings.toml")
}

impl Config {
    /// Effective surface opacity the shell renders: solid wins, else fixed frost.
    pub fn effective_opacity(&self) -> f64 {
        if self.solid_background { 1.0 } else { self.frosted_opacity }
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.version != SCHEMA_VERSION {
            return Err(bad(format!(
                "version = {} is not supported (expected {SCHEMA_VERSION})",
                self.version
            )));
        }
        if (self.frosted_opacity - FROSTED_OPACITY).abs() > f64::EPSILON {
            return Err(bad(format!(
                "appearance.frosted_opacity = {} rejected: frosted opacity is fixed at \
                 {FROSTED_OPACITY}; use appearance.solid_background = true for opaque surfaces",
                self.frosted_opacity
            )));
        }
        if !(1..=12).contains(&self.favorites_limit) {
            return Err(bad(format!(
                "launcher.favorites_limit = {} out of range 1..=12",
                self.favorites_limit
            )));
        }
        if !valid_shortcut(&self.shortcut) {
            return Err(bad(format!(
                "launcher.shortcut = {:?} rejected: expected mod+<key>, e.g. \"mod+k\"",
                self.shortcut
            )));
        }
        if !self.local_only {
            return Err(bad(
                "plugins.local_only = false rejected: Matcha plugins are local-only",
            ));
        }
        for app in self.templates.keys() {
            if !TEMPLATE_APPS.contains(&app.as_str()) {
                return Err(bad(format!(
                    "wallpaper.templates.{app} rejected: unknown app (known: {})",
                    TEMPLATE_APPS.join(", ")
                )));
            }
        }
        for (name, plugin) in &self.plugins {
            if !valid_slug(name) {
                return Err(bad(format!("plugin name {name:?} rejected: use lowercase slug")));
            }
            let mut seen: Vec<&str> = Vec::new();
            for perm in &plugin.permissions {
                if !PLUGIN_PERMISSIONS.contains(&perm.as_str()) {
                    return Err(bad(format!(
                        "plugin {name:?} permission {perm:?} rejected: not in allowlist ({})",
                        PLUGIN_PERMISSIONS.join(", ")
                    )));
                }
                if seen.contains(&perm.as_str()) {
                    return Err(bad(format!("plugin {name:?} lists permission {perm:?} twice")));
                }
                seen.push(perm);
            }
        }
        let mut seen_groups: Vec<&str> = Vec::new();
        for group in &self.collapsed_groups {
            if !SIDEBAR_GROUPS.contains(&group.as_str()) {
                return Err(bad(format!(
                    "ui.collapsed_groups entry {group:?} rejected: unknown group (known: {})",
                    SIDEBAR_GROUPS.join(", ")
                )));
            }
            if seen_groups.contains(&group.as_str()) {
                return Err(bad(format!("ui.collapsed_groups lists {group:?} twice")));
            }
            seen_groups.push(group);
        }
        if !crate::registry::PAGES.iter().any(|p| p.id == self.last_page) {
            return Err(bad(format!("ui.last_page = {:?} rejected: unknown page", self.last_page)));
        }
        Ok(())
    }

    pub fn to_toml(&self) -> String {
        let mut s = String::new();
        s.push_str("# Matcha Settings. Hand-edits are validated; invalid values are rejected.\n");
        s.push_str(&format!("version = {}\n\n", self.version));
        s.push_str("[appearance]\n");
        s.push_str(&format!("mode = {}\n", toml::escape_string(self.mode.as_str())));
        s.push_str(&format!("solid_background = {}\n", self.solid_background));
        s.push_str(&format!(
            "frosted_opacity = {} # fixed; use solid_background for opaque\n",
            toml::format_value(&Value::Float(self.frosted_opacity))
        ));
        s.push_str(&format!("menu_bar = {}\n", toml::escape_string(self.menu_bar.as_str())));
        s.push_str(&format!("accent = {}\n\n", toml::escape_string(self.accent.as_str())));
        s.push_str("[launcher]\n");
        s.push_str(&format!("density = {}\n", toml::escape_string(self.density.as_str())));
        s.push_str(&format!("favorites = {}\n", self.favorites));
        s.push_str(&format!("favorites_limit = {}\n", self.favorites_limit));
        s.push_str(&format!("shortcut = {}\n", toml::escape_string(&self.shortcut)));
        s.push_str(&format!("shortcut_hint = {}\n\n", self.shortcut_hint));
        s.push_str("[wallpaper]\n");
        s.push_str(&format!("tint_shell_first = {}\n", self.tint_shell_first));
        s.push_str(&format!("auto_apply_templates = {}\n\n", self.auto_apply_templates));
        s.push_str("[wallpaper.templates]\n");
        for app in TEMPLATE_APPS {
            let on = self.templates.get(*app).copied().unwrap_or(false);
            s.push_str(&format!("{app} = {on}\n"));
        }
        s.push_str("\n[plugins]\n");
        s.push_str(&format!("local_only = {} # locked on\n", self.local_only));
        for (name, plugin) in &self.plugins {
            s.push_str(&format!("\n[plugins.{name}]\n"));
            s.push_str(&format!("enabled = {}\n", plugin.enabled));
            s.push_str(&format!(
                "permissions = {}\n",
                toml::format_value(&Value::StrArray(plugin.permissions.clone()))
            ));
        }
        s.push_str("\n[ui]\n");
        s.push_str(&format!("sidebar_collapsed = {}\n", self.sidebar_collapsed));
        s.push_str(&format!(
            "collapsed_groups = {}\n",
            toml::format_value(&Value::StrArray(self.collapsed_groups.clone()))
        ));
        s.push_str(&format!("last_page = {}\n", toml::escape_string(&self.last_page)));
        s
    }

    /// Parse + validate. Missing keys fall back to defaults (partial files are
    /// fine); unknown keys/sections and invalid values are errors. On error
    /// nothing is applied: callers keep the previous config.
    pub fn from_toml(src: &str) -> Result<Config, ConfigError> {
        let doc = toml::parse(src).map_err(|e| bad(e.to_string()))?;
        check_empty_sections(&doc)?;
        let mut cfg = Config::default();
        // Start from empty plugin/template sets only if the file mentions them,
        // so a partial file does not silently drop defaults it never named.
        let mentions_plugins = doc.keys().any(|k| k.starts_with("plugins."));
        if mentions_plugins {
            cfg.plugins.clear();
        }
        for (section, table) in &doc {
            for (key, (value, line)) in table {
                apply(&mut cfg, section, key, value)
                    .map_err(|e| bad(format!("line {line}: {}", e.0)))?;
            }
        }
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn load(path: &Path) -> Result<Config, ConfigError> {
        let src = std::fs::read_to_string(path)
            .map_err(|e| bad(format!("cannot read {}: {e}", path.display())))?;
        Config::from_toml(&src)
    }

    /// Missing file means first run: defaults, not an error.
    pub fn load_or_default(path: &Path) -> Result<Config, ConfigError> {
        if path.exists() {
            Config::load(path)
        } else {
            Ok(Config::default())
        }
    }

    /// Atomic save: write a sibling temp file, fsync, rename over the target.
    /// A crash mid-save leaves either the old or the new file, never a torn one.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        self.validate()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| bad(format!("cannot create {}: {e}", parent.display())))?;
        }
        let tmp = path.with_extension("toml.tmp");
        {
            use std::io::Write;
            let mut file = std::fs::File::create(&tmp)
                .map_err(|e| bad(format!("cannot write {}: {e}", tmp.display())))?;
            file.write_all(self.to_toml().as_bytes())
                .and_then(|()| file.sync_all())
                .map_err(|e| bad(format!("cannot write {}: {e}", tmp.display())))?;
        }
        std::fs::rename(&tmp, path)
            .map_err(|e| bad(format!("cannot rename {} -> {}: {e}", tmp.display(), path.display())))?;
        // Sync the directory so the rename itself survives a crash.
        if let Some(parent) = path.parent() {
            if let Ok(dir) = std::fs::File::open(parent) {
                let _ = dir.sync_all();
            }
        }
        Ok(())
    }
}

fn valid_slug(s: &str) -> bool {
    !s.is_empty()
        && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !s.starts_with('-')
        && !s.ends_with('-')
}

fn valid_shortcut(s: &str) -> bool {
    match s.strip_prefix("mod+") {
        Some(key) => {
            key.len() == 1
                && key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        }
        None => false,
    }
}

fn want_str<'a>(section: &str, key: &str, v: &'a Value) -> Result<&'a str, ConfigError> {
    match v {
        Value::Str(s) => Ok(s),
        other => Err(bad(format!("{section}.{key} must be a string, got {}", other.kind()))),
    }
}
fn want_bool(section: &str, key: &str, v: &Value) -> Result<bool, ConfigError> {
    match v {
        Value::Bool(b) => Ok(*b),
        other => Err(bad(format!("{section}.{key} must be a boolean, got {}", other.kind()))),
    }
}

fn apply(cfg: &mut Config, section: &str, key: &str, v: &Value) -> Result<(), ConfigError> {
    match (section, key) {
        ("", "version") => match v {
            Value::Int(n) => cfg.version = *n,
            other => return Err(bad(format!("version must be an integer, got {}", other.kind()))),
        },
        ("appearance", "mode") => {
            cfg.mode = match want_str(section, key, v)? {
                "dark" => Mode::Dark,
                "light" => Mode::Light,
                other => return Err(bad(format!("appearance.mode = {other:?} rejected: dark or light"))),
            }
        }
        ("appearance", "solid_background") => cfg.solid_background = want_bool(section, key, v)?,
        ("appearance", "frosted_opacity") => match v {
            Value::Float(x) => {
                cfg.frosted_opacity = if (*x - LEGACY_FROSTED_OPACITY).abs() < f64::EPSILON
                    || (*x - LEGACY_FROSTED_OPACITY_76).abs() < f64::EPSILON
                {
                    FROSTED_OPACITY
                } else {
                    *x
                }
            }
            Value::Int(n) => cfg.frosted_opacity = *n as f64,
            other => {
                return Err(bad(format!(
                    "appearance.frosted_opacity must be a number, got {}",
                    other.kind()
                )))
            }
        },
        ("appearance", "menu_bar") => {
            cfg.menu_bar = match want_str(section, key, v)? {
                "clear" => MenuBar::Clear,
                "frosted" => MenuBar::Frosted,
                "solid" => MenuBar::Solid,
                other => {
                    return Err(bad(format!(
                        "appearance.menu_bar = {other:?} rejected: clear, frosted, or solid"
                    )))
                }
            }
        }
        ("appearance", "accent") => {
            cfg.accent = match want_str(section, key, v)? {
                "matcha" => Accent::Matcha,
                "blue" => Accent::Blue,
                "purple" => Accent::Purple,
                "orange" => Accent::Orange,
                "pink" => Accent::Pink,
                "graphite" => Accent::Graphite,
                other => return Err(bad(format!("appearance.accent = {other:?} rejected"))),
            }
        }
        ("launcher", "density") => {
            cfg.density = match want_str(section, key, v)? {
                "airy" => Density::Airy,
                "dense" => Density::Dense,
                other => {
                    return Err(bad(format!(
                        "launcher.density = {other:?} rejected: airy or dense"
                    )))
                }
            }
        }
        ("launcher", "favorites") => cfg.favorites = want_bool(section, key, v)?,
        ("launcher", "favorites_limit") => match v {
            Value::Int(n) => cfg.favorites_limit = *n,
            other => {
                return Err(bad(format!(
                    "launcher.favorites_limit must be an integer, got {}",
                    other.kind()
                )))
            }
        },
        ("launcher", "shortcut") => cfg.shortcut = want_str(section, key, v)?.to_string(),
        ("launcher", "shortcut_hint") => cfg.shortcut_hint = want_bool(section, key, v)?,
        ("wallpaper", "tint_shell_first") => cfg.tint_shell_first = want_bool(section, key, v)?,
        ("wallpaper", "auto_apply_templates") => {
            cfg.auto_apply_templates = want_bool(section, key, v)?
        }
        ("wallpaper.templates", app) => {
            cfg.templates.insert(app.to_string(), want_bool(section, key, v)?);
        }
        ("plugins", "local_only") => cfg.local_only = want_bool(section, key, v)?,
        ("ui", "sidebar_collapsed") => cfg.sidebar_collapsed = want_bool(section, key, v)?,
        ("ui", "collapsed_groups") => match v {
            Value::StrArray(items) => cfg.collapsed_groups = items.clone(),
            other => {
                return Err(bad(format!(
                    "ui.collapsed_groups must be an array of strings, got {}",
                    other.kind()
                )))
            }
        },
        ("ui", "last_page") => cfg.last_page = want_str(section, key, v)?.to_string(),
        _ if section.starts_with("plugins.") && section.len() > "plugins.".len() => {
            let name = &section["plugins.".len()..];
            if name.contains('.') {
                return Err(bad(format!("unknown section [{section}]")));
            }
            let plugin = cfg
                .plugins
                .entry(name.to_string())
                .or_insert(Plugin { enabled: false, permissions: Vec::new() });
            match key {
                "enabled" => plugin.enabled = want_bool(section, key, v)?,
                "permissions" => match v {
                    Value::StrArray(items) => plugin.permissions = items.clone(),
                    other => {
                        return Err(bad(format!(
                            "{section}.permissions must be an array of strings, got {}",
                            other.kind()
                        )))
                    }
                },
                _ => return Err(bad(format!("unknown key {section}.{key}"))),
            }
        }
        _ => {
            let where_ = if section.is_empty() {
                key.to_string()
            } else {
                format!("{section}.{key}")
            };
            return Err(bad(format!("unknown key {where_}")));
        }
    }
    Ok(())
}

/// Sections present in a document but holding no keys still need checking:
/// `[bogus]` with nothing under it is an error, not a no-op.
pub fn check_empty_sections(doc: &Document) -> Result<(), ConfigError> {
    const KNOWN: &[&str] = &[
        "",
        "appearance",
        "launcher",
        "wallpaper",
        "wallpaper.templates",
        "plugins",
        "ui",
    ];
    for section in doc.keys() {
        if KNOWN.contains(&section.as_str()) || section.starts_with("plugins.") {
            continue;
        }
        return Err(bad(format!("unknown section [{section}]")));
    }
    Ok(())
}
