use matcha_launcher::calc::{evaluate, CalcKind, CalculatorProvider};
use matcha_launcher::desktop::{
    parse_desktop, scan_apps, AppsProvider, ClipEntry, ClipKind, ClipboardProvider,
    CommandsProvider, FilesProvider,
};
use matcha_launcher::state::{
    action_set, Density, Effect, Favorites, HintEvent, HintState, Key, Launcher, Mods, Page,
    PersistedState, MAX_FAVORITES, MAX_HINT_SHOWS,
};
use matcha_launcher::{fuzzy_score, rank, Frecency, Hit, IconRef, Item, Provider, ProviderId, QueryCtx};
use std::path::PathBuf;

const TODAY: (i32, u32, u32) = (2026, 12, 23);

fn item(id: &str, title: &str, provider: ProviderId) -> Item {
    Item {
        id: id.into(),
        title: title.into(),
        subtitle: String::new(),
        provider,
        icon: IconRef::Generic,
        keywords: vec![],
        primary_action: "Open",
        pinned: false,
    }
}

fn hit(id: &str, title: &str, provider: ProviderId, score: i32) -> Hit {
    Hit::new(item(id, title, provider), score)
}

// ------------------------------------------------------------- ranking

#[test]
fn fuzzy_tiers_order_sensibly() {
    let exact = fuzzy_score("vim", "Vim").unwrap();
    let prefix = fuzzy_score("vim", "Vimdiff").unwrap();
    let word = fuzzy_score("set", "System Settings").unwrap();
    let substr = fuzzy_score("ett", "Settings").unwrap();
    let subseq = fuzzy_score("stg", "Settings").unwrap();
    assert!(exact > prefix && prefix > word && word > substr && substr > subseq);
    assert!(fuzzy_score("xyz", "Settings").is_none());
    assert!(fuzzy_score("clip", "Clipboard History").unwrap() > fuzzy_score("clip", "Eclipse").unwrap());
}

#[test]
fn fuzzy_is_accent_and_case_insensitive() {
    assert!(fuzzy_score("musica", "Música").is_some());
    assert_eq!(fuzzy_score("VIM", "vim"), fuzzy_score("vim", "Vim"));
}

#[test]
fn rank_is_deterministic_and_dedups() {
    let mut hits = vec![
        hit("app:b", "Beta", ProviderId::Apps, 500),
        hit("app:a", "Alpha", ProviderId::Apps, 500),
        hit("app:a", "Alpha", ProviderId::Apps, 900),
    ];
    rank(&mut hits, &Frecency::default(), 0);
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].item.id, "app:a"); // higher score kept
    assert_eq!(hits[1].item.id, "app:b");
}

#[test]
fn frecency_breaks_ties_but_never_buries_exact() {
    let mut frec = Frecency::default();
    for _ in 0..50 {
        frec.record("app:zed", 100);
    }
    let mut hits = vec![
        hit("app:zed", "Zed", ProviderId::Apps, fuzzy_score("vim", "Zed").unwrap_or(0)),
        hit("app:vim", "Vim", ProviderId::Apps, fuzzy_score("vim", "Vim").unwrap()),
    ];
    rank(&mut hits, &frec, 100);
    assert_eq!(hits[0].item.id, "app:vim");
    // Same score: frecency wins.
    let mut tied = vec![
        hit("app:a", "Alpha", ProviderId::Apps, 500),
        hit("app:zed", "Zed", ProviderId::Apps, 500),
    ];
    rank(&mut tied, &frec, 100);
    assert_eq!(tied[0].item.id, "app:zed");
}

#[test]
fn keyword_match_scores_below_title_match() {
    let apps = AppsProvider {
        apps: vec![
            parse_desktop("a", "[Desktop Entry]\nType=Application\nName=Notes\nExec=notes\nKeywords=settings;\n", PathBuf::from("a.desktop")).unwrap(),
            parse_desktop("b", "[Desktop Entry]\nType=Application\nName=Settings\nExec=settings\n", PathBuf::from("b.desktop")).unwrap(),
        ],
    };
    let mut hits = apps.query(&QueryCtx::new("settings", TODAY));
    rank(&mut hits, &Frecency::default(), 0);
    assert_eq!(hits[0].item.title, "Settings");
}

