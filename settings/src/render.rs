//! Interactive HTML proof generated from the registry + config.
//!
//! This is not a mockup with hand-written rows: the page list, control rows,
//! search index, defaults, and More menus all come from [`crate::registry`]
//! and [`crate::config`], embedded as JSON. The JS mirrors the Rust search
//! scoring and landing plan; the Rust side is the tested source of truth.
//! A GTK4 front end replaces this file, not the core.

use crate::config::Config;
use crate::registry::{CONTROLS, PAGES};

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '<' => out.push_str("\\u003c"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn icon_svg(name: &str, instance: &str) -> String {
    let raw = match name {
        "appearance" => include_str!("../assets/icons/appearance.svg"),
        "wallpaper" => include_str!("../assets/icons/wallpaper.svg"),
        "launcher" => include_str!("../assets/icons/launcher.svg"),
        "plugins" => include_str!("../assets/icons/plugins.svg"),
        _ => include_str!("../assets/icons/settings.svg"),
    };
    // Namespace gradient ids so the same tile can appear twice on one page.
    raw.replace("id=\"", &format!("id=\"{instance}-"))
        .replace("url(#", &format!("url(#{instance}-"))
}

fn registry_json() -> String {
    let mut s = String::from("{\"pages\":[");
    for (i, p) in PAGES.iter().enumerate() {
        if i > 0 { s.push(','); }
        s.push_str(&format!(
            "{{\"id\":{},\"title\":{},\"group\":{},\"groupTitle\":{},\"icon\":{}}}",
            json_escape(p.id),
            json_escape(p.title),
            json_escape(p.group),
            json_escape(p.group_title),
            json_escape(&icon_svg(p.icon, &format!("nav-{}", p.id))),
        ));
    }
    s.push_str("],\"controls\":[");
    for (i, c) in CONTROLS.iter().enumerate() {
        if i > 0 { s.push(','); }
        let keywords: Vec<String> = c.keywords.iter().map(|k| json_escape(k)).collect();
        s.push_str(&format!(
            "{{\"id\":{},\"page\":{},\"section\":{},\"title\":{},\"subtitle\":{},\"keywords\":[{}],\"kind\":{},\"configKey\":{},\"more\":{},\"destructive\":{},\"disabledReason\":{}}}",
            json_escape(c.id),
            json_escape(c.page),
            json_escape(c.section),
            json_escape(c.title),
            json_escape(c.subtitle),
            keywords.join(","),
            json_escape(c.kind.as_str()),
            json_escape(c.config_key),
            c.more,
            c.destructive,
            json_escape(c.disabled_reason),
        ));
    }
    s.push_str("]}");
    s
}

fn config_json(cfg: &Config) -> String {
    let templates: Vec<String> = cfg
        .templates
        .iter()
        .map(|(k, v)| format!("{}:{}", json_escape(k), v))
        .collect();
    let plugins: Vec<String> = cfg
        .plugins
        .iter()
        .map(|(name, p)| {
            let perms: Vec<String> = p.permissions.iter().map(|x| json_escape(x)).collect();
            format!(
                "{}:{{\"enabled\":{},\"permissions\":[{}]}}",
                json_escape(name),
                p.enabled,
                perms.join(",")
            )
        })
        .collect();
    let groups: Vec<String> = cfg.collapsed_groups.iter().map(|g| json_escape(g)).collect();
    format!(
        "{{\"version\":{},\"appearance\":{{\"mode\":{},\"solid_background\":{},\"frosted_opacity\":{},\"menu_bar\":{},\"accent\":{},\"accentHex\":{}}},\"launcher\":{{\"density\":{},\"favorites\":{},\"favorites_limit\":{},\"shortcut\":{},\"shortcut_hint\":{}}},\"wallpaper\":{{\"tint_shell_first\":{},\"auto_apply_templates\":{},\"templates\":{{{}}}}},\"plugins\":{{\"local_only\":{},\"installed\":{{{}}}}},\"ui\":{{\"sidebar_collapsed\":{},\"collapsed_groups\":[{}],\"last_page\":{}}}}}",
        cfg.version,
        json_escape(cfg.mode.as_str()),
        cfg.solid_background,
        cfg.frosted_opacity,
        json_escape(cfg.menu_bar.as_str()),
        json_escape(cfg.accent.as_str()),
        json_escape(cfg.accent.hex()),
        json_escape(cfg.density.as_str()),
        cfg.favorites,
        cfg.favorites_limit,
        json_escape(&cfg.shortcut),
        cfg.shortcut_hint,
        cfg.tint_shell_first,
        cfg.auto_apply_templates,
        templates.join(","),
        cfg.local_only,
        plugins.join(","),
        cfg.sidebar_collapsed,
        groups.join(","),
        json_escape(&cfg.last_page),
    )
}

pub fn render_html(cfg: &Config) -> String {
    TEMPLATE
        .replace("__REGISTRY_JSON__", &registry_json())
        .replace("__CONFIG_JSON__", &config_json(cfg))
        .replace("__SETTINGS_ICON__", &icon_svg("settings", "brand"))
}

const TEMPLATE: &str = include_str!("proof.html");
