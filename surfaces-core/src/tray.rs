//! Tray / status ownership.
//!
//! Rule (Brayan, 2026-12-24): menu bar owns status; dock is pinned apps
//! plus apps with real windows, only. Tray/status/background helpers
//! (GPU Screen Recorder, audio, network, mic, sync, tray applets) must
//! never appear in the dock; they live in the menu bar and, where they
//! have controls, in control center.
//!
//! This module is the shared predicate. The dock rendering fix itself
//! lives in shell-ui (perf agent); surfaces-core only defines who owns
//! what so both sides test against the same rule.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    /// Normal app the user pinned to the dock.
    PinnedApp,
    /// Normal app with at least one real, user-facing window.
    WindowApp,
    /// Status/tray applet: icon + menu, no main window (network, audio,
    /// bluetooth, sync, clipboard, ...).
    TrayApplet,
    /// Background helper process with a status presence but no window the
    /// user manages (GPU Screen Recorder, mic/screen-share indicators,
    /// update checkers, agents).
    BackgroundHelper,
}

#[derive(Clone, Debug)]
pub struct ShellItem {
    /// Desktop-entry / app id, e.g. "com.dec05eba.gpu_screen_recorder".
    pub id: String,
    pub name: String,
    pub kind: ItemKind,
    pub pinned: bool,
    /// Count of real user-facing windows (tray menus/popovers don't count).
    pub window_count: usize,
    /// Registers a tray/status item (SNI or equivalent).
    pub has_tray_icon: bool,
    /// Has controls that belong in control center (audio, network, mic).
    pub in_control_center: bool,
}

impl ShellItem {
    pub fn new(id: &str, name: &str, kind: ItemKind) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            kind,
            pinned: false,
            window_count: 0,
            has_tray_icon: false,
            in_control_center: false,
        }
    }
}

/// Known helper ids/names that are status-owned even if their desktop
/// entry looks like a regular app. Matched case-insensitively as a
/// substring of id or name. Extend here, never in the dock renderer.
pub const KNOWN_HELPERS: &[&str] = &[
    "gpu-screen-recorder",
    "gpu_screen_recorder",
    "pavucontrol-qt-tray",
    "nm-applet",
    "networkmanager",
    "blueman-applet",
    "pasystray",
    "volumeicon",
    "syncthingtray",
    "syncthing-gtk",
    "indicator",
    "tray",
    "statusnotifier",
    "xdg-desktop-portal",
    "polkit",
    "gcr-prompter",
    "kwallet",
    "gnome-keyring",
    "update-notifier",
    "clipboard",
    "wl-clip-persist",
    "easyeffects", // audio helper: menu bar / control center, not dock
];

fn looks_like_helper(item: &ShellItem) -> bool {
    let id = item.id.to_lowercase();
    let name = item.name.to_lowercase();
    KNOWN_HELPERS.iter().any(|h| id.contains(h) || name.contains(h))
}

/// True when the item is status-owned: menu bar (and control center),
/// never the dock. Kind wins first; known-helper matching catches
/// helpers misclassified as plain apps. A helper the user explicitly
/// pinned is still status-owned: pinning is a dock concept and these
/// have no window to raise, so the pin is ignored rather than honored
/// with a dead dock icon. (Unpinning/cleanup is the dock's concern.)
pub fn is_status_owned(item: &ShellItem) -> bool {
    matches!(item.kind, ItemKind::TrayApplet | ItemKind::BackgroundHelper)
        || looks_like_helper(item)
}

/// The dock predicate: pinned or windowed real apps, minus anything
/// status-owned. This is the whole rule; renderers must not add
/// exceptions on top.
pub fn belongs_in_dock(item: &ShellItem) -> bool {
    !is_status_owned(item) && (item.pinned || item.window_count > 0)
}

/// Menu bar owns status: tray icons and helpers show there. Normal apps
/// do not get menu-bar status slots just for running.
pub fn belongs_in_menu_bar(item: &ShellItem) -> bool {
    item.has_tray_icon || is_status_owned(item)
}

pub fn belongs_in_control_center(item: &ShellItem) -> bool {
    item.in_control_center && is_status_owned(item)
}

pub fn dock_items<'a>(items: &'a [ShellItem]) -> Vec<&'a ShellItem> {
    items.iter().filter(|i| belongs_in_dock(i)).collect()
}