// -------------------------------------------------------- desktop parse

#[test]
fn desktop_parse_skips_hidden_and_actions() {
    let hidden = "[Desktop Entry]\nType=Application\nName=X\nExec=x\nNoDisplay=true\n";
    assert!(parse_desktop("x", hidden, PathBuf::new()).is_none());
    let link = "[Desktop Entry]\nType=Link\nName=X\nExec=x\n";
    assert!(parse_desktop("x", link, PathBuf::new()).is_none());
    let no_exec = "[Desktop Entry]\nType=Application\nName=X\n";
    assert!(parse_desktop("x", no_exec, PathBuf::new()).is_none());
}

#[test]
fn desktop_parse_ignores_localized_and_action_sections() {
    // Real VM shape (libreoffice-startcenter.desktop): [Desktop Action]
    // sections carry their own Name/Exec that must not leak in.
    let text = "[Desktop Entry]\nType=Application\nName=LibreOffice\nName[es]=LibreOffice ES\nExec=libreoffice %U\nIcon=libreoffice-startcenter\nKeywords=office;writer;\n\n[Desktop Action Writer]\nName=Writer\nExec=libreoffice --writer\n";
    let app = parse_desktop("libreoffice-startcenter", text, PathBuf::new()).unwrap();
    assert_eq!(app.name, "LibreOffice");
    assert_eq!(app.exec, "libreoffice");
    assert_eq!(app.icon, IconRef::Theme("libreoffice-startcenter".into()));
    assert_eq!(app.keywords, vec!["office", "writer"]);
}

#[test]
fn desktop_icon_path_vs_theme() {
    let text = "[Desktop Entry]\nType=Application\nName=Python\nExec=/usr/bin/python3\nIcon=/usr/share/pixmaps/python3.xpm\n";
    let app = parse_desktop("python", text, PathBuf::new()).unwrap();
    assert_eq!(app.icon, IconRef::Path("/usr/share/pixmaps/python3.xpm".into()));
}

#[test]
fn scan_real_app_dirs() {
    // Integration: real /usr/share/applications on whatever machine runs
    // this (VM has LibreOffice, matcha does not). Assert scan invariants,
    // never a specific installed app.
    let apps = scan_apps(&[PathBuf::from("/usr/share/applications")]);
    assert!(!apps.is_empty(), "scan found no apps");
    assert!(apps.iter().all(|a| !a.name.is_empty() && !a.exec.is_empty()));
    let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
    assert!(!names.iter().any(|n| n.contains("XSLT")), "NoDisplay leaked: {names:?}");
}

// --------------------------------------------------------- calc routing

#[test]
fn calc_claims_natural_math() {
    for (q, want) in [
        ("2 x 2", "4"),
        ("2+3*4", "14"),
        ("(2+3)*4", "20"),
        ("15% of 80", "12"),
        ("15 percent of 80", "12"),
        ("two plus two", "4"),
        ("dos mas dos", "4"),
        ("sqrt(16)", "4"),
        ("2^10", "1,024"),
        ("10 / 4", "2.5"),
    ] {
        let r = evaluate(q, TODAY).unwrap_or_else(|| panic!("{q} not claimed"));
        assert_eq!(r.display, want, "query {q}");
        assert_eq!(r.kind, CalcKind::Math);
    }
}

#[test]
fn calc_claims_units_and_temperature() {
    let r = evaluate("5 km in miles", TODAY).unwrap();
    assert_eq!(r.kind, CalcKind::Unit);
    assert!(r.display.ends_with("miles"), "{}", r.display);
    assert_eq!(evaluate("100 f to c", TODAY).unwrap().display, "37.7777777778 °C");
    assert_eq!(evaluate("0 c in f", TODAY).unwrap().display, "32 °F");
    assert!(evaluate("5 km en millas", TODAY).is_some());
    // Cross-dimension refused, falls through.
    assert!(evaluate("5 km in kg", TODAY).is_none());
}

