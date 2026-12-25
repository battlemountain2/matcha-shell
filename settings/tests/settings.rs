use matcha_settings::config::{Config, Density, MenuBar, Mode, FROSTED_OPACITY};
use matcha_settings::registry::{control, CONTROLS, PAGES};
use matcha_settings::search::{landing_plan, search};
use std::collections::HashSet;

// ---------- defaults: the locked values ----------

#[test]
fn defaults_match_locked_decisions() {
    let cfg = Config::default();
    assert_eq!(cfg.mode, Mode::Dark, "dark first");
    assert!(!cfg.solid_background, "frosted by default, Solid is the toggle");
    assert_eq!(cfg.frosted_opacity, 0.68);
    assert_eq!(cfg.frosted_opacity, FROSTED_OPACITY);
    assert_eq!(cfg.menu_bar, MenuBar::Clear, "clear menu bar default");
    assert_eq!(cfg.density, Density::Airy, "Airy two-line default");
    assert!(cfg.favorites);
    assert_eq!(cfg.shortcut, "mod+k");
    assert!(cfg.tint_shell_first, "wallpaper tints shell first");
    assert!(cfg.auto_apply_templates);
    assert!(cfg.local_only, "plugins local-only");
    assert!(!cfg.sidebar_collapsed);
    assert!(cfg.collapsed_groups.is_empty());
    assert_eq!(cfg.effective_opacity(), 0.68);
    cfg.validate().unwrap();
}

#[test]
fn solid_background_wins_over_frost() {
    let mut cfg = Config::default();
    cfg.solid_background = true;
    assert_eq!(cfg.effective_opacity(), 1.0);
}

// ---------- persistence round-trip ----------

#[test]
fn toml_round_trip_is_lossless_and_stable() {
    let cfg = Config::default();
    let text = cfg.to_toml();
    let back = Config::from_toml(&text).unwrap();
    assert_eq!(cfg, back);
    assert_eq!(text, back.to_toml(), "serialization is deterministic");
}

#[test]
fn toml_round_trip_preserves_edits() {
    let mut cfg = Config::default();
    cfg.solid_background = true;
    cfg.menu_bar = MenuBar::Frosted;
    cfg.density = Density::Dense;
    cfg.favorites_limit = 4;
    cfg.templates.insert("artcraft".into(), true);
    cfg.templates.insert("files".into(), false);
    cfg.plugins.get_mut("clipboard-history").unwrap().enabled = true;
    cfg.sidebar_collapsed = true;
    cfg.collapsed_groups = vec!["extensions".into()];
    cfg.last_page = "launcher".into();
    let back = Config::from_toml(&cfg.to_toml()).unwrap();
    assert_eq!(cfg, back);
}

#[test]
fn partial_file_fills_defaults() {
    let cfg = Config::from_toml("[launcher]\ndensity = \"dense\"\n").unwrap();
    assert_eq!(cfg.density, Density::Dense);
    assert_eq!(cfg.menu_bar, MenuBar::Clear);
    assert!(cfg.plugins.contains_key("clipboard-history"));
}

