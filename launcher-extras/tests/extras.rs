use matcha_launcher_extras::grid::*;
use matcha_launcher_extras::modk::*;
use matcha_launcher_extras::rows::*;

const TODAY: Today = Today { year: 2026, month: 12, day: 24 };

fn grid() -> AppGrid {
    AppGrid::new(seed_catalog(), vec!["ghostty".into(), "obsidian".into(), "files".into()])
}

// --------------------------------------------------------------------- grid

#[test]
fn empty_query_favorites_first_then_alpha() {
    let g = grid();
    let names: Vec<&str> = g.page_apps().iter().map(|a| a.name.as_str()).collect();
    assert_eq!(&names[..3], &["Ghostty", "Obsidian", "Files"]);
    // Rest alphabetical: Anki before Ard ia etc.
    assert!(names[3..].windows(2).all(|w| w[0].to_lowercase() <= w[1].to_lowercase()));
}

#[test]
fn search_ranks_exact_prefix_substring() {
    let mut g = grid();
    g.set_query("zed");
    assert_eq!(g.selected_app().unwrap().name, "Zed");
    g.set_query("libre");
    assert_eq!(g.result_count(), 2);
    assert_eq!(g.selected_app().unwrap().name, "LibreOffice Calc"); // shorter title wins tier
    g.set_query("studio");
    let names: Vec<&str> = g.page_apps().iter().map(|a| a.name.as_str()).collect();
    assert!(names.contains(&"FL Studio") && names.contains(&"OBS Studio"));
    g.set_query("zzzznope");
    assert_eq!(g.result_count(), 0);
    assert!(g.selected_app().is_none());
}

#[test]
fn favorite_boost_never_buries_exact() {
    let mut g = AppGrid::new(seed_catalog(), vec!["obsidian".into()]);
    g.set_query("obs"); // OBS Studio exact-ish prefix vs Obsidian favorite prefix
    // Both prefix tier; favorite boost may order them, but exact "obs studio"
    // query must win outright.
    g.set_query("obs studio");
    assert_eq!(g.selected_app().unwrap().name, "OBS Studio");
}

#[test]
fn paging_and_dots() {
    let mut g = grid();
    assert_eq!(g.page_size(), 28);
    assert_eq!(g.page_count(), 2); // 32 seed apps
    assert_eq!(g.page(), 0);
    g.handle_key(GridKey::PageDown);
    assert_eq!(g.page(), 1);
    assert_eq!(g.page_apps().len(), 4);
    g.handle_key(GridKey::PageDown); // clamps
    assert_eq!(g.page(), 1);
    g.handle_key(GridKey::PageUp);
    assert_eq!(g.page(), 0);
}

#[test]
fn arrow_navigation_wraps_pages_by_index() {
    let mut g = grid();
    g.handle_key(GridKey::Down);
    assert_eq!(g.selected_in_page(), Some(7));
    g.handle_key(GridKey::Up);
    assert_eq!(g.selected_in_page(), Some(0));
    g.handle_key(GridKey::Left); // clamp at start
    assert_eq!(g.selected_in_page(), Some(0));
    g.handle_key(GridKey::End);
    assert_eq!(g.page(), 1);
    g.handle_key(GridKey::Right); // clamp at end
    assert_eq!(g.selected_app().unwrap().name, g.page_apps().last().unwrap().name);
    g.handle_key(GridKey::Home);
    assert_eq!(g.page(), 0);
}

#[test]
fn enter_launches_escape_layers() {
    let mut g = grid();
    assert_eq!(g.handle_key(GridKey::Enter), GridEffect::Launch("ghostty".into()));
    g.set_query("zed");
    assert_eq!(g.handle_key(GridKey::Escape), GridEffect::None); // clears search
    assert_eq!(g.query(), "");
    assert_eq!(g.handle_key(GridKey::Escape), GridEffect::Close);
}

#[test]
fn pin_cap_and_unknown_fail_loudly() {
    let mut g = AppGrid::new(seed_catalog(), vec![]);
    assert_eq!(g.pin("nope"), Err(PinError::UnknownApp));
    for app in seed_catalog().iter().take(MAX_FAVORITES) {
        g.pin(&app.id).unwrap();
    }
    let extra = &seed_catalog()[MAX_FAVORITES];
    assert_eq!(g.pin(&extra.id), Err(PinError::Full));
    assert_eq!(g.favorites().len(), MAX_FAVORITES); // nothing evicted
    g.unpin(&seed_catalog()[0].id);
    g.pin(&extra.id).unwrap();
}