#[test]
fn calc_claims_dates() {
    assert_eq!(evaluate("days until christmas", TODAY).unwrap().display, "2 days");
    assert_eq!(evaluate("dias hasta navidad", TODAY).unwrap().display, "2 days");
    assert_eq!(evaluate("days until new year", TODAY).unwrap().display, "9 days");
}

#[test]
fn translate_triggers_and_honest_miss() {
    let r = evaluate("how do you say thank you in spanish", TODAY).unwrap();
    assert_eq!(r.display, "gracias");
    assert_eq!(evaluate("gracias in english", TODAY).unwrap().display, "thank you");
    assert_eq!(evaluate("translate hello to spanish", TODAY).unwrap().display, "hola");
    let miss = evaluate("translate flibberty to spanish", TODAY).unwrap();
    assert!(miss.display.contains("No offline Spanish entry"));
}

#[test]
fn non_calc_queries_fall_through() {
    for q in ["vim", "settings", "route 66", "42", "clipboard", "firefox", "2", "hello"] {
        assert!(evaluate(q, TODAY).is_none(), "{q} wrongly claimed");
    }
}

#[test]
fn calc_hit_outranks_apps_in_root() {
    let mut hits = CalculatorProvider.query(&QueryCtx::new("2 x 2", TODAY));
    hits.push(hit("app:calc", "Calculator", ProviderId::Apps, 850));
    rank(&mut hits, &Frecency::default(), 0);
    assert_eq!(hits[0].item.id, "calc");
    assert_eq!(hits[0].item.title, "4");
}

// ------------------------------------------------------------ favorites

#[test]
fn favorites_cap_pin_unpin_reorder() {
    let mut favs = Favorites::default();
    for i in 0..MAX_FAVORITES {
        assert!(favs.pin(&format!("app:{i}")));
    }
    assert!(!favs.pin("app:overflow"), "7th favorite must fail, not evict");
    assert!(!favs.pin("app:0"), "duplicate pin fails");
    assert!(favs.unpin("app:0"));
    assert!(favs.pin("app:new"));
    assert!(favs.move_by("app:new", -2));
    assert_eq!(favs.ids()[3], "app:new");
    assert!(!favs.move_by("app:1", -5) || favs.ids()[0] == "app:1");
    assert!(favs.reorder(0, 5));
    assert_eq!(favs.ids().len(), MAX_FAVORITES);
}

#[test]
fn persisted_state_roundtrip_and_tolerance() {
    let mut state = PersistedState::default();
    state.density = Density::Dense;
    state.favorites.pin("app:org.mozilla.firefox");
    state.favorites.pin("file:/home/bry/a=b");
    state.hint.on_event(HintEvent::RootScreenShown);
    let text = state.serialize();
    assert_eq!(PersistedState::parse(&text), state);
    // Corrupt / future lines are skipped, defaults survive.
    let parsed = PersistedState::parse("density=bogus\nfuture_key=1\ngarbage\nfav=app:vim\n");
    assert_eq!(parsed.density, Density::Airy);
    assert_eq!(parsed.favorites.ids(), ["app:vim"]);
    // Over-cap favorites in file are capped on load.
    let many: String = (0..9).map(|i| format!("fav=app:{i}\n")).collect();
    assert_eq!(PersistedState::parse(&many).favorites.ids().len(), MAX_FAVORITES);
}

#[test]
fn density_defaults_airy_and_toggles() {
    assert_eq!(Density::default(), Density::Airy);
    assert!(Density::Airy.shows_subtitle());
    assert!(!Density::Dense.shows_subtitle());
    assert!(Density::Airy.row_height_px() > Density::Dense.row_height_px());
    assert_eq!(Density::Airy.toggled().toggled(), Density::Airy);
}