#[test]
fn save_and_load_via_disk() {
    let dir = std::env::temp_dir().join(format!("matcha-settings-test-{}", std::process::id()));
    let path = dir.join("settings.toml");
    let mut cfg = Config::default();
    cfg.density = Density::Dense;
    cfg.save(&path).unwrap();
    assert_eq!(Config::load(&path).unwrap(), cfg);
    assert!(!path.with_extension("toml.tmp").exists(), "temp file renamed away");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn missing_file_is_defaults_not_error() {
    let path = std::env::temp_dir().join("matcha-settings-definitely-missing.toml");
    assert_eq!(Config::load_or_default(&path).unwrap(), Config::default());
}

// ---------- invalid values are rejected, never clamped ----------

fn rejected(src: &str) -> String {
    Config::from_toml(src).expect_err("must reject").to_string()
}

#[test]
fn rejects_opacity_other_than_fixed_062() {
    let msg = rejected("[appearance]\nfrosted_opacity = 0.70\n");
    assert!(msg.contains("fixed at 0.68"), "{msg}");
    assert!(msg.contains("solid_background"), "{msg}");
    // Legacy calibrated values normalize cleanly.
    assert_eq!(Config::from_toml("[appearance]\nfrosted_opacity = 0.88\n").unwrap().frosted_opacity, 0.68);
    assert_eq!(Config::from_toml("[appearance]\nfrosted_opacity = 0.76\n").unwrap().frosted_opacity, 0.68);
}

#[test]
fn rejects_unknown_key_and_section() {
    assert!(rejected("[appearance]\nblur_radius = 20\n").contains("unknown key"));
    assert!(rejected("[bogus]\nx = 1\n").contains("unknown"));
    assert!(rejected("[bogus]\n").contains("unknown section"));
}

#[test]
fn rejects_bad_enums_and_types() {
    assert!(rejected("[launcher]\ndensity = \"compact\"\n").contains("airy or dense"));
    assert!(rejected("[appearance]\nmenu_bar = \"hidden\"\n").contains("clear, frosted, or solid"));
    assert!(rejected("[appearance]\nsolid_background = \"yes\"\n").contains("boolean"));
    assert!(rejected("[launcher]\nfavorites_limit = \"six\"\n").contains("integer"));
    assert!(rejected("version = 99\n").contains("not supported"));
}

#[test]
fn rejects_out_of_range_and_bad_shortcut() {
    assert!(rejected("[launcher]\nfavorites_limit = 0\n").contains("1..=12"));
    assert!(rejected("[launcher]\nfavorites_limit = 99\n").contains("1..=12"));
    assert!(rejected("[launcher]\nshortcut = \"ctrl+k\"\n").contains("mod+<key>"));
    assert!(rejected("[launcher]\nshortcut = \"mod+space\"\n").contains("mod+<key>"));
}

#[test]
fn rejects_plugin_escalation() {
    assert!(rejected("[plugins]\nlocal_only = false\n").contains("local-only"));
    let msg = rejected("[plugins.evil]\nenabled = true\npermissions = [\"network\"]\n");
    assert!(msg.contains("allowlist"), "{msg}");
    assert!(rejected("[plugins.x]\npermissions = [\"shell.exec\"]\n").contains("allowlist"));
    assert!(rejected(
        "[plugins.x]\npermissions = [\"clipboard.read\", \"clipboard.read\"]\n"
    )
    .contains("twice"));
}

#[test]
fn rejects_duplicate_keys_and_malformed_toml() {
    assert!(rejected("[launcher]\ndensity = \"airy\"\ndensity = \"dense\"\n").contains("duplicate"));
    assert!(rejected("[launcher\ndensity = \"airy\"\n").contains("malformed"));
    assert!(rejected("[launcher]\ndensity = airy\n").contains("double quotes"));
    assert!(rejected("[ui]\ncollapsed_groups = [\"nope\"]\n").contains("unknown group"));
    assert!(rejected("[wallpaper.templates]\nspotify = true\n").contains("unknown app"));
}

#[test]
fn error_names_the_line() {
    let msg = rejected("[appearance]\nmode = \"dark\"\nmenu_bar = \"hidden\"\n");
    assert!(msg.starts_with("line 3:"), "{msg}");
}

// ---------- registry integrity ----------

#[test]
fn registry_ids_are_unique_and_pages_exist() {
    let mut seen = HashSet::new();
    for c in CONTROLS {
        assert!(seen.insert(c.id), "duplicate control id {}", c.id);
        assert!(PAGES.iter().any(|p| p.id == c.page), "{} on unknown page", c.id);
        assert!(!c.title.is_empty() && !c.subtitle.is_empty(), "{}", c.id);
    }
    assert_eq!(PAGES.len(), 4);
}

#[test]
fn every_config_key_has_a_control() {
    for key in [
        "appearance.mode",
        "appearance.solid_background",
        "appearance.frosted_opacity",
        "appearance.menu_bar",
        "appearance.accent",
        "launcher.density",
        "launcher.favorites",
        "launcher.favorites_limit",
        "launcher.shortcut",
        "launcher.shortcut_hint",
        "wallpaper.tint_shell_first",
        "wallpaper.auto_apply_templates",
        "plugins.local_only",
    ] {
        assert!(
            CONTROLS.iter().any(|c| c.config_key == key),
            "no control writes {key}"
        );
    }
}

#[test]
fn locked_controls_carry_their_reasons() {
    let opacity = control("appearance.frosted_opacity").unwrap();
    assert!(opacity.disabled_reason.contains("68%"));
    let local = control("plugins.local_only").unwrap();
    assert!(local.disabled_reason.contains("Locked on"));
}

// ---------- search + landing ----------

#[test]
fn search_lands_exact_control() {
    let hits = search("solid background");
    assert_eq!(hits[0].control_id, "appearance.solid_background");
    assert_eq!(hits[0].page, "appearance");
    assert_eq!(hits[0].path, "Appearance › Surface");
    assert_eq!(hits[0].highlight_id, "appearance.solid_background");
    assert_eq!(hits[0].focus_id, "appearance.solid_background");
    assert!(!hits[0].open_more);
}

#[test]
fn search_synonyms_find_locked_controls() {
    assert_eq!(search("opacity")[0].control_id, "appearance.frosted_opacity");
    assert_eq!(search("transparent")[0].control_id, "appearance.solid_background");
    assert_eq!(search("compact")[0].control_id, "launcher.density");
    assert_eq!(search("mod+k")[0].control_id, "launcher.shortcut");
    assert_eq!(search("network")[0].control_id, "plugins.local_only");
    assert_eq!(search("clipboard permissions")[0].control_id, "plugins.clipboard_history.permissions");
}

#[test]
fn search_finds_more_menu_controls_and_flags_them() {
    let hits = search("reset launcher");
    assert_eq!(hits[0].control_id, "launcher.reset");
    assert!(hits[0].open_more, "landing must open the More menu");
    assert_eq!(hits[0].path, "Launcher › More");
}

#[test]
fn landing_expands_collapsed_group() {
    let hits = search("solid background");
    let plan = landing_plan(&hits[0], false, &["personal".to_string()]);
    assert_eq!(plan.expand_sidebar_group, Some("personal"));
    assert_eq!(plan.open_page, "appearance");
    assert!(!plan.open_more_menu);
    // Group already open: nothing to expand. Rail stays collapsed.
    let plan = landing_plan(&hits[0], true, &[]);
    assert_eq!(plan.expand_sidebar_group, None);
    assert!(!plan.uncollapse_sidebar);
}

#[test]
fn landing_opens_more_menu_for_buried_control() {
    let hits = search("clear recents");
    let plan = landing_plan(&hits[0], false, &["shell".to_string()]);
    assert_eq!(plan.expand_sidebar_group, Some("shell"));
    assert!(plan.open_more_menu);
    assert_eq!(plan.highlight_id, "launcher.clear_recents");
}

#[test]
fn empty_and_gibberish_searches_return_nothing() {
    assert!(search("").is_empty());
    assert!(search("   ").is_empty());
    assert!(search("xyzzy plugh").is_empty());
}

#[test]
fn search_is_case_insensitive_and_ranked() {
    let hits = search("DENSITY");
    assert_eq!(hits[0].control_id, "launcher.density");
    for pair in hits.windows(2) {
        assert!(pair[0].score >= pair[1].score, "hits sorted by score");
    }
}

// ---------- rendered proof is wired to the registry ----------

#[test]
fn proof_embeds_registry_defaults_and_no_picker() {
    let html = matcha_settings::render::render_html(&Config::default());
    for c in CONTROLS {
        assert!(html.contains(c.id), "proof missing control {}", c.id);
    }
    assert!(html.contains("\"solid_background\":false"));
    assert!(html.contains("\"density\":\"airy\""));
    assert!(html.contains("\"menu_bar\":\"clear\""));
    assert!(html.contains("Mod+K"));
    assert!(!html.contains("Ctrl+K"), "locked chord label is Mod+K");
    assert!(!html.contains("type=\"range\""), "no opacity picker, ever");
}