#[test]
fn toggle_favorite_keeps_selection() {
    let mut g = grid();
    g.set_query("zed");
    assert!(g.toggle_favorite("zed").unwrap());
    assert_eq!(g.selected_app().unwrap().name, "Zed");
    assert!(!g.toggle_favorite("zed").unwrap());
}

#[test]
fn owned_vs_theme_icons() {
    let apps = seed_catalog();
    let files = apps.iter().find(|a| a.id == "files").unwrap();
    assert!(matches!(files.icon, IconRef::Matcha(_)));
    let ghostty = apps.iter().find(|a| a.id == "ghostty").unwrap();
    assert!(matches!(ghostty.icon, IconRef::Theme(_)));
}

// --------------------------------------------------------------------- calc

#[test]
fn natural_math_claims() {
    assert_eq!(eval_math("2 x 2"), Some(4.0));
    assert_eq!(eval_math("2×3"), Some(6.0));
    assert_eq!(eval_math("6÷2"), Some(3.0));
    assert_eq!(eval_math("two plus two"), Some(4.0));
    assert_eq!(eval_math("dos mas dos"), Some(4.0));
    assert_eq!(eval_math("15% of 80"), Some(12.0));
    assert_eq!(eval_math("(2 + 3) * 4"), Some(20.0));
    assert_eq!(eval_math("sqrt 16"), Some(4.0));
    assert_eq!(eval_math("2^10"), Some(1024.0));
    assert_eq!(eval_math("10 - 4 - 3"), Some(3.0));
    let row = calc_row("2 x 2").unwrap();
    assert_eq!(row.title, "4");
    assert_eq!(row.copy_text.as_deref(), Some("4"));
}

#[test]
fn math_fall_through() {
    for q in ["vim", "42", "route 66", "ghostty", "2026-12-24", "hello world", ""] {
        assert_eq!(eval_math(q), None, "{q}");
    }
    assert_eq!(eval_math("1 / 0"), None);
}

#[test]
fn number_formatting() {
    assert_eq!(fmt_num(1234567.0), "1,234,567");
    assert_eq!(fmt_num(3.1068559612), "3.1068559612");
    assert_eq!(fmt_num(0.5), "0.5");
    assert_eq!(fmt_num(-42.0), "-42");
}

#[test]
fn units_claim_and_cross_dimension_falls_through() {
    let row = unit_row("5 km in miles").unwrap();
    assert_eq!(row.kind, RowKind::Unit);
    assert!(row.title.ends_with("miles"), "{}", row.title);
    assert!(unit_row("5km in m").unwrap().title.starts_with("5,000"));
    assert_eq!(unit_row("100 f to c").unwrap().title, "37.7777777778 °C");
    assert_eq!(unit_row("0 c to f").unwrap().title, "32 °F");
    assert!(unit_row("5 kilometros en millas").is_some());
    assert_eq!(unit_row("5 km in kg"), None);
    assert_eq!(unit_row("5 km in km"), None);
    assert_eq!(unit_row("km in miles"), None);
}

#[test]
fn date_stub_rows() {
    assert_eq!(date_row("days until christmas", TODAY).unwrap().title, "1 day until Christmas");
    assert_eq!(date_row("dias hasta navidad", TODAY).unwrap().title, "1 day until Christmas");
    let jan = Today { year: 2026, month: 1, day: 1 };
    assert_eq!(date_row("days until new year", jan).unwrap().title, "New Year is today");
    assert_eq!(date_row("next friday", TODAY), None); // not claimed
    assert_eq!(date_row("2026-12-25", TODAY), None);
}

// ---------------------------------------------------------------- translate

#[test]
fn translate_triggers_both_directions() {
    assert_eq!(translate_row("thank you in spanish").unwrap().title, "gracias");
    assert_eq!(translate_row("gracias en ingles").unwrap().title, "thank you");
    assert_eq!(translate_row("translate hola").unwrap().title, "hello");
    assert_eq!(translate_row("traduce happy birthday").unwrap().title, "feliz cumpleaños");
    assert_eq!(translate_row("good morning in spanish").unwrap().title, "buenos días");
}

#[test]
fn translate_miss_is_honest_and_low() {
    let row = translate_row("quantum entanglement in spanish").unwrap();
    assert_eq!(row.kind, RowKind::TranslateMiss);
    assert_eq!(row.copy_text, None);
    assert!(row.score < 300, "miss must not shadow apps");
    assert_eq!(translate_row("ghostty"), None); // no trigger, fall through
}