// ----------------------------------------------------------------- hint

#[test]
fn hint_visible_only_first_root_screen() {
    let hint = HintState::default();
    assert!(hint.hint_visible(Page::Root, true, false));
    assert!(!hint.hint_visible(Page::Root, false, false), "typing hides it");
    assert!(!hint.hint_visible(Page::Clipboard, true, false), "pages get actions, not hints");
    assert!(!hint.hint_visible(Page::Root, true, true), "menu open hides it");
}

#[test]
fn hint_retires_on_modk_or_after_max_shows() {
    let mut hint = HintState::default();
    hint.on_event(HintEvent::ModKOpened);
    assert!(hint.retired);
    assert!(!hint.hint_visible(Page::Root, true, false));

    let mut hint = HintState::default();
    for _ in 0..MAX_HINT_SHOWS {
        hint.on_event(HintEvent::RootScreenShown);
    }
    assert!(hint.retired);

    hint.on_event(HintEvent::ResetFromSettings);
    assert!(!hint.retired && hint.shows == 0);
}

// ------------------------------------------------------- selection stable

#[test]
fn async_batch_never_steals_selection() {
    let mut launcher = Launcher::new(PersistedState::default());
    let gen = launcher.set_query(
        "set".into(),
        vec![hit("app:settings", "Settings", ProviderId::Apps, 800)],
    );
    assert_eq!(launcher.selected().unwrap().item.id, "app:settings");
    // Async files batch lands with a higher raw score: it may rank
    // above, but Enter must still hit Settings.
    let applied = launcher.apply_batch(
        gen,
        vec![hit("file:/x/settings.md", "settings.md", ProviderId::Files, 5000)],
    );
    assert!(applied);
    assert_eq!(launcher.hits[0].item.id, "file:/x/settings.md");
    assert_eq!(launcher.selected().unwrap().item.id, "app:settings");
    assert_eq!(
        launcher.handle_key(Key::Enter, Mods::default()),
        Effect::Activate("app:settings".into())
    );
}

#[test]
fn stale_generation_batch_is_dropped() {
    let mut launcher = Launcher::new(PersistedState::default());
    let old_gen = launcher.set_query("a".into(), vec![]);
    launcher.set_query("ab".into(), vec![hit("app:ab", "Ab", ProviderId::Apps, 500)]);
    assert!(!launcher.apply_batch(old_gen, vec![hit("file:x", "x", ProviderId::Files, 999)]));
    assert_eq!(launcher.hits.len(), 1);
}

#[test]
fn selection_falls_to_nearest_when_item_vanishes() {
    let mut launcher = Launcher::new(PersistedState::default());
    let gen = launcher.set_query(
        "a".into(),
        vec![
            hit("app:a", "A", ProviderId::Apps, 900),
            hit("app:b", "B", ProviderId::Apps, 800),
        ],
    );
    launcher.handle_key(Key::Down, Mods::default());
    assert_eq!(launcher.selected().unwrap().item.id, "app:b");
    // Batch dedups/merges; selection id survives re-rank.
    launcher.apply_batch(gen, vec![hit("app:c", "C", ProviderId::Apps, 950)]);
    assert_eq!(launcher.selected().unwrap().item.id, "app:b");
}

#[test]
fn typing_resets_selection_to_top() {
    let mut launcher = Launcher::new(PersistedState::default());
    launcher.set_query(
        "s".into(),
        vec![
            hit("app:a", "A", ProviderId::Apps, 900),
            hit("app:b", "B", ProviderId::Apps, 800),
        ],
    );
    launcher.handle_key(Key::Down, Mods::default());
    launcher.set_query("se".into(), vec![hit("app:b", "B", ProviderId::Apps, 900)]);
    assert_eq!(launcher.selected().unwrap().item.id, "app:b");
}

// --------------------------------------------------------------- keyboard

