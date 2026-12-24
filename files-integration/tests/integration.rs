//! End-to-end scenarios across the piece-4 models.

use matcha_files_integration::launch::*;
use matcha_files_integration::quicklook::*;
use matcha_files_integration::share::*;
use matcha_files_integration::tokens::*;
use matcha_files_integration::verbs::*;

#[test]
fn mod_e_to_quicklook_convert_and_share() {
    // Mod+E with nothing running spawns Files at home, Details view.
    let mut favorites = Favorites::default();
    favorites.pin(Favorite {
        id: "gis".into(),
        label: "GIS".into(),
        target: Target::Path("/home/bry/GIS".into()),
        kind: FavoriteKind::Folder,
    });
    let plan = plan_launch(
        &LaunchRequest::mod_e(),
        &RunningState::default(),
        &favorites,
        &ViewState::default(),
    )
    .unwrap();
    assert!(!plan.executed);
    assert_eq!(plan.view, ViewMode::Details);

    // Spacebar on a FLAC: zoom from the row, one Open, Convert +
    // Show in folder, Share waiting in Mod+K.
    let item = QuickLookItem {
        path: "/home/bry/Music/demo.flac".into(),
        is_dir: false,
        default_app: Some("Music".into()),
        media_aspect: None,
    };
    let (state, effect) = key_effect(PanelState::Closed, Key::Space);
    assert_eq!((state, effect), (PanelState::Opening, KeyEffect::OpenPanel));
    let actions = panel_actions(&item, true);
    assert_eq!(actions.primary, "Open in Music");
    assert_eq!(actions.secondaries.len(), 2);

    // Convert popover -> WAV beside the original, original kept.
    let popover = convert_popover(&item);
    let wav = popover.options.iter().find(|o| o.format == "wav").unwrap();
    let convert = plan_convert(&item, wav);
    assert_eq!(convert.output, "/home/bry/Music/demo.wav");
    assert!(!convert.executed);

    // Show in folder reuses the Music window if one is open.
    let running = RunningState {
        windows: vec![WindowState {
            id: 9,
            target_key: Target::Path("/home/bry/Music".into()).key(),
            focused: true,
        }],
    };
    let reveal = plan_launch(
        &LaunchRequest {
            trigger: Trigger::Cli,
            target: Target::Reveal(item.path.clone()),
            new_window: false,
            view: None,
        },
        &running,
        &favorites,
        &ViewState::default(),
    )
    .unwrap();
    assert_eq!(
        reveal.action,
        LaunchAction::Reveal { window_id: 9, path: item.path.clone() }
    );

    // Share via LocalSend from Mod+K: sheet, pick mocha, plan only.
    let mut sheet = ShareSheet::new(
        vec![ShareItem { path: item.path.clone(), bytes: 28_400_000, kind: FileKind::Audio }],
        true,
    )
    .unwrap();
    sheet.set_devices(vec![Device {
        id: "mocha".into(),
        alias: "mocha".into(),
        kind: DeviceKind::Laptop,
        reachable: true,
    }]);
    sheet.select("mocha").unwrap();
    let send = sheet.send_plan().unwrap();
    assert_eq!(send.network, "local-only");
    assert!(!send.executed);
}

#[test]
fn trash_and_favorite_drops_stay_honest() {
    // Trash is reachable as a launch target and as a drop verb, and
    // the two never confuse pin (LINK) with move (MOVE).
    let trash = parse_target("trash:///").unwrap();
    assert_eq!(trash.argument(), "trash:///");

    let pin = resolve_drop(
        DropSource::Files, DropTarget::FavoritesSection, DropZone::Center,
        false, false, "Favorites", 1,
    );
    assert_eq!((pin.verb, pin.gtk_action), (DropVerb::Pin, GtkAction::Link));

    let into = resolve_drop(
        DropSource::Files, DropTarget::FavoriteFolder, DropZone::Center,
        false, false, "GIS", 1,
    );
    assert_eq!((into.verb, into.gtk_action), (DropVerb::MoveInto, GtkAction::Move));
    assert!(HERMES_GTK_LINK_PIN_FIX_OWED);
}

#[test]
fn verb_spec_and_glass_tokens_hold_together() {
    assert!(validate_registry().is_empty());
    // The surfaces this piece renders are panel-group members or
    // delegated, never both, and glass follows the locked alphas.
    for verb in ["app-grid", "overview", "control-center"] {
        assert!(PANEL_GROUP.contains(&verb));
    }
    assert_eq!(alpha_for(Region::Sidebar, GlassMode::Glass), 0.62);
    assert_eq!(alpha_for(Region::Header, GlassMode::Glass), 0.88);
    assert_eq!(alpha_for(Region::List, GlassMode::Glass), 1.0);
    assert_eq!(
        resolve_glass(false, false, false, false),
        GlassMode::Solid,
        "unacked blur must never render alpha alone"
    );
}