#[test]
fn merged_ranking_calc_top_miss_bottom() {
    let apps = seed_catalog();
    let ranked = merged_rank("2 x 2", &apps, TODAY);
    assert_eq!(ranked[0].1, "4");
    let ranked = merged_rank("zed", &apps, TODAY);
    assert_eq!(ranked[0].1, "Zed");
    // Miss score sits below even a subsequence app hit (300 tier):
    let miss = translate_row("obsidian in spanish").unwrap();
    assert!(miss.score < matcha_launcher_extras::fuzzy_score("obs", "obsidian").unwrap());
}

// --------------------------------------------------------------------- modk

#[test]
fn hint_first_screen_only_and_retires() {
    let mut hint = HintState::default();
    hint.on_open();
    assert!(hint.visible(Page::Launcher, true, false));
    assert!(!hint.visible(Page::Launcher, false, false)); // typing hides
    assert!(!hint.visible(Page::Clipboard, true, false)); // not root
    assert!(!hint.visible(Page::Launcher, true, true)); // menu open
    hint.on_modk_open();
    assert!(!hint.visible(Page::Launcher, true, false));
    hint.reset_from_settings();
    assert!(hint.visible(Page::Launcher, true, false));
    for _ in 0..=HINT_MAX_SHOWS {
        hint.on_open();
    }
    assert!(!hint.visible(Page::Launcher, true, false));
}

#[test]
fn per_page_actions_truthful() {
    let app_ctx = ActionContext {
        item_title: Some("Ghostty".into()),
        is_app: true,
        ..Default::default()
    };
    let ids: Vec<&str> = actions_for(Page::Launcher, &app_ctx).iter().map(|a| a.id).collect();
    assert_eq!(ids[0], "open");
    assert!(ids.contains(&"favorite") && ids.contains(&"app-grid"));

    let full = ActionContext { favorites_full: true, ..app_ctx.clone() };
    let ids: Vec<&str> = actions_for(Page::Launcher, &full).iter().map(|a| a.id).collect();
    assert!(!ids.contains(&"favorite"), "no dead pin when full");

    let clip = actions_for(Page::Clipboard, &ActionContext::default());
    let clear = clip.iter().find(|a| a.id == "clear-history").unwrap();
    assert_eq!(clear.safety, Safety::Confirm);
    assert!(clear.separator_before);
    let del = clip.iter().find(|a| a.id == "delete-clip").unwrap();
    assert_eq!(del.safety, Safety::Undo);

    let files = actions_for(Page::Files, &ActionContext {
        item_title: Some("notes.md".into()),
        has_file_path: true,
        ..Default::default()
    });
    assert!(files.iter().any(|a| a.id == "quick-look"));
    assert!(files.iter().any(|a| a.id == "copy-path"));

    // Translate miss: no copy/paste.
    let miss = actions_for(Page::Translate, &ActionContext::default());
    assert!(!miss.iter().any(|a| a.id == "copy" || a.id == "paste"));
    let hit = actions_for(Page::Translate, &ActionContext { has_copy_text: true, ..Default::default() });
    assert_eq!(hit[0].id, "copy");
}

#[test]
fn menu_keyboard_wrap_and_layered_escape() {
    let mut hint = HintState::default();
    let ctx = ActionContext { item_title: Some("Ghostty".into()), is_app: true, ..Default::default() };
    let mut menu = ActionsMenu::open(Page::Launcher, &ctx, &mut hint);
    assert!(hint.retired, "opening Mod+K retires the hint");
    assert_eq!(menu.handle_key(MenuKey::Enter), MenuEffect::Run("open"));
    menu.handle_key(MenuKey::Up); // wraps to last
    assert_eq!(menu.selected, menu.actions.len() - 1);
    menu.handle_key(MenuKey::Down); // wraps to first
    assert_eq!(menu.selected, 0);
    menu.handle_key(MenuKey::End);
    menu.handle_key(MenuKey::Home);
    assert_eq!(menu.selected, 0);
    assert_eq!(menu.handle_key(MenuKey::Escape), MenuEffect::Close);
    menu.typeahead('a');
    assert!(menu.selected_action().unwrap().label.starts_with('A'));
}

#[test]
fn menu_refresh_clamps() {
    let mut hint = HintState::default();
    let ctx = ActionContext { item_title: Some("Ghostty".into()), is_app: true, ..Default::default() };
    let mut menu = ActionsMenu::open(Page::Launcher, &ctx, &mut hint);
    menu.handle_key(MenuKey::End);
    menu.refresh(&ActionContext::default()); // fewer actions now
    assert!(menu.selected < menu.actions.len());
}