#[test]
fn keyboard_navigation_wraps_and_pages() {
    let mut launcher = Launcher::new(PersistedState::default());
    launcher.set_query(
        "a".into(),
        (0..10).map(|i| hit(&format!("app:{i}"), &format!("App{i}"), ProviderId::Apps, 900 - i)).collect(),
    );
    launcher.handle_key(Key::Up, Mods::default()); // wraps to bottom
    assert_eq!(launcher.selected_index(), Some(9));
    launcher.handle_key(Key::Down, Mods::default());
    assert_eq!(launcher.selected_index(), Some(0));
    launcher.handle_key(Key::PageDown, Mods::default());
    assert_eq!(launcher.selected_index(), Some(8));
    launcher.handle_key(Key::Char('n'), Mods { ctrl: true, ..Default::default() });
    assert_eq!(launcher.selected_index(), Some(9));
    launcher.handle_key(Key::Home, Mods::default());
    assert_eq!(launcher.selected_index(), Some(0));
}

#[test]
fn escape_layers_menu_then_page_then_close() {
    let mut launcher = Launcher::new(PersistedState::default());
    launcher.page = Page::Clipboard;
    let modk = Mods { mod_key: true, ..Default::default() };
    assert_eq!(launcher.handle_key(Key::Char('k'), modk), Effect::OpenActions);
    assert_eq!(launcher.handle_key(Key::Escape, Mods::default()), Effect::CloseActions);
    assert_eq!(
        launcher.handle_key(Key::Escape, Mods::default()),
        Effect::PageChanged(Page::Root)
    );
    assert_eq!(launcher.handle_key(Key::Escape, Mods::default()), Effect::CloseLauncher);
}

#[test]
fn modk_retires_hint_and_menu_enter_runs_action() {
    let mut launcher = Launcher::new(PersistedState::default());
    assert!(launcher.footer_hint_visible());
    let modk = Mods { mod_key: true, ..Default::default() };
    launcher.handle_key(Key::Char('k'), modk);
    assert!(!launcher.footer_hint_visible());
    assert!(launcher.state.hint.retired);
    // Root menu with no selection: first page action is Clipboard.
    assert_eq!(
        launcher.handle_key(Key::Enter, Mods::default()),
        Effect::PageChanged(Page::Clipboard)
    );
}

#[test]
fn favorite_chords_only_on_empty_root() {
    let mut state = PersistedState::default();
    state.favorites.pin("app:vim");
    let mut launcher = Launcher::new(state);
    assert_eq!(
        launcher.handle_key(Key::Favorite(0), Mods::default()),
        Effect::Activate("app:vim".into())
    );
    launcher.set_query("v".into(), vec![]);
    assert_eq!(launcher.handle_key(Key::Favorite(0), Mods::default()), Effect::None);
}

#[test]
fn typing_and_backspace_report_query_changes() {
    let mut launcher = Launcher::new(PersistedState::default());
    assert_eq!(
        launcher.handle_key(Key::Char('v'), Mods::default()),
        Effect::QueryChanged("v".into())
    );
    launcher.set_query("v".into(), vec![]);
    assert_eq!(
        launcher.handle_key(Key::Backspace, Mods::default()),
        Effect::QueryChanged(String::new())
    );
}

// --------------------------------------------------------------- actions