pub fn menu_bar_items<'a>(items: &'a [ShellItem]) -> Vec<&'a ShellItem> {
    items.iter().filter(|i| belongs_in_menu_bar(i)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pinned_app() -> ShellItem {
        let mut i = ShellItem::new("org.ghostty", "Ghostty", ItemKind::PinnedApp);
        i.pinned = true;
        i
    }
    fn window_app() -> ShellItem {
        let mut i = ShellItem::new("org.mozilla.firefox", "Firefox", ItemKind::WindowApp);
        i.window_count = 2;
        i
    }
    fn helper(id: &str, name: &str) -> ShellItem {
        let mut i = ShellItem::new(id, name, ItemKind::BackgroundHelper);
        i.has_tray_icon = true;
        i
    }

    #[test]
    fn dock_is_pinned_plus_window_apps_only() {
        assert!(belongs_in_dock(&pinned_app()));
        assert!(belongs_in_dock(&window_app()));
        // Running but windowless and unpinned: not in the dock.
        let idle = ShellItem::new("org.example.idle", "Idle", ItemKind::WindowApp);
        assert!(!belongs_in_dock(&idle));
    }

    #[test]
    fn gpu_screen_recorder_never_in_dock() {
        // Even misclassified as a window app with a "window" (its settings
        // popover) and even if somehow pinned.
        let mut gsr = ShellItem::new(
            "com.dec05eba.gpu_screen_recorder",
            "GPU Screen Recorder",
            ItemKind::WindowApp,
        );
        gsr.window_count = 1;
        gsr.pinned = true;
        gsr.has_tray_icon = true;
        assert!(is_status_owned(&gsr));
        assert!(!belongs_in_dock(&gsr));
        assert!(belongs_in_menu_bar(&gsr));
    }

    #[test]
    fn audio_network_mic_sync_helpers_excluded() {
        for (id, name) in [
            ("org.pulseaudio.pavucontrol", "Audio"), // via kind below
            ("nm-applet", "Network"),
            ("blueman-applet", "Bluetooth"),
            ("syncthingtray", "Syncthing"),
            ("org.example.mic-indicator", "Microphone"),
        ] {
            let mut item = helper(id, name);
            item.window_count = 1; // popover must not promote it to the dock
            item.in_control_center = true;
            assert!(!belongs_in_dock(&item), "{name} leaked into dock");
            assert!(belongs_in_menu_bar(&item), "{name} missing from menu bar");
            assert!(belongs_in_control_center(&item));
        }
        // Audio applet classified as a tray applet by kind.
        let mut audio = ShellItem::new("pasystray", "Audio", ItemKind::TrayApplet);
        audio.has_tray_icon = true;
        audio.in_control_center = true;
        assert!(!belongs_in_dock(&audio));
        assert!(belongs_in_menu_bar(&audio));
        assert!(belongs_in_control_center(&audio));
    }

    #[test]
    fn tray_applets_excluded_even_when_pinned() {
        let mut applet = ShellItem::new("org.example.tray", "Applet", ItemKind::TrayApplet);
        applet.pinned = true;
        applet.has_tray_icon = true;
        assert!(!belongs_in_dock(&applet));
        assert!(belongs_in_menu_bar(&applet));
    }

    #[test]
    fn normal_apps_do_not_get_status_slots() {
        assert!(!belongs_in_menu_bar(&pinned_app()));
        assert!(!belongs_in_menu_bar(&window_app()));
        assert!(!belongs_in_control_center(&window_app()));
    }

    #[test]
    fn partition_of_a_mixed_desktop() {
        let items = vec![
            pinned_app(),
            window_app(),
            helper("com.dec05eba.gpu_screen_recorder", "GPU Screen Recorder"),
            helper("nm-applet", "Network"),
            helper("syncthingtray", "Syncthing"),
        ];
        let dock: Vec<&str> = dock_items(&items).iter().map(|i| i.name.as_str()).collect();
        assert_eq!(dock, ["Ghostty", "Firefox"]);
        let bar: Vec<&str> = menu_bar_items(&items).iter().map(|i| i.name.as_str()).collect();
        assert_eq!(bar, ["GPU Screen Recorder", "Network", "Syncthing"]);
        // No item is in both.
        for item in &items {
            assert!(!(belongs_in_dock(item) && belongs_in_menu_bar(item)));
        }
    }
}