#[test]
fn action_sets_are_truthful_per_provider() {
    let favs = Favorites::default();
    let mut calc = hit("calc", "4", ProviderId::Calculator, 900);
    calc.item.primary_action = "Copy Result";
    let set = action_set(Page::Root, Some(&calc), &favs, Density::Airy);
    assert_eq!(set.actions[0].label, "Copy Result"); // primary from item
    assert_eq!(set.actions.iter().filter(|a| a.label.contains("Copy")).count(), 1, "no duplicate copy");
    assert!(!set.actions.iter().any(|a| a.id == "copy-path"));

    let file = hit("file:/x", "x.md", ProviderId::Files, 500);
    let set = action_set(Page::Root, Some(&file), &favs, Density::Airy);
    assert!(set.actions.iter().any(|a| a.id == "copy-path"));

    // Full favorites: no dead pin action for apps.
    let mut full = Favorites::default();
    for i in 0..MAX_FAVORITES {
        full.pin(&format!("app:{i}"));
    }
    let app = hit("app:vim", "Vim", ProviderId::Apps, 500);
    let set = action_set(Page::Root, Some(&app), &full, Density::Airy);
    assert!(!set.actions.iter().any(|a| a.id == "pin-favorite"));
    // Already pinned: shows Unpin instead.
    let pinned_app = hit("app:0", "Zero", ProviderId::Apps, 500);
    let set = action_set(Page::Root, Some(&pinned_app), &full, Density::Airy);
    assert!(set.actions.iter().any(|a| a.id == "unpin-favorite"));
}

#[test]
fn clipboard_page_actions_confirm_only_clear() {
    let favs = Favorites::default();
    let clip = hit("clip:1", "hello", ProviderId::Clipboard, 0);
    let set = action_set(Page::Clipboard, Some(&clip), &favs, Density::Airy);
    let clear = set.actions.iter().find(|a| a.id == "clear-clipboard").unwrap();
    assert!(clear.confirm && clear.destructive);
    let delete = set.actions.iter().find(|a| a.id == "delete-clip").unwrap();
    assert!(delete.destructive && !delete.confirm, "item delete uses undo");
    assert!(set.page_action_start < set.actions.len());
    // Page actions reachable with empty list.
    let empty = action_set(Page::Clipboard, None, &favs, Density::Airy);
    assert_eq!(empty.page_action_start, 0);
    assert!(empty.actions.iter().any(|a| a.id == "clear-clipboard"));
}

// ---------------------------------------------------- provider contracts

#[test]
fn commands_searchable_and_open_pages() {
    let provider = CommandsProvider::builtin();
    let hits = provider.query(&QueryCtx::new("clip", TODAY));
    assert!(hits.iter().any(|h| h.item.id == "cmd:clipboard"));
    assert!(provider.query(&QueryCtx::new("", TODAY)).is_empty());
    let density = provider.query(&QueryCtx::new("dense", TODAY));
    assert!(density.iter().any(|h| h.item.id == "cmd:density"));
}

#[test]
fn files_stub_caps_and_needs_two_chars() {
    let provider = FilesProvider::new(
        (0..20).map(|i| PathBuf::from(format!("/home/bry/notes/note-{i}.md"))).collect(),
    );
    assert!(provider.query(&QueryCtx::new("n", TODAY)).is_empty());
    let hits = provider.query(&QueryCtx::new("note", TODAY));
    assert_eq!(hits.len(), 5);
    assert!(provider.is_async());
}

#[test]
fn clipboard_page_pinned_first_root_capped() {
    let provider = ClipboardProvider::new(vec![
        ClipEntry { id: "1".into(), text: "hello world".into(), kind: ClipKind::Text, pinned: false, copied_day: 10 },
        ClipEntry { id: "2".into(), text: "hello pinned".into(), kind: ClipKind::Text, pinned: true, copied_day: 1 },
        ClipEntry { id: "3".into(), text: "unrelated".into(), kind: ClipKind::Text, pinned: false, copied_day: 11 },
    ]);
    let page = provider.page_hits("");
    assert_eq!(page[0].item.id, "clip:2");
    let root = provider.query(&QueryCtx::new("hello", TODAY));
    assert_eq!(root.len(), 2);
    assert!(provider.query(&QueryCtx::new("he", TODAY)).is_empty());
}

// ------------------------------------------- critique regression tests

#[test]
fn page_transition_kills_inflight_batches() {
    let mut launcher = Launcher::new(PersistedState::default());
    let gen = launcher.set_query("set".into(), vec![hit("app:s", "Settings", ProviderId::Apps, 800)]);
    launcher.set_page(Page::Clipboard);
    assert!(!launcher.apply_batch(gen, vec![hit("file:x", "x", ProviderId::Files, 999)]));
    assert!(launcher.hits.is_empty());
}

#[test]
fn rerank_after_frecency_does_not_corrupt_scores() {
    let mut launcher = Launcher::new(PersistedState::default());
    let gen = launcher.set_query("a".into(), vec![hit("app:a", "A", ProviderId::Apps, 500)]);
    let before = launcher.hits[0].score;
    launcher.frecency.record("app:a", 0);
    launcher.apply_batch(gen, vec![]);
    // Score grows by exactly the frecency boost, not by re-adding weight.
    assert_eq!(launcher.hits[0].score, before + launcher.frecency.boost("app:a", 0));
}

#[test]
fn hidden_user_override_masks_system_app() {
    let base = std::env::temp_dir().join(format!("matcha-mask-{}", std::process::id()));
    let (user, system) = (base.join("user"), base.join("system"));
    std::fs::create_dir_all(&user).unwrap();
    std::fs::create_dir_all(&system).unwrap();
    std::fs::write(user.join("vim.desktop"), "[Desktop Entry]\nType=Application\nName=Vim\nExec=vim\nHidden=true\n").unwrap();
    std::fs::write(system.join("vim.desktop"), "[Desktop Entry]\nType=Application\nName=Vim\nExec=vim\n").unwrap();
    let apps = scan_apps(&[user, system]);
    assert!(apps.is_empty(), "hidden override must mask system entry");
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn calc_unicode_ops_iso_date_and_invalid_dates() {
    assert_eq!(evaluate("2×3", TODAY).unwrap().display, "6");
    assert_eq!(evaluate("6÷2", TODAY).unwrap().display, "3");
    assert!(evaluate("2026-12-24", TODAY).is_none());
    assert!(evaluate("days until 2/30", TODAY).is_none());
    assert_eq!(evaluate("5km in m", TODAY).unwrap().display, "5,000 m");
    assert_eq!(evaluate("15% of 1,000", TODAY).unwrap().display, "150");
}

#[test]
fn clipboard_root_exact_match_not_hidden_by_pinned() {
    let mut entries = vec![ClipEntry { id: "pin".into(), text: "hello there friend".into(), kind: ClipKind::Text, pinned: true, copied_day: 1 }];
    for i in 0..4 {
        entries.push(ClipEntry { id: format!("{i}"), text: format!("hello {i}"), kind: ClipKind::Text, pinned: false, copied_day: 2 });
    }
    entries.push(ClipEntry { id: "exact".into(), text: "hello".into(), kind: ClipKind::Text, pinned: false, copied_day: 0 });
    let provider = ClipboardProvider::new(entries);
    let root = provider.query(&QueryCtx::new("hello", TODAY));
    assert!(root.iter().any(|h| h.item.id == "clip:exact"), "exact match capped out: {:?}", root.iter().map(|h| &h.item.id).collect::<Vec<_>>());
}

#[test]
fn ctrl_p_pins_on_clipboard_page_moves_elsewhere() {
    let mut launcher = Launcher::new(PersistedState::default());
    launcher.set_query("a".into(), vec![
        hit("app:a", "A", ProviderId::Apps, 900),
        hit("app:b", "B", ProviderId::Apps, 800),
    ]);
    let ctrl = Mods { ctrl: true, ..Default::default() };
    launcher.handle_key(Key::Char('p'), ctrl);
    assert_eq!(launcher.selected_index(), Some(1), "root Ctrl+P wraps up");
    launcher.set_page(Page::Clipboard);
    let gen = launcher.set_query("".into(), vec![hit("clip:1", "x", ProviderId::Clipboard, 0)]);
    let _ = gen;
    assert_eq!(launcher.handle_key(Key::Char('p'), ctrl), Effect::RunAction("pin-clip"));
}
