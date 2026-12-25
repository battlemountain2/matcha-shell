//! Matcha Shell layer-shell UI process.
//! Chrome: matcha-bar (clear, exclusive 32), matcha-dock (frosted 0.76,
//! magnification 1.4, smart auto-hide trigger).
//! Panels (mutually exclusive, daemon-owned): matcha-launcher,
//! matcha-clipboard, matcha-control-center, matcha-notifications,
//! matcha-settings, matcha-wallpaper, matcha-lock, matcha-app-grid,
//! matcha-overview. Plus matcha-menu overlay for tray/app/window/overflow
//! menus and click-through tray tooltips. Each is an Overlay layer
//! surface created on show and destroyed on hide, anchored to all edges
//! as a transparent catcher so outside-click dismisses; only the
//! visible panel rect is drawn/blurred.
//! Presentation is wgpu swapchain directly on each layer surface
//! (transparent clear, frame-callback paced, dirty-only), replacing
//! the wl_shm CPU raster that lagged in the nested test. wl_shm stays
//! as a logged fallback only if no wgpu adapter/surface is available.
//! Daemon owns panel state: Umbriel binds call `matcha-shell msg ...`;
//! this process subscribes to daemon revision events (no polling)
//! and shows/hides to match. Running windows come from
//! foreign-toplevel protocols when the compositor offers them
//! (wlr stateful first, ext list second), /proc filtered fallback last.

mod panels;

use matcha_launcher::desktop::{scan_apps, DesktopApp};
use matcha_launcher::{fuzzy_score, IconRef};
use matcha_render::icons::IconCache;
use matcha_render::menu::{tooltip_pill, MenuHit};
use matcha_render::scene::*;
use matcha_render::text::TextEngine;
use matcha_render::gpu::{GpuRenderer, PresentOutcome, PresentTarget};
use matcha_render::{cpu, Rect, Surface};
use matcha_launcher_extras::grid::{AppEntry, AppGrid, GridEffect, GridKey};
use matcha_launcher_extras::modk::{
    shortcut_action_id, Action, ActionContext, ActionsMenu, HintState, MenuEffect, MenuKey,
    Page as ModkPage, ShortcutChord,
};
use matcha_launcher_extras::rows::{RowKind, Today};
use matcha_launcher_extras::pages::{self as pg, ClipEntry, PageData, PageId, PageRow, PageStore, WindowEntry};
use matcha_settings_ui::lock::LockScreen;
use matcha_settings_ui::model::SettingsWindow;
use matcha_settings_ui::wallpaper::{self as wp_catalog, Picker};
use matcha_shell_ui::animation::{
    apply_modk_transform, apply_panel_transform, apply_selection_glide, LauncherMotion,
};
use matcha_shell_ui::live_data::{
    battery_status, calendar_dir, clear_private_ics_url, fetch_weather, load_all_calendar,
    now_unix, private_ics_instructions, probe_media, save_private_ics_url, BatteryStatus,
    CalEvent, CalendarLoad, MediaState, PrivateIcsError, PrivateIcsState, UsageStore,
    WeatherCache, PRIVATE_ICS_MAX_URL_LEN, PRIVATE_ICS_SOURCE_LABEL,
};
use matcha_shell_ui::menubar::{
    adapt_bar_tray, axis_to_sni_delta, bar_glass_base_from_config, build_app_menu,
    build_bar_content, build_overflow_menu, build_window_menu, default_icon_roots,
    status_cluster, should_hide_tray_for_bar,
    effective_bar_glass, hit_test, menu_max_rows_for_output, menu_subtitle_for_item,
    overflow_items, route_bar_click, route_menu_press, scroll_menu_view_with_limit,
    should_send_input_region, tooltip_for_item, union_damage_rect, BarAction, BarWidthCache,
    LocalAction, MenuNavEffect, MenuNavKey, MenuPressEffect, MenuSource, MenuState,
    PendingMenuState, TrayIconTracker, WindowMenuEntry, WindowTargetId, BTN_LEFT, BTN_MIDDLE,
    BTN_RIGHT, MENU_EDGE_PAD, MENU_TOP_Y, TOOLTIP_DWELL,
};
use matcha_shell_ui::{aggregate_windows, app_id_matches, Panel, ShellState, WindowInfo, WindowSource};
use matcha_tray::{ClickKind, TrayCommand, TrayEvent, TrayHandle, TrayItem};
use smithay_client_toolkit::foreign_toplevel_list::{
    ForeignToplevelList, ForeignToplevelListHandler,
};
use surfaces_core::control_center::{ControlCenter, KeyboardState, NetworkState, Tile};
use surfaces_core::slider_writer::{AsyncSliderHandle, SliderEvent};
use wayland_client::backend::ObjectId;
use wayland_client::Dispatch;
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1, zwlr_foreign_toplevel_manager_v1,
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_foreign_toplevel_list, delegate_keyboard, delegate_layer,
    delegate_output, delegate_pointer,
    delegate_registry, delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
    Connection, Proxy, QueueHandle,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind { Bar, Dock, Panel(Panel), Menu, Osd, Banner, Screenshot }
impl Kind {
    fn panel(self) -> Option<Panel> {
        match self { Kind::Panel(p) => Some(p), _ => None }
    }
}

struct Surf {
    kind: Kind,
    // Dropped before `layer`: wgpu surface must die before wl_surface.
    target: Option<PresentTarget>,
    layer: LayerSurface,
    pool: Option<SlotPool>,
    width: u32,
    height: u32,
    configured: bool,
    dirty: bool,
    scale: i32,
    /// wl frame callback pacing: true while a frame is in flight.
    frame_pending: bool,
    last_present: Instant,
    /// Last input regions sent (quantized). `None` means nothing has been
    /// committed yet, so even an explicitly empty region (tooltip) is sent.
    input_sent: Option<Vec<(i32, i32, i32, i32)>>,
    /// Previous SHM content damage bounds `(x0, y0, x1, y1)` in buffer px.
    prev_damage: Option<(i32, i32, i32, i32)>,
    /// Reused CPU-fallback render buffer, no per-frame allocation.
    img: cpu::Image,
}

struct WlrWindowEntry {
    gen_id: u64,
    handle: zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1,
    info: WindowInfo,
}

#[derive(Clone, Debug)]
enum ModkTarget {
    App(String),
    Window { gen_id: String, title: String },
    Notification { id: u64, app: String, title: String },
    Row(PageRow),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CopyOutcome {
    SystemAndHistory,
    SystemOnly,
    HistoryOnly,
    Failed,
}
impl CopyOutcome {
    fn delivered_to_clipboard(self) -> bool {
        matches!(self, CopyOutcome::SystemAndHistory | CopyOutcome::SystemOnly)
    }
}

fn installed_app_ids(apps: &[DesktopApp]) -> Vec<String> {
    apps.iter().map(|a| a.id.clone()).collect()
}
struct App {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    surfaces: Vec<Surf>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    mods: Modifiers,
    state: ShellState,
    apps: Vec<DesktopApp>,
    dock_apps: Vec<DockApp>,
    clipboard: Vec<ClipEntry>,
    page: PageId,
    filter_idx: usize,
    store: PageStore,
    capture: Option<Capture>,
    undo: Option<ScopedUndo>,
    store_readonly: bool,
    status_msg: Option<(String, Instant)>,
    modk_target: Option<ModkTarget>,
    cpu_sampler: CpuSampler,
    cached_cpu: Option<u8>,
    cached_date: String,
    last_widget_tick: Instant,
    // Live launcher data (usage frecency, calendar, weather, media).
    usage: UsageStore,
    cal_events: Vec<CalEvent>,
    cal_files: usize,
    cal_invalid_files: usize,
    cal_private_state: PrivateIcsState,
    cal_private_has_source: bool,
    cal_private_stale: bool,
    cal_private_events: usize,
    cal_loaded: Instant,
    cal_gen: u64,
    cal_rx: Option<std::sync::mpsc::Receiver<(u64, CalendarLoad)>>,
    weather: Option<WeatherCache>,
    weather_fetching: bool,
    last_weather_fetch: Instant,
    weather_rx: Option<std::sync::mpsc::Receiver<Option<WeatherCache>>>,
    media: MediaState,
    last_media_probe: Instant,
    media_rx: Option<std::sync::mpsc::Receiver<MediaState>>,
    battery: Option<BatteryStatus>,
    last_battery_probe: Instant,
    last_panel: Panel,
    clock: String,
    solid: bool,
    exit: bool,
    text: TextEngine,
    icons: IconCache,
    display_ptr: usize,
    gpu: Option<GpuRenderer>,
    gpu_failed: bool,
    // Panel models (daemon mirrors tiles/dnd/wallpaper/notifications).
    cc: ControlCenter,
    cc_drag: Option<bool>, // Some(true) = dragging Display, Some(false) = dragging Sound
    cc_edit_open: bool,
    cc_status: Option<(String, Instant)>,
    brightness_writer: AsyncSliderHandle,
    volume_writer: AsyncSliderHandle,
    notifications: Vec<matcha_shell_ui::notifications::RichNotification>,
    banners: Vec<matcha_shell_ui::notifications::RichNotification>,
    banner_ids: String,
    dnd: bool,
    screenshot_open: bool,
    shot_opts: surfaces_core::screenshot::CaptureOptions,
    shot_region: Option<surfaces_core::screenshot::Region>,
    shot_drag: Option<(f32, f32)>,
    shot_status: Option<String>,
    settings_win: SettingsWindow,
    settings_query: String,
    picker: Picker,
    wallpaper_sel: usize,
    lock_screen: LockScreen,
    grid: AppGrid,
    modk: Option<ActionsMenu>,
    motion: LauncherMotion,
    hint: HintState,
    // Daemon subscribe (revision events, no status polling).
    subscribe: Option<UnixStream>,
    frame_reader: matcha_daemon_ipc::FrameReader,
    last_subscribe_try: Instant,
    revision: u64,
    workspace: u32,
    // Compositor window truth.
    windows: Vec<WindowInfo>,
    wlr_window_ids: Vec<String>,
    window_source: WindowSource,
    ext_toplevels: ForeignToplevelList,
    wlr_handles: HashMap<ObjectId, WlrWindowEntry>,
    next_window_gen: u64,
    focused_app: String,
    last_dock: Instant,
    last_clock_check: Instant,
    dock_hide_at: Option<Instant>,
    /// Icon paths resolved once at startup (stat storm was per rebuild).
    icon_paths: HashMap<String, PathBuf>,
    /// Root entries cache. root_entries() is called several times
    /// per keystroke/frame (scene, layout, hit-test, selection
    /// reconcile); rebuilding search + page_data each time was the
    /// launcher's main CPU cost. Values are Rc so a cache hit is
    /// two refcount bumps, not a deep clone of every row string
    /// (the old hit path cloned both Vecs, and the miss path
    /// cloned the built value into the cache). Key is
    /// (query, day, minute): calendar upcoming-ness and date rows
    /// are minute/day sensitive, so a query-only key served stale
    /// rows across midnight and event start times. Mutation sites
    /// still invalidate explicitly (usage, store, calendar,
    /// clipboard, windows, page change).
    rows_cache: std::cell::RefCell<Option<(
        (String, i64, u32),
        std::rc::Rc<Vec<(String, String, PathBuf)>>,
        std::rc::Rc<Vec<RootEntry>>,
    )>>,
    // System tray + menu bar + overlay menus.
    tray: TrayHandle,
    tray_items: Vec<TrayItem>,
    tray_ready: Option<bool>,
    tray_unavailable: Option<String>,
    next_request_id: u64,
    bar_glass_base: BarGlass,
    bar_glass: BarGlass,
    bar_tray: Vec<BarTrayItem>,
    bar_state: BarState,
    bar_hits: Vec<(Rect, BarHit)>,
    bar_widths: BarWidthCache,
    bar_scale: f32,
    menu_scale: f32,
    tray_roots: Vec<PathBuf>,
    tray_icons: TrayIconTracker,
    menu: Option<MenuState>,
    pending_menu: PendingMenuState,
    menu_hits: Vec<(Rect, MenuHit)>,
    menu_surface_is_tooltip: bool,
    menu_captured_handles: HashMap<WindowTargetId, (ObjectId, zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1)>,
    next_window_token: u64,
    tooltip_hover: Option<(String, Rect, Instant)>,
    tooltip_shown: Option<(String, Rect, String, Option<String>)>,
    // OSD capsule overlay (daemon-owned state, shell expires it).
    osd: Option<surfaces_core::osd::OsdState>,
    osd_shown_at: Instant,
    /// High-water OSD seq ever shown this session. The daemon keeps
    /// reporting the last capsule until hidden, so expiry alone
    /// resurrects it on the next status event unless stale seqs
    /// are refused here (surfaces_core::osd::osd_should_show).
    osd_seen_seq: u64,
    // Session/power menu model + dry-run status line.
    session_menu: surfaces_core::session::SessionMenu,
    session_status: Option<String>,
}

fn icon_path(icon: &IconRef, name: &str) -> PathBuf {
    match icon {
        IconRef::Path(p) => PathBuf::from(p),
        IconRef::Matcha(n) => owned_icon(&format!("{n}.svg")),
        IconRef::Theme(_) | IconRef::Generic => {
            let n = match icon { IconRef::Theme(t) => t.as_str(), _ => name };
            for root in ["/usr/share/icons/breeze-dark", "/usr/share/icons/breeze",
                         "/usr/share/icons/hicolor", "/usr/local/share/icons/hicolor"] {
                for rel in [format!("apps/48/{n}.svg"), format!("apps/scalable/{n}.svg"),
                            format!("scalable/apps/{n}.svg"), format!("256x256/apps/{n}.png"),
                            format!("512x512/apps/{n}.png"), format!("128x128/apps/{n}.png"),
                            format!("48x48/apps/{n}.png")] {
                    let p = PathBuf::from(root).join(&rel);
                    if p.exists() { return p; }
                }
            }
            let home = std::env::var("HOME").unwrap_or_default();
            for rel in [format!("/usr/share/pixmaps/{n}.png"),
                        format!("/usr/share/pixmaps/{n}.svg"),
                        format!("{home}/.local/share/icons/hicolor/scalable/apps/{n}.svg"),
                        format!("{home}/.local/share/icons/hicolor/512x512/apps/{n}.png"),
                        format!("{home}/.local/share/icons/hicolor/256x256/apps/{n}.png")] {
                let p = PathBuf::from(&rel);
                if p.exists() { return p; }
            }
            if let Ok(rd) = std::fs::read_dir(format!("{home}/.local/share/icons")) {
                for e in rd.flatten() {
                    for rel in [format!("apps/scalable/{n}.svg"), format!("scalable/apps/{n}.svg")] {
                        let p = e.path().join(&rel);
                        if p.exists() { return p; }
                    }
                }
            }
            breeze_icon("apps/48/system-file-manager.svg")
        }
    }
}

fn app_dirs() -> Vec<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    vec![PathBuf::from(format!("{home}/.local/share/applications")),
         PathBuf::from("/usr/share/applications"),
         PathBuf::from("/usr/local/share/applications")]
}

/// Running processes by comm, with whether every instance looks like a
/// background/tray helper (cmdline flags). Dock shows pinned + real
/// window apps only (Brayan 2026-12-24: menu-bar/status items were
/// cluttering the dock); tray helpers stay in the menu bar.
struct RunningInfo {
    count: u32,
    /// True when all instances carry background/tray flags.
    background_only: bool,
}
fn running_comms() -> HashMap<String, RunningInfo> {
    let mut map: HashMap<String, RunningInfo> = HashMap::new();
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for e in rd.flatten() {
            if !e.file_name().to_string_lossy().chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let Ok(comm) = std::fs::read_to_string(e.path().join("comm")) else { continue };
            let cmdline = std::fs::read(e.path().join("cmdline"))
                .map(|b| String::from_utf8_lossy(&b).replace('\0', " ").to_lowercase())
                .unwrap_or_default();
            let background = ["--tray", "--background", "--daemon", "--hidden",
                              "--minimized", "--service", "--indicator",
                              "--applet", "--headless", "--no-window",
                              "tray", "applet", "indicator"]
                .iter().any(|f| cmdline.contains(f));
            let info = map.entry(comm.trim().to_lowercase())
                .or_insert(RunningInfo { count: 0, background_only: true });
            info.count += 1;
            if !background { info.background_only = false; }
        }
    }
    map
}

/// Tray/menu-bar/background helpers never enter the dock as running
/// apps, even when their process matches a .desktop entry.
const DOCK_EXCLUDE_EXEC: &[&str] = &[
    "gpu-screen-recorder", "easyeffects", "pavucontrol", "voxtype",
    "openpods", "surfshark", "noctalia", "nm-applet", "blueman-applet",
    "blueman-tray", "pasystray", "volumeicon", "udiskie", "flameshot",
    "kdeconnect-indicator", "solaar", "mullvad-gui", "protonvpn-app",
    "syncthingtray", "nextcloud", "dropbox", "megasync", "fcitx5",
    "ibus-daemon", "xdg-desktop-portal", "polkit-gnome-authentication-agent-1",
    "gnome-keyring-daemon", "kwalletd6", "playerctld", "input-remapper-gtk",
    "tailscale", "keyd-application-mapper", "wl-paste", "cliphist",
];
fn is_dock_background(app: &DesktopApp, info: Option<&RunningInfo>) -> bool {
    let base = exec_base(&app.exec);
    if DOCK_EXCLUDE_EXEC.contains(&base.as_str())
        || base.starts_with("matcha-") || base.starts_with("xdg-desktop-portal")
        || base.ends_with("-applet") || base.ends_with("-tray")
        || base.ends_with("-indicator") || base.ends_with("-daemon")
    {
        return true;
    }
    let name = app.name.to_lowercase();
    if ["tray", "applet", "indicator", "screen recorder", "background"]
        .iter().any(|w| name.contains(w))
    {
        return true;
    }
    // Exec itself asks for tray/background mode.
    let exec = app.exec.to_lowercase();
    if ["--tray", "--background", "--daemon", "--hidden", "--minimized"]
        .iter().any(|f| exec.contains(f))
    {
        return true;
    }
    info.map(|i| i.background_only).unwrap_or(false)
}

fn exec_base(exec: &str) -> String {
    let first = exec.split_whitespace().next().unwrap_or("");
    PathBuf::from(first).file_name().map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn trash_status() -> (u64, u64) {
    let home = std::env::var("HOME").unwrap_or_default();
    let dir = PathBuf::from(format!("{home}/.local/share/Trash/files"));
    let (mut items, mut bytes) = (0u64, 0u64);
    fn walk(p: &std::path::Path, bytes: &mut u64, depth: u32) {
        if depth > 4 { return; }
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                if let Ok(m) = e.metadata() {
                    if m.is_dir() { walk(&e.path(), bytes, depth + 1); }
                    else { *bytes += m.len(); }
                }
            }
        }
    }
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            items += 1;
            if let Ok(m) = e.metadata() {
                if m.is_dir() { walk(&e.path(), &mut bytes, 0); } else { bytes += m.len(); }
            }
        }
    }
    (items, bytes)
}

/// Local clock "Thu Dec 24  1:46 AM" via libc, no process spawn.
fn clock_string() -> String {
    unsafe {
        let mut t: libc::time_t = 0;
        libc::time(&mut t);
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        let mut buf = [0u8; 64];
        let fmt = b"%a %b %-d  %-I:%M %p\0";
        let n = libc::strftime(buf.as_mut_ptr() as *mut libc::c_char,
                               buf.len(), fmt.as_ptr() as *const libc::c_char, &tm);
        String::from_utf8_lossy(&buf[..n]).into_owned()
    }
}

/// Local date for calculator/date rows (injected into launcher-extras).
fn today() -> Today {
    unsafe {
        let mut t: libc::time_t = 0;
        libc::time(&mut t);
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        Today { year: tm.tm_year + 1900, month: (tm.tm_mon + 1) as u32, day: tm.tm_mday as u32 }
    }
}
fn minutes_now() -> u32 {
    unsafe {
        let mut t: libc::time_t = 0;
        libc::time(&mut t);
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        (tm.tm_hour * 60 + tm.tm_min) as u32
    }
}

/// Pinned always + running window apps appended + minimized separator
/// + Trash last. With compositor windows (`Some`, even empty) the
/// running set is compositor truth only; `None` is the /proc fallback
/// with background/tray filtering (menu bar owns those helpers).
fn build_dock(apps: &[DesktopApp], icon_paths: &HashMap<String, PathBuf>,
              windows: Option<&[WindowInfo]>) -> Vec<DockApp> {
    let by_id: HashMap<&str, &DesktopApp> = apps.iter().map(|a| (a.id.as_str(), a)).collect();
    let icon_of = |app: &DesktopApp| icon_paths.get(&app.id).cloned()
        .unwrap_or_else(|| icon_path(&app.icon, &app.name));
    let mut pinned = Vec::new();
    let mut running = Vec::new();
    if let Some(windows) = windows {
        let agg = aggregate_windows(windows);
        let find = |app: &DesktopApp| agg.iter().find(|a|
            app_id_matches(&a.app_id, &app.id, &exec_base(&app.exec), &app.name));
        for id in PINNED_DESKTOP_IDS {
            if let Some(app) = by_id.get(id) {
                let info = find(app);
                let wins = info.map(|a| a.count).unwrap_or(0);
                let mut d = DockApp::new(&app.name, icon_of(app), wins > 0);
                d.action = app.id.clone();
                d.windows = wins;
                d.minimized = info.map(|a| a.all_minimized && a.count > 0).unwrap_or(false);
                d.tooltip = Some(app.name.clone());
                pinned.push(d);
            }
        }
        let pinned_ids: HashSet<&str> = PINNED_DESKTOP_IDS.iter().copied().collect();
        for info in &agg {
            let Some(app) = apps.iter().find(|a|
                app_id_matches(&info.app_id, &a.id, &exec_base(&a.exec), &a.name))
            else { continue };
            if pinned_ids.contains(app.id.as_str()) { continue; }
            if running.iter().any(|d: &DockApp| d.action == app.id) { continue; }
            let mut d = DockApp::new(&app.name, icon_of(app), true);
            d.action = app.id.clone();
            d.windows = info.count;
            d.minimized = info.all_minimized;
            d.tooltip = Some(app.name.clone());
            running.push(d);
            if running.len() >= 8 { break; }
        }
    } else {
        let comms = running_comms();
        for id in PINNED_DESKTOP_IDS {
            if let Some(app) = by_id.get(id) {
                let base = exec_base(&app.exec);
                let wins = comms.get(&base).map(|i| i.count).unwrap_or(0)
                    .max(comms.get(&app.name.to_lowercase()).map(|i| i.count).unwrap_or(0));
                let mut d = DockApp::new(&app.name, icon_of(app), wins > 0);
                d.action = app.id.clone();
                d.windows = if wins > 0 { 1 } else { 0 };
                d.tooltip = Some(app.name.clone());
                pinned.push(d);
            }
        }
        let pinned_ids: HashSet<&str> = PINNED_DESKTOP_IDS.iter().copied().collect();
        let mut seen_base: HashSet<String> = HashSet::new();
        for app in apps {
            if pinned_ids.contains(app.id.as_str()) { continue; }
            let base = exec_base(&app.exec);
            if base.len() < 3 { continue; }
            if !seen_base.insert(base.clone()) { continue; }
            let Some(info) = comms.get(&base) else { continue };
            if is_dock_background(app, Some(info)) { continue; }
            let mut d = DockApp::new(&app.name, icon_of(app), true);
            d.action = app.id.clone();
            d.windows = 1;
            d.tooltip = Some(app.name.clone());
            running.push(d);
            if running.len() >= 6 { break; }
        }
    }
    let mut dock = merge_dock(pinned, running);
    let (items, bytes) = trash_status();
    let mut trash = DockApp::new("Trash", trash_icon(trash_tier(items, bytes)), false);
    trash.separator_before = true;
    trash.tooltip = Some(trash_tooltip(items, bytes));
    trash.action = "trash".into();
    dock.push(trash);
    dock
}

fn launcher_rows(apps: &[DesktopApp], query: &str, icon_paths: &HashMap<String, PathBuf>) -> Vec<LauncherRow> {
    let q = query.trim();
    let mut scored: Vec<(i32, &DesktopApp)> = apps.iter()
        .filter_map(|a| {
            if q.is_empty() { Some((0, a)) }
            else { fuzzy_score(q, &a.name).map(|s| (s, a)) }
        }).collect();
    if q.is_empty() {
        scored.sort_by(|a, b| {
            let pa = PINNED_DESKTOP_IDS.contains(&a.1.id.as_str());
            let pb = PINNED_DESKTOP_IDS.contains(&b.1.id.as_str());
            pb.cmp(&pa).then(a.1.name.cmp(&b.1.name))
        });
    } else {
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.name.cmp(&b.1.name)));
    }
    scored.into_iter().take(7).map(|(_, a)| {
        let mut r = LauncherRow::new(&a.name,
            if a.comment.is_empty() { a.generic_name.clone() } else { a.comment.clone() },
            icon_paths.get(&a.id).cloned().unwrap_or_else(|| icon_path(&a.icon, &a.name)));
        r.action = a.id.clone();
        r
    }).collect()
}

/// Reads `/proc/stat` for real live CPU utilization (delta-based).
#[derive(Default)]
struct CpuSampler {
    prev_total: u64,
    prev_idle: u64,
    last_pct: Option<u8>,
    last_sample: Option<Instant>,
}
impl CpuSampler {
    fn sample(&mut self) -> Option<u8> {
        let should_read = self.last_sample
            .map(|t| t.elapsed() >= Duration::from_millis(800))
            .unwrap_or(true);
        if !should_read {
            return self.last_pct;
        }
        self.last_sample = Some(Instant::now());
        let stat = std::fs::read_to_string("/proc/stat").ok()?;
        let line = stat.lines().next()?;
        let mut nums = line.split_whitespace().skip(1).filter_map(|s| s.parse::<u64>().ok());
        let user = nums.next()?;
        let nice = nums.next()?;
        let system = nums.next()?;
        let idle = nums.next()?;
        let iowait = nums.next().unwrap_or(0);
        let irq = nums.next().unwrap_or(0);
        let softirq = nums.next().unwrap_or(0);
        let steal = nums.next().unwrap_or(0);
        let idle_all = idle.saturating_add(iowait);
        let total = user.saturating_add(nice).saturating_add(system)
            .saturating_add(idle_all).saturating_add(irq)
            .saturating_add(softirq).saturating_add(steal);
        if self.prev_total > 0 && total > self.prev_total {
            let dt = total - self.prev_total;
            let di = idle_all.saturating_sub(self.prev_idle);
            let busy = dt.saturating_sub(di);
            self.last_pct = Some(((busy * 100) / dt).min(100) as u8);
        }
        self.prev_total = total;
        self.prev_idle = idle_all;
        self.last_pct
    }
}

fn calendar_date_label() -> String {
    unsafe {
        let mut t: libc::time_t = 0;
        libc::time(&mut t);
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        let mut buf = [0u8; 32];
        let fmt = b"%-d %b\0";
        let n = libc::strftime(buf.as_mut_ptr() as *mut libc::c_char,
                               buf.len(), fmt.as_ptr() as *const libc::c_char, &tm);
        String::from_utf8_lossy(&buf[..n]).into_owned()
    }
}

fn today_days() -> i64 {
    let t = today();
    matcha_shell_ui::live_data::days_from_civil(t.year, t.month, t.day)
}
fn local_utc_offset_min() -> i32 {
    unsafe {
        let mut t: libc::time_t = 0;
        libc::time(&mut t);
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        (tm.tm_gmtoff / 60) as i32
    }
}

fn favorite_entries(apps: &[DesktopApp], fav_ids: &[String],
                    icon_paths: &HashMap<String, PathBuf>) -> Vec<(String, String, PathBuf)> {
    let by_id: HashMap<&str, &DesktopApp> = apps.iter().map(|a| (a.id.as_str(), a)).collect();
    fav_ids.iter()
        .filter_map(|id| by_id.get(id.as_str()))
        .take(pg::MAX_FAVORITES)
        .map(|a| {
            let icon = icon_paths.get(&a.id).cloned()
                .unwrap_or_else(|| icon_path(&a.icon, &a.name));
            (a.id.clone(), a.name.clone(), icon)
        })
        .collect()
}

/// Pure reconciliation: keep selected stable ID when it survives; otherwise
/// clamp to nearest surviving index in the displayed list.
fn shortcut_chord_for_key(ctrl: bool, keysym: Keysym) -> Option<ShortcutChord> {
    if ctrl {
        match keysym {
            Keysym::p => Some(ShortcutChord::CtrlP),
            Keysym::c => Some(ShortcutChord::CtrlC),
            Keysym::s => Some(ShortcutChord::CtrlS),
            Keysym::Return | Keysym::KP_Enter => Some(ShortcutChord::CtrlEnter),
            Keysym::BackSpace => Some(ShortcutChord::CtrlBackspace),
            _ => None,
        }
    } else if keysym == Keysym::Delete {
        Some(ShortcutChord::Delete)
    } else {
        None
    }
}

fn strip_suffix_ci<'a>(s: &'a str, suffix_lower: &str) -> Option<&'a str> {
    let want: Vec<char> = suffix_lower.chars().collect();
    let mut it = s.char_indices().rev();
    let mut cut = s.len();
    for &wc in want.iter().rev() {
        let (idx, ch) = it.next()?;
        let mut lc = ch.to_lowercase();
        if lc.next() != Some(wc) || lc.next().is_some() {
            return None;
        }
        cut = idx;
    }
    Some(&s[..cut])
}

fn strip_prefix_ci<'a>(s: &'a str, prefix_lower: &str) -> Option<&'a str> {
    let mut it = s.char_indices();
    let mut cut = 0;
    for wc in prefix_lower.chars() {
        let (idx, ch) = it.next()?;
        let mut lc = ch.to_lowercase();
        if lc.next() != Some(wc) || lc.next().is_some() {
            return None;
        }
        cut = idx + ch.len_utf8();
    }
    Some(&s[cut..])
}

fn swap_translate_query(query: &str) -> String {
    let q = query.trim();
    if let Some(p) = strip_suffix_ci(q, " in spanish") {
        format!("{} in english", p.trim())
    } else if let Some(p) = strip_suffix_ci(q, " in english") {
        format!("{} in spanish", p.trim())
    } else if let Some(p) = strip_suffix_ci(q, " en espanol") {
        format!("{} en ingles", p.trim())
    } else if let Some(p) = strip_suffix_ci(q, " en español") {
        format!("{} en inglés", p.trim())
    } else if let Some(p) = strip_suffix_ci(q, " en ingles") {
        format!("{} en espanol", p.trim())
    } else if let Some(p) = strip_suffix_ci(q, " en inglés") {
        format!("{} en español", p.trim())
    } else if let Some(row) = matcha_launcher_extras::rows::translate_row(q) {
        let to_es = row.subtitle.starts_with("Spanish");
        let (is_traduce, phrase) = if let Some(p) = strip_prefix_ci(q, "translate ") {
            (false, p.trim())
        } else if let Some(p) = strip_prefix_ci(q, "traduce ") {
            (true, p.trim())
        } else {
            return q.to_string();
        };
        if phrase.is_empty() {
            return q.to_string();
        }
        match (is_traduce, to_es) {
            (false, true) => format!("{phrase} in english"),
            (false, false) => format!("{phrase} in spanish"),
            (true, true) => format!("{phrase} en ingles"),
            (true, false) => format!("{phrase} en espanol"),
        }
    } else {
        q.to_string()
    }
}

fn window_entries_from_snapshot(
    source: WindowSource,
    windows: &[WindowInfo],
    wlr_ids: &[String],
) -> Vec<WindowEntry> {
    if source == WindowSource::WlrForeignToplevel {
        windows.iter().zip(wlr_ids.iter()).map(|(w, gid)| WindowEntry {
            handle_id: Some(gid.clone()),
            app_id: w.app_id.clone(),
            title: w.title.clone(),
            minimized: w.minimized,
            activated: w.activated,
            fullscreen: w.fullscreen,
        }).collect()
    } else {
        windows.iter().map(|w| WindowEntry {
            handle_id: None,
            app_id: w.app_id.clone(),
            title: w.title.clone(),
            minimized: w.minimized,
            activated: w.activated,
            fullscreen: w.fullscreen,
        }).collect()
    }
}

fn sort_wlr_snapshot(mut entries: Vec<(u64, WindowInfo)>) -> (Vec<String>, Vec<WindowInfo>) {
    entries.sort_by(|a, b| a.1.title.cmp(&b.1.title)
        .then(a.1.app_id.cmp(&b.1.app_id))
        .then(a.0.cmp(&b.0)));
    let ids = entries.iter().map(|(gid, _)| gid.to_string()).collect();
    let infos = entries.into_iter().map(|(_, info)| info).collect();
    (ids, infos)
}

fn selected_window_row_id(
    page: PageId,
    panel: Panel,
    query: &str,
    filter: &str,
    store: &PageStore,
    today: Today,
    selected: usize,
    windows: &[WindowInfo],
    wlr_ids: &[String],
) -> Option<String> {
    if page == PageId::Windows {
        let data = PageData {
            clipboard: Vec::new(),
            windows: window_entries_from_snapshot(WindowSource::WlrForeignToplevel, windows, wlr_ids),
        ..Default::default()
        };
        pg::rows_for(PageId::Windows, query, filter, store, &data, today)
            .into_iter()
            .nth(selected)
            .map(|r| r.id)
    } else if panel == Panel::Overview {
        wlr_ids.get(selected).map(|id| format!("window:{id}"))
    } else {
        None
    }
}

fn reconcile_wlr_selection(
    page: PageId,
    panel: Panel,
    query: &str,
    filter: &str,
    store: &PageStore,
    today: Today,
    prev_selected: usize,
    prev_windows: &[WindowInfo],
    prev_wlr_ids: &[String],
    next_windows: &[WindowInfo],
    next_wlr_ids: &[String],
) -> usize {
    if page != PageId::Windows && panel != Panel::Overview {
        return prev_selected;
    }
    let prev_id = selected_window_row_id(
        page, panel, query, filter, store, today, prev_selected, prev_windows, prev_wlr_ids,
    );
    let next_ids: Vec<String> = if page == PageId::Windows {
        let data = PageData {
            clipboard: Vec::new(),
            windows: window_entries_from_snapshot(WindowSource::WlrForeignToplevel, next_windows, next_wlr_ids),
        ..Default::default()
        };
        pg::rows_for(PageId::Windows, query, filter, store, &data, today)
            .into_iter()
            .map(|r| r.id)
            .collect()
    } else {
        next_wlr_ids.iter().map(|id| format!("window:{id}")).collect()
    };
    reconcile_selection(prev_id.as_deref(), &next_ids, prev_selected)
}

fn reconcile_selection(prev_id: Option<&str>, new_ids: &[String], prev_idx: usize) -> usize {
    if new_ids.is_empty() { return 0; }
    if let Some(id) = prev_id {
        if let Some(pos) = new_ids.iter().position(|x| x == id) {
            return pos;
        }
    }
    prev_idx.min(new_ids.len() - 1)
}


/// Cold-start Suggestions must be real user apps, not alphabetical
/// system junk (picom, ImageMagick variants, Vim). Search still
/// finds everything; this filter only gates the empty-query list.
/// Pinned apps and apps the user actually launches (frecency > 0)
/// always pass -- real use beats category guesses.
fn is_cold_suggestion(app: &DesktopApp, usage_boost: i32) -> bool {
    if usage_boost > 0 || PINNED_DESKTOP_IDS.contains(&app.id.as_str()) {
        return true;
    }
    if app.terminal {
        return false;
    }
    let base = exec_base(&app.exec);
    const NEVER: &[&str] = &[
        "picom", "compton", "swaybg", "swayidle", "hyprpaper", "waybar",
        "mako", "dunst", "kanshi", "gammastep", "wlsunset", "cliphist",
        "wl-paste", "xdg-desktop-portal", "polkit-gnome-authentication-agent-1",
    ];
    if NEVER.contains(&base.as_str())
        || DOCK_EXCLUDE_EXEC.contains(&base.as_str())
        || base.starts_with("matcha-")
        || base.starts_with("xdg-desktop-portal")
        || ["-applet", "-tray", "-indicator", "-daemon"].iter()
            .any(|suf| base.ends_with(suf))
    {
        return false;
    }
    // Variant entries ("ImageMagick (color depth=q16)",
    // "Python (v3.12)") are not apps a person opens from Suggestions.
    if app.name.contains(" (") {
        return false;
    }
    // User-installed entries (~/.local/share/applications) are real
    // by construction. System entries need a user-facing category;
    // Utility/System/Settings-only helpers stay out. No categories
    // at all = unknown, allowed but ranked last.
    if is_user_app(app) || app.categories.is_empty() {
        return true;
    }
    const USER_FACING: &[&str] = &[
        "AudioVideo", "Audio", "Video", "Player", "Recorder", "Chat",
        "Email", "WebBrowser", "Network", "Game", "Graphics", "Office",
        "Development", "IDE", "Education", "Science", "FileManager",
        "TextEditor", "InstantMessaging", "P2P", "Feed", "Calendar",
        "ContactManagement", "ProjectManagement", "Finance", "Viewer",
    ];
    app.categories.iter().any(|c| USER_FACING.contains(&c.as_str()))
}

fn is_user_app(app: &DesktopApp) -> bool {
    let home = std::env::var("HOME").unwrap_or_default();
    if home.is_empty() {
        return false;
    }
    let user_dir = format!("{home}/.local/share/applications");
    app.path.starts_with(&user_dir)
}

/// Cold rank below frecency/pinned: user-installed first, then
/// everyday categories, then name. Never alphabetical junk first.
fn cold_rank(app: &DesktopApp) -> i32 {
    let mut score = 0;
    if is_user_app(app) {
        score += 40;
    }
    for c in &app.categories {
        score += match c.as_str() {
            "WebBrowser" | "Chat" | "InstantMessaging" | "AudioVideo"
            | "Audio" | "Video" | "Player" | "Game" => 20,
            "Network" | "Graphics" | "Office" | "Development" | "IDE" => 12,
            "FileManager" | "TextEditor" | "Education" | "Science" => 6,
            _ => 0,
        };
    }
    if app.categories.is_empty() {
        score -= 10;
    }
    score
}

/// Pure root builder shared between live root and `proof-page-root.png`.
fn build_root_entries(
    apps: &[DesktopApp],
    store: &PageStore,
    data: &PageData,
    icon_paths: &HashMap<String, PathBuf>,
    raw_query: &str,
    today: Today,
    usage: &UsageStore,
    now: i64,
) -> (Vec<(String, String, PathBuf)>, Vec<RootEntry>) {
    let query = raw_query.trim();
    let page_row = |r: &PageRow, footer: &'static str| {
        let mut lr = LauncherRow::new(&r.title, &r.subtitle, matcha_shell_ui::favicon::row_icon_path(&r.icon));
        lr.action = r.id.clone();
        lr.alias = r.alias.clone();
        lr.kind = r.kind.clone();
        RootEntry { row: lr, action: RootAction::Row(r.clone()), footer }
    };
    if query.is_empty() {
        let favs = favorite_entries(apps, &store.favorites, icon_paths);
        let mut entries: Vec<RootEntry> = Vec::new();
        for (id, name, icon) in favs.iter().take(3) {
            let mut lr = LauncherRow::new(name, "", icon.clone());
            lr.action = id.clone();
            lr.kind = "Application".into();
            entries.push(RootEntry { row: lr,
                action: RootAction::App(id.clone()), footer: "Open" });
        }
        // Suggestions: actual installed apps first, ranked by usage
        // frecency then pinned set then name, then launcher pages.
        // Brayan: root must show real apps, not only commands.
        let fav_ids: std::collections::HashSet<&str> =
            favs.iter().map(|(id, _, _)| id.as_str()).collect();
        let mut sugg_apps: Vec<&DesktopApp> = apps.iter()
            .filter(|a| !fav_ids.contains(a.id.as_str()))
            .filter(|a| is_cold_suggestion(a, usage.boost(&a.id, now)))
            .collect();
        sugg_apps.sort_by(|a, b| {
            usage.boost(&b.id, now).cmp(&usage.boost(&a.id, now))
                .then(PINNED_DESKTOP_IDS.contains(&b.id.as_str())
                    .cmp(&PINNED_DESKTOP_IDS.contains(&a.id.as_str())))
                .then(cold_rank(b).cmp(&cold_rank(a)))
                .then(a.name.cmp(&b.name))
        });
        // One slot per executable: LibreOffice Start Center/Writer/
        // Calc variants must not eat the whole Suggestions list.
        {
            let mut seen_exec: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            sugg_apps.retain(|a| seen_exec.insert(exec_base(&a.exec)));
        }
        let mut sugg: Vec<RootEntry> = Vec::new();
        for app in sugg_apps.into_iter().take(4) {
            let mut lr = LauncherRow::new(&app.name,
                if app.comment.is_empty() { app.generic_name.clone() }
                else { app.comment.clone() },
                icon_paths.get(&app.id).cloned()
                    .unwrap_or_else(|| icon_path(&app.icon, &app.name)));
            lr.action = app.id.clone();
            lr.kind = "Application".into();
            sugg.push(RootEntry { row: lr,
                action: RootAction::App(app.id.clone()), footer: "Open" });
        }
        let mut cmds = pg::root_command_rows("", store);
        cmds.sort_by(|a, b| {
            usage.boost(&b.id, now).cmp(&usage.boost(&a.id, now))
                .then((!a.id.starts_with("page:")).cmp(&!b.id.starts_with("page:")))
                .then(a.title.cmp(&b.title))
        });
        for r in cmds.into_iter().take(7usize.saturating_sub(sugg.len())) {
            sugg.push(page_row(&r, "Open"));
        }
        entries.extend(sugg);
        return (favs, entries);
    }
    // Sort tuple: (tier, score, neg_title, neg_id) -> higher tier/score wins, then alpha.
    let mut scored: Vec<(u8, i32, RootEntry)> = Vec::new();
    if let Some((extra, row)) = panels::extra_launcher_row(query, today) {
        let allowed = match row.kind {
            RowKind::Calculator | RowKind::Unit | RowKind::Date => store.is_enabled("page:calculator"),
            RowKind::Translate | RowKind::TranslateMiss => store.is_enabled("tool:translate"),
        };
        if allowed {
            let (tier, score, footer) = if row.kind == RowKind::TranslateMiss {
                (pg::TIER_FUZZY, row.score, "")
            } else {
                (pg::TIER_CALC_CLAIM, row.score + 10000, "Copy")
            };
            let mut lr = extra;
            lr.kind = match row.kind {
                RowKind::Calculator => "Calculator".into(),
                RowKind::Unit => "Unit".into(),
                RowKind::Date => "Date".into(),
                RowKind::Translate => "Translate".into(),
                RowKind::TranslateMiss => "No match".into(),
            };
            scored.push((tier, score, RootEntry {
                row: lr, action: RootAction::Extra(row.copy_text.is_some()), footer }));
        }
    }
    for app in apps {
        let name_score = fuzzy_score(query, &app.name);
        let kw_score = app.keywords.iter().chain([&app.generic_name])
            .filter(|k| !k.is_empty())
            .filter_map(|k| fuzzy_score(query, k))
            .max()
            .map(|s| s - 40);
        if let Some(s) = name_score.into_iter().chain(kw_score).max() {
            let mut lr = LauncherRow::new(&app.name,
                if app.comment.is_empty() { app.generic_name.clone() }
                else { app.comment.clone() },
                icon_paths.get(&app.id).cloned()
                    .unwrap_or_else(|| icon_path(&app.icon, &app.name)));
            lr.action = app.id.clone();
            lr.kind = "Application".into();
            scored.push((pg::TIER_FUZZY, s + 200 + usage.boost(&app.id, now),
                RootEntry { row: lr,
                action: RootAction::App(app.id.clone()), footer: "Open" }));
        }
    }
    for r in pg::root_command_rows(query, store) {
        let boost = usage.boost(&r.id, now);
        scored.push((r.match_tier, r.score + 120 + boost, page_row(&r, "Open")));
    }
    // Upcoming calendar events surface in root search (cap 3).
    if store.is_enabled("page:calendar") {
        for r in pg::rows_for(PageId::Calendar, query, "Agenda", store, data, today)
            .into_iter().take(3)
        {
            scored.push((r.match_tier, r.score + 100, page_row(&r, "Copy Event")));
        }
    }
    // Snippets/quicklinks surface in root only when their page is enabled.
    for (page, footer) in [(PageId::Snippets, "Copy Snippet"),
                           (PageId::Quicklinks, "Open Link")] {
        if !store.is_enabled(&format!("page:{}", page.slug())) { continue; }
        let cap = pg::spec(page).root_cap;
        let rows = pg::rows_for(page, query, "All", store, data, today);
        for r in rows.into_iter()
            .filter(|r| page != PageId::Quicklinks || {
                let qid = r.id.trim_start_matches("quicklink:");
                !store.quicklink(qid).map(|q| q.hidden_root).unwrap_or(false)
            })
            .take(cap)
        {
            scored.push((r.match_tier, r.score + 100, page_row(&r, footer)));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0)
        .then(b.1.cmp(&a.1))
        .then(a.2.row.title.cmp(&b.2.row.title))
        .then(a.2.row.action.cmp(&b.2.row.action)));
    let has_real_hit = scored.iter().any(|(_, _, e)| !matches!(e.action, RootAction::Extra(false)));
    if !has_real_hit && !query.is_empty() {
        let fallbacks = [
            (
                format!("fallback:web:{query}"),
                format!("Search Google for \"{query}\""),
                "Google · Open in browser".to_string(),
                "Web Search",
                "favicon:www.google.com",
                "Search Google",
            ),
            (
                format!("fallback:translate:{query}"),
                format!("Translate \"{query}\""),
                "Spanish / English offline".to_string(),
                "Translate",
                "launcher-translate.svg",
                "Translate",
            ),
            (
                format!("fallback:snippet:{query}"),
                format!("Create Snippet \"{query}\""),
                "Save reusable text".to_string(),
                "Fallback",
                "launcher-snippet.svg",
                "Create",
            ),
            (
                format!("fallback:quicklink:{query}"),
                format!("Create Quicklink \"{query}\""),
                "Save URL or search template".to_string(),
                "Fallback",
                "launcher-quicklink.svg",
                "Create",
            ),
        ];
        for (id, title, subtitle, kind, icon, footer) in fallbacks {
            let allowed = if id.starts_with("fallback:translate:") {
                store.is_enabled("tool:translate")
            } else if id.starts_with("fallback:snippet:") {
                store.is_enabled("page:snippets")
            } else if id.starts_with("fallback:quicklink:") {
                store.is_enabled("page:quicklinks")
            } else { true };
            if !allowed { continue; }
            let pr = PageRow {
                id: id.clone(),
                title: title.clone(),
                subtitle: subtitle.clone(),
                kind: kind.to_string(),
                icon: icon.to_string(),
                alias: None,
                copy_text: Some(query.to_string()),
                pinned: false,
                controllable: true,
                match_tier: 0,
                detail: Vec::new(),
                score: 0,
            };
            let mut lr = LauncherRow::new(title, subtitle, matcha_shell_ui::favicon::row_icon_path(icon));
            lr.action = id;
            lr.kind = kind.into();
            scored.push((0, 0, RootEntry { row: lr, action: RootAction::Row(pr), footer }));
        }
    }
    scored.truncate(7);
    (Vec::new(), scored.into_iter().map(|(_, _, e)| e).collect())
}

enum DaemonControl {
    Ok(Vec<String>),
    NotConnected,
    Refused,
    Indeterminate,
}

/// Spawn a dedicated background slider writer (brightness or volume) that
/// coalesces drag events to latest-wins and never blocks the UI thread.
fn spawn_slider_writer(is_brightness: bool, initial: f32) -> AsyncSliderHandle {
    let (name, verb, debounce) = if is_brightness {
        ("matcha-brightness-writer", "brightness", Duration::from_millis(45))
    } else {
        ("matcha-volume-writer", "volume", Duration::from_millis(30))
    };
    AsyncSliderHandle::spawn(name, debounce, initial, move |v| {
        let clamped = if is_brightness { v.clamp(0.05, 1.0) } else { v.clamp(0.0, 1.0) };
        let pct = (clamped * 100.0).round() as i32;
        let pct_str = pct.to_string();
        let path = match matcha_daemon_ipc::socket_path(None) {
            Ok(p) => p,
            Err(_) => {
                let mut controls = surfaces_core::system_controls::Controls::from_env();
                let res = if is_brightness {
                    controls.set_brightness(clamped)
                } else {
                    controls.set_volume(clamped)
                };
                return res.map(|_| ()).map_err(|e| e.to_string());
            }
        };
        match matcha_daemon_ipc::client_checked(&path, &["control-center", verb, &pct_str]) {
            Ok(_) => Ok(()),
            Err(matcha_daemon_ipc::ClientError::Connect(_)) => {
                let mut controls = surfaces_core::system_controls::Controls::from_env();
                let res = if is_brightness {
                    controls.set_brightness(clamped)
                } else {
                    controls.set_volume(clamped)
                };
                res.map(|_| ()).map_err(|e| e.to_string())
            }
            Err(matcha_daemon_ipc::ClientError::Protocol { code, message }) => {
                Err(format!("{code} {message}"))
            }
            Err(matcha_daemon_ipc::ClientError::Indeterminate(e)) => {
                Err(format!("indeterminate: {e}"))
            }
        }
    })
}

impl App {
    fn scene_for(&mut self, kind: Kind, width: u32, height: u32) -> Surface {
        match kind {
            Kind::Bar => {
                // Owned status cluster from real probe truth; tray
                // applets owned by status cluster OR Control Center
                // (mic, volume, network, bluetooth, battery, display,
                // keyboard backlight) are hidden while real third-party
                // app icons stay untouched.
                let status = status_cluster(&self.cc, self.battery);
                let covered: std::collections::HashSet<&str> =
                    status.iter().map(|i| i.glyph.key()).collect();
                let tray: Vec<BarTrayItem> = self.bar_tray.iter()
                    .filter(|bt| {
                        self.tray_items.iter().find(|it| it.key == bt.key)
                            .map(|it| !should_hide_tray_for_bar(it, &covered, &self.cc))
                            .unwrap_or(true)
                    })
                    .cloned()
                    .collect();
                let content = build_bar_content(
                    &self.focused_app,
                    &self.clock,
                    tray,
                    status,
                    &mut self.text,
                    &mut self.bar_widths,
                    self.bar_scale,
                );
                let (surf, hits) = menu_bar_layout(width as f32, self.bar_glass, &content, &self.bar_state);
                self.bar_hits = hits;
                surf
            }
            Kind::Dock => dock(&self.dock_apps, self.state.dock_pointer,
                               self.state.dock_visible, false, self.solid),
            Kind::Panel(panel) => self.panel_scene(panel, width as f32, height as f32),
            Kind::Menu => self.menu_scene(width as f32, height as f32),
            Kind::Osd => match self.osd {
                Some(osd) => panels::osd(osd, self.solid),
                None => Surface { logical_size: (width as f32, height as f32),
                                  exclusive_zone: -1, ..Default::default() },
            },
            Kind::Banner => panels::notification_banners(&self.banners, self.solid),
            Kind::Screenshot => panels::screenshot_ui(
                &self.shot_opts, self.shot_region,
                width as f32, height as f32, self.solid,
                self.shot_status.as_deref()),
        }
    }

    fn menu_scene(&mut self, surf_w: f32, surf_h: f32) -> Surface {
        if let Some(menu) = &self.menu {
            let (surf, hits, _) = menu.compose(surf_w, surf_h, self.solid);
            self.menu_hits = hits;
            return surf;
        }
        self.menu_hits.clear();
        if self.pending_menu.is_pending() {
            // Transparent interactive catcher while OpenMenu is in flight:
            // intercepts outside clicks and pairs with exclusive keyboard Esc.
            return Surface {
                logical_size: (surf_w, surf_h),
                input_regions: vec![Rect::new(0.0, 0.0, surf_w, surf_h)],
                exclusive_zone: -1,
                ..Default::default()
            };
        }
        if let Some((_, anchor, title, body)) = &self.tooltip_shown {
            let mut pill = tooltip_pill(title, body.as_deref(), self.solid);
            let pw = pill.logical_size.0;
            let desired_x = anchor.x + (anchor.w - pw) * 0.5;
            let max_x = (surf_w - pw - MENU_EDGE_PAD).max(MENU_EDGE_PAD);
            let dx = desired_x.clamp(MENU_EDGE_PAD, max_x);
            let dy = MENU_TOP_Y.min((surf_h - pill.logical_size.1 - MENU_EDGE_PAD).max(BAR_H));
            pill.offset(dx, dy);
            return Surface {
                logical_size: (surf_w, surf_h),
                quads: pill.quads,
                texts: pill.texts,
                icons: pill.icons,
                blur_regions: pill.blur_regions,
                input_regions: Vec::new(), // click-through tooltip
                exclusive_zone: -1,
                overlays: pill.overlays,
            };
        }
        Surface {
            logical_size: (surf_w, surf_h),
            exclusive_zone: -1,
            ..Default::default()
        }
    }

    /// Panel scene offset inside the fullscreen catcher surface.
    /// Input = whole catcher (outside-click dismiss); blur = panel only.
    fn panel_scene(&mut self, panel: Panel, surf_w: f32, surf_h: f32) -> Surface {
        let solid = self.solid;
        let mut scene = match panel {
            Panel::Launcher => {
                if self.page == PageId::Calendar {
                    let rows = self.page_rows();
                    let prompt = self.capture_prompt();
                    let status = self.active_status_msg();
                    let (month_label, days, source_label) = self.calendar_month_view();
                    let empty = self.calendar_empty_state();
                    panels::calendar_page_with_empty(
                        &rows, self.state.selected, &self.state.query,
                        self.filter_idx, solid, prompt, status,
                        &month_label, &days, &source_label,
                        (&empty.0, &empty.1))
                } else if self.page != PageId::Root {
                    let rows = self.page_rows();
                    let prompt = self.capture_prompt();
                    let status = self.active_status_msg();
                    panels::launcher_page_with_prompt(
                        self.page, &rows, self.state.selected,
                        &self.state.query, self.filter_idx, solid, prompt, status)
                } else {
                    // Root: real CPU + date widgets (weather/media hidden when no source),
                    // favorites + suggestions/results from one normalized layout.
                    let (favs, entries) = self.root_entries();
                    let query_empty = self.state.query.trim().is_empty();
                    // Favorites are the first favs.len() entries; suggestion
                    // apps after them must stay visible (not swallowed).
                    let fav_shown = if query_empty {
                        matcha_render::scene::root_layout(true, true, favs.len(), entries.len()).fav_shown
                    } else { 0 };
                    let rows: Vec<LauncherRow> = entries.iter().skip(fav_shown)
                        .map(|e| e.row.clone()).collect();
                    let fav_display: Vec<(String, PathBuf)> = favs.iter()
                        .map(|(_, name, icon)| (name.clone(), icon.clone())).collect();
                    let footer = entries.get(self.state.selected)
                        .map(|e| e.footer).unwrap_or("");
                    let widgets = self.widget_snapshot();
                    let prompt = self.capture_prompt();
                    let status = self.active_status_msg();
                    launcher_live_with_prompt(&rows, self.state.selected, &fav_display,
                                              query_empty, solid, &self.state.query, query_empty,
                                              footer, self.state.modk_label(),
                                              Some(&widgets), prompt, status)
                }
            }
            Panel::Clipboard => {
                let rows = self.page_rows();
                let prompt = self.capture_prompt();
                let status = self.active_status_msg();
                panels::launcher_page_with_prompt(
                    PageId::Clipboard, &rows, self.state.selected,
                    &self.state.query, self.filter_idx, solid, prompt, status)
            }
            Panel::ControlCenter => {
                let media_view = match &self.media {
                    MediaState::Playing { artist, title } => Some(panels::CcMediaView {
                        title: title.as_str(),
                        artist: artist.as_str(),
                        playing: true,
                        paused: false,
                    }),
                    MediaState::Paused { artist, title } => Some(panels::CcMediaView {
                        title: title.as_str(),
                        artist: artist.as_str(),
                        playing: false,
                        paused: true,
                    }),
                    MediaState::NotPlaying => None,
                };
                let status = self.cc_status.as_ref()
                    .filter(|(_, at)| at.elapsed() < Duration::from_secs(4))
                    .map(|(m, _)| m.as_str());
                panels::control_center_with_state(&self.cc, solid, media_view, self.cc_edit_open, status)
            }
            Panel::Notifications => {
                let prompt = self.capture_prompt();
                let status = self.active_status_msg();
                panels::notifications_rich(
                    &self.notifications, self.dnd, self.state.selected, solid, prompt, status)
            }
            Panel::Settings => {
                let priv_status = self.cal_private_state.label(now_unix());
                let prompt = self.capture_prompt();
                let status = self.active_status_msg();
                panels::settings_with_state(
                    &self.settings_win, self.state.selected, &self.settings_query, solid,
                    Some(&priv_status), prompt, status)
            }
            Panel::Wallpaper => panels::wallpaper(&self.picker, self.wallpaper_sel, solid),
            Panel::Lock => return panels::lock(&self.lock_screen, surf_w, surf_h),
            Panel::AppGrid => {
                let icon_paths = &self.icon_paths;
                let apps = &self.apps;
                let status = self.active_status_msg();
                panels::app_grid_with_status(&self.grid, &|id| {
                    icon_paths.get(id).cloned().unwrap_or_else(||
                        apps.iter().find(|a| a.id == id)
                            .map(|a| icon_path(&a.icon, &a.name))
                            .unwrap_or_else(|| owned_icon("launcher.svg")))
                }, solid, status)
            }
            Panel::Overview => panels::overview(
                &self.windows, self.workspace, self.window_source.label(),
                self.state.selected, solid),
            Panel::Session => panels::session(
                &self.session_menu, &self.lock_screen.user_name,
                self.session_status.as_deref(), solid),
            Panel::None => Surface::default(),
        };
        let (pw, ph) = scene.logical_size;
        let now = Instant::now();
        if matches!(panel, Panel::Launcher | Panel::Clipboard) {
            apply_selection_glide(&mut self.motion, &mut scene, now);
        }
        if let Some(menu) = &self.modk {
            let heading = self.modk_heading();
            let mut overlay = panels::modk_menu_titled(
                &menu.actions, menu.selected, pw, ph, solid, heading.as_deref());
            apply_modk_transform(&mut overlay, self.motion.modk_transform(now));
            panels::composite_overlay(&mut scene, overlay);
        }
        if matches!(panel, Panel::Launcher | Panel::Clipboard) {
            apply_panel_transform(&mut scene, self.motion.panel_transform(now));
        }
        let (x, y, _, _) = panel.rect_in(surf_w, surf_h);
        scene.offset(x, y);
        scene.logical_size = (surf_w, surf_h);
        scene.input_regions = vec![matcha_render::Rect::new(0.0, 0.0, surf_w, surf_h)];
        scene
    }

    fn mark_dirty(&mut self, kind: Kind) {
        for s in &mut self.surfaces { if s.kind == kind { s.dirty = true; } }
    }
    fn mark_panel_dirty(&mut self) {
        for s in &mut self.surfaces {
            if s.kind.panel().is_some() { s.dirty = true; }
        }
    }
    /// Prewarm icons for a surface kind once (show/start/dock change),
    /// never per frame.
    fn prewarm(&mut self, kind: Kind) {
        let (width, height) = self.surfaces.iter().find(|s| s.kind == kind)
            .map(|s| (s.width, s.height)).unwrap_or((1920, 1080));
        let scene = self.scene_for(kind, width, height);
        for e in cpu::prewarm_surface(&scene, 1.0, &mut self.icons) {
            eprintln!("icon: {e}");
        }
    }

    fn make_surface(&mut self, qh: &QueueHandle<Self>, kind: Kind) {
        if self.surfaces.iter().any(|s| s.kind == kind) { return; }
        let surface = self.compositor.create_surface(qh);
        let (ns, layer) = match kind {
            Kind::Bar => ("matcha-bar", Layer::Top),
            Kind::Dock => ("matcha-dock", Layer::Top),
            Kind::Panel(panel) => (panel.namespace(), Layer::Overlay),
            Kind::Menu => ("matcha-menu", Layer::Overlay),
            Kind::Osd => ("matcha-osd", Layer::Overlay),
            // Reuse the notifications namespace so Umbriel's blur rule
            // covers banner cards without a compositor config change.
            Kind::Banner => ("matcha-notifications", Layer::Overlay),
            Kind::Screenshot => ("matcha-screenshot", Layer::Overlay),
        };
        let ls = self.layer_shell.create_layer_surface(qh, surface, layer, Some(ns), None);
        let (w, h) = match kind {
            Kind::Bar => {
                ls.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
                ls.set_exclusive_zone(32);
                ls.set_keyboard_interactivity(KeyboardInteractivity::None);
                (0, 32)
            }
            Kind::Dock => {
                ls.set_anchor(Anchor::BOTTOM);
                ls.set_exclusive_zone(0);
                ls.set_margin(0, 0, 10, 0);
                ls.set_keyboard_interactivity(KeyboardInteractivity::None);
                (dock_width(&self.dock_apps) as u32, (DOCK_HEADROOM + DOCK_SLAB_H) as u32)
            }
            Kind::Panel(_) => {
                // Fullscreen catcher: outside-click dismiss + Esc.
                // Visible panel rect is drawn inside (Panel::rect_in).
                ls.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
                ls.set_exclusive_zone(-1);
                ls.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
                (0, 0)
            }
            Kind::Osd => {
                // Click-through capsule above the dock: no keyboard,
                // no input region, never closes the open panel.
                ls.set_anchor(Anchor::BOTTOM);
                ls.set_exclusive_zone(-1);
                ls.set_margin(0, 0, surfaces_core::osd::OSD_BOTTOM_MARGIN as i32, 0);
                ls.set_keyboard_interactivity(KeyboardInteractivity::None);
                (surfaces_core::osd::OSD_W as u32, surfaces_core::osd::OSD_H as u32)
            }
            Kind::Banner => {
                // Top-right stack under the bar; keyboard never grabbed,
                // input only on the cards (scene input_regions).
                ls.set_anchor(Anchor::TOP | Anchor::RIGHT);
                ls.set_exclusive_zone(-1);
                ls.set_margin(40, 12, 0, 0);
                ls.set_keyboard_interactivity(KeyboardInteractivity::None);
                (panels::BANNER_W as u32,
                 panels::banner_stack_h(&self.banners).max(1.0) as u32)
            }
            Kind::Screenshot => {
                ls.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
                ls.set_exclusive_zone(-1);
                ls.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
                (0, 0)
            }
            Kind::Menu => {
                // Overlay catcher for menus (exclusive keyboard, click-outside
                // dismiss) or click-through tray tooltip (no keyboard grab).
                ls.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
                ls.set_exclusive_zone(-1);
                let kb = if self.menu.is_some() || self.pending_menu.is_pending() {
                    KeyboardInteractivity::Exclusive
                } else {
                    KeyboardInteractivity::None
                };
                ls.set_keyboard_interactivity(kb);
                (0, 0)
            }
        };
        ls.set_size(w, h);
        ls.commit();
        // wgpu swapchain on this wl_surface; first surface also picks
        // the adapter (compatible-surface guarantee). SHM pool is only
        // allocated if GPU presentation is unavailable, sized to this
        // surface (perf: was a fixed multi-MB pool for every surface).
        let display = self.display_ptr as *mut std::ffi::c_void;
        let wl_ptr = ls.wl_surface().id().as_ptr() as *mut std::ffi::c_void;
        let mut target = None;
        if !self.gpu_failed {
            let made = match &self.gpu {
                Some(gpu) => unsafe { gpu.create_wayland_surface(display, wl_ptr) },
                None => match unsafe { GpuRenderer::with_wayland_surface(display, wl_ptr) } {
                    Ok((gpu, t)) => {
                        println!("matcha-shell-ui: wgpu {} ({}) presentation",
                                 gpu.adapter_name, gpu.adapter_backend);
                        self.gpu = Some(gpu);
                        Ok(t)
                    }
                    Err(e) => Err(e),
                },
            };
            match made {
                Ok(t) => target = Some(t),
                Err(e) => {
                    eprintln!("wgpu presentation unavailable, wl_shm fallback: {e}");
                    self.gpu_failed = true;
                    self.gpu = None;
                }
            }
        }
        let pool = if target.is_none() {
            let pool_w = if w == 0 { 2560 } else { w };
            let pool_h = if h == 0 { 1440 } else { h };
            Some(SlotPool::new((pool_w * pool_h * 4 * 2) as usize, &self.shm).expect("shm pool"))
        } else { None };
        self.surfaces.push(Surf { kind, target, layer: ls, pool,
                                  width: if w == 0 { 1920 } else { w },
                                  height: if h == 0 { 1080 } else { h },
                                  configured: false, dirty: true, scale: 1,
                                  frame_pending: false,
                                  last_present: Instant::now() - Duration::from_secs(1),
                                  input_sent: None,
                                  prev_damage: None,
                                  img: cpu::Image { w: 0, h: 0, rgba: Vec::new() } });
        self.prewarm(kind);
    }

    fn sync_panels(&mut self, qh: &QueueHandle<Self>) {
        let want = self.state.panel;
        self.surfaces.retain(|s| s.kind.panel().is_none() || s.kind.panel() == Some(want));
        if want != self.last_panel {
            if want != Panel::None {
                // A newly opened panel supersedes any bar/tray menu/tooltip.
                self.dismiss_tooltip(qh);
                self.close_menu(qh);
            }
            // Reset all transient modal/undo state on every panel identity change.
            self.modk = None;
            self.capture = None;
            self.undo = None;
            self.modk_target = None;
            self.status_msg = None;
            if want != Panel::None {
                self.on_panel_show(want);
            }
        }
        if want != Panel::None {
            self.make_surface(qh, Kind::Panel(want));
        }
        self.last_panel = want;
        self.mark_panel_dirty();
    }

    fn sync_menu_surface(&mut self, qh: &QueueHandle<Self>) {
        let want_menu = self.menu.is_some() || self.pending_menu.is_pending();
        let want_tooltip = !want_menu && self.tooltip_shown.is_some();
        if !want_menu && !want_tooltip {
            self.surfaces.retain(|s| s.kind != Kind::Menu);
            self.menu_hits.clear();
            self.menu_surface_is_tooltip = false;
            return;
        }
        let is_tooltip = want_tooltip;
        let has_surface = self.surfaces.iter().any(|s| s.kind == Kind::Menu);
        if has_surface && self.menu_surface_is_tooltip != is_tooltip {
            // Recreate surface when switching between click-through tooltip
            // (KeyboardInteractivity::None) and interactive menu (Exclusive).
            self.surfaces.retain(|s| s.kind != Kind::Menu);
        }
        self.menu_surface_is_tooltip = is_tooltip;
        if !self.surfaces.iter().any(|s| s.kind == Kind::Menu) {
            self.make_surface(qh, Kind::Menu);
        }
        self.mark_dirty(Kind::Menu);
    }

    /// OSD surface lifecycle: created on first show, destroyed on
    /// expiry/hide. Updates only mark dirty (coalesced repeats
    /// never recreate the layer surface per media-key press).
    fn sync_osd_surface(&mut self, qh: &QueueHandle<Self>) {
        if self.osd.is_none() {
            self.surfaces.retain(|s| s.kind != Kind::Osd);
            return;
        }
        if !self.surfaces.iter().any(|s| s.kind == Kind::Osd) {
            self.make_surface(qh, Kind::Osd);
        }
        self.mark_dirty(Kind::Osd);
    }

    fn sync_banner_surface(&mut self, qh: &QueueHandle<Self>) {
        if self.banners.is_empty() || self.state.panel == Panel::Notifications {
            self.surfaces.retain(|s| s.kind != Kind::Banner);
            return;
        }
        // Recreate when stack height changes (layer size is fixed at
        // creation); same-height updates just mark dirty.
        let want_h = panels::banner_stack_h(&self.banners).max(1.0) as u32;
        let have_h = self.surfaces.iter().find(|s| s.kind == Kind::Banner)
            .map(|s| s.height);
        if have_h != Some(want_h) {
            self.surfaces.retain(|s| s.kind != Kind::Banner);
            self.make_surface(qh, Kind::Banner);
        }
        self.mark_dirty(Kind::Banner);
    }
    fn sync_screenshot_surface(&mut self, qh: &QueueHandle<Self>) {
        if !self.screenshot_open {
            self.surfaces.retain(|s| s.kind != Kind::Screenshot);
            return;
        }
        if !self.surfaces.iter().any(|s| s.kind == Kind::Screenshot) {
            self.make_surface(qh, Kind::Screenshot);
        }
        self.mark_dirty(Kind::Screenshot);
    }
    fn refresh_banners(&mut self, qh: &QueueHandle<Self>) {
        self.banners.clear();
        if let Some(fields) = self.daemon(&["notifications", "banners"]) {
            for f in &fields {
                if let Some(n) = matcha_shell_ui::notifications::parse_rich(f) {
                    self.banners.push(n);
                }
            }
        }
        self.sync_banner_surface(qh);
    }

    /// Run the screenshot: hide UI first (toolbar must not be in the
    /// shot), capture on a worker thread, then copy/save + history +
    /// a Matcha notification with the outcome. Errors are honest.
    fn run_screenshot_capture(&mut self, qh: &QueueHandle<Self>) {
        use surfaces_core::screenshot::CaptureMode;
        let opts = self.shot_opts;
        let window = if opts.mode == CaptureMode::Window {
            matcha_shell_ui::capture::focused_window_geometry()
        } else { None };
        let dir = matcha_shell_ui::capture::screenshots_dir();
        // Reserve (create) the save file only when saving; copy-only
        // must not leave an empty placeholder in Pictures.
        let save = if opts.destination.saves() {
            matcha_shell_ui::capture::save_path_now(&dir)
        } else {
            dir.join("Screenshot-unused.png")
        };
        let plan = match matcha_shell_ui::capture::plan(
            &opts, self.shot_region, window, save.clone())
        {
            Ok(p) => p,
            Err(e) => {
                // Drop the reserved empty placeholder (save only).
                if opts.destination.saves() {
                    let _ = std::fs::remove_file(&save);
                }
                self.shot_status = Some(e);
                self.mark_dirty(Kind::Screenshot);
                self.draw_dirty(qh);
                return;
            }
        };
        let _ = self.daemon(&["screenshot", "hide"]);
        self.screenshot_open = false;
        self.sync_screenshot_surface(qh);
        self.draw_dirty(qh);
        std::thread::spawn(move || {
            // Let the compositor unmap the overlay before grim reads.
            std::thread::sleep(Duration::from_millis(180));
            let result = matcha_shell_ui::capture::run(&plan, opts.delay_secs);
            let Ok(path) = matcha_daemon_ipc::socket_path(None) else { return };
            match result {
                Ok(out) => {
                    // Image joins clipboard history when copied/saved.
                    // Copy-only stores the exact grim bytes, never a
                    // clipboard re-read (stale or someone else's copy).
                    let img_path = out.saved.clone().or_else(|| {
                        matcha_shell_ui::capture::store_clipboard_image(
                            &out.png, "image/png")
                            .ok().map(|s| s.path)
                    });
                    if let Some(p) = &img_path {
                        let _ = matcha_daemon_ipc::client(&path, &[
                            "clipboard", "add-image",
                            &p.to_string_lossy(), "image/png",
                            &out.w.to_string(), &out.h.to_string(),
                            &out.png.len().to_string()]);
                    }
                    let msg = match (&out.saved, out.copied, out.copy_failed) {
                        (Some(p), true, _) => format!("Screenshot copied + saved to {}",
                            p.file_name().unwrap_or_default().to_string_lossy()),
                        (Some(p), false, true) => format!(
                            "Screenshot saved to {} (copy failed)",
                            p.file_name().unwrap_or_default().to_string_lossy()),
                        (Some(p), false, false) => format!("Screenshot saved to {}",
                            p.file_name().unwrap_or_default().to_string_lossy()),
                        (None, true, _) => "Screenshot copied to clipboard".into(),
                        // run() errors copy-only failure, so this is
                        // unreachable; never claim a capture anyway.
                        (None, false, _) => "Screenshot failed: not copied".into(),
                    };
                    let _ = matcha_daemon_ipc::client(&path,
                        &["notifications", "post", &msg]);
                }
                Err(e) => {
                    let _ = matcha_daemon_ipc::client(&path,
                        &["notifications", "post",
                          &format!("Screenshot failed: {e}")]);
                }
            }
        });
    }
    fn screenshot_segment(&mut self, label: &str, qh: &QueueHandle<Self>) {
        use surfaces_core::screenshot::{CaptureDestination, CaptureMode};
        match label {
            "Full Screen" => self.shot_opts.mode = CaptureMode::FullScreen,
            "Region" => self.shot_opts.mode = CaptureMode::Region,
            "Window" => self.shot_opts.mode = CaptureMode::Window,
            "Copy" => self.shot_opts.destination = CaptureDestination::Copy,
            "Save" => self.shot_opts.destination = CaptureDestination::Save,
            "Copy + Save" => self.shot_opts.destination = CaptureDestination::CopyAndSave,
            "Delay" => self.shot_opts.cycle_delay(),
            "Capture" => {
                self.run_screenshot_capture(qh);
                return;
            }
            _ => {}
        }
        self.shot_status = None;
        self.mark_dirty(Kind::Screenshot);
        self.draw_dirty(qh);
    }

    fn alloc_request_id(&mut self) -> u64 {
        self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
        self.next_request_id
    }

    fn alloc_window_token(&mut self) -> WindowTargetId {
        self.next_window_token = self.next_window_token.wrapping_add(1).max(1);
        WindowTargetId(self.next_window_token)
    }

    fn dismiss_tooltip(&mut self, qh: &QueueHandle<Self>) {
        self.tooltip_hover = None;
        if self.tooltip_shown.take().is_some()
            && self.menu.is_none()
            && !self.pending_menu.is_pending()
        {
            self.sync_menu_surface(qh);
        }
    }

    fn close_menu(&mut self, qh: &QueueHandle<Self>) {
        if let Some(mut prev) = self.menu.take() {
            prev.cancel_pending_submenu();
            if let MenuSource::Tray { request_id, .. } = prev.source {
                let _ = self.tray.send(TrayCommand::CloseMenu { request_id });
            }
        }
        if let Some((req_id, _, _)) = self.pending_menu.cancel() {
            let _ = self.tray.send(TrayCommand::CloseMenu { request_id: req_id });
        }
        self.menu_captured_handles.clear();
        if self.bar_state.open.take().is_some() {
            self.mark_dirty(Kind::Bar);
        }
        self.sync_menu_surface(qh);
    }

    fn open_menu_state(&mut self, state: MenuState, qh: &QueueHandle<Self>) {
        // Close any previous menu first (sending CloseMenu for tray source).
        if let Some(mut prev) = self.menu.take() {
            prev.cancel_pending_submenu();
            if let MenuSource::Tray { request_id, .. } = prev.source {
                let _ = self.tray.send(TrayCommand::CloseMenu { request_id });
            }
        }
        if !matches!(state.source, MenuSource::Tray { .. }) {
            if let Some((req_id, _, _)) = self.pending_menu.cancel() {
                let _ = self.tray.send(TrayCommand::CloseMenu { request_id: req_id });
            }
        }
        self.tooltip_hover = None;
        self.tooltip_shown = None;
        self.bar_state.open = Some(state.open_hit.clone());
        self.menu = Some(state);
        self.mark_dirty(Kind::Bar);
        self.sync_menu_surface(qh);
        self.prewarm(Kind::Menu);
    }

    fn request_tray_menu(&mut self, key: String, anchor: Rect, qh: &QueueHandle<Self>) {
        self.dismiss_tooltip(qh);
        self.menu_captured_handles.clear();
        if let Some(mut prev) = self.menu.take() {
            prev.cancel_pending_submenu();
            if let MenuSource::Tray { request_id, .. } = prev.source {
                let _ = self.tray.send(TrayCommand::CloseMenu { request_id });
            }
        }
        if let Some((old_id, _, _)) = self.pending_menu.cancel() {
            let _ = self.tray.send(TrayCommand::CloseMenu { request_id: old_id });
        }
        let req_id = self.alloc_request_id();
        self.pending_menu.start(req_id, key.clone(), anchor);
        self.bar_state.open = Some(BarHit::Tray(key.clone()));
        if !self.tray.send(TrayCommand::OpenMenu { request_id: req_id, key }) {
            // Worker rejected/exited: clear highlight and pending state immediately.
            self.pending_menu.cancel();
            self.bar_state.open = None;
        }
        self.mark_dirty(Kind::Bar);
        self.sync_menu_surface(qh);
    }

    fn focused_wlr_handle_entry(
        &self,
    ) -> Option<(ObjectId, zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1)> {
        if self.window_source != WindowSource::WlrForeignToplevel {
            return None;
        }
        self.wlr_handles
            .iter()
            .find(|(_, e)| e.info.activated)
            .map(|(id, e)| (id.clone(), e.handle.clone()))
    }

    fn open_local_bar_menu(&mut self, hit: BarHit, anchor: Rect, qh: &QueueHandle<Self>) {
        if self.bar_state.open.as_ref() == Some(&hit) && self.menu.is_some() {
            self.close_menu(qh);
            return;
        }
        self.menu_captured_handles.clear();
        let focused_target = if let Some((obj_id, handle)) = self.focused_wlr_handle_entry() {
            let tok = self.alloc_window_token();
            self.menu_captured_handles.insert(tok, (obj_id, handle));
            Some(tok)
        } else {
            None
        };
        let state = match &hit {
            BarHit::AppMenu => {
                let (view, actions) = build_app_menu(&self.focused_app, focused_target);
                MenuState::local(MenuSource::App, view, actions, anchor, hit)
            }
            BarHit::Menu(0) => {
                let entries: Vec<WindowMenuEntry> = if self.window_source == WindowSource::WlrForeignToplevel {
                    let snapshot: Vec<_> = self
                        .wlr_handles
                        .iter()
                        .map(|(obj_id, e)| {
                            (obj_id.clone(), e.handle.clone(), e.info.clone())
                        })
                        .collect();
                    snapshot
                        .into_iter()
                        .map(|(obj_id, handle, info)| {
                            let tok = self.alloc_window_token();
                            self.menu_captured_handles.insert(tok, (obj_id, handle));
                            WindowMenuEntry {
                                target: Some(tok),
                                title: info.title,
                                app_id: info.app_id,
                                activated: info.activated,
                                can_activate: true,
                            }
                        })
                        .collect()
                } else {
                    // ext-foreign-toplevel-list and /proc cannot activate windows.
                    self.windows
                        .iter()
                        .map(|info| WindowMenuEntry {
                            target: None,
                            title: info.title.clone(),
                            app_id: info.app_id.clone(),
                            activated: info.activated,
                            can_activate: false,
                        })
                        .collect()
                };
                let (view, actions) = build_window_menu(&entries, focused_target);
                MenuState::local(MenuSource::Window, view, actions, anchor, hit)
            }
            BarHit::TrayOverflow => {
                let hidden = overflow_items(&self.tray_items, &self.bar_hits);
                let (view, actions) = build_overflow_menu(
                    &hidden,
                    &self.tray_roots,
                    &mut self.icons,
                    &mut self.tray_icons,
                    self.menu_scale,
                );
                MenuState::local(MenuSource::Overflow, view, actions, anchor, hit)
            }
            _ => return,
        };
        self.open_menu_state(state, qh);
    }

    fn handle_bar_action(&mut self, action: BarAction, anchor: Rect, qh: &QueueHandle<Self>) {
        match action {
            BarAction::None => {}
            BarAction::OpenAppMenu => self.open_local_bar_menu(BarHit::AppMenu, anchor, qh),
            BarAction::OpenWindowMenu => self.open_local_bar_menu(BarHit::Menu(0), anchor, qh),
            BarAction::OpenOverflowMenu => self.open_local_bar_menu(BarHit::TrayOverflow, anchor, qh),
            BarAction::OpenTrayMenu { key } => {
                if self.bar_state.open.as_ref() == Some(&BarHit::Tray(key.clone())) && self.menu.is_some() {
                    self.close_menu(qh);
                } else {
                    self.request_tray_menu(key, anchor, qh);
                }
            }
            BarAction::ToggleControlCenter => {
                self.close_menu(qh);
                let _ = self.daemon(&["control-center", "toggle"]);
            }
            BarAction::ToggleSession => {
                self.close_menu(qh);
                let _ = self.daemon(&["session", "toggle"]);
            }
            BarAction::ToggleNotifications => {
                self.close_menu(qh);
                let _ = self.daemon(&["notifications", "toggle"]);
            }
            BarAction::TrayClick { key, kind } => {
                self.close_menu(qh);
                let x = (anchor.x + anchor.w * 0.5).round() as i32;
                let _ = self.tray.send(TrayCommand::Click { key, kind, x, y: 32 });
            }
        }
    }

    fn activate_menu_entry(&mut self, id: i32, timestamp: u32, qh: &QueueHandle<Self>) {
        let Some(menu) = self.menu.as_ref() else { return };
        match &menu.source {
            MenuSource::Tray { key, request_id } => {
                let (key, request_id) = (key.clone(), *request_id);
                let _ = self.tray.send(TrayCommand::MenuEvent {
                    request_id,
                    key,
                    id,
                    timestamp,
                });
                self.close_menu(qh);
            }
            MenuSource::App | MenuSource::Window | MenuSource::Overflow => {
                let local = menu.local_actions.get(&id).cloned();
                let anchor = menu.anchor;
                let captured = self.menu_captured_handles.clone();
                self.close_menu(qh);
                if let Some(action) = local {
                    match action {
                        LocalAction::OpenSettings => {
                            let _ = self.daemon(&["settings", "show"]);
                        }
                        LocalAction::LockScreen => {
                            let _ = self.daemon(&["lock"]);
                        }
                        LocalAction::CloseWindow(Some(tok)) => {
                            if let Some((obj_id, handle)) = captured.get(&tok) {
                                if self.wlr_handles.contains_key(obj_id) {
                                    handle.close();
                                }
                            }
                        }
                        LocalAction::MinimizeWindow(Some(tok)) => {
                            if let Some((obj_id, handle)) = captured.get(&tok) {
                                if self.wlr_handles.contains_key(obj_id) {
                                    handle.set_minimized();
                                }
                            }
                        }
                        LocalAction::ActivateWindow(tok) => {
                            if let Some((obj_id, handle)) = captured.get(&tok) {
                                if self.wlr_handles.contains_key(obj_id) {
                                    if let Some(seat) = self.seat_state.seats().next() {
                                        handle.activate(&seat);
                                    }
                                }
                            }
                        }
                        LocalAction::CloseWindow(None) | LocalAction::MinimizeWindow(None) => {}
                        LocalAction::OverflowItemClick(key) => {
                            let item_is_menu = self
                                .tray_items
                                .iter()
                                .find(|it| it.key == key)
                                .map(|it| it.item_is_menu)
                                .unwrap_or(false);
                            let act = route_bar_click(&BarHit::Tray(key), BTN_LEFT, item_is_menu);
                            self.handle_bar_action(act, anchor, qh);
                        }
                    }
                }
            }
        }
    }

    fn drain_tray(&mut self, qh: &QueueHandle<Self>) {
        while let Some(ev) = self.tray.try_recv() {
            match ev {
                TrayEvent::Items(items) => {
                    self.tray_items = items;
                    self.bar_tray = adapt_bar_tray(
                        &self.tray_items,
                        &self.tray_roots,
                        &mut self.icons,
                        &mut self.tray_icons,
                        self.bar_scale,
                    );
                    let open_gone = self.menu.as_ref().is_some_and(|m| match &m.source {
                        MenuSource::Tray { key, .. } => {
                            !self.tray_items.iter().any(|it| &it.key == key)
                        }
                        _ => false,
                    });
                    if open_gone {
                        self.close_menu(qh);
                    }
                    if self.pending_menu.active.as_ref().is_some_and(|(_, k, _)| {
                        !self.tray_items.iter().any(|it| &it.key == k)
                    }) {
                        self.pending_menu.cancel();
                        if self.menu.is_none() && self.bar_state.open.take().is_some() {
                            self.mark_dirty(Kind::Bar);
                        }
                        self.sync_menu_surface(qh);
                    }
                    if self.tooltip_hover.as_ref().is_some_and(|(k, _, _)| {
                        !self.tray_items.iter().any(|it| &it.key == k)
                    }) {
                        self.tooltip_hover = None;
                    }
                    if self.tooltip_shown.as_ref().is_some_and(|(k, _, _, _)| {
                        !self.tray_items.iter().any(|it| &it.key == k)
                    }) {
                        self.dismiss_tooltip(qh);
                    }
                    self.prewarm(Kind::Bar);
                    self.mark_dirty(Kind::Bar);
                }
                TrayEvent::Ready { watcher } => {
                    eprintln!("matcha-shell-ui: tray ready (watcher={watcher})");
                    self.tray_ready = Some(watcher);
                    self.tray_unavailable = None;
                    self.mark_dirty(Kind::Bar);
                }
                TrayEvent::Unavailable(reason) => {
                    eprintln!("matcha-shell-ui: tray unavailable: {reason}");
                    self.tray_ready = None;
                    self.tray_unavailable = Some(reason);
                    self.mark_dirty(Kind::Bar);
                }
                TrayEvent::MenuOpened { request_id, key, root } => {
                    let Some((_, _, anchor)) = self.pending_menu.take_matching(request_id, &key) else {
                        continue; // stale or cancelled request_id
                    };
                    let (title, subtitle, icon_theme_path) = self
                        .tray_items
                        .iter()
                        .find(|it| it.key == key)
                        .map(|it| {
                            (
                                Some(it.label().to_string()),
                                menu_subtitle_for_item(it),
                                it.icon_theme_path.clone(),
                            )
                        })
                        .unwrap_or((None, None, String::new()));
                    let state = MenuState::tray(
                        key,
                        request_id,
                        title,
                        subtitle,
                        icon_theme_path,
                        root,
                        anchor,
                        &self.tray_roots,
                        &mut self.icons,
                        &mut self.tray_icons,
                        self.menu_scale,
                    );
                    self.open_menu_state(state, qh);
                }
                TrayEvent::MenuUpdated { request_id, key, root } => {
                    let matches = self.menu.as_ref().is_some_and(|m| match &m.source {
                        MenuSource::Tray {
                            key: mk,
                            request_id: mr,
                        } => *mr == request_id && mk == &key,
                        _ => false,
                    });
                    if !matches {
                        continue; // stale request_id
                    }
                    if let Some(menu) = &mut self.menu {
                        menu.refresh_tray(
                            root,
                            &self.tray_roots,
                            &mut self.icons,
                            &mut self.tray_icons,
                            self.menu_scale,
                        );
                    }
                    self.prewarm(Kind::Menu);
                    self.mark_dirty(Kind::Menu);
                }
                TrayEvent::MenuInvalidated { request_id } => {
                    let pending_match = self.pending_menu.take_matching_id(request_id).is_some();
                    let open_match = self.menu.as_ref().is_some_and(|m| match &m.source {
                        MenuSource::Tray { request_id: mr, .. } => *mr == request_id,
                        _ => false,
                    });
                    if open_match {
                        if let Some(mut prev) = self.menu.take() {
                            prev.cancel_pending_submenu();
                        }
                    }
                    if pending_match || open_match {
                        self.menu_captured_handles.clear();
                        if self.bar_state.open.take().is_some() {
                            self.mark_dirty(Kind::Bar);
                        }
                        // Deliberately NO ContextMenu fallback on invalidation.
                        self.sync_menu_surface(qh);
                    }
                }
                TrayEvent::MenuFailed { request_id, key, reason } => {
                    eprintln!("matcha-shell-ui: tray menu failed for {key} (req {request_id}): {reason}");
                    let pending_anchor = self
                        .pending_menu
                        .take_matching(request_id, &key)
                        .map(|(_, _, a)| a);
                    let open_anchor = self.menu.as_ref().and_then(|m| match &m.source {
                        MenuSource::Tray {
                            key: mk,
                            request_id: mr,
                        } if *mr == request_id && mk == &key => Some(m.anchor),
                        _ => None,
                    });
                    let Some(anchor) = pending_anchor.or(open_anchor) else {
                        continue; // stale or cancelled request_id: no ContextMenu fallback
                    };
                    if open_anchor.is_some() {
                        self.close_menu(qh);
                    } else {
                        if self.bar_state.open.take().is_some() {
                            self.mark_dirty(Kind::Bar);
                        }
                        self.sync_menu_surface(qh);
                    }
                    let x = (anchor.x + anchor.w * 0.5).round() as i32;
                    let _ = self.tray.send(TrayCommand::Click {
                        key,
                        kind: ClickKind::Context,
                        x,
                        y: 32,
                    });
                }
                TrayEvent::Log(msg) => {
                    eprintln!("matcha-shell-ui: {msg}");
                }
            }
        }
    }

    /// Refresh panel data once on show, never per frame.
    fn on_panel_show(&mut self, panel: Panel) {
        if panel == Panel::Launcher {
            // Real favicons: fetch missing provider/quicklink hosts
            // in the background; neutral glyph until cache lands.
            let mut hosts: Vec<String> = pg::SEARCH_PROVIDERS.iter()
                .map(|p| p.host.to_string()).collect();
            for q in &self.store.quicklinks {
                let host = pg::template_host(&q.template);
                if pg::favicon_host_ok(&host) && !hosts.contains(&host) {
                    hosts.push(host);
                }
            }
            matcha_shell_ui::favicon::fetch_missing(hosts);
        }
        if matches!(panel, Panel::Launcher | Panel::Clipboard) {
            self.motion.trigger_open(Instant::now());
        }
        match panel {
            Panel::Clipboard => self.enter_page(PageId::Clipboard),
            Panel::Notifications => self.refresh_notifications(),
            Panel::ControlCenter => {
                self.cc_edit_open = false;
                self.cc_drag = None;
                self.cc_status = None;
                // Trigger fresh async media probe so CC media card stays live.
                if self.media_rx.is_none()
                    && self.last_media_probe.elapsed() >= Duration::from_secs(2)
                {
                    self.last_media_probe = Instant::now();
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.media_rx = Some(rx);
                    std::thread::spawn(move || { let _ = tx.send(probe_media()); });
                }
                // Real system state on show: daemon snapshot first.
                // Never repeat an indeterminate daemon snapshot locally.
                match self.daemon_control(&["control-center", "snapshot"]) {
                    DaemonControl::Ok(fields) => self.apply_cc_fields(&fields),
                    DaemonControl::NotConnected => {
                        let mut controls =
                            surfaces_core::system_controls::Controls::from_env();
                        let snap = controls.snapshot();
                        self.cc.controls_live = Some(controls.is_live());
                        self.cc.brightness_known = snap.brightness.is_some();
                        if let Some(b) = snap.brightness {
                            self.cc.brightness = b;
                            self.brightness_writer.sync_confirmed(b);
                        }
                        self.cc.volume_known = snap.volume.is_some();
                        if let Some(v) = snap.volume {
                            self.cc.volume = v;
                            self.volume_writer.sync_confirmed(v);
                        }
                        self.cc.muted_known = snap.muted.is_some();
                        if let Some(m) = snap.muted { self.cc.muted = m; }
                        self.cc.wifi_known = snap.wifi.is_some();
                        if let Some(w) = snap.wifi { self.cc.wifi = w; }
                        self.cc.network_state = snap.network_state;
                        self.cc.bluetooth_known = snap.bluetooth.is_some();
                        if let Some(b) = snap.bluetooth { self.cc.bluetooth = b; }
                        self.cc.dark_known = snap.dark.is_some();
                        if let Some(d) = snap.dark { self.cc.dark = d; }
                        if let Some(k) = snap.keyboard {
                            self.cc.keyboard_backlight = Some(k);
                            self.cc.keyboard_state = KeyboardState::Known;
                        } else if snap.keyboard_absent {
                            self.cc.keyboard_backlight = None;
                            self.cc.keyboard_state = KeyboardState::Absent;
                        } else {
                            self.cc.keyboard_backlight = None;
                            self.cc.keyboard_state = KeyboardState::Unknown;
                        }
                        self.cc.localsend_known = snap.localsend_known;
                        if snap.localsend_known {
                            self.cc.localsend_available = snap.localsend_available;
                        }
                    }
                    DaemonControl::Refused | DaemonControl::Indeterminate => {}
                }
            }
            Panel::Launcher => {
                self.hint.on_open();
                self.cached_cpu = self.cpu_sampler.sample();
                self.cached_date = calendar_date_label();
                self.last_widget_tick = Instant::now();
                self.enter_page(PageId::Root);
            }
            Panel::Session => {
                self.session_menu.reset();
                self.session_status = None;
            }
            Panel::Lock => {
                self.lock_screen.minutes = minutes_now();
                self.lock_screen.clear();
                self.lock_screen.rejected = false;
            }
            _ => {}
        }
    }

    fn daemon(&self, args: &[&str]) -> Option<Vec<String>> {
        let path = matcha_daemon_ipc::socket_path(None).ok()?;
        matcha_daemon_ipc::client(&path, args).ok()
    }

    /// Control verbs must distinguish:
    /// - confirmed pre-delivery connect failure (`NotConnected`, local fallback ok),
    /// - daemon protocol refusal (`Refused`, never retry locally),
    /// - indeterminate post-delivery timeout/drop (`Indeterminate`, NEVER retry
    ///   locally; reconcile via snapshot).
    fn daemon_control(&self, args: &[&str]) -> DaemonControl {
        let Ok(path) = matcha_daemon_ipc::socket_path(None) else {
            return DaemonControl::NotConnected;
        };
        match matcha_daemon_ipc::client_checked(&path, args) {
            Ok(fields) => DaemonControl::Ok(fields),
            Err(matcha_daemon_ipc::ClientError::Connect(_)) => DaemonControl::NotConnected,
            Err(matcha_daemon_ipc::ClientError::Protocol { .. }) => DaemonControl::Refused,
            Err(matcha_daemon_ipc::ClientError::Indeterminate(_)) => DaemonControl::Indeterminate,
        }
    }

    fn reconcile_controls(&mut self) {
        if let Some(fields) = self.daemon(&["control-center", "snapshot"]) {
            self.apply_cc_fields(&fields);
        }
    }

    fn hide_panel(&mut self, qh: &QueueHandle<Self>) {
        let panel = self.state.panel;
        if panel == Panel::None { return; }
        let _ = self.daemon(&[panel.name(), "hide"]);
        self.state.set_panel(Panel::None);
        self.sync_panels(qh);
    }

    /// Apply a daemon status snapshot/event: named visibility is truth.
    fn apply_status(&mut self, fields: &[String], qh: &QueueHandle<Self>) {
        let get = |k: &str| fields.iter().find_map(|f| f.strip_prefix(k));
        if let Some(rev) = get("revision=").and_then(|v| v.parse().ok()) {
            // Revision going backwards = daemon restarted; its OSD
            // seq counter restarted too, so reset the high-water
            // mark or the first post-restart capsule is refused.
            if rev < self.revision {
                self.osd_seen_seq = 0;
            }
            self.revision = rev;
        }
        if let Some(ws) = get("workspace=").and_then(|v| v.parse().ok()) {
            self.workspace = ws;
        }
        self.dnd = get("dnd=") == Some("1");
        self.cc.focus = self.dnd;
        self.apply_cc_fields(fields);
        if let Some(current) = get("wallpaper_current=") {
            if let Some(w) = wp_catalog::wallpaper(current) {
                self.picker.select(w.id);
                self.picker.apply();
                self.wallpaper_sel = wp_catalog::WALLPAPERS.iter()
                    .position(|x| x.id == w.id).unwrap_or(0);
            }
        }
        let dock_want = get("dock=") != Some("0");
        if dock_want != self.state.dock_visible && self.state.dock_pointer.is_none() {
            // Daemon dock verb is a visibility request; pointer hover
            // still wins while the user is on the dock.
            self.state.dock_visible = dock_want;
            self.resize_dock();
        }
        // OSD: only a seq newer than every seq already shown
        // (re)shows + resets the hide timer. Comparing against the
        // currently-shown capsule alone resurrects an expired one:
        // expiry clears self.osd, then the next status snapshot
        // still carries the same seq and it pops back up.
        match get("osd=").and_then(surfaces_core::osd::OsdState::parse_field) {
            Some(osd) if surfaces_core::osd::osd_should_show(self.osd_seen_seq, osd.seq) => {
                self.osd_seen_seq = osd.seq;
                self.osd = Some(osd);
                self.osd_shown_at = Instant::now();
                self.sync_osd_surface(qh);
            }
            Some(_) => {}
            None => {
                if self.osd.take().is_some() {
                    self.sync_osd_surface(qh);
                }
            }
        }
        let want = get("panel=").and_then(Panel::from_name).unwrap_or(Panel::None);
        if want != self.state.panel {
            self.state.set_panel(want);
            self.sync_panels(qh);
        } else {
            self.mark_panel_dirty();
        }
        if self.state.panel == Panel::Notifications {
            self.refresh_notifications();
        }
        // Banner stack follows daemon banner_ids (freedesktop ingest,
        // expiry, dismiss all bump revision + change the id set).
        let ids = get("banner_ids=").unwrap_or("").to_string();
        if ids != self.banner_ids {
            self.banner_ids = ids;
            self.refresh_banners(qh);
        } else if self.state.panel == Panel::Notifications {
            self.sync_banner_surface(qh);
        }
        let shot = get("screenshot=") == Some("1");
        if shot != self.screenshot_open {
            self.screenshot_open = shot;
            if shot {
                self.shot_region = None;
                self.shot_drag = None;
                self.shot_status = None;
            }
            self.sync_screenshot_surface(qh);
        }
    }

    /// Tile/slider/pill fields from a daemon status or snapshot frame.
    fn apply_cc_fields(&mut self, fields: &[String]) {
        let get = |k: &str| fields.iter().find_map(|f| f.strip_prefix(k));
        if let Some(v) = get("dnd=") {
            self.dnd = v == "1";
            self.cc.focus = self.dnd;
        }
        for (key, tile) in [("tile_wifi=", Tile::Wifi), ("tile_bluetooth=", Tile::Bluetooth),
                            ("tile_dark=", Tile::Dark), ("tile_airplane=", Tile::Airplane)] {
            if let Some(v) = get(key) {
                let on = v == "1";
                match tile {
                    Tile::Wifi => self.cc.wifi = on,
                    Tile::Bluetooth => self.cc.bluetooth = on,
                    Tile::Dark => self.cc.dark = on,
                    Tile::Airplane => self.cc.airplane = on,
                    Tile::Focus => {}
                }
            }
        }
        if let Some(v) = get("network_state=") {
            self.cc.network_state = match v {
                "wifi_connected" => NetworkState::WifiConnected,
                "wifi_disconnected" => NetworkState::WifiDisconnected,
                "ethernet" => NetworkState::Ethernet,
                "off" => NetworkState::Off,
                "unavailable" => NetworkState::Unavailable,
                _ => NetworkState::Unknown,
            };
        }
        if let Some(v) = get("controls_live=") {
            self.cc.controls_live = Some(v == "1");
        }
        if let Some(v) = get("wifi_known=") { self.cc.wifi_known = v == "1"; }
        if let Some(v) = get("bluetooth_known=") { self.cc.bluetooth_known = v == "1"; }
        if let Some(v) = get("dark_known=") { self.cc.dark_known = v == "1"; }
        if let Some(v) = get("brightness_known=") { self.cc.brightness_known = v == "1"; }
        if let Some(v) = get("volume_known=") { self.cc.volume_known = v == "1"; }
        if let Some(v) = get("muted_known=") { self.cc.muted_known = v == "1"; }
        if let Some(v) = get("localsend_known=") { self.cc.localsend_known = v == "1"; }
        if let Some(v) = get("brightness=").and_then(|v| v.parse::<f32>().ok()) {
            if self.cc.brightness_known || get("brightness_known=").is_none() {
                let norm = (v / 100.0).clamp(0.0, 1.0);
                if self.cc_drag != Some(true) {
                    self.cc.brightness = norm;
                }
                self.brightness_writer.sync_confirmed(norm);
            }
        }
        if let Some(v) = get("volume=").and_then(|v| v.parse::<f32>().ok()) {
            if self.cc.volume_known || get("volume_known=").is_none() {
                let norm = (v / 100.0).clamp(0.0, 1.0);
                if self.cc_drag != Some(false) {
                    self.cc.volume = norm;
                }
                self.volume_writer.sync_confirmed(norm);
            }
        }
        if let Some(v) = get("muted=") {
            if self.cc.muted_known || get("muted_known=").is_none() {
                self.cc.muted = v == "1";
            }
        }
        if let Some(v) = get("keyboard=") {
            self.cc.keyboard_backlight =
                v.parse::<f32>().ok().map(|n| (n / 100.0).clamp(0.0, 1.0));
        }
        if let Some(v) = get("keyboard_state=") {
            self.cc.keyboard_state = match v {
                "known" => KeyboardState::Known,
                "absent" => KeyboardState::Absent,
                _ => KeyboardState::Unknown,
            };
        } else if get("keyboard=").is_some() {
            self.cc.keyboard_state = if self.cc.keyboard_backlight.is_some() {
                KeyboardState::Known
            } else {
                KeyboardState::Unknown
            };
        }
        if let Some(v) = get("localsend=") {
            if self.cc.localsend_known || get("localsend_known=").is_none() {
                self.cc.localsend_available = v == "1";
            }
        }
        for (key, is_wifi) in [
            ("airplane_wifi_before=", true),
            ("airplane_bluetooth_before=", false),
        ] {
            if let Some(v) = get(key) {
                let parsed = match v {
                    "1" => Some(true),
                    "0" => Some(false),
                    _ => None,
                };
                let (rw, rb) = self.cc.remembered_radios();
                if is_wifi {
                    self.cc.set_remembered_radios(parsed, rb);
                } else {
                    self.cc.set_remembered_radios(rw, parsed);
                }
            }
        }
    }

    fn set_cc_status(&mut self, msg: impl Into<String>) {
        self.cc_status = Some((msg.into(), Instant::now()));
        self.mark_panel_dirty();
    }

    /// Slider set: instant optimistic UI update + debounced, coalesced,
    /// latest-wins async write off the UI thread. `commit = true` on
    /// pointer release / discrete key step bypasses debounce so the
    /// final value is always applied; errors roll back honestly when
    /// drained in `poll_live_workers`.
    fn apply_slider(&mut self, is_brightness: bool, v: f32, commit: bool) {
        let clamped = if is_brightness {
            self.cc.set_brightness(v);
            self.cc.brightness
        } else {
            self.cc.set_volume(v);
            self.cc.volume
        };
        let writer = if is_brightness { &self.brightness_writer } else { &self.volume_writer };
        if commit {
            writer.commit(clamped);
        } else {
            writer.submit(clamped);
        }
        self.mark_panel_dirty();
    }

    fn run_media_action(&mut self, verb: &'static str) {
        if !surfaces_core::system_controls::is_live_env_value(
            std::env::var(surfaces_core::system_controls::LIVE_ENV).ok().as_deref()
        ) {
            self.set_cc_status(format!("Dry-run: playerctl {verb}"));
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("matcha-media-ctl".into())
            .spawn(move || {
                let _ = Command::new("playerctl")
                    .arg(verb)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
            });
        if spawned.is_ok() {
            self.last_media_probe = Instant::now() - Duration::from_secs(10);
        } else {
            self.set_cc_status("Media control failed");
        }
    }

    fn toggle_mute(&mut self) {
        match self.daemon_control(&["control-center", "mute", "toggle"]) {
            DaemonControl::Ok(fields) => self.apply_cc_fields(&fields),
            DaemonControl::NotConnected => {
                let mut controls = surfaces_core::system_controls::Controls::from_env();
                let target = if controls.is_live() {
                    match controls.muted() {
                        Ok(cur) => !cur,
                        Err(_) => {
                            self.mark_panel_dirty();
                            return;
                        }
                    }
                } else {
                    !self.cc.muted
                };
                if controls.set_muted(target).is_ok() {
                    self.cc.muted = target;
                }
            }
            DaemonControl::Refused => {}
            DaemonControl::Indeterminate => self.reconcile_controls(),
        }
        self.mark_panel_dirty();
    }

    /// Subscribe to daemon revision events; reconnect with backoff.
    /// Fallback while disconnected: panels still work locally (Esc /
    /// outside-click hide), daemon verbs resume on reconnect.
    fn ensure_subscribe(&mut self, qh: &QueueHandle<Self>) {
        if self.subscribe.is_some() { return; }
        if self.last_subscribe_try.elapsed() < Duration::from_secs(2) { return; }
        self.last_subscribe_try = Instant::now();
        let Ok(path) = matcha_daemon_ipc::socket_path(None) else { return };
        match matcha_daemon_ipc::subscribe_stream(&path) {
            Ok((stream, fields)) => {
                println!("matcha-shell-ui: daemon subscribe connected (revision events)");
                self.subscribe = Some(stream);
                self.frame_reader = matcha_daemon_ipc::FrameReader::new();
                self.apply_status(&fields, qh);
            }
            Err(e) => eprintln!("daemon subscribe unavailable, retrying: {e}"),
        }
    }

    fn drain_subscribe(&mut self, qh: &QueueHandle<Self>) {
        let mut events: Vec<Vec<String>> = Vec::new();
        let mut dead = false;
        if let Some(stream) = &mut self.subscribe {
            let mut buf = [0u8; 8192];
            loop {
                match stream.read(&mut buf) {
                    Ok(0) => { dead = true; break; }
                    Ok(n) => match self.frame_reader.push(&buf[..n]) {
                        Ok(frames) => events.extend(frames.into_iter()
                            .filter(|f| f.get(2).map(String::as_str) == Some("event"))
                            .map(|f| f[3..].to_vec())),
                        Err(e) => {
                            eprintln!("daemon subscribe framing error: {e}");
                            dead = true;
                            break;
                        }
                    },
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(e) => {
                        eprintln!("daemon subscribe read error: {e}");
                        dead = true;
                        break;
                    }
                }
            }
        }
        if dead {
            eprintln!("daemon subscribe closed, will reconnect");
            self.subscribe = None;
        }
        for fields in events {
            self.apply_status(&fields, qh);
        }
    }

    /// Timers + tray event drain: clock, trash/dock refresh, subscribe
    /// reconnect, nonblocking tray channel drain (<=100ms idle poll
    /// latency), and tray tooltip 600ms hover dwell.
    /// Panel state arrives by subscribe event, never by polling.
    fn tick(&mut self, qh: &QueueHandle<Self>) {
        if let Some(osd) = self.osd {
            if !surfaces_core::osd::osd_visible(
                0, self.osd_shown_at.elapsed().as_millis() as u64)
            {
                self.osd = None;
                self.sync_osd_surface(qh);
                // Clear the daemon's copy of exactly this seq so
                // later snapshots report osd=none; conditional, so
                // a newer press in flight is never killed.
                let seq = osd.seq.to_string();
                let _ = self.daemon(&["osd", "hide", &seq]);
            }
        }
        self.drain_tray(qh);
        self.ensure_subscribe(qh);
        if let Some((_, exp)) = &self.status_msg {
            if Instant::now() >= *exp {
                self.status_msg = None;
                self.mark_panel_dirty();
            }
        }
        if self.state.panel == Panel::Launcher && self.page == PageId::Root
            && self.last_widget_tick.elapsed() >= Duration::from_secs(1)
        {
            self.last_widget_tick = Instant::now();
            let cpu = self.cpu_sampler.sample();
            let date = calendar_date_label();
            let changed = cpu != self.cached_cpu || date != self.cached_date;
            self.cached_cpu = cpu;
            self.cached_date = date;
            // Media probe runs on a worker (playerctl has a hard
            // timeout there too); UI renders the latest snapshot.
            if self.media_rx.is_none()
                && self.last_media_probe.elapsed() >= Duration::from_secs(2)
            {
                self.last_media_probe = Instant::now();
                let (tx, rx) = std::sync::mpsc::channel();
                self.media_rx = Some(rx);
                std::thread::spawn(move || {
                    let _ = tx.send(probe_media());
                });
            }
            if self.cal_loaded.elapsed() >= Duration::from_secs(60) {
                self.refresh_calendar();
            }
            if changed {
                self.mark_panel_dirty();
            }
        }
        // Drain async slider workers (never block UI; roll back honestly on failure).
        for ev in self.brightness_writer.poll_events() {
            match ev {
                SliderEvent::Applied { value, latest: true } => {
                    if self.cc_drag != Some(true) {
                        self.cc.brightness = value;
                    }
                    self.cc.brightness_known = true;
                    self.mark_panel_dirty();
                }
                SliderEvent::Failed { rollback, error } => {
                    self.cc.brightness = rollback;
                    eprintln!("matcha-shell-ui: brightness write failed: {error}");
                    self.set_cc_status("Brightness failed");
                }
                SliderEvent::Applied { .. } => {}
            }
        }
        for ev in self.volume_writer.poll_events() {
            match ev {
                SliderEvent::Applied { value, latest: true } => {
                    if self.cc_drag != Some(false) {
                        self.cc.volume = value;
                    }
                    self.cc.volume_known = true;
                    self.mark_panel_dirty();
                }
                SliderEvent::Failed { rollback, error } => {
                    self.cc.volume = rollback;
                    eprintln!("matcha-shell-ui: volume write failed: {error}");
                    self.set_cc_status("Volume failed");
                }
                SliderEvent::Applied { .. } => {}
            }
        }
        if self.cc_status.as_ref().is_some_and(|(_, at)| at.elapsed() >= Duration::from_secs(4)) {
            self.cc_status = None;
            self.mark_panel_dirty();
        }
        // Collect finished media/calendar workers; never block.
        if let Some(rx) = &self.media_rx {
            if let Ok(media) = rx.try_recv() {
                self.media_rx = None;
                if media != self.media {
                    self.media = media;
                    self.mark_panel_dirty();
                }
            }
        }
        if let Some(rx) = &self.cal_rx {
            match rx.try_recv() {
                Ok((gen, load)) => {
                    self.cal_rx = None;
                    if gen == self.cal_gen {
                        self.cal_events = load.events;
                        self.cal_files = load.valid_files;
                        self.cal_invalid_files = load.invalid_files;
                        self.cal_private_state = load.private_state;
                        self.cal_private_has_source = load.private_has_source;
                        self.cal_private_stale = load.private_stale;
                        self.cal_private_events = load.private_event_count;
                        self.cal_loaded = Instant::now();
                        *self.rows_cache.borrow_mut() = None;
                        self.mark_panel_dirty();
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    // Never leave a disconnected receiver wedged permanently.
                    self.cal_rx = None;
                    self.cal_loaded = Instant::now();
                    self.mark_panel_dirty();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        // Battery for the menu bar status cluster (30s cadence).
        if self.last_battery_probe.elapsed() >= Duration::from_secs(30) {
            self.last_battery_probe = Instant::now();
            let battery = battery_status();
            if battery != self.battery {
                self.battery = battery;
                self.mark_dirty(Kind::Bar);
            }
        }
        // Weather: background fetch at startup + every 30 min, cache
        // fallback with stale label. Never blocks the UI thread.
        // Collect a finished background fetch first.
        if let Some(rx) = &self.weather_rx {
            if let Ok(result) = rx.try_recv() {
                self.weather_rx = None;
                self.weather_fetching = false;
                // Fresh fetch wins; failure keeps the labeled cache.
                if let Some(w) = result.or_else(WeatherCache::load) {
                    if self.weather.as_ref() != Some(&w) {
                        self.weather = Some(w);
                        self.mark_panel_dirty();
                    }
                }
            }
        }
        if !self.weather_fetching
            && self.last_weather_fetch.elapsed() >= Duration::from_secs(1800)
        {
            self.weather_fetching = true;
            self.last_weather_fetch = Instant::now();
            let (tx, rx) = std::sync::mpsc::channel();
            self.weather_rx = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(fetch_weather());
            });
        }
        if self.state.panel == Panel::None
            && self.menu.is_none() && !self.pending_menu.is_pending() && self.tooltip_shown.is_none() {
            if let Some((key, anchor, since)) = &self.tooltip_hover {
                if since.elapsed() >= TOOLTIP_DWELL {
                    let key = key.clone();
                    let anchor = *anchor;
                    if let Some(item) = self.tray_items.iter().find(|it| it.key == key) {
                        if let Some((title, body)) = tooltip_for_item(item) {
                            self.tooltip_shown = Some((key, anchor, title, body));
                            self.sync_menu_surface(qh);
                        }
                    }
                }
            }
        }
        if self.last_clock_check.elapsed() >= Duration::from_secs(1) {
            self.last_clock_check = Instant::now();
            let c = clock_string();
            if c != self.clock {
                self.clock = c;
                self.mark_dirty(Kind::Bar);
                if self.state.panel == Panel::Lock {
                    self.lock_screen.minutes = minutes_now();
                    self.mark_panel_dirty();
                }
            }
        }
        // Trash tier + (proc fallback only) running scan every 5s.
        // With a toplevel source, window changes rebuild the dock.
        if self.last_dock.elapsed() > Duration::from_secs(5) {
            self.last_dock = Instant::now();
            self.rebuild_dock();
        }
        if let Some(at) = self.dock_hide_at {
            if Instant::now() >= at && self.state.dock_pointer.is_none() {
                self.state.dock_visible = false;
                self.dock_hide_at = None;
                self.resize_dock();
            }
        }
    }

    fn rebuild_dock(&mut self) {
        let windows = if self.window_source == WindowSource::ProcFallback {
            None
        } else {
            Some(self.windows.as_slice())
        };
        let fresh = build_dock(&self.apps, &self.icon_paths, windows);
        let sig = |d: &[DockApp]| d.iter()
            .map(|a| format!("{}:{}:{}:{}:{:?}", a.action, a.running, a.windows,
                             a.minimized, a.tooltip))
            .collect::<Vec<_>>();
        if sig(&fresh) != sig(&self.dock_apps) {
            self.dock_apps = fresh;
            self.prewarm(Kind::Dock);
            self.resize_dock();
        }
    }

    /// Compositor windows changed: dock + focused app + overview.
    fn windows_changed(&mut self) {
        *self.rows_cache.borrow_mut() = None;
        if let Some(win) = self.windows.iter().find(|w| w.activated) {
            let name = self.apps.iter()
                .find(|a| app_id_matches(&win.app_id, &a.id, &exec_base(&a.exec), &a.name))
                .map(|a| a.name.clone())
                .unwrap_or_else(|| win.app_id.clone());
            if name != self.focused_app {
                self.focused_app = name;
                self.mark_dirty(Kind::Bar);
            }
        }
        self.rebuild_dock();
        if self.page == PageId::Windows { self.mark_panel_dirty(); }
        if self.state.panel == Panel::Overview {
            self.mark_panel_dirty();
        }
    }

    fn refresh_notifications(&mut self) {
        self.notifications.clear();
        if let Some(fields) = self.daemon(&["notifications", "list-rich", "20"]) {
            for f in &fields {
                if let Some(n) = matcha_shell_ui::notifications::parse_rich(f) {
                    self.notifications.push(n);
                }
            }
        }
    }

    fn refresh_clipboard(&mut self) {
        *self.rows_cache.borrow_mut() = None;
        // wl-paste sync: current system clipboard joins history
        // (deduped by daemon), text or image, so copies from any app
        // appear here. Image wins when both are offered (a copied
        // screenshot also offers a filename as text on some apps).
        let mut synced_image = false;
        if let Some((mime, bytes)) = matcha_shell_ui::capture::read_clipboard_image() {
            if let Ok(stored) = matcha_shell_ui::capture::store_clipboard_image(&bytes, &mime) {
                // Only suppress text sync when the image actually
                // landed in history (daemon ok reply).
                synced_image = self.daemon(&["clipboard", "add-image",
                    &stored.path.to_string_lossy(), &stored.mime,
                    &stored.w.to_string(), &stored.h.to_string(),
                    &stored.bytes.to_string()]).is_some();
            }
        }
        if !synced_image {
            if let Some(text) = read_clipboard_paste(8192) {
                let t = text.trim_end_matches('\n');
                if !t.is_empty() { let _ = self.daemon(&["clipboard", "add", t]); }
            }
        }
        self.clipboard.clear();
        if let Some(fields) = self.daemon(&["clipboard", "list", "0", "200"]) {
            for f in &fields {
                let mut parts = f.splitn(3, ' ');
                let id = parts.next().unwrap_or("").to_string();
                let pinned = parts.next() == Some("pinned");
                let Some(rest) = parts.next() else { continue };
                if let Some(img) = rest.strip_prefix("image ") {
                    // image <mime> <wxh> <bytes> <path%20encoded>
                    let mut ip = img.splitn(4, ' ');
                    let mime = ip.next().unwrap_or("image/png").to_string();
                    let dims = ip.next().unwrap_or("0x0");
                    let bytes: u64 = ip.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                    let path = ip.next().unwrap_or("")
                        .replace("%20", " ").replace("%25", "%");
                    let (w, h) = dims.split_once('x')
                        .map(|(a, b)| (a.parse().unwrap_or(0), b.parse().unwrap_or(0)))
                        .unwrap_or((0, 0));
                    self.clipboard.push(ClipEntry {
                        id, text: String::new(), pinned,
                        image_path: Some(path), image_mime: Some(mime),
                        image_w: w, image_h: h, image_bytes: bytes,
                    });
                } else {
                    self.clipboard.push(ClipEntry::text(id, rest.to_string(), pinned));
                }
            }
        }
    }

    fn resize_dock(&mut self) {
        let w = dock_width(&self.dock_apps) as u32;
        let h = if self.state.dock_visible { (DOCK_HEADROOM + DOCK_SLAB_H) as u32 } else { 2 };
        for s in &mut self.surfaces {
            if s.kind == Kind::Dock {
                s.layer.set_size(w, h);
                s.width = w; s.height = h; s.dirty = true;
                s.layer.commit();
            }
        }
    }

    fn draw(&mut self, idx: usize, qh: &QueueHandle<Self>) {
        let (kind, width, height, scale) = {
            let s = &self.surfaces[idx];
            (s.kind, s.width, s.height, s.scale.max(1) as f32)
        };
        let scene = self.scene_for(kind, width, height);
        if self.surfaces[idx].target.is_some() && self.gpu.is_some() {
            for e in cpu::prewarm_surface(&scene, scale, &mut self.icons) {
                eprintln!("icon: {e}");
            }
            let surf = &mut self.surfaces[idx];
            let wl = surf.layer.wl_surface().clone();
            // Input region always sent on first commit (including explicitly
            // empty tooltip region), then only when quantized rects change.
            let regions: Vec<(i32, i32, i32, i32)> = scene.input_regions.iter()
                .map(|r| (r.x.round() as i32, r.y.round() as i32,
                          r.w.round() as i32, r.h.round() as i32)).collect();
            if should_send_input_region(&surf.input_sent, &regions) {
                if let Ok(region) = Region::new(&self.compositor) {
                    for r in &regions { region.add(r.0, r.1, r.2, r.3); }
                    wl.set_input_region(Some(region.wl_region()));
                    surf.input_sent = Some(regions);
                }
            }
            let _ = surf.layer.set_buffer_scale(scale as u32);
            let (bw, bh) = scene.buffer_size(scale);
            wl.damage_buffer(0, 0, bw as i32, bh as i32);
            // Frame callback before present: present() commits, and the
            // callback paces the next dirty frame to vsync.
            wl.frame(qh, wl.clone());
            let mut target = surf.target.take().expect("checked");
            let gpu = self.gpu.as_mut().expect("checked");
            let outcome = gpu.present(&mut target, &scene, scale,
                                      &mut self.icons, &mut self.text);
            let surf = &mut self.surfaces[idx];
            surf.last_present = Instant::now();
            match outcome {
                Ok(PresentOutcome::Presented) => {
                    surf.target = Some(target);
                    surf.dirty = false;
                    surf.frame_pending = true;
                }
                Ok(PresentOutcome::Skipped) => {
                    // Occluded/timeout: keep dirty; frame callback (or
                    // the retry throttle in draw_dirty) re-drives it.
                    surf.target = Some(target);
                    surf.frame_pending = true;
                }
                Ok(PresentOutcome::Reconfigured) => {
                    surf.target = Some(target);
                    surf.frame_pending = false;
                    self.draw(idx, qh);
                }
                Err(e) => {
                    eprintln!("wgpu present failed, wl_shm fallback: {e}");
                    drop(target);
                    self.gpu = None;
                    self.gpu_failed = true;
                    for s in &mut self.surfaces {
                        s.target = None;
                        if s.pool.is_none() {
                            let bytes = (s.width.max(1) * s.height.max(1) * 4 * 2) as usize;
                            s.pool = SlotPool::new(bytes, &self.shm).ok();
                        }
                        s.frame_pending = false;
                        s.dirty = true;
                    }
                    self.draw(idx, qh);
                }
            }
            return;
        }
        for e in cpu::prewarm_surface(&scene, scale, &mut self.icons) {
            eprintln!("icon: {e}");
        }
        // Take the reuse buffer out so scene/icon borrows stay simple.
        let mut img = std::mem::replace(
            &mut self.surfaces[idx].img,
            cpu::Image { w: 0, h: 0, rgba: Vec::new() });
        cpu::render_transparent_into(&scene, scale, &mut self.icons, &mut self.text, &mut img);
        let surf = &mut self.surfaces[idx];
        let (bw, bh) = (img.w as i32, img.h as i32);
        let Some(pool) = surf.pool.as_mut() else { surf.img = img; return };
        let Ok((buffer, canvas)) = pool.create_buffer(bw, bh, bw * 4, wl_shm::Format::Argb8888)
        else { surf.img = img; return };
        // Premultiply BGRA, skipping transparent pixels (most headroom).
        for (dst, src) in canvas.chunks_exact_mut(4).zip(img.rgba.chunks_exact(4)) {
            let a = src[3] as u32;
            if a == 0 {
                dst.copy_from_slice(&[0, 0, 0, 0]);
            } else if a == 255 {
                dst[0] = src[2]; dst[1] = src[1]; dst[2] = src[0]; dst[3] = 255;
            } else {
                dst[0] = (src[2] as u32 * a / 255) as u8;
                dst[1] = (src[1] as u32 * a / 255) as u8;
                dst[2] = (src[0] as u32 * a / 255) as u8;
                dst[3] = src[3];
            }
        }
        surf.img = img;
        let wl = surf.layer.wl_surface().clone();
        // Input region always sent on first commit (including explicitly
        // empty tooltip region), then only when quantized rects change.
        let regions: Vec<(i32, i32, i32, i32)> = scene.input_regions.iter()
            .map(|r| (r.x.round() as i32, r.y.round() as i32,
                      r.w.round() as i32, r.h.round() as i32)).collect();
        if should_send_input_region(&surf.input_sent, &regions) {
            if let Ok(region) = Region::new(&self.compositor) {
                for r in &regions { region.add(r.0, r.1, r.2, r.3); }
                wl.set_input_region(Some(region.wl_region()));
                surf.input_sent = Some(regions);
            }
        }
        let _ = surf.layer.set_buffer_scale(scale as u32);
        // Damage = union of previous and current drawn content bounds so
        // closing a flyout or shrinking a menu never leaves stale pixels.
        let (mut dx0, mut dy0, mut dx1, mut dy1) = (bw, bh, 0i32, 0i32);
        let mut grow = |x: f32, y: f32, w: f32, h: f32| {
            dx0 = dx0.min((x * scale).floor() as i32);
            dy0 = dy0.min((y * scale).floor() as i32);
            dx1 = dx1.max(((x + w) * scale).ceil() as i32);
            dy1 = dy1.max(((y + h) * scale).ceil() as i32);
        };
        for q in &scene.quads { grow(q.rect.x, q.rect.y, q.rect.w, q.rect.h); }
        for i in &scene.icons { grow(i.rect.x, i.rect.y, i.rect.w, i.rect.h); }
        for tx in &scene.texts { grow(tx.x, tx.y, tx.w, tx.size * 1.6); }
        let curr = (dx1 > dx0 && dy1 > dy0).then_some((dx0, dy0, dx1, dy1));
        let (ux, uy, uw, uh) = union_damage_rect(surf.prev_damage, curr, bw, bh);
        surf.prev_damage = curr;
        wl.damage_buffer(ux, uy, uw, uh);
        wl.frame(qh, wl.clone());
        if buffer.attach_to(&wl).is_ok() {
            surf.layer.commit();
        }
        surf.dirty = false;
        surf.frame_pending = true;
        surf.last_present = Instant::now();
    }

    /// Frame-callback pacing: a surface redraws at most once per
    /// compositor frame; pointer motion between frames only marks
    /// dirty and coalesces. 100ms fallback if no frame arrives
    /// (occluded surface). Idle = zero redraws.
    fn draw_dirty(&mut self, qh: &QueueHandle<Self>) {
        let now = Instant::now();
        let animating = self.motion.settle(now);
        for i in 0..self.surfaces.len() {
            if animating && self.surfaces[i].kind.panel().is_some() {
                self.surfaces[i].dirty = true;
            }
            let s = &self.surfaces[i];
            // Dirty-only, frame-callback paced: zero idle redraws,
            // hover magnification capped at display refresh. 100ms
            // fallback if no frame arrives (occluded surface).
            let retry = s.frame_pending
                && s.last_present.elapsed() > Duration::from_millis(100);
            if s.configured && s.dirty && (!s.frame_pending || retry) {
                self.surfaces[i].frame_pending = false;
                self.draw(i, qh);
            }
        }
    }

    /// Record usage only after the process actually spawns: a
    /// broken .desktop entry must not climb Suggestions.
    fn launch_app(&mut self, id: &str) -> bool {
        let Some(app) = self.apps.iter().find(|a| a.id == id).cloned() else {
            return false;
        };
        // Strip desktop field codes (%U, %f, ...) before spawn.
        let parts: Vec<&str> = app.exec.split_whitespace()
            .filter(|p| !p.starts_with('%')).collect();
        let Some((cmd, args)) = parts.split_first() else {
            return false;
        };
        match Command::new(cmd).args(args).spawn() {
            Ok(_) => {
                self.record_usage(id);
                true
            }
            Err(e) => {
                eprintln!("launch failed for {id}: {e}");
                self.set_status(format!("Could not open {}", app.name));
                false
            }
        }
    }

    fn record_usage(&mut self, id: &str) {
        if id.is_empty() || !self.usage.enabled {
            return;
        }
        self.usage.record(id, now_unix());
        if let Err(e) = self.usage.save() {
            eprintln!("usage save failed: {e}");
        }
        *self.rows_cache.borrow_mut() = None;
    }
    fn clear_usage(&mut self) {
        let snapshot = self.usage.clone();
        self.usage.clear();
        match self.usage.save() {
            Ok(()) => {
                *self.rows_cache.borrow_mut() = None;
                self.set_status("Usage history cleared");
            }
            Err(e) => {
                self.usage = snapshot;
                eprintln!("usage clear save failed: {e}");
                self.set_status("Could not clear usage history (save failed)");
            }
        }
        self.mark_panel_dirty();
    }
    fn toggle_usage(&mut self) {
        let snapshot = self.usage.clone();
        self.usage.enabled = !self.usage.enabled;
        match self.usage.save() {
            Ok(()) => {
                *self.rows_cache.borrow_mut() = None;
                self.set_status(if self.usage.enabled {
                    "Usage history resumed"
                } else {
                    "Usage history paused"
                });
            }
            Err(e) => {
                self.usage = snapshot;
                eprintln!("usage toggle save failed: {e}");
                self.set_status("Could not change usage history (save failed)");
            }
        }
        self.mark_panel_dirty();
    }
    fn toggle_tile(&mut self, tile: Tile) {
        let name = match tile {
            Tile::Wifi => "wifi", Tile::Bluetooth => "bluetooth",
            Tile::Focus => "focus", Tile::Dark => "dark",
            Tile::Airplane => "airplane",
        };
        // Daemon owns tile state and runs the real system command;
        // subscribe event mirrors it back. Local fallback runs only on
        // confirmed pre-delivery connect failure and shares the backend
        // airplane transition and fresh toggle read rules.
        match self.daemon_control(&["control-center", "tile", name, "toggle"]) {
            DaemonControl::Ok(fields) => {
                self.apply_cc_fields(&fields);
                self.reconcile_controls();
            }
            DaemonControl::Refused => {
                self.reconcile_controls();
                self.set_cc_status(format!("{name} failed"));
            }
            DaemonControl::Indeterminate => self.reconcile_controls(),
            DaemonControl::NotConnected => {
                let mut controls = surfaces_core::system_controls::Controls::from_env();
                if tile == Tile::Focus {
                    let want = !self.cc.focus;
                    if controls.set_focus(want).is_ok() {
                        self.cc.focus = want;
                        self.dnd = want;
                    }
                } else if tile == Tile::Airplane {
                    let want = !self.cc.airplane;
                    if want {
                        let rep = controls.apply_airplane(
                            true,
                            surfaces_core::system_controls::RadioState {
                                wifi: Some(self.cc.wifi),
                                bluetooth: Some(self.cc.bluetooth),
                            },
                        );
                        if rep.error.is_none() {
                            self.cc.set_airplane_state(
                                true,
                                rep.radios.wifi,
                                rep.radios.bluetooth,
                            );
                        } else {
                            if let surfaces_core::system_controls::RadioOp::Applied(w) = rep.wifi {
                                self.cc.wifi = w;
                            } else if let Ok(w) = controls.wifi() {
                                self.cc.wifi = w;
                            }
                            if let surfaces_core::system_controls::RadioOp::Applied(b) = rep.bluetooth {
                                self.cc.bluetooth = b;
                            } else if let Ok(b) = controls.bluetooth() {
                                self.cc.bluetooth = b;
                            }
                            if let Some(e) = rep.error {
                                eprintln!("matcha-shell-ui: airplane enter failed: {e}");
                            }
                        }
                    } else {
                        let (rw, rb) = self.cc.remembered_radios();
                        if rw.is_none() && rb.is_none() {
                            eprintln!("matcha-shell-ui: refusing local airplane exit (remembered radio state unknown)");
                        } else {
                            let rep = controls.apply_airplane(
                                false,
                                surfaces_core::system_controls::RadioState {
                                    wifi: rw,
                                    bluetooth: rb,
                                },
                            );
                            if rep.error.is_none() {
                                self.cc.set_airplane_state(
                                    false,
                                    rep.radios.wifi,
                                    rep.radios.bluetooth,
                                );
                            } else {
                                let rec = controls.reconcile_airplane_exit(&rep);
                                if !rec.stay_in_airplane {
                                    self.cc.airplane = false;
                                    self.cc.set_remembered_radios(None, None);
                                }
                                if let Some(w) = rec.wifi { self.cc.wifi = w; }
                                if let Some(b) = rec.bluetooth { self.cc.bluetooth = b; }
                                if let Some(e) = rep.error {
                                    if rec.readback_confirmed_on {
                                        eprintln!("matcha-shell-ui: airplane exit failed but readback confirmed active radio(s); exited airplane: {e}");
                                    } else if rec.stay_in_airplane {
                                        eprintln!("matcha-shell-ui: airplane exit failed: {e}");
                                    } else {
                                        eprintln!("matcha-shell-ui: airplane exit incomplete: {e}");
                                    }
                                }
                            }
                        }
                    }
                } else if self.cc.tile_enabled(tile) {
                    let want = if controls.is_live() {
                        match controls.read_tile(tile) {
                            Ok(cur) => !cur,
                            Err(_) => {
                                self.mark_panel_dirty();
                                return;
                            }
                        }
                    } else {
                        !self.cc.is_on(tile)
                    };
                    if controls.set_tile(tile, want).is_ok() {
                        match tile {
                            Tile::Wifi => self.cc.wifi = want,
                            Tile::Bluetooth => self.cc.bluetooth = want,
                            Tile::Dark => self.cc.dark = want,
                            Tile::Focus | Tile::Airplane => {}
                        }
                    }
                }
            }
        }
        self.mark_panel_dirty();
    }

    fn activate_selected(&mut self, qh: &QueueHandle<Self>) {
        match self.state.panel {
            Panel::Launcher => {
                if self.page != PageId::Root {
                    if let Some(row) = self.selected_row() {
                        self.activate_row(&row, qh);
                    }
                    return;
                }
                let (_, entries) = self.root_entries();
                if let Some(entry) = entries.get(self.state.selected).cloned() {
                    match entry.action {
                        RootAction::App(id) => {
                            self.launch_app(&id);
                            self.hide_panel(qh);
                        }
                        RootAction::Row(row) => self.activate_row(&row, qh),
                        RootAction::Extra(activatable) => {
                            if !activatable {
                                // Translate miss: not activatable.
                                return;
                            }
                            if let Some((_, row)) =
                                panels::extra_launcher_row(&self.state.query, today())
                            {
                                if let Some(copy) = &row.copy_text {
                                    let outcome = self.copy_text(copy);
                                    if outcome.delivered_to_clipboard()
                                        && matches!(row.kind, RowKind::Calculator | RowKind::Unit | RowKind::Date) {
                                        let expr = row.subtitle.clone();
                                        let res = copy.clone();
                                        let _ = self.mutate_store(|s| {
                                            s.calc.record(&expr, &res);
                                            Ok(())
                                        });
                                    }
                                    if !outcome.delivered_to_clipboard() {
                                        return;
                                    }
                                }
                            }
                            self.hide_panel(qh);
                        }
                    }
                }
            }
            Panel::Clipboard => {
                if let Some(row) = self.selected_row() {
                    self.activate_row(&row, qh);
                }
            }
            Panel::ControlCenter => {
                if self.cc_edit_open {
                    self.toggle_tile(Tile::Airplane);
                } else if let Some(tile) = Tile::DEFAULT.get(self.state.selected) {
                    self.toggle_tile(*tile);
                }
            }
            Panel::Notifications => {
                if let Some(n) = self.notifications.get(self.state.selected).cloned() {
                    // Enter = default action when the app offered one,
                    // else dismiss (freedesktop convention).
                    if n.has_default_action() {
                        let _ = self.daemon(&["notifications", "action",
                            &n.id.to_string(), "default"]);
                    } else {
                        let _ = self.daemon(&["notifications", "dismiss", &n.id.to_string()]);
                    }
                    self.refresh_notifications();
                    self.mark_panel_dirty();
                }
            }
            Panel::Settings => {
                let controls = matcha_settings_ui::registry::controls_on(self.settings_win.page);
                if let Some(c) = controls.get(self.state.selected) {
                    if c.id == "appearance.solid_background" {
                        self.settings_win.solid_background = !self.settings_win.solid_background;
                        self.solid = self.settings_win.solid_background;
                        self.bar_glass = effective_bar_glass(self.bar_glass_base, self.solid);
                        for s in &mut self.surfaces { s.dirty = true; }
                    } else if c.id == "launcher.calendar_private_url" {
                        self.begin_private_ics_capture();
                    } else if c.id == "launcher.calendar_private_url_clear" {
                        self.prompt_clear_private_ics();
                    }
                }
                self.mark_panel_dirty();
            }
            Panel::Wallpaper => {
                if let Some(w) = wp_catalog::WALLPAPERS.get(self.wallpaper_sel) {
                    let _ = self.daemon(&["wallpaper", "set", w.id]);
                    self.picker.select(w.id);
                    self.picker.apply();
                    self.mark_panel_dirty();
                }
            }
            Panel::Lock => {
                // No authenticator wired yet: submit is a request the
                // daemon/compositor must answer; until then reject
                // honestly in-model rather than fake an unlock.
                use matcha_settings_ui::lock::Submit;
                if self.lock_screen.submit() != Submit::Empty {
                    self.lock_screen.reject();
                }
                self.mark_panel_dirty();
            }
            Panel::AppGrid => {
                if let Some(app) = self.grid.selected_app().cloned() {
                    self.launch_app(&app.id);
                }
                self.hide_panel(qh);
            }
            Panel::Overview => {
                self.activate_window(self.state.selected);
                self.hide_panel(qh);
            }
            Panel::Session => self.session_activate(qh),
            Panel::None => {}
        }
    }

    /// Session row activation: destructive actions arm first
    /// (model rule), second activation executes. Execution is
    /// gated on MATCHA_CONTROLS=live like every real control;
    /// dry-run keeps the panel open with an honest status line.
    fn session_activate(&mut self, qh: &QueueHandle<Self>) {
        use surfaces_core::session::{SessionAction, SessionOutcome};
        let action = match self.session_menu.activate() {
            SessionOutcome::Armed(_) => {
                self.session_status = None;
                self.mark_panel_dirty();
                return;
            }
            // Lock is disabled until PAM unlock exists; never enter
            // a lock surface nothing can unlock.
            SessionOutcome::Disabled(a) => {
                self.session_status = Some(format!(
                    "{} unavailable until PAM unlock lands", a.label()));
                self.mark_panel_dirty();
                return;
            }
            SessionOutcome::Execute(a) => a,
        };
        let live = surfaces_core::system_controls::is_live_env_value(
            std::env::var(surfaces_core::system_controls::LIVE_ENV).ok().as_deref());
        let (program, args): (&str, Vec<String>) = match action {
            SessionAction::Sleep => ("systemctl", vec!["suspend".into()]),
            SessionAction::Restart => ("systemctl", vec!["reboot".into()]),
            SessionAction::ShutDown => ("systemctl", vec!["poweroff".into()]),
            SessionAction::LogOut => match std::env::var("XDG_SESSION_ID") {
                Ok(id) if !id.is_empty() =>
                    ("loginctl", vec!["terminate-session".into(), id]),
                _ => {
                    self.session_status =
                        Some("Log Out unavailable: no XDG_SESSION_ID".into());
                    self.mark_panel_dirty();
                    return;
                }
            },
            // Disabled in the model; handled above, never executed.
            SessionAction::Lock => {
                self.session_status =
                    Some("Lock Screen unavailable until PAM unlock lands".into());
                self.mark_panel_dirty();
                return;
            }
        };
        if !live {
            self.session_status = Some(format!(
                "Dry-run: {} {} (MATCHA_CONTROLS=live to enable)",
                program, args.join(" ")));
            self.mark_panel_dirty();
            return;
        }
        match Command::new(program).args(&args).spawn() {
            Ok(_) => self.hide_panel(qh),
            Err(e) => {
                self.session_status = Some(format!("{} failed: {e}", action.label()));
                self.mark_panel_dirty();
            }
        }
    }

    fn resolve_wlr_handle(&self, gen_id: &str)
        -> Option<&zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1>
    {
        self.wlr_handles.values()
            .find(|entry| entry.gen_id.to_string() == gen_id)
            .map(|entry| &entry.handle)
    }

    fn activate_window_by_handle(&mut self, gen_id: &str) -> bool {
        let Some(seat) = self.seat_state.seats().next() else { return false };
        let Some(handle) = self.resolve_wlr_handle(gen_id) else {
            self.set_status("Window no longer available");
            return false;
        };
        handle.activate(&seat);
        true
    }

    fn activate_window(&mut self, index: usize) {
        if self.window_source != WindowSource::WlrForeignToplevel { return; }
        let gen_id = self.wlr_window_ids.get(index).cloned();
        if let Some(gid) = gen_id {
            self.activate_window_by_handle(&gid);
        }
    }

    fn modk_heading(&self) -> Option<String> {
        if let Some(target) = &self.modk_target {
            return match target {
                ModkTarget::App(app_id) => self.apps.iter().find(|a| &a.id == app_id).map(|a| a.name.clone()),
                ModkTarget::Window { title, .. } => Some(title.clone()),
                ModkTarget::Notification { app, title, .. } => Some(format!("{app} · {title}")),
                ModkTarget::Row(row) => Some(row.title.clone()),
            };
        }
        self.current_page_row().map(|r| r.title)
    }

    fn current_action_set(&self) -> Vec<Action> {
        let disabled = self.store.disabled_commands();
        let installed = installed_app_ids(&self.apps);
        match self.state.panel {
            Panel::Launcher if self.page == PageId::Root => {
                let (_, entries) = self.root_entries();
                match entries.get(self.state.selected) {
                    Some(e) => match &e.action {
                        RootAction::App(app_id) => {
                            let ctx = ActionContext {
                                item_title: Some(e.row.title.clone()),
                                is_app: true,
                                is_favorite: self.store.is_favorite(app_id),
                                favorites_full: self.store.favorites_full_in(&installed),
                                disabled,
                                usage_enabled: self.usage.enabled,
                                ..Default::default()
                            };
                            matcha_launcher_extras::modk::actions_for(ModkPage::Launcher, &ctx)
                        }
                        RootAction::Row(row) => pg::page_actions_with_usage(PageId::Root, Some(row), &self.store, self.usage.enabled),
                        RootAction::Extra(activatable) => {
                            if !*activatable {
                                return Vec::new();
                            }
                            if let Some(extra) = matcha_launcher_extras::rows::extra_row(&self.state.query, today()) {
                                match extra.kind {
                                    RowKind::Translate => {
                                        let ctx = ActionContext {
                                            has_copy_text: extra.copy_text.is_some(),
                                            disabled,
                                            usage_enabled: self.usage.enabled,
                                            ..Default::default()
                                        };
                                        matcha_launcher_extras::modk::actions_for(ModkPage::Translate, &ctx)
                                    }
                                    RowKind::Calculator | RowKind::Unit | RowKind::Date => {
                                        if let Some(row) = self.extra_page_row() {
                                            pg::page_actions_with_usage(PageId::Calculator, Some(&row), &self.store, self.usage.enabled)
                                        } else {
                                            Vec::new()
                                        }
                                    }
                                    RowKind::TranslateMiss => Vec::new(),
                                }
                            } else {
                                Vec::new()
                            }
                        }
                    },
                    None => pg::page_actions_with_usage(PageId::Root, None, &self.store, self.usage.enabled),
                }
            }
            Panel::Launcher | Panel::Clipboard => {
                pg::page_actions_with_usage(self.page, self.selected_row().as_ref(), &self.store, self.usage.enabled)
            }
            Panel::AppGrid => {
                let target = self.grid.selected_app().map(|a| a.id.clone());
                let is_fav = target.as_deref().map(|id| self.store.is_favorite(id)).unwrap_or(false);
                let ctx = ActionContext {
                    item_title: self.grid.selected_app().map(|a| a.name.clone()),
                    is_app: target.is_some(),
                    is_favorite: is_fav,
                    favorites_full: self.store.favorites_full_in(&installed),
                    disabled,
                    usage_enabled: self.usage.enabled,
                    ..Default::default()
                };
                matcha_launcher_extras::modk::actions_for(ModkPage::Launcher, &ctx)
            }
            Panel::Notifications => {
                let has_item = self.notifications.get(self.state.selected).is_some();
                let has_any = !self.notifications.is_empty();
                let ctx = ActionContext {
                    has_copy_text: has_item,
                    has_file_path: has_any,
                    disabled,
                    ..Default::default()
                };
                matcha_launcher_extras::modk::actions_for(ModkPage::Notifications, &ctx)
            }
            _ => Vec::new(),
        }
    }

    fn capture_modk_target(&self) -> Option<ModkTarget> {
        match self.state.panel {
            Panel::Launcher if self.page == PageId::Root => {
                let (_, entries) = self.root_entries();
                match entries.get(self.state.selected)? {
                    e => match &e.action {
                        RootAction::App(app_id) => Some(ModkTarget::App(app_id.clone())),
                        RootAction::Row(row) => {
                            if let Some(gid) = row.id.strip_prefix("window:") {
                                Some(ModkTarget::Window {
                                    gen_id: gid.to_string(),
                                    title: row.title.clone(),
                                })
                            } else {
                                Some(ModkTarget::Row(row.clone()))
                            }
                        }
                        RootAction::Extra(true) => self.extra_page_row().map(ModkTarget::Row),
                        RootAction::Extra(false) => None,
                    },
                }
            }
            Panel::Launcher | Panel::Clipboard => {
                let row = self.selected_row()?;
                if let Some(gid) = row.id.strip_prefix("window:") {
                    Some(ModkTarget::Window {
                        gen_id: gid.to_string(),
                        title: row.title,
                    })
                } else {
                    Some(ModkTarget::Row(row))
                }
            }
            Panel::AppGrid => self.grid.selected_app().map(|a| ModkTarget::App(a.id.clone())),
            Panel::Notifications => {
                let n = self.notifications.get(self.state.selected)?.clone();
                Some(ModkTarget::Notification { id: n.id, app: n.app, title: n.title })
            }
            _ => None,
        }
    }

    fn open_modk(&mut self) {
        let actions = self.current_action_set();
        if actions.is_empty() {
            self.set_status("No actions available for this item");
            return;
        }
        self.modk_target = self.capture_modk_target();
        self.state.modk_used = true;
        self.modk = Some(ActionsMenu::open_actions(actions, &mut self.hint));
        self.motion.trigger_modk_open(Instant::now());
        self.mark_panel_dirty();
    }

    fn toggle_favorite_id(&mut self, app_id: &str) {
        let installed = installed_app_ids(&self.apps);
        let id = app_id.to_string();
        match self.mutate_store(|s| s.toggle_favorite_in(&id, &installed).map_err(|e| e.to_string())) {
            Ok(added) => {
                self.grid.set_favorites(self.store.favorites.clone());
                self.reconcile_current_selection(None);
                self.set_status(if added { "Added to Favorites" } else { "Removed from Favorites" });
            }
            Err(msg) => {
                if self.status_msg.is_none() || !msg.is_empty() {
                    self.set_status(msg);
                }
            }
        }
    }

    fn run_modk_action(&mut self, id: &str, qh: &QueueHandle<Self>) {
        let target = self.modk_target.take();
        if id == "copy-notification" {
            if let Some(ModkTarget::Notification { app, title, .. }) = target {
                let text = if title.is_empty() { app } else { format!("{app}: {title}") };
                let _ = self.copy_text(&text);
                self.mark_panel_dirty();
            }
            return;
        }
        if id == "dismiss-notification" {
            if let Some(ModkTarget::Notification { id: nid, .. }) = target {
                if self.daemon(&["notifications", "dismiss", &nid.to_string()]).is_some() {
                    self.refresh_notifications();
                } else {
                    self.set_status("Dismiss failed (daemon unavailable)");
                }
                self.mark_panel_dirty();
            }
            return;
        }
        if id == "clear-notifications" {
            self.capture = Some(Capture::plain(
                "Clear all notifications?",
                "",
                CaptureKind::Confirm("clear-notifications"),
            ));
            self.mark_panel_dirty();
            return;
        }
        if id == "swap" {
            self.state.query = swap_translate_query(&self.state.query);
            self.state.selected = 0;
            self.mark_panel_dirty();
            return;
        }
        if matches!(id, "clear-usage" | "toggle-usage") {
            if id == "clear-usage" {
                self.clear_usage();
            } else {
                self.toggle_usage();
            }
            return;
        }
        if matches!(self.state.panel, Panel::Launcher | Panel::Clipboard)
            && !matches!(id, "open" | "settings" | "app-grid" | "favorite" | "unfavorite")
        {
            self.run_page_action_with_target(id, target, qh);
            return;
        }
        match id {
            "open" => {
                if let Some(ModkTarget::App(app_id)) = target {
                    self.launch_app(&app_id);
                    self.hide_panel(qh);
                } else {
                    self.activate_selected(qh);
                }
            }
            "copy" => {
                let row = target.and_then(|t| match t {
                    ModkTarget::Row(r) => Some(r),
                    _ => None,
                });
                if let Some(r) = &row {
                    if let Some(delivered) = self.copy_clip_image_row(r) {
                        if delivered {
                            self.hide_panel(qh);
                        }
                    } else if let Some(t) = &r.copy_text {
                        if self.copy_text(t).delivered_to_clipboard() {
                            self.hide_panel(qh);
                        }
                    }
                }
            }
            "copy-keep-open" => {
                let row = target.and_then(|t| match t {
                    ModkTarget::Row(r) => Some(r),
                    _ => None,
                });
                if let Some(r) = &row {
                    if self.copy_clip_image_row(r).is_none() {
                        if let Some(t) = &r.copy_text {
                            let _ = self.copy_text(t);
                        }
                    }
                }
                self.mark_panel_dirty();
            }
            "app-grid" => { self.run_command_id("tool:app-grid", qh); }
            "settings" => { self.run_command_id("fn:settings", qh); }
            "favorite" | "unfavorite" => {
                let app_id = target.and_then(|t| match t {
                    ModkTarget::App(a) => Some(a),
                    _ => None,
                }).or_else(|| {
                    if self.state.panel == Panel::AppGrid {
                        self.grid.selected_app().map(|a| a.id.clone())
                    } else { None }
                });
                if let Some(aid) = app_id {
                    self.toggle_favorite_id(&aid);
                }
                self.mark_panel_dirty();
            }
            _ => self.mark_panel_dirty(),
        }
    }
}


// ---------------------------------------------------------- launcher pages
/// Inline single-line input inside a launcher page: create/edit
/// snippet or quicklink, set alias/hotkey/keyword, quicklink argument,
/// save-clip-as-snippet, and destructive-action confirmation. One
/// mechanism for every page (Vicinae forms, reduced to the field that
/// matters); Esc cancels, Enter commits, nothing runs on type.
#[derive(Clone, Debug)]
enum CaptureKind {
    Alias(String),
    CreateSnippetName,
    CreateSnippetBody(String),
    EditSnippet(String),
    CreateQuicklinkName,
    CreateQuicklinkTemplate(String),
    EditQuicklink(String),
    QuicklinkArg(String),
    SaveSnippet(String),
    SetPrivateIcsUrl,
    Confirm(&'static str),
    ConfirmCloseWindow(String),
}
#[derive(Clone)]
struct Capture { prompt: String, buffer: String, kind: CaptureKind, masked: String }
impl std::fmt::Debug for Capture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let buf = if matches!(self.kind, CaptureKind::SetPrivateIcsUrl) {
            "[redacted]"
        } else {
            self.buffer.as_str()
        };
        f.debug_struct("Capture")
            .field("prompt", &self.prompt)
            .field("buffer", &buf)
            .field("kind", &self.kind)
            .field("masked", &self.masked)
            .finish()
    }
}
impl Capture {
    fn plain(prompt: impl Into<String>, buffer: impl Into<String>, kind: CaptureKind) -> Self {
        Self { prompt: prompt.into(), buffer: buffer.into(), kind, masked: String::new() }
    }
    fn update_mask(&mut self) {
        if matches!(self.kind, CaptureKind::SetPrivateIcsUrl) {
            self.masked = mask_secret_input(&self.buffer);
        }
    }
}

/// Redacted on-screen placeholder for secret URL capture: never reveals
/// host, path, query token, or exact length beyond a small cap.
fn mask_secret_input(s: &str) -> String {
    let n = s.chars().count().min(16);
    "\u{2022}".repeat(n)
}

/// Bounded clipboard read for paste (never logs clipboard content).
fn read_clipboard_paste(max_bytes: usize) -> Option<String> {
    read_clipboard_paste_from("wl-paste", max_bytes, Duration::from_millis(500))
}

fn read_clipboard_paste_from(
    program: &str,
    max_bytes: usize,
    timeout: Duration,
) -> Option<String> {
    use std::io::Read;
    use std::process::Stdio;
    let mut cmd = Command::new(program);
    cmd.arg("--no-newline")
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().ok()?;
    let kill_child = |c: &mut std::process::Child| {
        #[cfg(unix)]
        {
            let pgid = c.id() as libc::pid_t;
            if pgid > 0 {
                unsafe { libc::kill(-pgid, libc::SIGKILL); }
            }
        }
        let _ = c.kill();
        let _ = c.wait();
    };
    let deadline = Instant::now() + timeout;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.by_ref().take((max_bytes + 1) as u64).read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    let bytes = loop {
        match rx.try_recv() {
            Ok(b) => break Some(b),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => break None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                if Instant::now() >= deadline {
                    kill_child(&mut child);
                    drop(rx);
                    drop(reader);
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }?;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                kill_child(&mut child);
                drop(rx);
                drop(reader);
                return None;
            }
        }
    };
    let _ = reader.join();
    if !status.success() || bytes.len() > max_bytes {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?;
    if text.chars().any(|c| c.is_control()) {
        return None;
    }
    Some(text)
}

#[derive(Clone, Debug)]
enum Undo {
    Snippet(pg::SnippetEntry, usize),
    Quicklink(pg::QuicklinkEntry, usize),
    Clip { text: String, pinned: bool },
}
#[derive(Clone, Debug)]
struct ScopedUndo {
    kind: Undo,
    page: PageId,
    expires_at: Instant,
}

#[derive(Clone)]
enum RootAction {
    App(String),
    Row(PageRow),
    Extra(bool),
}
#[derive(Clone)]
struct RootEntry {
    row: LauncherRow,
    action: RootAction,
    footer: &'static str,
}

fn store_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() { return PathBuf::from(xdg).join("matcha/launcher-pages.txt"); }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(".config/matcha/launcher-pages.txt")
}

/// Returns `(store, readonly)`. Only `ErrorKind::NotFound` seeds a writable
/// default store; unreadable/unsupported/warning-laden files are preserved
/// read-only so we never overwrite recoverable user data.
fn load_store_from(path: &std::path::Path) -> (PageStore, bool) {
    match std::fs::read_to_string(path) {
        Ok(text) => match PageStore::parse_checked(&text) {
            Ok((store, warnings)) => {
                if !warnings.is_empty() {
                    for w in &warnings {
                        eprintln!("launcher-pages store warning ({}): {w}", path.display());
                    }
                    eprintln!("launcher-pages store opened read-only to preserve unrecognized records");
                    (store, true)
                } else {
                    (store, false)
                }
            }
            Err(e) => {
                eprintln!("launcher-pages store unreadable ({}): {e}; preserving file read-only", path.display());
                (PageStore::default(), true)
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            (PageStore::default(), false)
        }
        Err(e) => {
            eprintln!("launcher-pages store read failed ({}): {e}; preserving file read-only", path.display());
            (PageStore::default(), true)
        }
    }
}

fn load_store() -> (PageStore, bool) {
    load_store_from(&store_path())
}

fn save_store_to(path: &std::path::Path, store: &PageStore, readonly: bool) -> Result<(), String> {
    if readonly {
        eprintln!("launcher-pages store is read-only; refusing to overwrite {}", path.display());
        return Err("Store is read-only (check stderr)".into());
    }
    if let Some(dir) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(dir) {
            eprintln!("launcher-pages mkdir failed ({}): {e}", dir.display());
            return Err("Could not save launcher store".into());
        }
    }
    let tmp = path.with_extension("txt.tmp");
    if let Err(e) = std::fs::write(&tmp, store.serialize()) {
        eprintln!("launcher-pages write failed ({}): {e}", tmp.display());
        return Err("Could not save launcher store".into());
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        eprintln!("launcher-pages rename failed ({} -> {}): {e}", tmp.display(), path.display());
        return Err("Could not save launcher store".into());
    }
    Ok(())
}

fn apply_store_mutation_to<T, F>(
    path: &std::path::Path,
    store: &mut PageStore,
    readonly: bool,
    f: F,
) -> Result<T, String>
where
    F: FnOnce(&mut PageStore) -> Result<T, String>,
{
    if readonly {
        return Err("Store is read-only (check stderr)".into());
    }
    let snapshot = store.clone();
    let val = match f(store) {
        Ok(v) => v,
        Err(e) => {
            *store = snapshot;
            return Err(e);
        }
    };
    if let Err(e) = save_store_to(path, store, readonly) {
        *store = snapshot;
        return Err(e);
    }
    Ok(val)
}

impl App {
    fn set_status(&mut self, msg: impl Into<String>) {
        self.status_msg = Some((msg.into(), Instant::now() + Duration::from_secs(4)));
        self.mark_panel_dirty();
    }
    fn active_status_msg(&self) -> Option<&str> {
        let (msg, exp) = self.status_msg.as_ref()?;
        if Instant::now() < *exp {
            Some(msg.as_str())
        } else {
            None
        }
    }
    fn capture_prompt(&self) -> Option<HeaderPrompt<'_>> {
        let cap = self.capture.as_ref()?;
        match cap.kind {
            CaptureKind::Confirm(_) | CaptureKind::ConfirmCloseWindow(_) => {
                Some(HeaderPrompt::Confirm(&cap.prompt))
            }
            CaptureKind::SetPrivateIcsUrl => {
                Some(HeaderPrompt::Edit(&cap.prompt, &cap.masked))
            }
            _ => Some(HeaderPrompt::Edit(&cap.prompt, &cap.buffer)),
        }
    }
    fn mutate_store<T, F>(&mut self, f: F) -> Result<T, String>
    where
        F: FnOnce(&mut PageStore) -> Result<T, String>,
    {
        let res = apply_store_mutation_to(&store_path(), &mut self.store, self.store_readonly, f);
        *self.rows_cache.borrow_mut() = None;
        if let Err(ref e) = res {
            self.set_status(e.clone());
        }
        res
    }
    fn default_apps(&self) -> Vec<(String,String,String,String)> {
        use std::sync::OnceLock;
        static CACHE: OnceLock<Vec<(String,String,String,String)>> = OnceLock::new();
        // App names resolved against scanned apps at first use; desktop ids
        // from xdg-mime are system truth, never guessed.
        let raw = CACHE.get_or_init(|| {
            let cats = [("Browser","x-scheme-handler/https","Web"),("Mail","x-scheme-handler/mailto","Web"),
                ("Files","inode/directory","Documents"),("Text Editor","text/plain","Documents"),
                ("PDF","application/pdf","Documents"),("Music","audio/mpeg","Media"),
                ("Video","video/mp4","Media"),("Photos","image/png","Media"),("Archive","application/zip","Documents"),("Spreadsheet","application/vnd.openxmlformats-officedocument.spreadsheetml.sheet","Documents"),
                ("Slides","application/vnd.openxmlformats-officedocument.presentationml.presentation","Documents"),
                ("Calendar","text/calendar","Documents"),("Maps","x-scheme-handler/geo","Web"),
                ("Torrent","x-scheme-handler/magnet","Web"),("Code","text/x-rust","Documents")];
            cats.iter().filter_map(|(cat,mime,group)| {
                let out = Command::new("xdg-mime").args(["query","default",mime]).output().ok()?;
                let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if id.is_empty() { None } else { Some((cat.to_string(), id.clone(), id, group.to_string())) }
            }).collect()
        });
        raw.iter().map(|(cat,id,desktop,group)| {
            let name = self.apps.iter().find(|a| a.id == *desktop || format!("{}.desktop", a.id) == *desktop)
                .map(|a| a.name.clone()).unwrap_or_else(|| id.clone());
            (cat.clone(), name, desktop.clone(), group.clone())
        }).collect()
    }
    fn page_data(&self) -> PageData {
        let td = today_days();
        PageData {
            clipboard: self.clipboard.clone(),
            windows: window_entries_from_snapshot(
                self.window_source,
                &self.windows,
                &self.wlr_window_ids,
            ),
            // Agenda/root search: upcoming or ongoing only; elapsed
            // timed events today never occupy agenda slots.
            calendar: self.cal_events.iter()
                .filter(|e| e.is_upcoming(td, minutes_now()))
                .take(60)
                .map(|e| pg::CalendarEntry {
                    id: e.id.clone(),
                    title: e.title.clone(),
                    when_label: e.when_label(td),
                    source: e.source.clone(),
                    location: e.location.clone(),
                    days_from_today: (e.start_days - td) as i32,
                })
                .collect(),
            default_apps: if self.page == PageId::DefaultApps { self.default_apps() } else { Vec::new() },
            calendar_sources: vec![
                ("Private ICS URL".into(), self.cal_private_state.label(now_unix())),
                ("Local ICS".into(), if self.cal_files > 0 {
                    let invalid = if self.cal_invalid_files > 0 {
                        format!(", {} invalid", self.cal_invalid_files)
                    } else {
                        String::new()
                    };
                    format!("{} file(s){invalid} in {}",
                            self.cal_files, calendar_dir().display())
                } else if self.cal_invalid_files > 0 {
                    format!("{} invalid .ics file(s) in {}",
                            self.cal_invalid_files, calendar_dir().display())
                } else {
                    format!("No .ics files in {}", calendar_dir().display())
                }),
            ],
        }
    }
    fn begin_private_ics_capture(&mut self) {
        self.capture = Some(Capture::plain(
            "Paste Private ICS URL (https/webcal, Ctrl+V)",
            "",
            CaptureKind::SetPrivateIcsUrl,
        ));
        self.set_status(private_ics_instructions());
        self.mark_panel_dirty();
    }
    fn purge_private_calendar_state(&mut self, next_state: PrivateIcsState) {
        self.cal_gen = self.cal_gen.wrapping_add(1);
        self.cal_rx = None;
        self.cal_events.retain(|e| e.source != PRIVATE_ICS_SOURCE_LABEL);
        self.cal_private_state = next_state;
        self.cal_private_has_source = false;
        self.cal_private_stale = false;
        self.cal_private_events = 0;
        *self.rows_cache.borrow_mut() = None;
    }
    fn prompt_clear_private_ics(&mut self) {
        self.capture = Some(Capture::plain(
            "Remove Private ICS URL and cache? Enter to confirm, Esc to cancel",
            "",
            CaptureKind::Confirm("clear-private-ics"),
        ));
        self.mark_panel_dirty();
    }
    fn apply_private_ics_outcome(&mut self, out: PrivateIcsUiOutcome) {
        if let Some(next_state) = out.purge_state {
            self.purge_private_calendar_state(next_state);
        }
        self.set_status(&out.status);
        if let Some(force) = out.refresh {
            self.refresh_calendar_force(force);
        }
    }
    fn clear_private_ics(&mut self) {
        self.apply_private_ics_outcome(private_ics_clear_outcome(clear_private_ics_url()));
        self.mark_panel_dirty();
    }
    /// Calendar scan/parse + private ICS TTL refresh on a worker thread;
    /// the UI keeps rendering the previous snapshot until the load lands.
    fn refresh_calendar(&mut self) {
        self.refresh_calendar_force(false);
    }
    fn refresh_calendar_force(&mut self, force_refresh: bool) {
        if !force_refresh && self.cal_rx.is_some() {
            return;
        }
        self.cal_gen = self.cal_gen.wrapping_add(1);
        let gen = self.cal_gen;
        self.cal_loaded = Instant::now();
        let (tx, rx) = std::sync::mpsc::channel();
        self.cal_rx = Some(rx);
        let (td, off, now) = (today_days(), local_utc_offset_min(), now_unix());
        std::thread::spawn(move || {
            let load = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                load_all_calendar(td, 62, off, now, force_refresh)
            }))
            .unwrap_or_else(|_| CalendarLoad {
                private_state: PrivateIcsState::Error {
                    error: PrivateIcsError::InvalidCalendar,
                    cached_fetched_unix: None,
                },
                ..Default::default()
            });
            let _ = tx.send((gen, load));
        });
    }
    fn calendar_empty_state(&self) -> (String, String) {
        let filter = pg::spec(PageId::Calendar)
            .filters
            .get(self.filter_idx)
            .copied()
            .unwrap_or("Agenda");
        let has_source = self.cal_files > 0 || self.cal_private_has_source;
        calendar_empty_state_for(
            has_source,
            self.cal_invalid_files,
            &self.cal_private_state,
            filter,
            &self.state.query,
        )
    }
    fn calendar_month_view(&self) -> (String, Vec<panels::CalDay>, String) {
        use matcha_shell_ui::live_data::{civil_from_days, days_from_civil, weekday_of, MONTHS};
        let t = today();
        let td = today_days();
        let first = days_from_civil(t.year, t.month, 1);
        let lead = weekday_of(first) as i64;
        let start = first - lead;
        let event_days: std::collections::HashSet<i64> =
            self.cal_events.iter().map(|e| e.start_days).collect();
        let days = (0..42).map(|i| {
            let d = start + i;
            let (y, m, day) = civil_from_days(d);
            panels::CalDay {
                day,
                in_month: y == t.year && m == t.month,
                is_today: d == td,
                has_event: event_days.contains(&d),
            }
        }).collect();
        let priv_short = self.cal_private_state.short_label(now_unix());
        let source_label = match (self.cal_files > 0, priv_short) {
            (true, Some(ps)) => {
                let invalid = if self.cal_invalid_files > 0 {
                    format!(" \u{b7} {} invalid", self.cal_invalid_files)
                } else {
                    String::new()
                };
                format!("Local ICS ({}){invalid} \u{b7} {ps}", self.cal_files)
            }
            (true, None) => {
                let invalid = if self.cal_invalid_files > 0 {
                    format!(" \u{b7} {} invalid", self.cal_invalid_files)
                } else {
                    String::new()
                };
                format!("Local ICS \u{b7} {} file(s){invalid}", self.cal_files)
            }
            (false, Some(ps)) => ps,
            (false, None) if self.cal_invalid_files > 0 => {
                format!("Calendar import failed \u{b7} {} invalid .ics file(s)",
                        self.cal_invalid_files)
            }
            (false, None) => "No calendar source \u{b7} Sources tab to connect".to_string(),
        };
        (format!("{} {}", MONTHS[(t.month - 1) as usize], t.year), days, source_label)
    }
    fn widget_snapshot(&self) -> WidgetSnapshot {
        let td = today_days();
        let upcoming: Vec<&CalEvent> = self.cal_events.iter()
            .filter(|e| e.is_upcoming(td, minutes_now()))
            .take(2)
            .collect();
        // Only a valid local ICS file or synced Private ICS cache counts
        // as a calendar source.
        let has_source = self.cal_files > 0 || self.cal_private_has_source;
        let (date_label, empty_label) = calendar_widget_labels(
            &self.cached_date,
            !upcoming.is_empty(),
            has_source,
            self.cal_private_has_source,
            self.cal_private_stale,
            self.cal_invalid_files,
            &self.cal_private_state,
        );
        WidgetSnapshot {
            cpu: self.cached_cpu.map(|p| CpuWidget { percent: p }),
            calendar: Some(CalendarWidget {
                date_label,
                events: upcoming.iter().map(|e| {
                    // Short form fits the widget card without clipping.
                    let when = if e.start_days == td {
                        e.start_min.map(matcha_shell_ui::live_data::fmt_time)
                            .unwrap_or_else(|| "All day".into())
                    } else if e.start_days == td + 1 {
                        e.start_min.map(|m| format!("Tmrw {}",
                            matcha_shell_ui::live_data::fmt_time(m)))
                            .unwrap_or_else(|| "Tmrw".into())
                    } else {
                        let label = e.when_label(td);
                        label.splitn(2, ' ').nth(1).unwrap_or(&label).to_string()
                    };
                    (e.title.clone(), when)
                }).collect(),
                empty_label,
            }),
            // MATCHA_WEATHER=off hides even the cached card.
            weather: if std::env::var("MATCHA_WEATHER")
                .map(|v| v == "off").unwrap_or(false) {
                None
            } else {
                self.weather.as_ref().map(|w| WeatherWidget {
                    temp: format!("{}°", w.temp_f.round() as i64),
                    city: w.city.clone(),
                    condition: w.condition.clone(),
                    high_low: w.high_low_label(),
                    stale_label: w.stale_label(now_unix()),
                })
            },
            media: Some(match &self.media {
                MediaState::Playing { artist, title } => MediaWidget {
                    artist: artist.clone(), title: title.clone(),
                    playing: true, paused: false,
                },
                MediaState::Paused { artist, title } => MediaWidget {
                    artist: artist.clone(), title: title.clone(),
                    playing: false, paused: true,
                },
                MediaState::NotPlaying => MediaWidget {
                    artist: String::new(), title: String::new(),
                    playing: false, paused: false,
                },
            }),
        }
    }
    fn current_filter(&self) -> &'static str {
        let filters = pg::spec(self.page).filters;
        filters.get(self.filter_idx).copied().unwrap_or("All")
    }
    fn page_rows(&self) -> Vec<PageRow> {
        pg::rows_for(self.page, &self.state.query, self.current_filter(),
                     &self.store, &self.page_data(), today())
    }
    fn selected_row(&self) -> Option<PageRow> {
        self.page_rows().into_iter().nth(self.state.selected)
    }
    fn current_selected_id(&self) -> Option<String> {
        if self.page == PageId::Root && self.state.panel == Panel::Launcher {
            let (_, entries) = self.root_entries();
            entries.get(self.state.selected).map(|e| e.row.action.clone())
        } else {
            self.selected_row().map(|r| r.id)
        }
    }
    fn reconcile_current_selection(&mut self, prev_id: Option<&str>) {
        if self.page == PageId::Root && self.state.panel == Panel::Launcher {
            let ids: Vec<String> = self.root_entries().1.iter()
                .map(|e| e.row.action.clone()).collect();
            self.state.selected = reconcile_selection(prev_id, &ids, self.state.selected);
            let vis = self.root_visible_len();
            if self.state.selected >= vis {
                self.state.selected = vis.saturating_sub(1);
            }
        } else {
            let ids: Vec<String> = self.page_rows().into_iter().map(|r| r.id).collect();
            self.state.selected = reconcile_selection(prev_id, &ids, self.state.selected);
        }
    }
    fn enter_page(&mut self, page: PageId) {
        let forward = page != PageId::Root;
        self.motion.trigger_page(forward, Instant::now());
        self.page = page;
        self.filter_idx = 0;
        self.capture = None;
        self.undo = None;
        self.modk = None;
        self.motion.trigger_modk_close();
        self.modk_target = None;
        self.state.query.clear();
        self.state.selected = 0;
        *self.rows_cache.borrow_mut() = None;
        if page == PageId::Clipboard { self.refresh_clipboard(); }
        if page == PageId::Calendar { self.refresh_calendar(); }
        self.mark_panel_dirty();
    }
    /// Copy = daemon history + wl-copy when present (real system
    /// clipboard on matcha). Returns exact delivery outcome so callers
    /// keep the panel visible on clipboard-delivery failure.
    fn copy_text(&mut self, text: &str) -> CopyOutcome {
        let daemon_ok = self.daemon(&["clipboard", "add", text]).is_some();
        let wl_ok = match Command::new("wl-copy")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(mut child) => {
                let wrote = if let Some(mut stdin) = child.stdin.take() {
                    use std::io::Write;
                    stdin.write_all(text.as_bytes()).is_ok()
                } else {
                    false
                };
                let status_ok = child.wait().map(|s| s.success()).unwrap_or(false);
                wrote && status_ok
            }
            Err(_) => false,
        };
        let outcome = match (wl_ok, daemon_ok) {
            (true, true) => CopyOutcome::SystemAndHistory,
            (true, false) => CopyOutcome::SystemOnly,
            (false, true) => CopyOutcome::HistoryOnly,
            (false, false) => CopyOutcome::Failed,
        };
        if !outcome.delivered_to_clipboard() {
            eprintln!("copy_text: wl-copy failed or unavailable (daemon_ok={daemon_ok})");
            self.set_status(if daemon_ok {
                "Saved to history only (wl-copy unavailable)"
            } else {
                "Copy failed (daemon and wl-copy unavailable)"
            });
        }
        outcome
    }
    /// Copy an image history entry back to the system clipboard with
    /// its real MIME type (paste targets receive image/png etc.).
    fn copy_clip_image(&mut self, entry: &ClipEntry) -> bool {
        let (Some(path), Some(mime)) = (&entry.image_path, &entry.image_mime)
        else { return false };
        match matcha_shell_ui::capture::copy_image_file(
            std::path::Path::new(path), mime)
        {
            Ok(true) => true,
            _ => {
                self.set_status("Image copy failed (wl-copy unavailable)");
                false
            }
        }
    }
    /// If `row` is a clipboard image row, copy the image itself
    /// (real MIME) and return Some(delivered). Generic copy paths
    /// must use this instead of copy_text, which is None for
    /// images so the cache path can never leak as text.
    fn copy_clip_image_row(&mut self, row: &PageRow) -> Option<bool> {
        if !row.is_clip_image() {
            return None;
        }
        let clip_id = row.id.strip_prefix("clip:")?;
        let entry = self.clipboard.iter()
            .find(|e| e.id == clip_id && e.is_image()).cloned()?;
        Some(self.copy_clip_image(&entry))
    }
    fn expand_snippet_entry(&mut self, sn: &pg::SnippetEntry) -> String {
        if sn.body.contains("{clipboard}") {
            self.refresh_clipboard();
        }
        let clip = self.clipboard.iter().find(|c| !c.is_image())
            .map(|c| c.text.clone()).unwrap_or_default();
        let t = today();
        let date = format!("{:04}-{:02}-{:02}", t.year, t.month, t.day);
        pg::expand_snippet(&sn.body, &date, &clip)
    }
    fn run_command_id(&mut self, id: &str, qh: &QueueHandle<Self>) -> bool {
        if !self.store.is_enabled(id) {
            self.set_status("Command is disabled (re-enable in Extensions)");
            return false;
        }
        if let Some(slug) = id.strip_prefix("page:") {
            if let Some(page) = PageId::from_slug(slug) {
                if self.state.panel == Panel::Clipboard && page != PageId::Clipboard {
                    let _ = self.daemon(&["launcher", "show"]);
                }
                self.enter_page(page);
                return true;
            }
        }
        match id {
            "tool:translate" => {
                self.enter_page(PageId::Root);
                self.state.query = "translate ".into();
            }
            "tool:app-grid" => { let _ = self.daemon(&["app-grid", "show"]); }
            "tool:screenshot" => {
                let _ = self.daemon(&["screenshot", "show"]);
                self.hide_panel(qh);
            }
            "tool:wallpaper" => { let _ = self.daemon(&["wallpaper", "show"]); }
            "tool:files" => {
                let home = std::env::var("HOME").unwrap_or_default();
                let _ = Command::new("xdg-open").arg(home).spawn();
                self.hide_panel(qh);
            }
            "fn:settings" => { let _ = self.daemon(&["settings", "show"]); }
            "fn:control-center" => { let _ = self.daemon(&["control-center", "show"]); }
            "fn:overview" => { let _ = self.daemon(&["overview", "show"]); }
            "fn:notifications" => { let _ = self.daemon(&["notifications", "show"]); }
            "fn:wallpaper-next" => {
                let _ = self.daemon(&["wallpaper", "next"]);
                self.hide_panel(qh);
            }
            "fn:focus-toggle" => {
                let _ = self.daemon(&["notifications", "dnd", "toggle"]);
                self.hide_panel(qh);
            }
            "fn:dock-toggle" => {
                let _ = self.daemon(&["dock", "toggle"]);
                self.hide_panel(qh);
            }
            "fn:clear-notifications" => {
                self.capture = Some(Capture::plain(
                    "Clear all notifications? Enter confirms",
                    "",
                    CaptureKind::Confirm("clear-notifications"),
                ));
                self.mark_panel_dirty();
            }
            _ => {
                self.mark_panel_dirty();
                return false;
            }
        }
        true
    }
    fn extra_page_row(&self) -> Option<PageRow> {
        let extra = matcha_launcher_extras::rows::extra_row(&self.state.query, today())?;
        let allowed = match extra.kind {
            RowKind::Calculator | RowKind::Unit | RowKind::Date => self.store.is_enabled("page:calculator"),
            RowKind::Translate => self.store.is_enabled("tool:translate"),
            RowKind::TranslateMiss => false,
        };
        if !allowed { return None; }
        let copy_text = extra.copy_text.clone()?;
        let kind = match extra.kind {
            RowKind::Calculator => "Calculator",
            RowKind::Unit => "Unit",
            RowKind::Date => "Date",
            RowKind::Translate => "Translate",
            RowKind::TranslateMiss => return None,
        };
        Some(PageRow {
            id: format!("calc:{}", extra.subtitle),
            title: extra.title.clone(),
            subtitle: extra.subtitle.clone(),
            kind: kind.into(),
            icon: if extra.kind == RowKind::Translate { "launcher-translate.svg" } else { "launcher-calc.svg" }.into(),
            alias: None,
            copy_text: Some(copy_text),
            pinned: false,
            controllable: false,
            match_tier: pg::TIER_CALC_CLAIM,
            detail: vec![("Expression".into(), extra.subtitle), ("Type".into(), kind.into())],
            score: extra.score,
        })
    }
    fn current_page_row(&self) -> Option<PageRow> {
        if self.page == PageId::Root {
            let entries = self.root_entries().1;
            match entries.get(self.state.selected)?.action.clone() {
                RootAction::Row(r) => Some(r),
                RootAction::Extra(true) => self.extra_page_row(),
                RootAction::Extra(false) | RootAction::App(_) => None,
            }
        } else {
            self.selected_row()
        }
    }
    fn activate_row(&mut self, row: &PageRow, qh: &QueueHandle<Self>) {
        let id = row.id.as_str();
        if self.page == PageId::Extensions && (id.starts_with("page:") || id.starts_with("tool:") || id.starts_with("fn:")) {
            let current = self.store.overlay(id)
                .and_then(|o| o.alias.clone()).unwrap_or_default();
            self.capture = Some(Capture::plain(
                format!("Alias for {}", row.title),
                current,
                CaptureKind::Alias(id.to_string()),
            ));
            self.mark_panel_dirty();
            return;
        }
        if id == "cal:private" {
            self.begin_private_ics_capture();
        } else if id == "cal:ics" {
            let dir = calendar_dir();
            let _ = std::fs::create_dir_all(&dir);
            let _ = Command::new("xdg-open").arg(&dir).spawn();
            self.set_status(format!("Drop .ics files in {}", dir.display()));
            self.mark_panel_dirty();
        } else if id.starts_with("event:") {
            if let Some(text) = &row.copy_text {
                if self.copy_text(text).delivered_to_clipboard() {
                    self.hide_panel(qh);
                }
            }
        } else if id.starts_with("page:") || id.starts_with("tool:") || id.starts_with("fn:") {
            if self.run_command_id(id, qh) {
                self.record_usage(id);
            }
        } else if let Some(glyph) = id.strip_prefix("emoji:") {
            if self.copy_text(glyph).delivered_to_clipboard() {
                self.hide_panel(qh);
            }
        } else if id.starts_with("clip:") {
            let clip_id = id.trim_start_matches("clip:").to_string();
            if let Some(entry) = self.clipboard.iter()
                .find(|e| e.id == clip_id).cloned()
            {
                if entry.is_image() {
                    if self.copy_clip_image(&entry) {
                        self.hide_panel(qh);
                    }
                } else if self.copy_text(&entry.text).delivered_to_clipboard() {
                    self.hide_panel(qh);
                }
            } else if let Some(text) = &row.copy_text {
                if self.copy_text(text).delivered_to_clipboard() {
                    self.hide_panel(qh);
                }
            }
        } else if id.starts_with("calc:") {
            if let Some(result) = &row.copy_text {
                let outcome = self.copy_text(result);
                if outcome.delivered_to_clipboard() {
                    let expr = row.subtitle.clone();
                    let res = result.clone();
                    let _ = self.mutate_store(|s| {
                        s.calc.record(&expr, &res);
                        Ok(())
                    });
                }
                if outcome.delivered_to_clipboard() {
                    self.hide_panel(qh);
                }
            }
        } else if let Some(sid) = id.strip_prefix("snippet:") {
            if let Some(sn) = self.store.snippet(sid).cloned() {
                let expanded = self.expand_snippet_entry(&sn);
                if self.copy_text(&expanded).delivered_to_clipboard() {
                    self.hide_panel(qh);
                }
            }
        } else if let Some(qid) = id.strip_prefix("quicklink:") {
            if let Some(q) = self.store.quicklink(qid).cloned() {
                if q.template.contains("{query}") {
                    self.capture = Some(Capture::plain(
                        format!("Search {}", q.name),
                        "",
                        CaptureKind::QuicklinkArg(qid.to_string()),
                    ));
                    self.mark_panel_dirty();
                } else {
                    let _ = Command::new("xdg-open").arg(&q.template).spawn();
                    self.hide_panel(qh);
                }
            }
        } else if let Some(handle_id) = id.strip_prefix("window:") {
            if self.activate_window_by_handle(handle_id) {
                self.hide_panel(qh);
            }
        } else if let Some(q) = id.strip_prefix("fallback:web:") {
            let encoded: String = q.bytes().flat_map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => vec![b as char],
                b' ' => vec!['+'],
                _ => format!("%{b:02X}").chars().collect(),
            }).collect();
            let url = format!("https://www.google.com/search?q={encoded}");
            let _ = Command::new("xdg-open").arg(url).spawn();
            self.hide_panel(qh);
        } else if let Some(q) = id.strip_prefix("fallback:translate:") {
            self.enter_page(PageId::Root);
            self.state.query = format!("translate {q}");
            *self.rows_cache.borrow_mut() = None;
            self.mark_panel_dirty();
        } else if let Some(q) = id.strip_prefix("fallback:snippet:") {
            self.capture = Some(Capture::plain(
                format!("Snippet body for {q}"),
                "",
                CaptureKind::CreateSnippetBody(q.to_string()),
            ));
            self.mark_panel_dirty();
        } else if let Some(q) = id.strip_prefix("fallback:quicklink:") {
            self.capture = Some(Capture::plain(
                "URL or path ({query} for search)",
                "",
                CaptureKind::CreateQuicklinkTemplate(q.to_string()),
            ));
            self.mark_panel_dirty();
        } else if id.starts_with("web:") {
            if let Some(url) = &row.copy_text {
                if self.state.query.trim().is_empty() {
                    self.set_status("Type a search first");
                } else {
                    let _ = Command::new("xdg-open").arg(url).spawn();
                    self.hide_panel(qh);
                }
            }
        } else if let Some(desktop) = id.strip_prefix("default:") {
            let _ = Command::new("gtk-launch").arg(desktop.trim_end_matches(".desktop")).spawn();
            self.hide_panel(qh);
        } else if id.starts_with("window-ro:") {
            self.set_status("Window controls unavailable on ext-toplevel");
        }
    }
    /// Unified root selection using the shared pure `build_root_entries`.
    fn root_entries(&self) -> (std::rc::Rc<Vec<(String, String, PathBuf)>>,
                                std::rc::Rc<Vec<RootEntry>>) {
        let key = (self.state.query.clone(), today_days(), minutes_now());
        if let Some((k, favs, entries)) = &*self.rows_cache.borrow() {
            if *k == key {
                return (favs.clone(), entries.clone()); // Rc bumps only
            }
        }
        let built = build_root_entries(&self.apps, &self.store, &self.page_data(),
                           &self.icon_paths, &self.state.query, today(),
                           &self.usage, now_unix());
        let built = (std::rc::Rc::new(built.0), std::rc::Rc::new(built.1));
        *self.rows_cache.borrow_mut() = Some((key, built.0.clone(), built.1.clone()));
        built
    }
    /// Shared `RootLayout` matching `launcher_live_full` pixel-for-pixel.
    fn root_layout_info(&self) -> matcha_render::scene::RootLayout {
        let (favs, entries) = self.root_entries();
        let query_empty = self.state.query.trim().is_empty();
        let fav_shown = if query_empty {
            matcha_render::scene::root_layout(true, true, favs.len(), entries.len()).fav_shown
        } else { 0 };
        let row_count = entries.len().saturating_sub(fav_shown);
        // Live root always shows at least the real calendar date card.
        matcha_render::scene::root_layout(query_empty, true, favs.len(), row_count)
    }
    fn root_visible_len(&self) -> usize {
        self.root_layout_info().total_visible
    }
    fn commit_capture(&mut self, qh: &QueueHandle<Self>) {
        let Some(cap) = self.capture.take() else { return };
        let text = cap.buffer.trim().to_string();
        match cap.kind {
            CaptureKind::Confirm(id) => self.run_confirmed(id, qh),
            CaptureKind::ConfirmCloseWindow(handle_id) => {
                if !self.window_op_by_handle(&handle_id, "close") {
                    self.set_status("Window disappeared; close cancelled");
                }
            }
            CaptureKind::Alias(target) => {
                if !text.is_empty() {
                    if let Some(conflict) = self.store.alias_conflict(&target, &text) {
                        self.capture = Some(Capture::plain(
                            format!("'{text}' used by {conflict} — choose another"),
                            text,
                            CaptureKind::Alias(target),
                        ));
                        self.mark_panel_dirty();
                        return;
                    }
                } else if let Some((builtin, owner)) = self.store.alias_conflict_if_cleared(&target) {
                    self.capture = Some(Capture::plain(
                        format!("'{builtin}' used by {owner} — choose another"),
                        "",
                        CaptureKind::Alias(target),
                    ));
                    self.mark_panel_dirty();
                    return;
                }
                let prev = self.current_selected_id();
                let new_alias = Some(text).filter(|t| !t.is_empty());
                if self.mutate_store(|s| {
                    s.overlay_mut(&target).alias = new_alias;
                    Ok(())
                }).is_ok() {
                    self.reconcile_current_selection(prev.as_deref());
                }
            }
            CaptureKind::CreateSnippetName => {
                if !text.is_empty() {
                    self.capture = Some(Capture::plain(
                        "Snippet text",
                        "",
                        CaptureKind::CreateSnippetBody(text),
                    ));
                }
            }
            CaptureKind::CreateSnippetBody(name) => {
                // Preserve intentional leading/trailing whitespace in snippet bodies.
                if !cap.buffer.is_empty() {
                    let prev = self.current_selected_id();
                    let keyword = name.to_lowercase().replace(' ', "-");
                    let body = cap.buffer;
                    if let Ok(new_id) = self.mutate_store(|s| {
                        let id = s.next_snippet_id();
                        s.snippets.push(pg::SnippetEntry::new(id.clone(), name, keyword, body, false));
                        Ok(id)
                    }) {
                        let sel = format!("snippet:{new_id}");
                        self.reconcile_current_selection(Some(&sel));
                        if self.page != PageId::Snippets {
                            self.reconcile_current_selection(prev.as_deref());
                        }
                    }
                }
            }
            CaptureKind::EditSnippet(sid) => {
                if !cap.buffer.is_empty() {
                    let body = cap.buffer;
                    let sel = format!("snippet:{sid}");
                    if self.mutate_store(|s| {
                        let sn = s.snippet_mut(&sid).ok_or("Snippet no longer exists")?;
                        sn.body = body;
                        Ok(())
                    }).is_ok() {
                        self.reconcile_current_selection(Some(&sel));
                    }
                }
            }
            CaptureKind::CreateQuicklinkName => {
                if !text.is_empty() {
                    self.capture = Some(Capture::plain(
                        "URL or path ({query} for search)",
                        "",
                        CaptureKind::CreateQuicklinkTemplate(text),
                    ));
                }
            }
            CaptureKind::CreateQuicklinkTemplate(name) => {
                if !text.is_empty() {
                    if let Ok(new_id) = self.mutate_store(|s| {
                        let id = s.next_quicklink_id();
                        s.quicklinks.push(pg::QuicklinkEntry::new(id.clone(), name, text, false, false));
                        Ok(id)
                    }) {
                        let sel = format!("quicklink:{new_id}");
                        self.reconcile_current_selection(Some(&sel));
                    }
                }
            }
            CaptureKind::EditQuicklink(qid) => {
                if !text.is_empty() {
                    let sel = format!("quicklink:{qid}");
                    if self.mutate_store(|s| {
                        let q = s.quicklink_mut(&qid).ok_or("Quicklink no longer exists")?;
                        q.template = text;
                        Ok(())
                    }).is_ok() {
                        self.reconcile_current_selection(Some(&sel));
                    }
                }
            }
            CaptureKind::QuicklinkArg(qid) => {
                if let Some(q) = self.store.quicklink(&qid).cloned() {
                    let url = pg::expand_quicklink(&q.template, &text);
                    let _ = Command::new("xdg-open").arg(url).spawn();
                    self.hide_panel(qh);
                    return;
                }
            }
            CaptureKind::SaveSnippet(body) => {
                if !text.is_empty() {
                    let keyword = text.to_lowercase().replace(' ', "-");
                    if self.mutate_store(|s| {
                        let id = s.next_snippet_id();
                        s.snippets.push(pg::SnippetEntry::new(id, text, keyword, body, false));
                        Ok(())
                    }).is_ok() {
                        self.set_status("Saved as snippet");
                    }
                }
            }
            CaptureKind::SetPrivateIcsUrl => {
                self.apply_private_ics_outcome(private_ics_save_outcome(save_private_ics_url(&text)));
            }
        }
        self.mark_panel_dirty();
    }
    fn run_confirmed(&mut self, id: &str, qh: &QueueHandle<Self>) {
        match id {
            "clear-private-ics" => {
                self.clear_private_ics();
            }
            "clear-history" => {
                if self.daemon(&["clipboard", "clear"]).is_some() {
                    self.refresh_clipboard();
                    self.reconcile_current_selection(None);
                } else {
                    self.set_status("Clear failed (daemon unavailable)");
                }
            }
            "clear-calc" => {
                if self.mutate_store(|s| {
                    s.calc.entries.clear();
                    Ok(())
                }).is_ok() {
                    self.reconcile_current_selection(None);
                }
            }
            "clear-notifications" => {
                if self.daemon(&["notifications", "clear"]).is_some() {
                    self.refresh_notifications();
                    self.state.selected = self.state.selected
                        .min(self.notifications.len().saturating_sub(1));
                    if self.state.panel == Panel::Launcher {
                        self.hide_panel(qh);
                    }
                } else {
                    self.set_status("Clear failed (daemon unavailable)");
                }
            }
            _ => {}
        }
        self.mark_panel_dirty();
    }
    fn window_op_by_handle(&mut self, gen_id: &str, op: &str) -> bool {
        let Some(handle) = self.resolve_wlr_handle(gen_id) else {
            return false;
        };
        match op {
            "close" => handle.close(),
            "maximize" => handle.set_maximized(),
            "minimize" => handle.set_minimized(),
            "fullscreen" => handle.set_fullscreen(None),
            _ => return false,
        }
        self.mark_panel_dirty();
        true
    }
    fn undo_last(&mut self) {
        let Some(scoped) = self.undo.take() else { return };
        if Instant::now() >= scoped.expires_at || scoped.page != self.page {
            self.set_status("Undo expired");
            return;
        }
        let prev = self.current_selected_id();
        match scoped.kind.clone() {
            Undo::Snippet(sn, idx) => {
                let restored_id = format!("snippet:{}", sn.id);
                if self.mutate_store(|s| {
                    let at = idx.min(s.snippets.len());
                    s.snippets.insert(at, sn);
                    Ok(())
                }).is_ok() {
                    self.reconcile_current_selection(Some(&restored_id));
                } else {
                    self.undo = Some(scoped);
                }
            }
            Undo::Quicklink(q, idx) => {
                let restored_id = format!("quicklink:{}", q.id);
                if self.mutate_store(|s| {
                    let at = idx.min(s.quicklinks.len());
                    s.quicklinks.insert(at, q);
                    Ok(())
                }).is_ok() {
                    self.reconcile_current_selection(Some(&restored_id));
                } else {
                    self.undo = Some(scoped);
                }
            }
            Undo::Clip { text, pinned } => {
                if let Some(reply) = self.daemon(&["clipboard", "add", &text]) {
                    if pinned {
                        if let Some(new_id) = reply.first() {
                            let _ = self.daemon(&["clipboard", "pin", new_id]);
                        }
                    }
                    self.refresh_clipboard();
                    self.reconcile_current_selection(prev.as_deref());
                } else {
                    self.undo = Some(scoped);
                    self.set_status("Undo failed (daemon unavailable)");
                }
            }
        }
        self.mark_panel_dirty();
    }
    /// Mod+K / shortcut action execution for launcher pages.
    /// Uses a frozen `ModkTarget` when invoked from Mod+K so live updates
    /// (e.g. window reordering) never retarget the action.
    fn run_page_action(&mut self, id: &str, qh: &QueueHandle<Self>) {
        self.run_page_action_with_target(id, None, qh);
    }
    fn run_page_action_with_target(&mut self, id: &str, target: Option<ModkTarget>, qh: &QueueHandle<Self>) {
        if id.starts_with("page:") || id.starts_with("tool:") || id.starts_with("fn:") {
            if self.run_command_id(id, qh) {
                self.record_usage(id);
            }
            return;
        }
        let frozen_window = target.as_ref().and_then(|t| match t {
            ModkTarget::Window { gen_id, title } => Some((gen_id.clone(), title.clone())),
            _ => None,
        });
        let row = match target {
            Some(ModkTarget::Row(r)) => Some(r),
            Some(ModkTarget::Window { ref gen_id, ref title }) => Some(PageRow {
                id: format!("window:{gen_id}"),
                title: title.clone(),
                subtitle: String::new(),
                kind: "Window".into(),
                icon: "launcher-window.svg".into(),
                alias: None,
                copy_text: None,
                pinned: false,
                controllable: true,
                match_tier: 0,
                detail: Vec::new(),
                score: 0,
            }),
            Some(ModkTarget::App(_)) | Some(ModkTarget::Notification { .. }) => None,
            None => self.current_page_row(),
        };
        let prev_id = row.as_ref().map(|r| r.id.clone());
        match id {
            "refresh-calendar" => {
                self.refresh_calendar_force(true);
                self.set_status("Refreshing calendar…");
                self.mark_panel_dirty();
            }
            "set-private-ics" => {
                self.begin_private_ics_capture();
            }
            "clear-private-ics" => {
                self.prompt_clear_private_ics();
            }
            "open-ics-folder" => {
                let dir = calendar_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = Command::new("xdg-open").arg(&dir).spawn();
                self.set_status(format!("Drop .ics files in {}", dir.display()));
                self.mark_panel_dirty();
            }
            "clear-usage" => self.clear_usage(),
            "toggle-usage" => self.toggle_usage(),
            "primary" => {
                if let Some((gen_id, _)) = frozen_window {
                    if self.activate_window_by_handle(&gen_id) {
                        self.hide_panel(qh);
                    }
                } else if let Some(r) = &row {
                    self.activate_row(r, qh);
                } else {
                    self.activate_selected(qh);
                }
            }
            "copy" => {
                if let Some(r) = &row {
                    if r.id.starts_with("quicklink:") {
                        self.run_page_action_with_target("copy-link", Some(ModkTarget::Row(r.clone())), qh);
                        return;
                    }
                    if let Some(sid) = r.id.strip_prefix("snippet:") {
                        if let Some(sn) = self.store.snippet(sid).cloned() {
                            let expanded = self.expand_snippet_entry(&sn);
                            if self.copy_text(&expanded).delivered_to_clipboard() {
                                self.hide_panel(qh);
                            }
                        }
                        return;
                    }
                    if let Some(delivered) = self.copy_clip_image_row(r) {
                        if delivered {
                            self.hide_panel(qh);
                        }
                    } else if let Some(text) = &r.copy_text {
                        if self.copy_text(text).delivered_to_clipboard() {
                            self.hide_panel(qh);
                        }
                    }
                    // Noncopyable row: consume without dismissing.
                }
            }
            "copy-keep-open" => {
                if let Some(r) = &row {
                    if let Some(sid) = r.id.strip_prefix("snippet:") {
                        if let Some(sn) = self.store.snippet(sid).cloned() {
                            let expanded = self.expand_snippet_entry(&sn);
                            let _ = self.copy_text(&expanded);
                        }
                    } else if self.copy_clip_image_row(r).is_none() {
                        if let Some(text) = &r.copy_text {
                            let _ = self.copy_text(text);
                        }
                    }
                }
                self.mark_panel_dirty();
            }
            "copy-expression" => {
                if let Some(r) = &row {
                    if !r.subtitle.is_empty() && self.copy_text(&r.subtitle).delivered_to_clipboard() {
                        self.hide_panel(qh);
                    }
                }
            }
            "copy-link" => {
                if let Some(r) = &row {
                    if r.id.starts_with("web:") {
                        if let Some(url) = &r.copy_text {
                            if self.copy_text(url).delivered_to_clipboard() {
                                self.hide_panel(qh);
                            }
                        }
                    } else if let Some(qid) = r.id.strip_prefix("quicklink:") {
                        if let Some(q) = self.store.quicklink(qid).cloned() {
                            // Keep `{query}` template verbatim instead of empty replacement.
                            if self.copy_text(&q.template).delivered_to_clipboard() {
                                self.hide_panel(qh);
                            }
                        }
                    }
                }
            }
            "pin" | "unpin" => {
                let pin = id == "pin";
                if let Some(r) = &row {
                    if let Some(clip_id) = r.id.strip_prefix("clip:") {
                        let _ = self.daemon(&["clipboard",
                            if pin { "pin" } else { "unpin" }, clip_id]);
                        self.refresh_clipboard();
                    } else if let Some(glyph) = r.id.strip_prefix("emoji:") {
                        let g = glyph.to_string();
                        let _ = self.mutate_store(|s| {
                            if pin {
                                if !s.pinned_emoji.iter().any(|x| x == &g) {
                                    s.pinned_emoji.push(g);
                                }
                            } else {
                                s.pinned_emoji.retain(|x| x != &g);
                            }
                            Ok(())
                        });
                    } else if let Some(sid) = r.id.strip_prefix("snippet:") {
                        let sid = sid.to_string();
                        let _ = self.mutate_store(|s| {
                            let sn = s.snippet_mut(&sid).ok_or("Snippet no longer exists")?;
                            sn.pinned = pin;
                            Ok(())
                        });
                    } else if let Some(qid) = r.id.strip_prefix("quicklink:") {
                        let qid = qid.to_string();
                        let _ = self.mutate_store(|s| {
                            let q = s.quicklink_mut(&qid).ok_or("Quicklink no longer exists")?;
                            q.pinned = pin;
                            Ok(())
                        });
                    }
                }
                self.reconcile_current_selection(prev_id.as_deref());
                self.mark_panel_dirty();
            }
            "delete" => {
                if let Some(r) = &row {
                    if let Some(clip_id) = r.id.strip_prefix("clip:") {
                        // Register undo ONLY after daemon confirms successful removal.
                        if self.daemon(&["clipboard", "remove", clip_id]).is_some() {
                            if let Some(text) = r.copy_text.clone() {
                                self.undo = Some(ScopedUndo {
                                    kind: Undo::Clip { text, pinned: r.pinned },
                                    page: self.page,
                                    expires_at: Instant::now() + Duration::from_secs(15),
                                });
                                self.set_status("Deleted · Ctrl+Z to undo");
                            } else {
                                self.set_status("Deleted");
                            }
                            self.refresh_clipboard();
                        } else {
                            self.set_status("Delete failed (daemon error)");
                        }
                    } else if let Some(sid) = r.id.strip_prefix("snippet:") {
                        let sid = sid.to_string();
                        if let Ok(removed) = self.mutate_store(|s| {
                            let idx = s.snippets.iter().position(|x| x.id == sid)
                                .ok_or("Snippet no longer exists")?;
                            Ok((s.snippets.remove(idx), idx))
                        }) {
                            self.undo = Some(ScopedUndo {
                                kind: Undo::Snippet(removed.0, removed.1),
                                page: self.page,
                                expires_at: Instant::now() + Duration::from_secs(15),
                            });
                            self.set_status("Deleted · Ctrl+Z to undo");
                        }
                    } else if let Some(qid) = r.id.strip_prefix("quicklink:") {
                        let qid = qid.to_string();
                        if let Ok(removed) = self.mutate_store(|s| {
                            let idx = s.quicklinks.iter().position(|x| x.id == qid)
                                .ok_or("Quicklink no longer exists")?;
                            Ok((s.quicklinks.remove(idx), idx))
                        }) {
                            self.undo = Some(ScopedUndo {
                                kind: Undo::Quicklink(removed.0, removed.1),
                                page: self.page,
                                expires_at: Instant::now() + Duration::from_secs(15),
                            });
                            self.set_status("Deleted · Ctrl+Z to undo");
                        }
                    }
                }
                self.reconcile_current_selection(None);
                self.mark_panel_dirty();
            }
            "save-snippet" => {
                if let Some(text) = row.as_ref().and_then(|r| r.copy_text.clone()) {
                    self.capture = Some(Capture::plain(
                        "Snippet name",
                        "",
                        CaptureKind::SaveSnippet(text),
                    ));
                }
                self.mark_panel_dirty();
            }
            "clear-history" | "clear-calc" => {
                let label = match id {
                    "clear-history" => "Clear clipboard history?",
                    _ => "Clear calculator history?",
                };
                self.capture = Some(Capture::plain(
                    label,
                    "",
                    CaptureKind::Confirm(match id {
                        "clear-history" => "clear-history",
                        _ => "clear-calc",
                    }),
                ));
                self.mark_panel_dirty();
            }
            "close-window" => {
                if let Some((gen_id, title)) = frozen_window.or_else(|| {
                    row.as_ref().and_then(|r| {
                        r.id.strip_prefix("window:").map(|gid| (gid.to_string(), r.title.clone()))
                    })
                }) {
                    if self.resolve_wlr_handle(&gen_id).is_none() {
                        self.set_status("Window no longer available");
                    } else {
                        self.capture = Some(Capture::plain(
                            format!("Close {title}?"),
                            "",
                            CaptureKind::ConfirmCloseWindow(gen_id),
                        ));
                    }
                } else {
                    self.set_status("Window controls unavailable");
                }
                self.mark_panel_dirty();
            }
            "create" => {
                self.capture = Some(if self.page == PageId::Quicklinks {
                    Capture::plain("Quicklink name", "", CaptureKind::CreateQuicklinkName)
                } else {
                    Capture::plain("Snippet name", "", CaptureKind::CreateSnippetName)
                });
                self.mark_panel_dirty();
            }
            "edit" => {
                if let Some(r) = &row {
                    if let Some(sid) = r.id.strip_prefix("snippet:") {
                        if let Some(sn) = self.store.snippet(sid) {
                            self.capture = Some(Capture::plain(
                                "Snippet text",
                                sn.body.clone(),
                                CaptureKind::EditSnippet(sid.to_string()),
                            ));
                        }
                    } else if let Some(qid) = r.id.strip_prefix("quicklink:") {
                        if let Some(q) = self.store.quicklink(qid) {
                            self.capture = Some(Capture::plain(
                                "URL or path",
                                q.template.clone(),
                                CaptureKind::EditQuicklink(qid.to_string()),
                            ));
                        }
                    }
                }
                self.mark_panel_dirty();
            }
            "duplicate" => {
                if let Some(r) = &row {
                    if let Some(sid) = r.id.strip_prefix("snippet:") {
                        let sid = sid.to_string();
                        if let Ok(new_id) = self.mutate_store(|s| {
                            let idx = s.snippets.iter().position(|x| x.id == sid)
                                .ok_or("Snippet no longer exists")?;
                            let mut copy = s.snippets[idx].clone();
                            copy.id = s.next_snippet_id();
                            copy.name = format!("{} copy", copy.name);
                            copy.keyword = format!("{}-copy", copy.keyword);
                            let out = copy.id.clone();
                            s.snippets.insert(idx + 1, copy);
                            Ok(out)
                        }) {
                            let sel = format!("snippet:{new_id}");
                            self.reconcile_current_selection(Some(&sel));
                        }
                    } else if let Some(qid) = r.id.strip_prefix("quicklink:") {
                        let qid = qid.to_string();
                        if let Ok(new_id) = self.mutate_store(|s| {
                            let idx = s.quicklinks.iter().position(|x| x.id == qid)
                                .ok_or("Quicklink no longer exists")?;
                            let mut copy = s.quicklinks[idx].clone();
                            copy.id = s.next_quicklink_id();
                            copy.name = format!("{} copy", copy.name);
                            let out = copy.id.clone();
                            s.quicklinks.insert(idx + 1, copy);
                            Ok(out)
                        }) {
                            let sel = format!("quicklink:{new_id}");
                            self.reconcile_current_selection(Some(&sel));
                        }
                    }
                }
                self.mark_panel_dirty();
            }
            "hide-root" | "show-root" => {
                if let Some(qid) = row.as_ref().and_then(|r| r.id.strip_prefix("quicklink:")).map(String::from) {
                    let hide = id == "hide-root";
                    let _ = self.mutate_store(|s| {
                        let q = s.quicklink_mut(&qid).ok_or("Quicklink no longer exists")?;
                        q.hidden_root = hide;
                        Ok(())
                    });
                }
                self.reconcile_current_selection(prev_id.as_deref());
                self.mark_panel_dirty();
            }
            "set-alias" => {
                if let Some(r) = &row {
                    let current = self.store.overlay(&r.id)
                        .and_then(|o| o.alias.clone()).unwrap_or_default();
                    self.capture = Some(Capture::plain(
                        format!("Alias for {}", r.title),
                        current,
                        CaptureKind::Alias(r.id.clone()),
                    ));
                }
                self.mark_panel_dirty();
            }
            "enable" | "disable" => {
                if let Some(r) = &row {
                    if r.id == "page:extensions" && id == "disable" {
                        self.set_status("Extensions cannot be disabled");
                    } else {
                        let rid = r.id.clone();
                        let enabled = id == "enable";
                        let _ = self.mutate_store(|s| {
                            s.overlay_mut(&rid).enabled = enabled;
                            Ok(())
                        });
                        self.reconcile_current_selection(prev_id.as_deref());
                    }
                }
                self.mark_panel_dirty();
            }
            "reset-overlay" => {
                if let Some(r) = &row {
                    let rid = r.id.clone();
                    if self.mutate_store(|s| s.reset_alias(&rid)).is_ok() {
                        self.reconcile_current_selection(prev_id.as_deref());
                    }
                }
                self.mark_panel_dirty();
            }
            "configure" => {
                if let Some(r) = &row {
                    if r.id.starts_with("page:") || r.id.starts_with("tool:") || r.id.starts_with("fn:") {
                        let title = r.title.clone();
                        self.enter_page(PageId::Extensions);
                        self.state.query = title;
                        self.reconcile_current_selection(Some(&r.id));
                    }
                }
                self.mark_panel_dirty();
            }
            "maximize" | "minimize" | "fullscreen" => {
                if let Some((gen_id, _)) = frozen_window.or_else(|| {
                    row.as_ref().and_then(|r| {
                        r.id.strip_prefix("window:").map(|gid| (gid.to_string(), r.title.clone()))
                    })
                }) {
                    if self.window_op_by_handle(&gen_id, id) {
                        if id != "minimize" { self.hide_panel(qh); }
                    } else {
                        self.set_status("Window no longer available");
                    }
                }
            }
            _ => self.mark_panel_dirty(),
        }
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>,
                            surface: &wl_surface::WlSurface, factor: i32) {
        let mut bar_changed = false;
        let mut menu_changed = false;
        for s in &mut self.surfaces {
            if s.layer.wl_surface() == surface {
                s.scale = factor;
                s.dirty = true;
                if s.kind == Kind::Bar {
                    bar_changed = true;
                } else if s.kind == Kind::Menu {
                    menu_changed = true;
                }
            }
        }
        if bar_changed {
            self.bar_scale = factor.max(1) as f32;
            self.bar_tray = adapt_bar_tray(
                &self.tray_items,
                &self.tray_roots,
                &mut self.icons,
                &mut self.tray_icons,
                self.bar_scale,
            );
        }
        if menu_changed || bar_changed {
            self.menu_scale = self.bar_scale.max(if menu_changed { factor.max(1) as f32 } else { 1.0 });
            if let Some(menu) = &mut self.menu {
                menu.reseed_icons(
                    &self.tray_roots,
                    &mut self.icons,
                    &mut self.tray_icons,
                    self.menu_scale,
                );
            }
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>,
                         _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, qh: &QueueHandle<Self>,
             surface: &wl_surface::WlSurface, _: u32) {
        for s in &mut self.surfaces {
            if s.layer.wl_surface() == surface { s.frame_pending = false; }
        }
        self.draw_dirty(qh);
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>,
                     _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>,
                     _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState { &mut self.output_state }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        let closed_menu = self
            .surfaces
            .iter()
            .any(|s| &s.layer == layer && s.kind == Kind::Menu);
        self.surfaces.retain(|s| &s.layer != layer);
        if closed_menu && !self.menu_surface_is_tooltip {
            // Compositor-initiated closure clears the logical menu session too.
            if let Some(mut prev) = self.menu.take() {
                prev.cancel_pending_submenu();
                if let MenuSource::Tray { request_id, .. } = prev.source {
                    let _ = self.tray.send(TrayCommand::CloseMenu { request_id });
                }
            }
            if let Some((req_id, _, _)) = self.pending_menu.cancel() {
                let _ = self.tray.send(TrayCommand::CloseMenu { request_id: req_id });
            }
            self.menu_hits.clear();
            self.menu_captured_handles.clear();
            self.menu_surface_is_tooltip = false;
            if self.bar_state.open.take().is_some() {
                self.mark_dirty(Kind::Bar);
            }
        } else if closed_menu {
            self.tooltip_shown = None;
            self.menu_surface_is_tooltip = false;
        }
    }
    fn configure(&mut self, _: &Connection, qh: &QueueHandle<Self>, layer: &LayerSurface,
                 configure: LayerSurfaceConfigure, _serial: u32) {
        for s in &mut self.surfaces {
            if &s.layer == layer {
                if configure.new_size.0 > 0 { s.width = configure.new_size.0; }
                if configure.new_size.1 > 0 { s.height = configure.new_size.1; }
                s.configured = true;
                s.dirty = true;
            }
        }
        self.draw_dirty(qh);
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState { &mut self.seat_state }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>,
                      seat: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>,
                         _: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Keyboard {
            if let Some(k) = self.keyboard.take() { k.release(); }
        }
        if capability == Capability::Pointer {
            if let Some(p) = self.pointer.take() { p.release(); }
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard,
             _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard,
             _: &wl_surface::WlSurface, _: u32) {}
    fn press_key(&mut self, _: &Connection, qh: &QueueHandle<Self>,
                 _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        // Active bar/tray menu (or pending OpenMenu request) owns keyboard first.
        if self.menu.is_none() && self.pending_menu.is_pending() {
            if event.keysym == Keysym::Escape {
                self.close_menu(qh);
                self.draw_dirty(qh);
            }
            return;
        }
        if self.menu.is_some() {
            let nav_key = match event.keysym {
                Keysym::Up => Some(MenuNavKey::Up),
                Keysym::Down => Some(MenuNavKey::Down),
                Keysym::Left => Some(MenuNavKey::Left),
                Keysym::Right => Some(MenuNavKey::Right),
                Keysym::Return | Keysym::KP_Enter => Some(MenuNavKey::Enter),
                Keysym::Escape => Some(MenuNavKey::Escape),
                Keysym::Home => Some(MenuNavKey::Home),
                Keysym::End => Some(MenuNavKey::End),
                _ => None,
            };
            if let Some(key) = nav_key {
                let menu_out_h = self
                    .surfaces
                    .iter()
                    .find(|s| s.kind == Kind::Menu)
                    .map(|s| s.height as f32)
                    .unwrap_or(1080.0);
                let effect = {
                    let menu = self.menu.as_mut().unwrap();
                    let active_view = if menu.child_focused {
                        menu.child.as_ref().map(|(_, c)| c).unwrap_or(&menu.root)
                    } else {
                        &menu.root
                    };
                    let max_rows = menu_max_rows_for_output(active_view, menu_out_h);
                    menu.handle_key_with_limit(key, max_rows)
                };
                match effect {
                    MenuNavEffect::None => {}
                    MenuNavEffect::Changed => self.mark_dirty(Kind::Menu),
                    MenuNavEffect::OpenSubmenu { id, .. } => {
                        let req = if let Some(menu) = &mut self.menu {
                            let need = menu.open_submenu(
                                id,
                                key == MenuNavKey::Right,
                                &self.tray_roots,
                                &mut self.icons,
                                &mut self.tray_icons,
                                self.menu_scale,
                            );
                            if need {
                                if let MenuSource::Tray { request_id, .. } = menu.source {
                                    Some(request_id)
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        if let Some(request_id) = req {
                            let _ = self.tray.send(TrayCommand::OpenSubmenu { request_id, id });
                        }
                        self.mark_dirty(Kind::Menu);
                    }
                    MenuNavEffect::Activate { id, .. } => {
                        self.activate_menu_entry(id, event.time, qh);
                    }
                    MenuNavEffect::CloseMenu => {
                        self.close_menu(qh);
                    }
                }
                self.draw_dirty(qh);
            }
            return;
        }
        if self.screenshot_open {
            use surfaces_core::screenshot::{CaptureDestination, CaptureMode};
            match event.keysym {
                Keysym::Escape => {
                    let _ = self.daemon(&["screenshot", "hide"]);
                    self.screenshot_open = false;
                    self.sync_screenshot_surface(qh);
                }
                Keysym::Return | Keysym::KP_Enter => {
                    self.run_screenshot_capture(qh);
                    return;
                }
                Keysym::f => self.shot_opts.mode = CaptureMode::FullScreen,
                Keysym::r => self.shot_opts.mode = CaptureMode::Region,
                Keysym::w => self.shot_opts.mode = CaptureMode::Window,
                Keysym::c => self.shot_opts.destination = CaptureDestination::Copy,
                Keysym::s => self.shot_opts.destination = CaptureDestination::Save,
                Keysym::b => self.shot_opts.destination = CaptureDestination::CopyAndSave,
                Keysym::d => self.shot_opts.cycle_delay(),
                _ => {}
            }
            self.mark_dirty(Kind::Screenshot);
            self.draw_dirty(qh);
            return;
        }
        let panel = self.state.panel;
        if panel == Panel::None { return; }
        // Modal stack order: Capture/Confirm > Mod+K > Panel.
        if self.capture.is_some() {
            if event.keysym == Keysym::Escape {
                self.capture = None;
                self.mark_panel_dirty();
                self.draw_dirty(qh);
                return;
            }
            let is_confirm = matches!(
                self.capture.as_ref().map(|c| &c.kind),
                Some(CaptureKind::Confirm(_) | CaptureKind::ConfirmCloseWindow(_))
            );
            match event.keysym {
                Keysym::Return | Keysym::KP_Enter => {
                    self.commit_capture(qh);
                    self.draw_dirty(qh);
                    return;
                }
                Keysym::BackSpace if !is_confirm => {
                    if let Some(cap) = &mut self.capture {
                        cap.buffer.pop();
                        cap.update_mask();
                    }
                }
                Keysym::v if !is_confirm && self.mods.ctrl && !self.mods.alt && !self.mods.logo => {
                    if let Some(pasted) = read_clipboard_paste(PRIVATE_ICS_MAX_URL_LEN + 64) {
                        if let Some(cap) = &mut self.capture {
                            let is_secret = matches!(cap.kind, CaptureKind::SetPrivateIcsUrl);
                            let limit = PRIVATE_ICS_MAX_URL_LEN + 64;
                            if is_secret && cap.buffer.len().saturating_add(pasted.len()) > limit {
                                self.set_status("URL exceeds maximum length");
                            } else {
                                cap.buffer.push_str(&pasted);
                                cap.update_mask();
                            }
                        }
                    } else if matches!(self.capture.as_ref().map(|c| &c.kind), Some(CaptureKind::SetPrivateIcsUrl)) {
                        self.set_status("Clipboard paste unavailable or invalid");
                    }
                }
                _ if !is_confirm => {
                    if let Some(text) = event.utf8.as_ref()
                        .filter(|_| !self.mods.ctrl && !self.mods.alt && !self.mods.logo)
                        .filter(|t| t.chars().all(|c| !c.is_control()))
                    {
                        if let Some(cap) = &mut self.capture {
                            let is_secret = matches!(cap.kind, CaptureKind::SetPrivateIcsUrl);
                            let limit = PRIVATE_ICS_MAX_URL_LEN + 64;
                            if !is_secret || cap.buffer.len().saturating_add(text.len()) <= limit {
                                cap.buffer.push_str(text);
                                cap.update_mask();
                            }
                        }
                    }
                }
                _ => {}
            }
            self.mark_panel_dirty();
            self.draw_dirty(qh);
            return;
        }
        // Mod+K toggles the actions menu (layered: Esc closes menu first).
        if self.mods.logo && event.keysym == Keysym::k {
            if self.modk.is_some() {
                self.modk = None;
                self.modk_target = None;
                self.mark_panel_dirty();
            } else {
                self.open_modk();
            }
            self.draw_dirty(qh);
            return;
        }
        let chord = shortcut_chord_for_key(self.mods.ctrl, event.keysym);
        if self.modk.is_some() {
            if let Some(c) = chord {
                let matched = self.modk.as_ref()
                    .and_then(|m| shortcut_action_id(&m.actions, c));
                if let Some(action_id) = matched {
                    self.modk = None;
                    self.run_modk_action(action_id, qh);
                }
                self.mark_panel_dirty();
                self.draw_dirty(qh);
                return;
            }
            let key = match event.keysym {
                Keysym::Escape => Some(MenuKey::Escape),
                Keysym::Down => Some(MenuKey::Down),
                Keysym::Up => Some(MenuKey::Up),
                Keysym::Return | Keysym::KP_Enter => Some(MenuKey::Enter),
                Keysym::Home => Some(MenuKey::Home),
                Keysym::End => Some(MenuKey::End),
                _ => None,
            };
            if let Some(key) = key {
                let effect = self.modk.as_mut().unwrap().handle_key(key);
                match effect {
                    MenuEffect::Close => {
                        self.modk = None;
                        self.modk_target = None;
                    }
                    MenuEffect::Run(id) => {
                        self.modk = None;
                        self.run_modk_action(id, qh);
                    }
                    MenuEffect::None => {}
                }
            } else if let Some(text) = &event.utf8 {
                if let Some(c) = text.chars().next() {
                    if let Some(menu) = &mut self.modk { menu.typeahead(c); }
                }
            }
            self.mark_panel_dirty();
            self.draw_dirty(qh);
            return;
        }
        if event.keysym == Keysym::Escape {
            // Layered Esc: armed session confirm disarms before hiding.
            if panel == Panel::Session && self.session_menu.armed.is_some() {
                self.session_menu.armed = None;
                self.mark_panel_dirty();
                self.draw_dirty(qh);
                return;
            }
            // Layered Esc: sub-page backs to root before hiding.
            if panel == Panel::Launcher && self.page != PageId::Root {
                self.enter_page(PageId::Root);
                self.draw_dirty(qh);
                return;
            }
            // App grid Esc clears search first (model rule).
            if panel == Panel::AppGrid && !self.grid.query().is_empty() {
                self.grid.set_query("");
                self.mark_panel_dirty();
                self.draw_dirty(qh);
                return;
            }
            self.hide_panel(qh);
            return;
        }
        let typed = event.utf8.as_ref()
            .filter(|_| !self.mods.ctrl && !self.mods.alt && !self.mods.logo)
            .filter(|t| t.chars().all(|c| !c.is_control()))
            .cloned();
        match panel {
            Panel::Launcher | Panel::Clipboard => {
                let len = if self.page == PageId::Root
                    && panel == Panel::Launcher
                {
                    self.root_visible_len()
                } else {
                    self.page_rows().len()
                };
                let cols = if self.page == PageId::Emoji {
                    panels::EMOJI_COLS as i32
                } else { 1 };
                if self.mods.ctrl && event.keysym == Keysym::v {
                    // Paste: image clipboard joins history + opens
                    // Clipboard page; text pastes into the query.
                    if let Some((mime, bytes)) =
                        matcha_shell_ui::capture::read_clipboard_image()
                    {
                        match matcha_shell_ui::capture::store_clipboard_image(
                            &bytes, &mime)
                        {
                            Ok(stored) => {
                                // Claim success only on daemon ok;
                                // a rejected add-image is a failure.
                                if self.daemon(&["clipboard", "add-image",
                                    &stored.path.to_string_lossy(), &stored.mime,
                                    &stored.w.to_string(), &stored.h.to_string(),
                                    &stored.bytes.to_string()]).is_some()
                                {
                                    self.refresh_clipboard();
                                    self.enter_page(PageId::Clipboard);
                                    self.set_status(
                                        "Image pasted into clipboard history");
                                } else {
                                    self.set_status(
                                        "Image paste failed (daemon rejected it)");
                                }
                            }
                            Err(e) => {
                                self.set_status(format!("Image paste failed: {e}"));
                            }
                        }
                    } else if let Some(text) = read_clipboard_paste(8192) {
                        let clean: String = text.chars()
                            .filter(|c| !c.is_control()).collect();
                        self.state.query.push_str(clean.trim());
                        self.state.selected = 0;
                    }
                    self.mark_panel_dirty();
                    self.draw_dirty(qh);
                    return;
                }
                if self.mods.ctrl && event.keysym == Keysym::z {
                    self.undo_last();
                    self.mark_panel_dirty();
                    self.draw_dirty(qh);
                    return;
                }
                if let Some(c) = chord {
                    if c != ShortcutChord::Delete || panel == Panel::Clipboard {
                        let actions = self.current_action_set();
                        if let Some(action_id) = shortcut_action_id(&actions, c) {
                            self.modk_target = self.capture_modk_target();
                            self.run_modk_action(action_id, qh);
                            self.mark_panel_dirty();
                            self.draw_dirty(qh);
                            return;
                        }
                        if self.mods.ctrl {
                            // Consume unavailable shortcut chords without dismissing.
                            return;
                        }
                    }
                }
                match event.keysym {
                    Keysym::Down => self.state.move_selection(cols, len),
                    Keysym::Up => self.state.move_selection(-cols, len),
                    Keysym::Right if self.page == PageId::Emoji =>
                        self.state.move_selection(1, len),
                    Keysym::Left if self.page == PageId::Emoji =>
                        self.state.move_selection(-1, len),
                    Keysym::Page_Down => self.state.move_selection(
                        panels::page_visible_rows(self.page) as i32, len),
                    Keysym::Page_Up => self.state.move_selection(
                        -(panels::page_visible_rows(self.page) as i32), len),
                    Keysym::Home => self.state.selected = 0,
                    Keysym::End => self.state.selected = len.saturating_sub(1),
                    Keysym::Tab | Keysym::ISO_Left_Tab => {
                        let n = pg::spec(self.page).filters.len();
                        if n > 1 {
                            let prev = self.current_selected_id();
                            self.filter_idx = if event.keysym == Keysym::ISO_Left_Tab
                                || self.mods.shift {
                                (self.filter_idx + n - 1) % n
                            } else {
                                (self.filter_idx + 1) % n
                            };
                            self.reconcile_current_selection(prev.as_deref());
                        }
                    }
                    Keysym::Return | Keysym::KP_Enter => {
                        self.activate_selected(qh); return;
                    }
                    Keysym::BackSpace => {
                        if self.state.query.pop().is_none()
                            && self.page != PageId::Root
                            && panel == Panel::Launcher
                        {
                            self.enter_page(PageId::Root);
                        } else {
                            self.state.selected = 0;
                        }
                    }
                    Keysym::Delete if panel == Panel::Clipboard => {
                        self.run_page_action("delete", qh);
                        self.draw_dirty(qh);
                        return;
                    }
                    _ => if let Some(text) = typed {
                        self.state.query.push_str(&text);
                        self.state.selected = 0;
                    },
                }
            }
            Panel::ControlCenter => match event.keysym {
                Keysym::Down | Keysym::Right => self.state.move_selection(1, Tile::DEFAULT.len()),
                Keysym::Up | Keysym::Left => self.state.move_selection(-1, Tile::DEFAULT.len()),
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    self.activate_selected(qh); return;
                }
                Keysym::plus | Keysym::equal => {
                    if self.cc.volume_known {
                        let v = self.cc.volume + 0.05;
                        self.apply_slider(false, v, true);
                    }
                }
                Keysym::minus => {
                    if self.cc.volume_known {
                        let v = self.cc.volume - 0.05;
                        self.apply_slider(false, v, true);
                    }
                }
                Keysym::m => self.toggle_mute(),
                _ => {}
            },
            Panel::Notifications => {
                if let Some(c) = chord {
                    let actions = self.current_action_set();
                    if let Some(action_id) = shortcut_action_id(&actions, c) {
                        self.modk_target = self.capture_modk_target();
                        self.run_modk_action(action_id, qh);
                        self.mark_panel_dirty();
                        self.draw_dirty(qh);
                        return;
                    }
                    if self.mods.ctrl { return; }
                }
                match event.keysym {
                    Keysym::Down => self.state.move_selection(1, self.notifications.len()),
                    Keysym::Up => self.state.move_selection(-1, self.notifications.len()),
                    Keysym::Return | Keysym::KP_Enter => {
                        self.activate_selected(qh); return;
                    }
                    _ => {}
                }
            },
            Panel::Settings => {
                let controls = matcha_settings_ui::registry::controls_on(self.settings_win.page);
                match event.keysym {
                    Keysym::Down => {
                        self.settings_win.highlight = None;
                        self.state.move_selection(1, controls.len());
                    }
                    Keysym::Up => {
                        self.settings_win.highlight = None;
                        self.state.move_selection(-1, controls.len());
                    }
                    Keysym::Right | Keysym::Left => {
                        let pages = matcha_settings_ui::registry::PAGES;
                        let cur = pages.iter().position(|p| p.id == self.settings_win.page)
                            .unwrap_or(0);
                        let next = if event.keysym == Keysym::Right {
                            (cur + 1) % pages.len()
                        } else {
                            (cur + pages.len() - 1) % pages.len()
                        };
                        self.settings_win.page = pages[next].id;
                        self.settings_win.highlight = None;
                        self.state.selected = 0;
                    }
                    Keysym::Return | Keysym::KP_Enter => { self.activate_selected(qh); return; }
                    Keysym::BackSpace => {
                        self.settings_query.pop();
                        settings_apply_search(
                            &mut self.settings_win,
                            &self.settings_query,
                            &mut self.state.selected,
                        );
                    }
                    _ => if let Some(text) = typed {
                        self.settings_query.push_str(&text);
                        settings_apply_search(
                            &mut self.settings_win,
                            &self.settings_query,
                            &mut self.state.selected,
                        );
                    },
                }
            }
            Panel::Wallpaper => {
                let n = wp_catalog::WALLPAPERS.len();
                match event.keysym {
                    Keysym::Right => self.wallpaper_sel = (self.wallpaper_sel + 1).min(n - 1),
                    Keysym::Left => self.wallpaper_sel = self.wallpaper_sel.saturating_sub(1),
                    Keysym::Down => self.wallpaper_sel = (self.wallpaper_sel + 3).min(n - 1),
                    Keysym::Up => self.wallpaper_sel = self.wallpaper_sel.saturating_sub(3),
                    Keysym::Return | Keysym::KP_Enter => { self.activate_selected(qh); return; }
                    _ => {}
                }
            }
            Panel::Lock => match event.keysym {
                Keysym::Return | Keysym::KP_Enter => { self.activate_selected(qh); return; }
                Keysym::BackSpace => self.lock_screen.backspace(),
                _ => if typed.is_some() { self.lock_screen.type_char(); },
            },
            Panel::AppGrid => {
                if let Some(c) = chord {
                    let actions = self.current_action_set();
                    if let Some(action_id) = shortcut_action_id(&actions, c) {
                        self.modk_target = self.capture_modk_target();
                        self.run_modk_action(action_id, qh);
                        self.mark_panel_dirty();
                        self.draw_dirty(qh);
                        return;
                    }
                    if self.mods.ctrl { return; }
                }
                let key = match event.keysym {
                    Keysym::Left => Some(GridKey::Left),
                    Keysym::Right => Some(GridKey::Right),
                    Keysym::Up => Some(GridKey::Up),
                    Keysym::Down => Some(GridKey::Down),
                    Keysym::Page_Down => Some(GridKey::PageDown),
                    Keysym::Page_Up => Some(GridKey::PageUp),
                    Keysym::Home => Some(GridKey::Home),
                    Keysym::End => Some(GridKey::End),
                    Keysym::Return | Keysym::KP_Enter => Some(GridKey::Enter),
                    _ => None,
                };
                if let Some(key) = key {
                    match self.grid.handle_key(key) {
                        GridEffect::Launch(id) => {
                            self.launch_app(&id);
                            self.hide_panel(qh);
                            return;
                        }
                        GridEffect::Close => { self.hide_panel(qh); return; }
                        GridEffect::None => {}
                    }
                } else if event.keysym == Keysym::BackSpace {
                    let mut q = self.grid.query().to_string();
                    q.pop();
                    self.grid.set_query(&q);
                } else if let Some(text) = typed {
                    let q = format!("{}{}", self.grid.query(), text);
                    self.grid.set_query(&q);
                }
            }
            Panel::Session => match event.keysym {
                Keysym::Down | Keysym::Right => self.session_menu.move_selection(1),
                Keysym::Up | Keysym::Left => self.session_menu.move_selection(-1),
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    self.activate_selected(qh); return;
                }
                _ => {}
            },
            Panel::Overview => match event.keysym {
                Keysym::Down | Keysym::Right =>
                    self.state.move_selection(1, self.windows.len()),
                Keysym::Up | Keysym::Left =>
                    self.state.move_selection(-1, self.windows.len()),
                Keysym::Return | Keysym::KP_Enter => { self.activate_selected(qh); return; }
                _ => {
                    if let Some(text) = typed {
                        if let Ok(n) = text.parse::<u32>() {
                            if (1..=9).contains(&n) {
                                let _ = self.daemon(&["overview", "workspace", &n.to_string()]);
                                self.workspace = n;
                            }
                        }
                    }
                }
            },
            Panel::None => {}
        }
        self.mark_panel_dirty();
        self.draw_dirty(qh);
    }
    fn repeat_key(&mut self, c: &Connection, qh: &QueueHandle<Self>,
                  k: &wl_keyboard::WlKeyboard, serial: u32, event: KeyEvent) {
        self.press_key(c, qh, k, serial, event);
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>,
                   _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>,
                        _: &wl_keyboard::WlKeyboard, _: u32, modifiers: Modifiers,
                        _: RawModifiers, _: u32) {
        self.mods = modifiers;
    }
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, qh: &QueueHandle<Self>,
                     _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for event in events {
            let surf = self.surfaces.iter()
                .find(|s| s.layer.wl_surface() == &event.surface)
                .map(|s| (s.kind, s.width as f32, s.height as f32));
            let Some((kind, surf_w, surf_h)) = surf else { continue };
            let (px, py) = (event.position.0 as f32, event.position.1 as f32);
            match event.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    if kind == Kind::Screenshot {
                        if let Some((x0, y0)) = self.shot_drag {
                            self.shot_region = surfaces_core::screenshot::Region::from_drag(
                                x0, y0, px, py);
                            self.mark_dirty(Kind::Screenshot);
                        }
                    } else if kind == Kind::Dock {
                        self.state.dock_pointer = Some(px);
                        self.dock_hide_at = None;
                        if !self.state.dock_visible {
                            self.state.dock_visible = true;
                            self.resize_dock();
                        }
                        self.mark_dirty(Kind::Dock);
                    } else if let Some(is_brightness) = self.cc_drag.filter(|_| kind == Kind::Panel(Panel::ControlCenter)) {
                        let (rx, _, _, _) = Panel::ControlCenter.rect_in(surf_w, surf_h);
                        let lx = px - rx;
                        let layout = surfaces_core::control_center::layout();
                        let card = if is_brightness { layout.brightness_card } else { layout.volume_card };
                        let v = ((lx - card.x - 16.0) / (card.w - 32.0)).clamp(0.0, 1.0);
                        self.apply_slider(is_brightness, v, false);
                    } else if kind == Kind::Bar {
                        let hit = hit_test(&self.bar_hits, px, py).map(|(r, h)| (r, h.clone()));
                        let new_hover = hit.as_ref().map(|(_, h)| h.clone());
                        if new_hover != self.bar_state.hover {
                            self.bar_state.hover = new_hover.clone();
                            self.mark_dirty(Kind::Bar);
                            match hit {
                                Some((anchor, BarHit::Tray(key)))
                                    if self.menu.is_none() && !self.pending_menu.is_pending() =>
                                {
                                    let same_shown = self
                                        .tooltip_shown
                                        .as_ref()
                                        .is_some_and(|(k, _, _, _)| k == &key);
                                    if !same_shown {
                                        self.dismiss_tooltip(qh);
                                        self.tooltip_hover = Some((key, anchor, Instant::now()));
                                    }
                                }
                                _ => self.dismiss_tooltip(qh),
                            }
                        }
                    } else if kind == Kind::Menu && self.menu.is_some() {
                        let hit = hit_test(&self.menu_hits, px, py).map(|(_, h)| *h);
                        let mut changed = false;
                        let mut open_sub: Option<(i32, Option<u64>)> = None;
                        if let Some(menu) = &mut self.menu {
                            match hit {
                                Some(MenuHit::Parent(id)) => {
                                    let enabled = menu.is_entry_enabled(id, false);
                                    let target = enabled.then_some(id);
                                    if menu.root.hover != target || menu.child_focused {
                                        menu.root.hover = target;
                                        menu.child_focused = false;
                                        changed = true;
                                    }
                                    if enabled && menu.is_submenu_entry(id) {
                                        // Immediate submenu open on hover (documented policy):
                                        // shows already-populated children right away and sends
                                        // OpenSubmenu at most once per row per session.
                                        let need = menu.open_submenu(
                                            id,
                                            false,
                                            &self.tray_roots,
                                            &mut self.icons,
                                            &mut self.tray_icons,
                                            self.menu_scale,
                                        );
                                        let req_id = if need {
                                            if let MenuSource::Tray { request_id, .. } = menu.source {
                                                Some(request_id)
                                            } else {
                                                None
                                            }
                                        } else {
                                            None
                                        };
                                        open_sub = Some((id, req_id));
                                        changed = true;
                                    } else if menu.child.is_some() || menu.pending_submenu.is_some() {
                                        menu.close_child();
                                        changed = true;
                                    }
                                }
                                Some(MenuHit::Child(id)) => {
                                    if let Some((_, child)) = &mut menu.child {
                                        let enabled = child
                                            .entries
                                            .iter()
                                            .any(|e| e.id == id && e.enabled && !e.separator);
                                        let target = enabled.then_some(id);
                                        if child.hover != target || !menu.child_focused {
                                            child.hover = target;
                                            menu.child_focused = true;
                                            changed = true;
                                        }
                                    }
                                }
                                None => {}
                            }
                        }
                        if let Some((id, Some(request_id))) = open_sub {
                            let _ = self.tray.send(TrayCommand::OpenSubmenu { request_id, id });
                        }
                        if changed {
                            self.mark_dirty(Kind::Menu);
                        }
                    }
                }
                PointerEventKind::Release { button, .. } if button == BTN_LEFT => {
                    if kind == Kind::Screenshot && self.shot_drag.take().is_some() {
                        self.mark_dirty(Kind::Screenshot);
                        self.draw_dirty(qh);
                    }
                    if let Some(is_brightness) = self.cc_drag.take() {
                        let final_v = if is_brightness { self.cc.brightness } else { self.cc.volume };
                        self.apply_slider(is_brightness, final_v, true);
                    }
                }
                PointerEventKind::Leave { .. } => {
                    if kind == Kind::Dock {
                        self.state.dock_pointer = None;
                        self.dock_hide_at = Some(Instant::now() + Duration::from_millis(700));
                        self.mark_dirty(Kind::Dock);
                    } else if kind == Kind::Bar {
                        if self.bar_state.hover.take().is_some() {
                            self.mark_dirty(Kind::Bar);
                        }
                        self.dismiss_tooltip(qh);
                    }
                }
                PointerEventKind::Press { button, time, .. }
                    if button == BTN_LEFT || button == BTN_RIGHT || button == BTN_MIDDLE =>
                {
                    if kind == Kind::Banner && button == BTN_LEFT {
                        match panels::banner_hit(&self.banners, px, py) {
                            Some(panels::BannerHit::Dismiss(id)) => {
                                let _ = self.daemon(&["notifications", "dismiss",
                                    &id.to_string()]);
                            }
                            Some(panels::BannerHit::Action(id, key)) => {
                                let _ = self.daemon(&["notifications", "action",
                                    &id.to_string(), &key]);
                            }
                            Some(panels::BannerHit::Body(id)) => {
                                let has_default = self.banners.iter()
                                    .find(|n| n.id == id)
                                    .map(|n| n.has_default_action()).unwrap_or(false);
                                if has_default {
                                    let _ = self.daemon(&["notifications", "action",
                                        &id.to_string(), "default"]);
                                } else {
                                    let _ = self.daemon(&["notifications", "dismiss",
                                        &id.to_string()]);
                                }
                            }
                            None => {}
                        }
                        self.refresh_banners(qh);
                        self.draw_dirty(qh);
                        return;
                    } else if kind == Kind::Screenshot && button == BTN_LEFT {
                        if let Some(label) = panels::screenshot_toolbar_hit(
                            surf_w, surf_h, px, py)
                        {
                            self.screenshot_segment(label, qh);
                        } else if self.shot_opts.mode
                            == surfaces_core::screenshot::CaptureMode::Region
                        {
                            self.shot_drag = Some((px, py));
                            self.shot_region = None;
                            self.mark_dirty(Kind::Screenshot);
                            self.draw_dirty(qh);
                        }
                        return;
                    } else if kind == Kind::Dock {
                        if button == BTN_RIGHT {
                            // Right-click dock: app grid entry point.
                            let _ = self.daemon(&["app-grid", "toggle"]);
                            continue;
                        }
                        if button == BTN_LEFT {
                            if let Some(i) = dock_hit(&self.dock_apps, px, py) {
                                let action = self.dock_apps[i].action.clone();
                                if action == "trash" {
                                    let _ = Command::new("xdg-open").arg("trash:///").spawn();
                                } else {
                                    self.launch_app(&action);
                                }
                            }
                        }
                    } else if kind == Kind::Bar {
                        self.dismiss_tooltip(qh);
                        if let Some((anchor, hit)) =
                            hit_test(&self.bar_hits, px, py).map(|(r, h)| (r, h.clone()))
                        {
                            let item_is_menu = match &hit {
                                BarHit::Tray(k) => self
                                    .tray_items
                                    .iter()
                                    .find(|it| &it.key == k)
                                    .map(|it| it.item_is_menu)
                                    .unwrap_or(false),
                                _ => false,
                            };
                            let action = route_bar_click(&hit, button, item_is_menu);
                            self.handle_bar_action(action, anchor, qh);
                            return;
                        }
                    } else if kind == Kind::Menu {
                        if self.menu.is_none() {
                            if self.pending_menu.is_pending() {
                                self.close_menu(qh);
                            }
                            return;
                        }
                        let hit = hit_test(&self.menu_hits, px, py).map(|(_, h)| *h);
                        let press_effect = route_menu_press(self.menu.as_ref().unwrap(), hit, button);
                        match press_effect {
                            MenuPressEffect::CloseMenu => {
                                self.close_menu(qh);
                                return;
                            }
                            MenuPressEffect::Ignore => {
                                return;
                            }
                            MenuPressEffect::OpenSubmenu(id) => {
                                let req = self.menu.as_mut().and_then(|m| {
                                    let need = m.open_submenu(
                                        id,
                                        false,
                                        &self.tray_roots,
                                        &mut self.icons,
                                        &mut self.tray_icons,
                                        self.menu_scale,
                                    );
                                    if need {
                                        if let MenuSource::Tray { request_id, .. } = m.source {
                                            Some(request_id)
                                        } else {
                                            None
                                        }
                                    } else {
                                        None
                                    }
                                });
                                if let Some(request_id) = req {
                                    let _ = self.tray.send(TrayCommand::OpenSubmenu { request_id, id });
                                }
                                self.mark_dirty(Kind::Menu);
                                return;
                            }
                            MenuPressEffect::Activate { id, .. } => {
                                self.activate_menu_entry(id, time, qh);
                                return;
                            }
                        }
                    } else if (button == BTN_LEFT || button == BTN_RIGHT) && kind.panel().is_some() {
                        let panel = kind.panel().unwrap();
                        let (rx, ry, rw, rh) = panel.rect_in(surf_w, surf_h);
                        let inside = px >= rx && px < rx + rw && py >= ry && py < ry + rh;
                        if !inside {
                            // Outside-panel click routes through modal stack first.
                            if self.capture.is_some() {
                                self.capture = None;
                                self.mark_panel_dirty();
                                self.draw_dirty(qh);
                                return;
                            }
                            if self.modk.is_some() {
                                self.modk = None;
                                self.modk_target = None;
                                self.mark_panel_dirty();
                                self.draw_dirty(qh);
                                return;
                            }
                            self.hide_panel(qh);
                            return;
                        }
                        let (lx, ly) = (px - rx, py - ry);
                        self.panel_click(panel, lx, ly, qh);
                        return;
                    }
                }
                PointerEventKind::Axis { horizontal, vertical, .. } => {
                    if kind == Kind::Bar {
                        if let Some((_, BarHit::Tray(key))) =
                            hit_test(&self.bar_hits, px, py).map(|(r, h)| (r, h.clone()))
                        {
                            let v = axis_to_sni_delta(vertical.discrete, vertical.value120, vertical.absolute);
                            let h = axis_to_sni_delta(horizontal.discrete, horizontal.value120, horizontal.absolute);
                            if v != 0 {
                                let _ = self.tray.send(TrayCommand::Scroll {
                                    key,
                                    delta: v,
                                    horizontal: false,
                                });
                            } else if h != 0 {
                                let _ = self.tray.send(TrayCommand::Scroll {
                                    key,
                                    delta: h,
                                    horizontal: true,
                                });
                            }
                        }
                    } else if kind == Kind::Menu && self.menu.is_some() {
                        let v = axis_to_sni_delta(vertical.discrete, vertical.value120, vertical.absolute);
                        if v != 0 {
                            let rows = v.signum();
                            let in_child = matches!(
                                hit_test(&self.menu_hits, px, py).map(|(_, h)| *h),
                                Some(MenuHit::Child(_))
                            );
                            let changed = if let Some(menu) = &mut self.menu {
                                if in_child {
                                    if let Some((_, child)) = &mut menu.child {
                                        let max_rows = menu_max_rows_for_output(child, surf_h);
                                        scroll_menu_view_with_limit(child, rows, max_rows)
                                    } else {
                                        false
                                    }
                                } else {
                                    let max_rows = menu_max_rows_for_output(&menu.root, surf_h);
                                    scroll_menu_view_with_limit(&mut menu.root, rows, max_rows)
                                }
                            } else {
                                false
                            };
                            if changed {
                                self.mark_dirty(Kind::Menu);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

impl App {
    fn panel_click(&mut self, panel: Panel, lx: f32, ly: f32, qh: &QueueHandle<Self>) {
        // Modal pointer routing: topmost modal consumes click completely.
        if self.capture.is_some() {
            // Capture/confirm consumes pointer input without mutating selection/filters/rows.
            return;
        }
        let root_panel_h = if panel == Panel::Launcher && self.page == PageId::Root {
            let (favs, entries) = self.root_entries();
            let qe = self.state.query.trim().is_empty();
            let lay = self.root_layout_info();
            let has_extra = entries.first().is_some_and(|e| e.row.action == "matcha-extra-row")
                && self.state.selected == lay.fav_shown;
            let _ = (favs, qe);
            matcha_render::scene::root_panel_height(&lay, has_extra)
        } else {
            panel.size().1
        };
        if let Some((pw, ph)) = self.modk.as_ref().map(|_| (panel.size().0, root_panel_h)) {
            let hit = self.modk.as_ref().map(|menu| {
                let lay = panels::modk_layout(&menu.actions, menu.selected, pw, ph);
                if !panels::rect_contains(lay.rect, lx, ly) {
                    None
                } else {
                    lay.row_rects.into_iter()
                        .find(|(_, r)| panels::rect_contains(*r, lx, ly))
                        .map(|(i, _)| (i, menu.actions[i].id))
                }
            }).unwrap_or(None);
            match hit {
                Some((i, id)) => {
                    if let Some(m) = &mut self.modk { m.selected = i; }
                    self.modk = None;
                    self.run_modk_action(id, qh);
                }
                None => {
                    // Outside click (or non-row menu area) dismisses without pass-through.
                    let inside = self.modk.as_ref()
                        .map(|m| panels::rect_contains(
                            panels::modk_layout(&m.actions, m.selected, pw, ph).rect, lx, ly))
                        .unwrap_or(false);
                    if !inside {
                        self.modk = None;
                        self.modk_target = None;
                    }
                }
            }
            self.mark_panel_dirty();
            self.draw_dirty(qh);
            return;
        }
        match panel {
            Panel::Launcher | Panel::Clipboard => {
                if self.page != PageId::Root || panel == Panel::Clipboard {
                    // Back button, filter chips, footer menu / primary / actions pills.
                    if lx >= 24.0 && lx < 56.0 && ly >= 22.0 && ly < 54.0
                        && panel == Panel::Launcher
                    {
                        self.enter_page(PageId::Root);
                        self.draw_dirty(qh);
                        return;
                    }
                    for (i, chip) in panels::chip_rects(self.page).iter().enumerate() {
                        if panels::rect_contains(*chip, lx, ly) {
                            let prev = self.current_selected_id();
                            self.filter_idx = i;
                            self.reconcile_current_selection(prev.as_deref());
                            self.mark_panel_dirty();
                            self.draw_dirty(qh);
                            return;
                        }
                    }
                    let (menu_btn, primary_btn, actions_btn) =
                        footer_rects(panels::PAGE_H, pg::spec(self.page).primary_action);
                    if panels::rect_contains(menu_btn, lx, ly)
                        || panels::rect_contains(actions_btn, lx, ly)
                    {
                        self.open_modk();
                        self.draw_dirty(qh);
                        return;
                    }
                    if panels::rect_contains(primary_btn, lx, ly) {
                        let can_act = if self.page == PageId::Root && panel == Panel::Launcher {
                            self.root_entries().1.get(self.state.selected)
                                .map(|e| !e.footer.is_empty()).unwrap_or(false)
                        } else {
                            self.selected_row()
                                .map(|r| self.page != PageId::Windows || r.controllable)
                                .unwrap_or(false)
                        };
                        if can_act {
                            self.activate_selected(qh);
                        }
                        return;
                    }
                    let rows = self.page_rows();
                    let hit = if self.page == PageId::Calendar {
                        panels::calendar_row_hit(rows.len(), self.state.selected, lx, ly)
                    } else {
                        panels::page_row_hit(self.page, rows.len(), self.state.selected, lx, ly)
                    };
                    if let Some(idx) = hit
                    {
                        self.state.selected = idx;
                        self.activate_selected(qh);
                        return;
                    }
                } else {
                    let footer_label = self.root_entries().1.get(self.state.selected)
                        .map(|e| e.footer).unwrap_or("");
                    let (menu_btn, primary_btn, actions_btn) =
                        footer_rects(root_panel_h, footer_label);
                    if panels::rect_contains(menu_btn, lx, ly)
                        || panels::rect_contains(actions_btn, lx, ly)
                    {
                        self.open_modk();
                        self.draw_dirty(qh);
                        return;
                    }
                    if panels::rect_contains(primary_btn, lx, ly) {
                        let can_act = self.root_entries().1.get(self.state.selected)
                            .map(|e| !e.footer.is_empty()).unwrap_or(false);
                        if can_act {
                            self.activate_selected(qh);
                        }
                        return;
                    }
                    let lay = self.root_layout_info();
                    if let Some(idx) = panels::root_row_hit(&lay, lx, ly) {
                        self.state.selected = idx;
                        self.activate_selected(qh);
                        return;
                    }
                }
                self.mark_panel_dirty();
            }
            Panel::ControlCenter => {
                let layout = surfaces_core::control_center::layout();
                let e = layout.edit_pill;
                let in_edit = lx >= e.x && lx < e.x + e.w && ly >= e.y && ly < e.y + e.h;
                if self.cc_edit_open {
                    if in_edit {
                        self.cc_edit_open = false;
                        self.mark_panel_dirty();
                        return;
                    }
                    let air = panels::cc_edit_airplane_rect();
                    if panels::rect_contains(air, lx, ly) {
                        self.toggle_tile(Tile::Airplane);
                        return;
                    }
                    return;
                }
                if in_edit {
                    self.cc_edit_open = true;
                    self.mark_panel_dirty();
                    return;
                }
                // Media transport buttons (Prev / Play-Pause / Next).
                let btns = panels::cc_media_buttons(layout.media_card);
                for (i, verb) in ["previous", "play-pause", "next"].iter().enumerate() {
                    if panels::rect_contains(btns[i], lx, ly) {
                        self.run_media_action(verb);
                        return;
                    }
                }
                for (i, (tile, r)) in layout.tiles.iter().enumerate() {
                    if lx >= r.x && lx < r.x + r.w && ly >= r.y && ly < r.y + r.h {
                        self.state.selected = i;
                        self.toggle_tile(*tile);
                        return;
                    }
                }
                // Slider cards: ignore unavailable controls; otherwise press
                // starts optimistic drag and queues coalesced async write.
                for (card, is_brightness) in
                    [(layout.brightness_card, true), (layout.volume_card, false)] {
                    if lx >= card.x && lx < card.x + card.w
                        && ly >= card.y && ly < card.y + card.h {
                        let known = if is_brightness {
                            self.cc.brightness_known
                        } else {
                            self.cc.volume_known
                        };
                        if !known { return; }
                        let v = ((lx - card.x - 16.0) / (card.w - 32.0)).clamp(0.0, 1.0); // capsule track
                        self.cc_drag = Some(is_brightness);
                        self.apply_slider(is_brightness, v, false);
                        return;
                    }
                }
                // Keyboard pill: cycle backlight off/half/full.
                let k = layout.keyboard_card;
                if lx >= k.x && lx < k.x + k.w && ly >= k.y && ly < k.y + k.h {
                    match self.daemon_control(
                        &["control-center", "keyboard", "cycle"]) {
                        DaemonControl::Ok(fields) => {
                            if fields.iter().any(|f| f == "executed=true") {
                                self.apply_cc_fields(&fields);
                            }
                        }
                        DaemonControl::NotConnected => {
                            let mut controls =
                                surfaces_core::system_controls::Controls::from_env();
                            match controls.cycle_keyboard_backlight() {
                                Ok((level, outcome)) if outcome.executed => {
                                    self.cc.keyboard_backlight = Some(level);
                                    self.cc.keyboard_state = KeyboardState::Known;
                                }
                                Ok(_) => {}
                                Err(surfaces_core::system_controls::ControlError::Unavailable(_))
                                    if controls.keyboard_confirmed_absent() =>
                                {
                                    self.cc.keyboard_backlight = None;
                                    self.cc.keyboard_state = KeyboardState::Absent;
                                }
                                Err(_) => {}
                            }
                        }
                        DaemonControl::Refused => {} // refused: keep last known level
                        DaemonControl::Indeterminate => self.reconcile_controls(),
                    }
                    self.mark_panel_dirty();
                    return;
                }
                // LocalSend pill: launch it, panel gets out of the way.
                let l = layout.localsend_card;
                if lx >= l.x && lx < l.x + l.w && ly >= l.y && ly < l.y + l.h {
                    match self.daemon_control(
                        &["control-center", "localsend", "launch"]) {
                        DaemonControl::Ok(fields) => {
                            if fields.iter().any(|f| f == "executed=true") {
                                self.hide_panel(qh);
                            }
                        }
                        DaemonControl::NotConnected => {
                            match surfaces_core::system_controls::Controls::from_env()
                                .launch_localsend() {
                                Ok(o) if o.executed => self.hide_panel(qh),
                                Ok(_) => {} // dry-run: keep availability as-is
                                Err(surfaces_core::system_controls::ControlError::Unavailable(_)) => {
                                    self.cc.localsend_available = false;
                                    self.mark_panel_dirty();
                                }
                                Err(_) => {}
                            }
                        }
                        DaemonControl::Refused => {
                            if let Some(fields) = self.daemon(
                                &["control-center", "localsend", "status"]) {
                                self.apply_cc_fields(&fields);
                            }
                            self.mark_panel_dirty();
                        }
                        DaemonControl::Indeterminate => {
                            // Never re-launch on indeterminate IPC outcome.
                            self.reconcile_controls();
                            self.mark_panel_dirty();
                        }
                    }
                    return;
                }
            }
            Panel::Notifications => {
                if ly >= 60.0 {
                    let idx = ((ly - 60.0) / 86.0) as usize;
                    if idx < self.notifications.len() {
                        self.state.selected = idx;
                        self.mark_panel_dirty();
                    }
                }
            }
            Panel::Settings => {
                if self.capture.is_some() {
                    return;
                }
                let page_count = matcha_settings_ui::registry::PAGES.len();
                let control_count =
                    matcha_settings_ui::registry::controls_on(self.settings_win.page).len();
                if let Some(hit) = panels::settings_hit_test(lx, ly, page_count, control_count) {
                    match hit {
                        panels::SettingsHit::Sidebar(idx) => {
                            if let Some(page) = matcha_settings_ui::registry::PAGES.get(idx) {
                                self.settings_win.page = page.id;
                                self.settings_win.highlight = None;
                                self.state.selected = 0;
                            }
                        }
                        panels::SettingsHit::Control(idx) => {
                            self.settings_win.highlight = None;
                            self.state.selected = idx;
                            self.activate_selected(qh);
                            return;
                        }
                    }
                }
                self.mark_panel_dirty();
            }
            Panel::Wallpaper => {
                let card_w = (880.0 - 48.0 - 32.0) / 3.0;
                if ly >= 60.0 {
                    let col = ((lx - 24.0) / (card_w + 16.0)) as usize;
                    let row = ((ly - 60.0) / 194.0) as usize;
                    let idx = row * 3 + col.min(2);
                    if idx < wp_catalog::WALLPAPERS.len() {
                        if self.wallpaper_sel == idx {
                            self.activate_selected(qh);
                            return;
                        }
                        self.wallpaper_sel = idx;
                    }
                }
                self.mark_panel_dirty();
            }
            Panel::AppGrid => {
                let cell_w = (880.0 - 96.0) / self.grid.cols.max(1) as f32;
                if ly >= 96.0 {
                    let col = ((lx - 48.0) / cell_w) as usize;
                    let row = ((ly - 96.0) / 118.0) as usize;
                    let idx = row * self.grid.cols.max(1) + col;
                    let app_id = self.grid.page_apps().get(idx).map(|a| a.id.clone());
                    if let Some(app_id) = app_id {
                        self.launch_app(&app_id);
                        self.hide_panel(qh);
                        return;
                    }
                }
            }
            Panel::Overview => {
                let card_w = (880.0 - 48.0 - 32.0) / 3.0;
                if ly >= 112.0 {
                    let col = ((lx - 24.0) / (card_w + 16.0)) as usize;
                    let row = ((ly - 112.0) / 128.0) as usize;
                    let idx = row * 3 + col.min(2);
                    if idx < self.windows.len() {
                        self.state.selected = idx;
                        self.activate_selected(qh);
                        return;
                    }
                } else if ly >= 56.0 && ly < 88.0 {
                    let n = ((lx - 24.0) / 52.0) as u32 + 1;
                    if (1..=9).contains(&n) {
                        let _ = self.daemon(&["overview", "workspace", &n.to_string()]);
                        self.workspace = n;
                        self.mark_panel_dirty();
                    }
                }
            }
            Panel::Session => {
                for i in 0..surfaces_core::session::SessionAction::ALL.len() {
                    if panels::rect_contains(panels::session_row_rect(i), lx, ly) {
                        self.session_menu.select(i);
                        self.activate_selected(qh);
                        return;
                    }
                }
                self.mark_panel_dirty();
            }
            Panel::Lock | Panel::None => {}
        }
        self.draw_dirty(qh);
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm { &mut self.shm }
}

impl ForeignToplevelListHandler for App {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelList {
        &mut self.ext_toplevels
    }
    fn new_toplevel(&mut self, _: &Connection, _: &QueueHandle<Self>,
                    _: smithay_client_toolkit::reexports::protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1) {
        self.refresh_ext_windows();
    }
    fn update_toplevel(&mut self, _: &Connection, _: &QueueHandle<Self>,
                       _: smithay_client_toolkit::reexports::protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1) {
        self.refresh_ext_windows();
    }
    fn toplevel_closed(&mut self, _: &Connection, _: &QueueHandle<Self>,
                       _: smithay_client_toolkit::reexports::protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1) {
        self.refresh_ext_windows();
    }
}

impl App {
    fn refresh_ext_windows(&mut self) {
        if self.window_source != WindowSource::ExtForeignToplevelList { return; }
        self.windows = self.ext_toplevels.toplevels().iter()
            .filter_map(|h| self.ext_toplevels.info(h))
            .map(|info| WindowInfo {
                app_id: info.app_id, title: info.title,
                minimized: false, activated: false, fullscreen: false,
            }).collect();
        self.windows_changed();
    }
    fn refresh_wlr_windows(&mut self) {
        if self.window_source != WindowSource::WlrForeignToplevel { return; }
        let (next_ids, next_windows) = sort_wlr_snapshot(
            self.wlr_handles.values()
                .map(|e| (e.gen_id, e.info.clone()))
                .collect(),
        );
        self.state.selected = reconcile_wlr_selection(
            self.page,
            self.state.panel,
            &self.state.query,
            self.current_filter(),
            &self.store,
            today(),
            self.state.selected,
            &self.windows,
            &self.wlr_window_ids,
            &next_windows,
            &next_ids,
        );
        self.wlr_window_ids = next_ids;
        self.windows = next_windows;
        self.windows_changed();
    }
}

/// zwlr-foreign-toplevel-management: stateful window truth
/// (minimized/activated/fullscreen), preferred over ext list.
impl Dispatch<zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1, ()> for App {
    fn event(_: &mut Self, _: &zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1,
             _: zwlr_foreign_toplevel_manager_v1::Event, _: &(),
             _: &Connection, _: &QueueHandle<Self>) {}
    wayland_client::event_created_child!(App,
        zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1, [
            zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE =>
                (zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1, ())
        ]);
}

impl Dispatch<zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1, ()> for App {
    fn event(state: &mut Self,
             handle: &zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1,
             event: zwlr_foreign_toplevel_handle_v1::Event, _: &(),
             _: &Connection, _: &QueueHandle<Self>) {
        use zwlr_foreign_toplevel_handle_v1::Event;
        let id = handle.id();
        match event {
            Event::Closed => {
                state.wlr_handles.remove(&id);
                handle.destroy();
                state.refresh_wlr_windows();
            }
            Event::Done => state.refresh_wlr_windows(),
            Event::Title { title } => {
                let gen = &mut state.next_window_gen;
                state.wlr_handles.entry(id)
                    .or_insert_with(|| {
                        *gen += 1;
                        WlrWindowEntry { gen_id: *gen, handle: handle.clone(), info: WindowInfo::default() }
                    })
                    .info.title = title;
            }
            Event::AppId { app_id } => {
                let gen = &mut state.next_window_gen;
                state.wlr_handles.entry(id)
                    .or_insert_with(|| {
                        *gen += 1;
                        WlrWindowEntry { gen_id: *gen, handle: handle.clone(), info: WindowInfo::default() }
                    })
                    .info.app_id = app_id;
            }
            Event::State { state: bytes } => {
                // Enum: maximized=0 minimized=1 activated=2 fullscreen=3.
                let gen = &mut state.next_window_gen;
                let info = &mut state.wlr_handles.entry(id)
                    .or_insert_with(|| {
                        *gen += 1;
                        WlrWindowEntry { gen_id: *gen, handle: handle.clone(), info: WindowInfo::default() }
                    })
                    .info;
                info.minimized = bytes.contains(&1);
                info.activated = bytes.contains(&2);
                info.fullscreen = bytes.contains(&3);
            }
            _ => {}
        }
    }
}

delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_seat!(App);
delegate_keyboard!(App);
delegate_pointer!(App);
delegate_layer!(App);
delegate_registry!(App);
delegate_foreign_toplevel_list!(App);
impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState { &mut self.registry_state }
    registry_handlers![OutputState, SeatState];
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--proof") {
        let dir = args.get(i + 1).map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        proof(&dir);
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--polish-proofs") {
        let dir = args.get(i + 1).map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        polish_proofs(&dir);
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--notif-shot-clip-proofs") {
        let dir = args.get(i + 1).map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        notif_shot_clip_proofs(&dir);
        return;
    }
    if args.iter().any(|a| a == "--bench") {
        bench();
        return;
    }
    let conn = Connection::connect_to_env().expect("wayland connect");
    let (globals, mut event_queue) = registry_queue_init(&conn).expect("registry");
    let qh = event_queue.handle();
    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor");
    let layer_shell = LayerShell::bind(&globals, &qh).expect("zwlr_layer_shell_v1");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm");
    let apps = scan_apps(&app_dirs());
    let icon_paths: HashMap<String, PathBuf> = apps.iter()
        .map(|a| (a.id.clone(), icon_path(&a.icon, &a.name))).collect();
    let cfg = matcha_settings::config::Config::load_or_default(
        &matcha_settings::config::default_path())
        .unwrap_or_default();
    let solid = cfg.solid_background;
    let bar_glass_base = bar_glass_base_from_config(&cfg);
    let bar_glass = effective_bar_glass(bar_glass_base, solid);
    let tray = matcha_tray::spawn();
    // Compositor window truth: wlr stateful > ext list > /proc.
    let global_names: Vec<String> = globals.contents().clone_list().iter()
        .map(|g| g.interface.clone()).collect();
    let has_wlr = global_names.iter()
        .any(|n| n == "zwlr_foreign_toplevel_manager_v1");
    let has_ext = global_names.iter()
        .any(|n| n == "ext_foreign_toplevel_list_v1");
    let window_source = if has_wlr {
        WindowSource::WlrForeignToplevel
    } else if has_ext {
        WindowSource::ExtForeignToplevelList
    } else {
        WindowSource::ProcFallback
    };
    if has_wlr {
        let _ = globals.bind::<zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1, _, _>(
            &qh, 1..=3, ());
    }
    let ext_toplevels = ForeignToplevelList::new(&globals, &qh);
    println!("matcha-shell-ui: windows source={} (wlr={} ext={})",
             window_source.label(), has_wlr, has_ext);
    let (mut store, store_readonly) = load_store();
    let installed_ids = installed_app_ids(&apps);
    if !store_readonly {
        store.seed_installed_favorites(&PINNED_DESKTOP_IDS, &installed_ids);
    }
    let grid_apps: Vec<AppEntry> = apps.iter().map(|a| AppEntry {
        id: a.id.clone(),
        name: a.name.clone(),
        icon: matcha_launcher_extras::grid::IconRef::Theme(a.name.clone()),
    }).collect();
    let grid = AppGrid::with_capacity(grid_apps, store.favorites.clone(), pg::MAX_FAVORITES);
    let user = std::env::var("USER").unwrap_or_else(|_| "Matcha".into());
    let lock_wallpaper = wp_catalog::wallpaper("matcha-dusk").unwrap();
    let lock_screen = LockScreen::new(&user, minutes_now(),
        &clock_string(), lock_wallpaper.id, lock_wallpaper.palette());
    let dock_apps = build_dock(&apps, &icon_paths,
        if window_source == WindowSource::ProcFallback { None } else { Some(&[]) });
    let mut app = App {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor, layer_shell, shm,
        surfaces: Vec::new(), keyboard: None, pointer: None,
        mods: Modifiers::default(), state: ShellState::default(),
        apps, dock_apps, clipboard: Vec::new(),
        clock: String::new(), solid, exit: false,
        text: TextEngine::new(), icons: IconCache::default(),
        display_ptr: conn.display().id().as_ptr() as usize,
        gpu: None, gpu_failed: false,
        cc: ControlCenter::default(),
        cc_drag: None,
        cc_edit_open: false,
        cc_status: None,
        brightness_writer: spawn_slider_writer(true, ControlCenter::default().brightness),
        volume_writer: spawn_slider_writer(false, ControlCenter::default().volume),
        notifications: Vec::new(), banners: Vec::new(), banner_ids: String::new(), dnd: false,
        screenshot_open: false,
        shot_opts: surfaces_core::screenshot::CaptureOptions::default(),
        shot_region: None, shot_drag: None, shot_status: None,
        settings_win: SettingsWindow { solid_background: solid, ..Default::default() },
        settings_query: String::new(),
        picker: Picker::default(), wallpaper_sel: 0,
        lock_screen, grid, modk: None, motion: LauncherMotion::default(), hint: HintState::default(),
        page: PageId::Root, filter_idx: 0, store,
        capture: None, undo: None, store_readonly,
        status_msg: None, modk_target: None,
        cpu_sampler: CpuSampler::default(),
        cached_cpu: None,
        cached_date: calendar_date_label(),
        last_widget_tick: Instant::now() - Duration::from_secs(2),
        usage: UsageStore::load(),
        cal_events: Vec::new(),
        cal_files: 0,
        cal_invalid_files: 0,
        cal_private_state: PrivateIcsState::NotConfigured,
        cal_private_has_source: false,
        cal_private_stale: false,
        cal_private_events: 0,
        cal_loaded: Instant::now() - Duration::from_secs(3600),
        cal_gen: 0,
        cal_rx: None,
        weather: WeatherCache::load(),
        weather_fetching: false,
        last_weather_fetch: Instant::now() - Duration::from_secs(3600),
        weather_rx: None,
        media: MediaState::NotPlaying,
        last_media_probe: Instant::now() - Duration::from_secs(10),
        media_rx: None,
        battery: battery_status(),
        last_battery_probe: Instant::now(),
        last_panel: Panel::None,
        subscribe: None,
        frame_reader: matcha_daemon_ipc::FrameReader::new(),
        last_subscribe_try: Instant::now() - Duration::from_secs(10),
        revision: 0, workspace: 1,
        windows: Vec::new(), wlr_window_ids: Vec::new(),
        window_source, ext_toplevels,
        wlr_handles: HashMap::new(), next_window_gen: 0,
        focused_app: "Files".into(),
        last_dock: Instant::now(),
        last_clock_check: Instant::now() - Duration::from_secs(2),
        dock_hide_at: None,
        icon_paths,
        rows_cache: std::cell::RefCell::new(None),
        tray,
        tray_items: Vec::new(),
        tray_ready: None,
        tray_unavailable: None,
        next_request_id: 0,
        bar_glass_base,
        bar_glass,
        bar_tray: Vec::new(),
        bar_state: BarState::default(),
        bar_hits: Vec::new(),
        bar_widths: BarWidthCache::default(),
        bar_scale: 1.0,
        menu_scale: 1.0,
        tray_roots: default_icon_roots(),
        tray_icons: TrayIconTracker::default(),
        menu: None,
        pending_menu: PendingMenuState::default(),
        menu_hits: Vec::new(),
        menu_surface_is_tooltip: false,
        menu_captured_handles: HashMap::new(),
        next_window_token: 0,
        tooltip_hover: None,
        tooltip_shown: None,
        osd: None,
        osd_shown_at: Instant::now(),
        osd_seen_seq: 0,
        session_menu: surfaces_core::session::SessionMenu::default(),
        session_status: None,
    };
    println!("matcha-shell-ui: {} apps, dock {} items, fonts {}",
             app.apps.len(), app.dock_apps.len(), app.text.font_report().summary());
    app.make_surface(&qh, Kind::Bar);
    app.make_surface(&qh, Kind::Dock);
    // First calendar load on a worker so root widgets/agenda have
    // real data on first open without blocking startup.
    app.refresh_calendar();
    loop {
        event_queue.flush().ok();
        if let Some(guard) = event_queue.prepare_read() {
            use std::os::fd::AsRawFd;
            let mut pfds = vec![libc::pollfd {
                fd: guard.connection_fd().as_raw_fd(),
                events: libc::POLLIN, revents: 0,
            }];
            if let Some(stream) = &app.subscribe {
                pfds.push(libc::pollfd {
                    fd: stream.as_raw_fd(), events: libc::POLLIN, revents: 0,
                });
            }
            // Poll at <=100ms when idle so nonblocking tray channel drains
            // keep <=100ms tray latency without busy-spinning.
            let mut timeout = if app.surfaces.iter().any(|s| s.dirty) { 4 } else { 100 };
            if app.osd.is_some() {
                let rem = surfaces_core::osd::OSD_TTL_MS
                    .saturating_sub(app.osd_shown_at.elapsed().as_millis() as u64) as i32;
                timeout = timeout.min(rem.max(1));
            }
            if app.menu.is_none() && !app.pending_menu.is_pending() && app.tooltip_shown.is_none() {
                if let Some((_, _, since)) = &app.tooltip_hover {
                    let rem = TOOLTIP_DWELL.saturating_sub(since.elapsed()).as_millis() as i32;
                    timeout = timeout.min(rem.max(1));
                }
            }
            let rc = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as u64, timeout) };
            if rc > 0 && pfds[0].revents & libc::POLLIN != 0 {
                let _ = guard.read();
            } else {
                drop(guard);
            }
            if pfds.len() > 1 && pfds[1].revents & (libc::POLLIN | libc::POLLHUP) != 0 {
                app.drain_subscribe(&qh);
            }
        }
        event_queue.dispatch_pending(&mut app).expect("dispatch");
        app.tick(&qh);
        app.draw_dirty(&qh);
        if app.exit {
            let _ = app.tray.send(TrayCommand::Shutdown);
            break;
        }
    }
}

/// Offscreen proofs, no Wayland needed: desktop composite 2400x1500
/// plus every panel at full logical size. Written into `dir`.
fn proof(dir: &std::path::Path) {
    std::fs::create_dir_all(dir).expect("proof dir");
    let apps = scan_apps(&app_dirs());
    let icon_paths: HashMap<String, PathBuf> = apps.iter()
        .map(|a| (a.id.clone(), icon_path(&a.icon, &a.name))).collect();
    let mut dock_apps = build_dock(&apps, &icon_paths, None);
    if dock_apps.len() < 8 {
        // VM has few .desktop files; proof dock set shows real spacing.
        dock_apps = proof_dock_apps();
    }
    if let Some(d) = dock_apps.iter_mut().find(|d| d.name == "Ardia" || d.name == "Photos") {
        d.badge = Some(2); d.running = true; d.windows = 2;
    }
    let mut text = TextEngine::new();
    let mut icons = IconCache::default();
    println!("proof: {} apps dock={:?} fonts {}",
             apps.len(),
             dock_apps.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(),
             text.font_report().summary());
    let write = |name: &str, scene: &Surface, scale: f32,
                 icons: &mut IconCache, text: &mut TextEngine| {
        for e in cpu::prewarm_surface(scene, scale, icons) { eprintln!("icon: {e}"); }
        let img = cpu::render_transparent(scene, scale, icons, text);
        let path = dir.join(name);
        img.write_png(&path).expect("write proof");
        println!("proof {} {}x{}", path.display(), img.w, img.h);
    };
    // Desktop composite: bar + launcher + dock.
    let (w, h) = (2400.0f32, 1500.0f32);
    let mut s = Surface { logical_size: (w, h), ..Default::default() };
    s.quads.push(matcha_render::Quad::new(
        matcha_render::Rect::new(0.0, 0.0, w, h), 0.0,
        matcha_render::Color::hex(0x2e3b33, 1.0), matcha_render::QuadKind::Solid));
    let bar = menu_bar_live(w, false, false, "Files", "Thu Dec 24  1:15 AM");
    s.quads.extend(bar.quads); s.texts.extend(bar.texts); s.icons.extend(bar.icons);
    let proof_widgets = WidgetSnapshot::proof_fixtures();
    let rows = launcher_rows(&apps, "", &icon_paths);
    let rows = if rows.len() < 4 { proof_launcher_rows() } else { rows };
    let fav_ids: Vec<String> = PINNED_DESKTOP_IDS.iter().map(|s| s.to_string()).collect();
    let fav_tuples = favorite_entries(&apps, &fav_ids, &icon_paths);
    let favs: Vec<(String, PathBuf)> = if fav_tuples.len() < 4 {
        proof_favorites()
    } else {
        fav_tuples.into_iter().map(|(_, n, p)| (n, p)).collect()
    };
    let mut l = launcher_live_full(&rows, 0, &favs, true, false, "", true,
                                   "Open", Some("Mod+K"), Some(&proof_widgets), None);
    l.offset((w - LAUNCHER_W) / 2.0, 90.0);
    s.quads.extend(l.quads); s.texts.extend(l.texts); s.icons.extend(l.icons);
    let mut d = dock(&dock_apps, Some(dock_width(&dock_apps) / 2.0), true, false, false);
    d.offset((w - d.logical_size.0) / 2.0, h - 24.0 - d.logical_size.1);
    s.quads.extend(d.quads); s.texts.extend(d.texts); s.icons.extend(d.icons);
    write("proof-desktop.png", &s, 1.0, &mut icons, &mut text);
    // Launcher calculator + translate rows.
    for (name, query) in [("proof-launcher-calc.png", "2 x 2"),
                          ("proof-launcher-translate.png", "thank you in spanish")] {
        let mut rows = launcher_rows(&apps, query, &icon_paths);
        if let Some((extra, _)) = panels::extra_launcher_row(query, today()) {
            rows.insert(0, extra);
        }
        let scene = launcher_live(&rows, 0, &[], false, false, query,
                                  "Copy", Some("Actions  Mod+K"));
        write(name, &scene, 1.0, &mut icons, &mut text);
    }
    // Mod+K menu over launcher.
    let ctx = ActionContext {
        item_title: Some("Ghostty".into()), is_app: true, ..Default::default()
    };
    let mut hint = HintState::default();
    let menu = ActionsMenu::open(ModkPage::Launcher, &ctx, &mut hint);
    let mut scene = launcher_live(&proof_launcher_rows(), 0, &proof_favorites(),
                                  false, false, "", "Open", Some("Actions  Mod+K"));
    let overlay = panels::modk_menu(&menu.actions, 0, LAUNCHER_W, LAUNCHER_H, false);
    panels::composite_overlay(&mut scene, overlay);
    write("proof-modk.png", &scene, 1.0, &mut icons, &mut text);
    // Panels at full logical size.
    let cc = ControlCenter::default();
    write("proof-control-center.png", &panels::control_center(&cc, false),
          1.0, &mut icons, &mut text);
    let notifs = vec![
        (3, "Matcha".to_string(), "Daemon subscribe connected".to_string()),
        (2, "Matcha".to_string(), "Wallpaper set to Matcha Dusk".to_string()),
        (1, "Matcha".to_string(), "Control center tile wifi on".to_string()),
    ];
    write("proof-notifications.png", &panels::notifications(&notifs, false, 0, false),
          1.0, &mut icons, &mut text);
    write("proof-settings.png",
          &panels::settings(&SettingsWindow::default(), 0, "", false),
          1.0, &mut icons, &mut text);
    write("proof-wallpaper.png", &panels::wallpaper(&Picker::default(), 0, false),
          1.0, &mut icons, &mut text);
    let grid_apps: Vec<AppEntry> = if apps.len() >= 14 {
        apps.iter().map(|a| AppEntry {
            id: a.id.clone(), name: a.name.clone(),
            icon: matcha_launcher_extras::grid::IconRef::Theme(a.name.clone()),
        }).collect()
    } else {
        matcha_launcher_extras::grid::seed_catalog()
    };
    let grid = AppGrid::new(grid_apps, vec![]);
    write("proof-app-grid.png", &panels::app_grid(&grid, &|id| {
        // VM proof stand-ins: Breeze fixtures for existing apps,
        // owned icons for Matcha surfaces. On matcha the scanned
        // desktop entries resolve real icons through icon_paths.
        icon_paths.get(id).cloned().unwrap_or_else(|| match id {
            "files" => breeze_icon("apps/48/system-file-manager.svg"),
            "settings" => owned_icon("settings.svg"),
            "launcher" => owned_icon("launcher.svg"),
            "clipboard" => owned_icon("clipboard.svg"),
            "ghostty" | "konsole" => breeze_icon("apps/48/utilities-terminal.svg"),
            "ardia" | "firefox" => breeze_icon("apps/48/internet-web-browser.svg"),
            "kate" | "zed" | "code" => breeze_icon("apps/48/kate.svg"),
            "ark" => breeze_icon("apps/48/ark.svg"),
            "spotify" | "vlc" => breeze_icon("apps/48/amarok.svg"),
            "gimp" | "blender" | "spectacle" => breeze_icon("apps/48/gwenview.svg"),
            _ => breeze_icon("apps/48/system-file-manager.svg"),
        })
    }, false), 1.0, &mut icons, &mut text);
    let windows = vec![
        WindowInfo { app_id: "com.mitchellh.ghostty".into(), title: "matcha-shell".into(),
                     minimized: false, activated: true, fullscreen: false },
        WindowInfo { app_id: "ardia".into(), title: "Matcha Shell roadmap".into(),
                     minimized: false, activated: false, fullscreen: false },
        WindowInfo { app_id: "steam".into(), title: "Steam".into(),
                     minimized: true, activated: false, fullscreen: false },
    ];
    write("proof-overview.png",
          &panels::overview(&windows, 1, "wlr-foreign-toplevel", 0, false),
          1.0, &mut icons, &mut text);
    let wp = wp_catalog::wallpaper("matcha-dusk").unwrap();
    let mut lock = LockScreen::new("Brayan", 1 * 60 + 52,
                                   "Thursday, December 24", wp.id, wp.palette());
    for _ in 0..6 { lock.type_char(); }
    write("proof-lock.png", &panels::lock(&lock, 1920.0, 1080.0),
          1.0, &mut icons, &mut text);
    let c = clipboard(&[("hello from clipboard".into(), true),
                        ("2 x 2 = 4".into(), false)], 0, false);
    write("proof-clipboard.png", &c, 1.0, &mut icons, &mut text);
    let fs = file_search("matcha", &[("matcha-shell.rs", "word"), ("matcha-notes.md", "pdf"),
        ("matcha-dusk.heic", "photos"), ("matcha-assets", "files"), ("matcha-backup.zip", "archive")], 0, false);
    write("proof-file-search.png", &fs, 1.0, &mut icons, &mut text);
    let mut store = PageStore::default();
    for (name, keyword, body) in [
        ("Meeting notes", "meet", "{date} · Agenda and next steps"),
        ("Signature", "sig", "Best wishes, Brayan"),
    ] {
        let id = store.next_snippet_id();
        store.snippets.push(pg::SnippetEntry::new(id, name, keyword, body, false));
    }
    store.calc.record("2 x 2", "4");
    store.calc.record("5 km in miles", "3.11 miles");
    let data = PageData {
        clipboard: ["https://www.openstreetmap.org", "Review the shell layout", "#85ad76"]
            .into_iter().enumerate().map(|(i, text)|
                pg::ClipEntry::text(i.to_string(), text.into(), i == 0)).collect(),
        windows: windows.iter().enumerate().map(|(i, w)| WindowEntry {
            handle_id: Some(format!("wlr-{}", i + 1)),
            app_id: w.app_id.clone(), title: w.title.clone(), minimized: w.minimized,
            activated: w.activated, fullscreen: w.fullscreen }).collect(),
        calendar: vec![
            pg::CalendarEntry { id: "proof1".into(), title: "Christmas Eve".into(),
                when_label: "Today · All day".into(), source: "ICS · personal".into(),
                location: String::new(), days_from_today: 0 },
            pg::CalendarEntry { id: "proof2".into(), title: "Dentist".into(),
                when_label: "Tomorrow 2:00 PM".into(), source: "ICS · personal".into(),
                location: "Clinic".into(), days_from_today: 1 },
            pg::CalendarEntry { id: "proof3".into(), title: "Flight to Denver".into(),
                when_label: "Sun Dec 27 9:40 AM".into(), source: "ICS · travel".into(),
                location: "ABQ".into(), days_from_today: 3 },
        ],
        default_apps: vec![("Browser".into(),"Ardia".into(),"ardia.desktop".into(),"Web".into()),
            ("Files".into(),"Hermes".into(),"hermes.desktop".into(),"Documents".into()),
            ("PDF".into(),"PdfCraft".into(),"pdfcraft.desktop".into(),"Documents".into())],
        calendar_sources: vec![
            ("Private ICS URL".into(), "Not configured".into()),
            ("Local ICS".into(), "2 file(s) in ~/.config/matcha/calendar".into()),
        ],
    };
    // Build root proof through the production `build_root_entries` model.
    let proof_apps: Vec<DesktopApp> = if apps.len() >= 3 {
        apps.clone()
    } else {
        vec![
            DesktopApp { id: "files".into(), name: "Files".into(), generic_name: "File Manager".into(),
                comment: String::new(), exec: "files".into(), icon: IconRef::Matcha("launcher-files".into()),
                keywords: Vec::new(), categories: Vec::new(), path: PathBuf::new(), terminal: false },
            DesktopApp { id: "browser".into(), name: "Browser".into(), generic_name: "Web Browser".into(),
                comment: String::new(), exec: "browser".into(), icon: IconRef::Matcha("launcher-browser".into()),
                keywords: Vec::new(), categories: Vec::new(), path: PathBuf::new(), terminal: false },
            DesktopApp { id: "terminal".into(), name: "Terminal".into(), generic_name: "Terminal".into(),
                comment: String::new(), exec: "terminal".into(), icon: IconRef::Matcha("launcher-terminal".into()),
                keywords: Vec::new(), categories: Vec::new(), path: PathBuf::new(), terminal: false },
            DesktopApp { id: "settings".into(), name: "Settings".into(), generic_name: "System Settings".into(),
                comment: String::new(), exec: "settings".into(), icon: IconRef::Matcha("launcher-settings".into()),
                keywords: Vec::new(), categories: Vec::new(), path: PathBuf::new(), terminal: false },
            DesktopApp { id: "music".into(), name: "Music".into(), generic_name: "Music Player".into(),
                comment: String::new(), exec: "music".into(), icon: IconRef::Matcha("launcher-music".into()),
                keywords: Vec::new(), categories: Vec::new(), path: PathBuf::new(), terminal: false },
            DesktopApp { id: "photos".into(), name: "Photos".into(), generic_name: "Photo Viewer".into(),
                comment: String::new(), exec: "photos".into(), icon: IconRef::Matcha("launcher-photos".into()),
                keywords: Vec::new(), categories: Vec::new(), path: PathBuf::new(), terminal: false },
            DesktopApp { id: "code".into(), name: "Code".into(), generic_name: "Text Editor".into(),
                comment: String::new(), exec: "code".into(), icon: IconRef::Matcha("launcher-command".into()),
                keywords: Vec::new(), categories: Vec::new(), path: PathBuf::new(), terminal: false },
        ]
    };
    let seed_favs: &[&str] = if apps.len() >= 3 {
        &PINNED_DESKTOP_IDS
    } else {
        &["files", "browser", "terminal"]
    };
    let proof_installed = installed_app_ids(&proof_apps);
    store.seed_installed_favorites(seed_favs, &proof_installed);
    for sp in pg::PAGES {
        let rows = pg::rows_for(sp.id, "", sp.filters.first().copied().unwrap_or("All"),
                                &store, &data, today());
        assert!(!rows.is_empty(), "empty proof for {:?}", sp.id);
        let mut scene = if sp.id == PageId::Root {
            let proof_usage = UsageStore::default(); // cold start
            let (root_favs, root_entries) = build_root_entries(
                &proof_apps, &store, &data, &icon_paths, "", today(), &proof_usage, now_unix());
            let fav_shown = matcha_render::scene::root_layout(
                true, true, root_favs.len(), root_entries.len()).fav_shown;
            let sugg_rows: Vec<LauncherRow> = root_entries.iter()
                .skip(fav_shown).map(|e| e.row.clone()).collect();
            let fav_display: Vec<(String, PathBuf)> = root_favs.into_iter()
                .map(|(_, name, icon)| (name, icon)).collect();
            // Live calendar-only proof (initial CPU sample pending).
            let live_cal = WidgetSnapshot {
                cpu: None,
                calendar: Some(CalendarWidget { date_label: "24 Dec".into(), events: Vec::new(), empty_label: "No calendar source".into() }),
                weather: None,
                media: None,
            };
            let cal_scene = launcher_live_with_prompt(
                &sugg_rows, 0, &fav_display, true, false, "", true,
                "Open", Some("Mod+K"), Some(&live_cal), None, None);
            write("proof-page-root-live-cal.png", &cal_scene, 1.0, &mut icons, &mut text);
            // Live CPU + calendar two-card proof (dynamic ring at 72%).
            let live_two = WidgetSnapshot {
                cpu: Some(CpuWidget { percent: 72 }),
                calendar: Some(CalendarWidget { date_label: "24 Dec".into(), events: Vec::new(), empty_label: "No calendar source".into() }),
                weather: None,
                media: None,
            };
            let two_scene = launcher_live_with_prompt(
                &sugg_rows, 0, &fav_display, true, false, "", true,
                "Open", Some("Mod+K"), Some(&live_two), None, None);
            write("proof-page-root-live-cpu-cal.png", &two_scene, 1.0, &mut icons, &mut text);
            // All four live widgets, honest states: real CPU shape,
            // ICS events, cached weather labeled stale, Not Playing.
            let live_all = WidgetSnapshot {
                cpu: Some(CpuWidget { percent: 34 }),
                calendar: Some(CalendarWidget {
                    date_label: "24 Dec".into(),
                    events: vec![("Christmas Eve".into(), "All day".into()),
                                 ("Dentist".into(), "Tmrw 2:00 PM".into())],
                    empty_label: String::new(),
                }),
                weather: Some(WeatherWidget {
                    temp: "41°".into(), city: "Albuquerque".into(),
                    condition: "Clear".into(), high_low: "H:52° L:28°".into(),
                    stale_label: "Stale · 2h old".into(),
                }),
                media: Some(MediaWidget {
                    artist: String::new(), title: String::new(),
                    playing: false, paused: false,
                }),
            };
            let all_scene = launcher_live_with_prompt(
                &sugg_rows, 0, &fav_display, true, false, "", true,
                "Open", Some("Mod+K"), Some(&live_all), None, None);
            write("proof-page-root-live-widgets.png", &all_scene, 1.0, &mut icons, &mut text);
            launcher_live_full(&sugg_rows, 0, &fav_display, true, false, "", true,
                               "Open", Some("Mod+K"), Some(&proof_widgets), None)
        } else if sp.id == PageId::Calendar {
            let t = today();
            let td = today_days();
            let first = matcha_shell_ui::live_data::days_from_civil(t.year, t.month, 1);
            let lead = matcha_shell_ui::live_data::weekday_of(first) as i64;
            let days: Vec<panels::CalDay> = (0..42).map(|i| {
                let d = first - lead + i;
                let (y, m, day) = matcha_shell_ui::live_data::civil_from_days(d);
                panels::CalDay {
                    day,
                    in_month: y == t.year && m == t.month,
                    is_today: d == td,
                    has_event: [0, 1, 3].contains(&(d - td)),
                }
            }).collect();
            panels::calendar_page(&rows, 0, "", 0, false, None, None,
                &format!("{} {}", matcha_shell_ui::live_data::MONTHS[(t.month - 1) as usize], t.year),
                &days, "Local ICS · Private ICS not configured")
        } else {
            panels::launcher_page(sp.id, &rows, 0, "", 0, false, None)
        };
        write(&format!("proof-page-{}.png", sp.id.slug()), &scene, 1.0, &mut icons, &mut text);
        if sp.id == PageId::Quicklinks {
            let actions = pg::page_actions(sp.id, rows.first(), &store);
            let overlay = panels::modk_menu_titled(
                &actions, actions.len() - 1, LAUNCHER_W, LAUNCHER_H, false,
                rows.first().map(|r| r.title.as_str()));
            panels::composite_overlay(&mut scene, overlay);
            write("proof-page-quicklinks-modk.png", &scene, 1.0, &mut icons, &mut text);
        }
    }
    // Dock closeup at 2x.
    let mut apps2 = proof_dock_apps();
    if let Some(d) = apps2.iter_mut().find(|d| d.name == "Photos") {
        d.badge = Some(2); d.running = true; d.windows = 2;
    }
    let dw = dock_width(&apps2);
    let mut d = dock(&apps2, Some(dw / 2.0), true, false, false);
    let mut bg = Surface { logical_size: (dw + 80.0, d.logical_size.1 + 80.0), ..Default::default() };
    bg.quads.push(matcha_render::Quad::new(
        matcha_render::Rect::new(0.0, 0.0, dw + 80.0, d.logical_size.1 + 80.0), 0.0,
        matcha_render::Color::hex(0x3a4034, 1.0), matcha_render::QuadKind::Solid));
    d.offset(40.0, 40.0);
    bg.quads.extend(d.quads); bg.texts.extend(d.texts); bg.icons.extend(d.icons);
    write("proof-dock.png", &bg, 2.0, &mut icons, &mut text);

    // Phase 3 live menubar + tray menu/submenu + app menu + tooltip proofs.
    proof_menubar_live(dir, &mut icons, &mut text);
}

fn proof_menubar_live(dir: &std::path::Path, icons: &mut IconCache, text: &mut TextEngine) {
    use matcha_tray::{MenuNode, Pixmap, Status, ToggleKind, TrayItem};
    use std::sync::Arc;

    let write_2x = |name: &str, scene: &Surface, icons: &mut IconCache, text: &mut TextEngine| {
        for e in cpu::prewarm_surface(scene, 2.0, icons) {
            eprintln!("icon: {e}");
        }
        let img = cpu::render(scene, 2.0, icons, text);
        let path = dir.join(name);
        img.write_png(&path).expect("write menubar proof");
        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        println!("proof {} {}x{} ({:.1} KB)", path.display(), img.w, img.h, bytes as f64 / 1024.0);
    };

    let breeze_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../shell-renderer/assets/breeze-fixtures");
    let breeze_str = breeze_dir.to_string_lossy().into_owned();

    // Synthesize a crisp 36x36 ARGB32 tray pixmap (exercises SNI Pixmap -> IconCache seeding).
    let side = 36u32;
    let mut argb = vec![0u8; (side * side * 4) as usize];
    for y in 0..side {
        for x in 0..side {
            let dx = x as f32 - (side as f32 - 1.0) * 0.5;
            let dy = y as f32 - (side as f32 - 1.0) * 0.5;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= 13.5 {
                let i = ((y * side + x) * 4) as usize;
                let a = ((14.5 - dist).clamp(0.0, 1.0) * 255.0) as u8;
                if dist <= 4.8 {
                    argb[i..i + 4].copy_from_slice(&[a, 242, 239, 233]);
                } else {
                    argb[i..i + 4].copy_from_slice(&[a, 112, 136, 174]);
                }
            }
        }
    }
    let mk_item = |key: &str, title: &str, status: Status, icon_name: &str| TrayItem {
        key: key.into(),
        bus_name: ":1.42".into(),
        path: format!("/StatusNotifierItem/{key}"),
        id: key.into(),
        title: title.into(),
        category: "ApplicationStatus".into(),
        status,
        icon_name: icon_name.into(),
        icon_theme_path: breeze_str.clone(),
        icon_pixmaps: Vec::new(),
        attention_icon_name: String::new(),
        attention_pixmaps: Vec::new(),
        overlay_icon_name: String::new(),
        overlay_pixmaps: Vec::new(),
        tooltip: Default::default(),
        menu_path: Some("/MenuBar".into()),
        item_is_menu: false,
        window_id: 0,
    };

    let mut pix_item = mk_item("discord-pix", "Discord", Status::Active, "");
    pix_item.icon_pixmaps.push(Pixmap {
        width: side,
        height: side,
        argb: Arc::from(argb),
    });
    pix_item.tooltip.title = "Discord".into();
    pix_item.tooltip.text = "2 unread mentions in #matcha".into();

    let mut audio_item = mk_item("audio", "Sound", Status::NeedsAttention, "audio-volume-high-symbolic");
    audio_item.tooltip.title = "Sound".into();
    audio_item.tooltip.text = "Output: Studio Monitors (68%)".into();

    let mut tray_items = vec![
        mk_item("battery", "Battery", Status::Active, "battery-100-symbolic"),
        audio_item.clone(),
        mk_item("network", "Network", Status::Passive, "network-wireless-connected-100-symbolic"),
        pix_item,
    ];
    for i in 0..8 {
        let icon = if i % 2 == 0 { "audio-volume-high-symbolic" } else { "battery-100-symbolic" };
        let status = if i % 3 == 0 { Status::Passive } else { Status::Active };
        tray_items.push(mk_item(&format!("extra-{i}"), &format!("Extra {i}"), status, icon));
    }

    let roots = default_icon_roots();
    let mut tracker = TrayIconTracker::default();
    // Same dedup as live: owned status covers audio/battery applets.
    let status_fixtures = proof_bar_status_fixtures();
    let tray_items: Vec<TrayItem> = matcha_shell_ui::menubar::dedup_tray(&tray_items, &status_fixtures)
        .into_iter().cloned().collect();
    let bar_tray = adapt_bar_tray(&tray_items, &roots, icons, &mut tracker, 2.0);
    let mut width_cache = BarWidthCache::default();
    let content = build_bar_content(
        "Files",
        "Thu Dec 24  10:12 PM",
        bar_tray,
        status_fixtures,
        text,
        &mut width_cache,
        2.0,
    );

    // 1. proof-menubar-live.png: 1920x440 @ 2x desktop-width composite.
    let (w, h) = (1920.0f32, 440.0f32);
    let mut bg = Surface { logical_size: (w, h), ..Default::default() };
    let bar_state = BarState {
        hover: Some(BarHit::Menu(0)),
        open: Some(BarHit::Tray("audio".into())),
    };
    let (bar, hits) = menu_bar_layout(w, BarGlass::Scrim, &content, &bar_state);
    let audio_anchor = hits
        .iter()
        .find(|(_, hit)| *hit == BarHit::Tray("audio".into()))
        .map(|(r, _)| *r)
        .unwrap_or_else(|| Rect::new(w - 280.0, 4.0, 26.0, 24.0));

    let mk_node = |id: i32, label: &str, enabled: bool, sep: bool, toggle: ToggleKind, state: i32, shortcut: &[&str], children: Vec<MenuNode>| MenuNode {
        id,
        label: label.into(),
        enabled,
        visible: true,
        separator: sep,
        icon_name: String::new(),
        icon_data: Vec::new(),
        toggle,
        toggle_state: state,
        shortcuts: shortcut.iter().map(|s| s.to_string()).collect(),
        children_display: !children.is_empty(),
        children,
    };
    let mut profiles = mk_node(
        7,
        "Audio Profiles",
        true,
        false,
        ToggleKind::None,
        -1,
        &[],
        vec![
            mk_node(101, "High Fidelity (96 kHz)", true, false, ToggleKind::Checkmark, 1, &[], vec![]),
            mk_node(102, "Balanced (48 kHz)", true, false, ToggleKind::Checkmark, 0, &[], vec![]),
            mk_node(103, "Low Latency", true, false, ToggleKind::Checkmark, 0, &[], vec![]),
        ],
    );
    profiles.icon_name = "audio-volume-high-symbolic".into();
    let tree = mk_node(
        0,
        "",
        true,
        false,
        ToggleKind::None,
        -1,
        &[],
        vec![
            mk_node(1, "Mute Output", true, false, ToggleKind::Checkmark, 0, &[], vec![]),
            mk_node(2, "", false, true, ToggleKind::None, -1, &[], vec![]),
            mk_node(3, "Studio Monitors", true, false, ToggleKind::Radio, 1, &[], vec![]),
            mk_node(4, "Headphones", true, false, ToggleKind::Radio, 0, &[], vec![]),
            mk_node(5, "HDMI Audio (Disconnected)", false, false, ToggleKind::None, -1, &[], vec![]),
            mk_node(6, "", false, true, ToggleKind::None, -1, &[], vec![]),
            profiles,
            mk_node(8, "Sound Settings\u{2026}", true, false, ToggleKind::None, -1, &["Mod+,"], vec![]),
            mk_node(9, "", false, true, ToggleKind::None, -1, &[], vec![]),
            mk_node(10, "Quit", true, false, ToggleKind::None, -1, &["Ctrl+Q"], vec![]),
        ],
    );
    let mut ms = MenuState::tray(
        "audio".into(),
        1,
        Some(audio_item.label().into()),
        menu_subtitle_for_item(&audio_item),
        breeze_str,
        tree,
        audio_anchor,
        &roots,
        icons,
        &mut tracker,
        2.0,
    );
    ms.root.hover = Some(7);
    let _ = ms.open_submenu(7, false, &roots, icons, &mut tracker, 2.0);
    if let Some((_, child)) = &mut ms.child {
        child.hover = Some(101);
    }
    let (menu_surf, _, _) = ms.compose(w, h, false);

    bg.quads.extend(bar.quads); bg.texts.extend(bar.texts); bg.icons.extend(bar.icons);
    bg.quads.extend(menu_surf.quads); bg.texts.extend(menu_surf.texts); bg.icons.extend(menu_surf.icons);
    write_2x("proof-menubar-live.png", &bg, icons, text);

    // 2. proof-app-menu-live.png: 1920x280 @ 2x desktop-width composite with App menu open.
    let ah = 280.0f32;
    let mut abg = Surface { logical_size: (w, ah), ..Default::default() };
    let app_bar_state = BarState { hover: None, open: Some(BarHit::AppMenu) };
    let (app_bar, app_hits) = menu_bar_layout(w, BarGlass::Scrim, &content, &app_bar_state);
    let app_anchor = app_hits
        .iter()
        .find(|(_, hit)| *hit == BarHit::AppMenu)
        .map(|(r, _)| *r)
        .unwrap_or_else(|| Rect::new(8.0, 4.0, 46.0, 24.0));
    let (mut app_view, app_actions) = build_app_menu("Files", Some(WindowTargetId(1)));
    app_view.hover = Some(-1);
    let app_ms = MenuState::local(MenuSource::App, app_view, app_actions, app_anchor, BarHit::AppMenu);
    let (app_menu_surf, _, _) = app_ms.compose(w, ah, false);
    abg.quads.extend(app_bar.quads); abg.texts.extend(app_bar.texts); abg.icons.extend(app_bar.icons);
    abg.quads.extend(app_menu_surf.quads); abg.texts.extend(app_menu_surf.texts); abg.icons.extend(app_menu_surf.icons);
    write_2x("proof-app-menu-live.png", &abg, icons, text);

    // 3. proof-tooltip-live.png: 760x140 @ 2x closeup showing click-through tooltip pill.
    let (tw, th) = (760.0f32, 140.0f32);
    let mut tbg = Surface { logical_size: (tw, th), ..Default::default() };
    let t_state = BarState { hover: Some(BarHit::Tray("discord-pix".into())), open: None };
    let (t_bar, t_hits) = menu_bar_layout(tw, BarGlass::Scrim, &content, &t_state);
    let t_anchor = t_hits
        .iter()
        .find(|(_, hit)| *hit == BarHit::Tray("discord-pix".into()))
        .map(|(r, _)| *r)
        .unwrap_or_else(|| Rect::new(tw - 200.0, 4.0, 26.0, 24.0));
    let mut pill = tooltip_pill("Discord", Some("2 unread mentions in #matcha"), false);
    let pw = pill.logical_size.0;
    let dx = (t_anchor.x + (t_anchor.w - pw) * 0.5).clamp(MENU_EDGE_PAD, (tw - pw - MENU_EDGE_PAD).max(MENU_EDGE_PAD));
    pill.offset(dx, MENU_TOP_Y);
    tbg.quads.extend(t_bar.quads); tbg.texts.extend(t_bar.texts); tbg.icons.extend(t_bar.icons);
    tbg.quads.extend(pill.quads); tbg.texts.extend(pill.texts); tbg.icons.extend(pill.icons);
    write_2x("proof-tooltip-live.png", &tbg, icons, text);

    // 4. Battery strip: charging 10/50/100 + Full + discharging 10
    // through the real tint pipeline (fill tracks charge, bolt is a
    // transparent knockout, Full has no bolt).
    let batt_status = vec![
        BarStatusItem::new(StatusGlyph::BatteryCharging(10)),
        BarStatusItem::new(StatusGlyph::BatteryCharging(50)),
        BarStatusItem::new(StatusGlyph::BatteryCharging(100)),
        BarStatusItem::new(StatusGlyph::Battery(100)),
        BarStatusItem::new(StatusGlyph::Battery(10)),
        BarStatusItem::new(StatusGlyph::Wifi),
        BarStatusItem::new(StatusGlyph::Volume),
    ];
    let mut batt_cache = BarWidthCache::default();
    let batt_content = build_bar_content(
        "Files", "Thu Dec 24  10:12 PM", Vec::new(), batt_status,
        text, &mut batt_cache, 2.0);
    let (batt_bar, _) = menu_bar_layout(760.0, BarGlass::Scrim, &batt_content,
                                        &BarState::default());
    let mut bbg = Surface { logical_size: (760.0, 64.0), ..Default::default() };
    bbg.quads.extend(batt_bar.quads);
    bbg.texts.extend(batt_bar.texts);
    bbg.icons.extend(batt_bar.icons);
    write_2x("proof-menubar-battery-charging.png", &bbg, icons, text);
}

/// CPU frame-cost bench: scene build + transparent render, icons/text
/// prewarmed once (steady state, like hover magnification). Pointer
/// sweeps the dock so magnification layout runs every frame.
fn bench() {
    let mut text = TextEngine::new();
    let mut icons = IconCache::default();
    let dock_apps = proof_dock_apps();
    let rows = proof_launcher_rows();
    let favs = proof_favorites();
    let run = |name: &str, iters: u32, text: &mut TextEngine,
               icons: &mut IconCache, mut make: Box<dyn FnMut(u32) -> Surface>| {
        let first = make(0);
        for e in cpu::prewarm_surface(&first, 1.0, icons) { eprintln!("icon: {e}"); }
        let _ = cpu::render_transparent(&first, 1.0, icons, text);
        let t0 = Instant::now();
        let mut bytes = 0usize;
        for i in 0..iters {
            let scene = make(i);
            let img = cpu::render_transparent(&scene, 1.0, icons, text);
            bytes += img.rgba.len();
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0 / iters as f64;
        println!("bench {name}: {ms:.3} ms/frame ({iters} iters, {}x{})",
                 first.logical_size.0 as u32, first.logical_size.1 as u32);
        std::hint::black_box(bytes);
    };
    let dw = dock_width(&dock_apps);
    run("dock", 300, &mut text, &mut icons, Box::new(move |i| {
        let px = (i % 100) as f32 / 100.0 * dw;
        dock(&dock_apps, Some(px), true, false, false)
    }));
    run("launcher", 100, &mut text, &mut icons, Box::new(move |_| {
        launcher_live(&rows, 0, &favs, true, false, "", "Open", Some("Mod+K"))
    }));
    run("bar", 300, &mut text, &mut icons, Box::new(|_| {
        menu_bar_live(2560.0, false, false, "Files", "Thu Dec 24  1:46 AM")
    }));
}

/// Render transparent full-size foreground layers for the polish-round
/// proofs so the compositor script can place them over a busy wallpaper
/// with an accurate sigma=16 / saturate=1.2 blur estimate.
fn polish_proofs(dir: &std::path::Path) {
    use matcha_shell_ui::live_data::BatteryState;
    use matcha_shell_ui::menubar::dedup_tray_for_bar;
    use matcha_tray::model::Tooltip;
    use matcha_tray::{Pixmap, Status};
    use std::sync::Arc;
    std::fs::create_dir_all(dir).expect("create polish proof dir");
    let mut text = TextEngine::new();
    let mut icons = IconCache::default();
    let mut tracker = TrayIconTracker::default();
    let roots = default_icon_roots();
    let write = |name: &str, scene: &Surface, scale: f32, icons: &mut IconCache, text: &mut TextEngine| {
        for e in cpu::prewarm_surface(scene, scale, icons) {
            eprintln!("polish icon warn: {e}");
        }
        let img = cpu::render_transparent(scene, scale, icons, text);
        let path = dir.join(name);
        img.write_png(&path).expect("write polish proof");
        println!("polish {} {}x{}", path.display(), img.w, img.h);
    };
    let mk_argb = |w: u32, h: u32, draw: &dyn Fn(u32, u32) -> (u8, u8, u8, u8)| -> Pixmap {
        let mut argb = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let (r, g, b, a) = draw(x, y);
                argb.extend_from_slice(&[a, r, g, b]);
            }
        }
        Pixmap { width: w, height: h, argb: Arc::from(argb) }
    };
    let mk_item = |bus: &str, id: &str, title: &str, icon_name: &str, px: Pixmap, status: Status| TrayItem {
        key: format!("{bus}/StatusNotifierItem"),
        bus_name: bus.into(), path: "/StatusNotifierItem".into(),
        id: id.into(), title: title.into(), category: "ApplicationStatus".into(),
        status, icon_name: icon_name.into(), icon_theme_path: String::new(),
        icon_pixmaps: vec![px], attention_icon_name: String::new(),
        attention_pixmaps: Vec::new(), overlay_icon_name: String::new(),
        overlay_pixmaps: Vec::new(),
        tooltip: Tooltip { icon_name: String::new(), title: title.into(), text: String::new() },
        menu_path: None, item_is_menu: false, window_id: 0,
    };
    // 1. Blue microphone (deduped by CC)
    let mic_px = mk_argb(24, 24, &|x, y| {
        let (dx, dy) = (x as f32 - 12.0, y as f32 - 10.0);
        if (dx.abs() < 3.5 && dy.abs() < 5.5) || (dx.abs() < 6.0 && dy > 2.0 && dy < 7.0 && (dx * dx + (dy - 2.0) * (dy - 2.0)).sqrt() > 4.2) || (dx.abs() < 1.3 && y >= 15 && y <= 20) {
            (86, 156, 255, 255)
        } else { (0, 0, 0, 0) }
    });
    // 2. White sliders/equalizer (EasyEffects/mixer — deduped)
    let sliders_px = mk_argb(24, 24, &|x, y| {
        let bar = (x == 6 || x == 7 || x == 12 || x == 13 || x == 18 || x == 19) && y >= 4 && y <= 20;
        let k1 = x >= 4 && x <= 9 && y >= 7 && y <= 10;
        let k2 = x >= 10 && x <= 15 && y >= 13 && y <= 16;
        let k3 = x >= 16 && x <= 21 && y >= 9 && y <= 12;
        if bar || k1 || k2 || k3 { (245, 245, 245, 255) } else { (0, 0, 0, 0) }
    });
    // 3. Teal shield VPN (Surfshark — keep)
    let vpn_px = mk_argb(24, 24, &|x, y| {
        let (fx, fy) = (x as f32 - 12.0, y as f32 - 12.0);
        let in_shape = fy > -9.0 && fy < 9.5 && fx.abs() < (8.0 - (fy + 2.0).max(0.0) * 0.65);
        let stripe = (fx + fy * 0.6).abs() < 1.8 && fy > -4.0 && fy < 4.5;
        if in_shape && !stripe { (32, 190, 200, 255) } else if in_shape { (12, 72, 82, 255) } else { (0, 0, 0, 0) }
    });
    // 4. Pixel-art green/yellow robot (non-square 28x22 to prove aspect-preserving fit!)
    let robot_px = mk_argb(28, 22, &|x, y| {
        if x >= 3 && x <= 24 && y >= 3 && y <= 19 {
            if y <= 5 || y >= 17 || x <= 5 || x >= 22 { (232, 212, 92, 255) }
            else if y >= 8 && y <= 11 && ((x >= 8 && x <= 12) || (x >= 15 && x <= 19)) { (28, 30, 34, 255) }
            else if y == 14 && x >= 10 && x <= 17 { (22, 42, 36, 255) }
            else { (74, 196, 168, 255) }
        } else { (0, 0, 0, 0) }
    });
    // 5. Pink/white "Vc" (keep)
    let vc_px = mk_argb(24, 24, &|x, y| {
        let v = y >= 5 && y <= 13 && ((x as i32 - (5 + (y - 5) as i32 / 2)).abs() <= 1 || (x as i32 - (12 - (y - 5) as i32 / 2)).abs() <= 1);
        let c = {
            let (dx, dy) = (x as f32 - 16.5, y as f32 - 15.0);
            let d = (dx * dx + dy * dy).sqrt();
            d >= 2.2 && d <= 4.3 && dx < 2.2
        };
        if v { (248, 246, 244, 255) } else if c { (238, 78, 128, 255) } else { (0, 0, 0, 0) }
    });
    // 6. Antigravity ring mark (keep)
    let ag_px = mk_argb(24, 24, &|x, y| {
        let (dx, dy) = (x as f32 - 12.0, y as f32 - 12.0);
        let d = (dx * dx + dy * dy).sqrt();
        if (d >= 6.8 && d <= 8.8) || (dx.abs() < 1.1 && dy > -4.8 && dy < 2.2) || (dx.abs() < 1.3 && dy >= 3.2 && dy <= 5.2) {
            (238, 238, 242, 255)
        } else { (0, 0, 0, 0) }
    });
    // 7. Steam-like crisp monochrome logo (keep)
    let steam_px = mk_argb(24, 24, &|x, y| {
        let (dx, dy) = (x as f32 - 12.0, y as f32 - 12.0);
        let d = (dx * dx + dy * dy).sqrt();
        let hole = ((x as f32 - 14.5).powi(2) + (y as f32 - 9.5).powi(2)).sqrt() < 2.1;
        let arm = ((x as f32 - 9.0).powi(2) + (y as f32 - 15.0).powi(2)).sqrt() < 2.4;
        if d <= 8.5 && !hole && !arm { (232, 234, 238, 255) } else { (0, 0, 0, 0) }
    });

    let mut cc = ControlCenter::default();
    cc.wifi = true;
    cc.wifi_known = true;
    cc.network_state = NetworkState::WifiConnected;
    cc.bluetooth = true;
    cc.bluetooth_known = true;
    cc.focus = false;
    cc.dark = true;
    cc.dark_known = true;
    cc.brightness = 0.68;
    cc.brightness_known = true;
    cc.volume = 0.54;
    cc.volume_known = true;
    cc.muted = false;
    cc.muted_known = true;
    cc.keyboard_backlight = Some(0.5);
    cc.keyboard_state = KeyboardState::Known;
    cc.localsend_available = true;
    cc.localsend_known = true;
    cc.controls_live = Some(true);
    let batt = Some(BatteryStatus { percent: 82, state: BatteryState::Discharging });
    let status = status_cluster(&cc, batt);

    let full_mix = vec![
        mk_item(":1.2", "mic-indicator", "Microphone", "audio-input-microphone", mic_px, Status::Active),
        mk_item(":1.3", "easyeffects", "Easy Effects", "sliders", sliders_px, Status::Active),
        mk_item(":1.4", "surfshark", "Surfshark", "surfshark", vpn_px, Status::Active),
        mk_item(":1.5", "bot-helper", "CoolBot", "coolbot", robot_px, Status::Active),
        mk_item(":1.6", "vc-app", "Vc", "vc", vc_px, Status::Active),
        mk_item(":1.7", "antigravity", "Antigravity", "antigravity", ag_px, Status::Active),
        mk_item(":1.8", "steam", "Steam", "steam", steam_px, Status::Active),
    ];
    let kept_items: Vec<TrayItem> = dedup_tray_for_bar(&full_mix, &status, &cc).into_iter().cloned().collect();
    let kept_bar = adapt_bar_tray(&kept_items, &roots, &mut icons, &mut tracker, 2.0);
    let mut bar_widths = BarWidthCache::default();
    let bar_content = build_bar_content("Matcha", "Thu Dec 24  6:51 PM", kept_bar, status.clone(), &mut text, &mut bar_widths, 2.0);
    let hover_state = BarState {
        hover: Some(BarHit::Tray(":1.7/StatusNotifierItem".into())),
        open: None,
    };
    let (bar_surf, _) = menu_bar_layout(760.0, BarGlass::Scrim, &bar_content, &hover_state);
    write("raw-menubar-closeup.png", &bar_surf, 2.0, &mut icons, &mut text);

    let mut overflow_items = kept_items.clone();
    for (i, name) in ["Discord", "Obsidian", "Slack", "Tailscale"].iter().enumerate() {
        let hue_px = mk_argb(24, 24, &|x, y| {
            let (dx, dy) = (x as f32 - 12.0, y as f32 - 12.0);
            if dx * dx + dy * dy <= 64.0 { (120 + (i as u8 * 30), 170, 210, 255) } else { (0, 0, 0, 0) }
        });
        overflow_items.push(mk_item(&format!(":1.2{i}"), name, name, "", hue_px, Status::Active));
    }
    let ov_bar = adapt_bar_tray(&overflow_items, &roots, &mut icons, &mut tracker, 2.0);
    let ov_content = build_bar_content("Matcha", "Thu Dec 24  6:51 PM", ov_bar, status, &mut text, &mut bar_widths, 2.0);
    let (ov_surf, _) = menu_bar_layout(760.0, BarGlass::Scrim, &ov_content, &BarState::default());
    write("raw-menubar-overflow.png", &ov_surf, 2.0, &mut icons, &mut text);

    let mv = panels::CcMediaView {
        title: "Midnight Tea",
        artist: "Nujabes",
        playing: true,
        paused: false,
    };
    write("raw-cc.png", &panels::control_center_with_state(&cc, false, Some(mv), false, None), 1.0, &mut icons, &mut text);
    write("raw-cc-edit.png", &panels::control_center_with_state(&cc, false, None, true, None), 1.0, &mut icons, &mut text);
    let mut cc_un = ControlCenter::default();
    cc_un.keyboard_state = KeyboardState::Absent;
    cc_un.localsend_known = true;
    cc_un.localsend_available = false;
    cc_un.controls_live = Some(false);
    write("raw-cc-unavailable.png", &panels::control_center_with_state(&cc_un, false, None, false, None), 1.0, &mut icons, &mut text);

    let widgets = WidgetSnapshot::proof_fixtures();
    let l_scene = launcher_live_full(
        &proof_launcher_rows(), 0, &proof_favorites(), true, false, "", true,
        "Open", Some("Mod+K"), Some(&widgets), None,
    );
    write("raw-launcher.png", &l_scene, 1.0, &mut icons, &mut text);

    let search_rows = vec![
        LauncherRow::new("Files", "Home folder", launcher_icon("files")).kind("Application"),
        LauncherRow::new("Firefox", "Web browser", launcher_icon("browser")).alias("ff").kind("Application"),
        LauncherRow::new("Find in Clipboard", "Clipboard History", launcher_icon("clipboard")).alias("clip").kind("Command"),
        LauncherRow::new("Filter Notifications", "Recent alerts", launcher_icon("command")).kind("Command"),
        LauncherRow::new("42 * 1.15", "= 48.3", launcher_icon("calc")).kind("Calculator"),
    ];
    let s_scene = launcher_live_full(
        &search_rows, 0, &[], false, false, "fi", false,
        "Open", Some("Actions Mod+K"), None, None,
    );
    write("raw-launcher-search.png", &s_scene, 1.0, &mut icons, &mut text);

    let preview_store = PageStore::default();
    let preview_data = PageData {
        clipboard: vec![
            pg::ClipEntry::text("1".into(), "matcha-shell msg launcher toggle\n# Opens Raycast-inspired shell with Umbriel 52px glass blur and frame-paced spring motion.".into(), true),
            pg::ClipEntry::text("2".into(), "https://github.com/matcha-shell/matcha-design-overhaul".into(), false),
            pg::ClipEntry::text("3".into(), "cargo test --manifest-path shell-ui/Cargo.toml".into(), false),
        ],
        ..Default::default()
    };
    let preview_rows = pg::rows_for(PageId::Clipboard, "", "All Types", &preview_store, &preview_data, Today { year: 2026, month: 12, day: 25 });
    let p_scene = panels::launcher_page_with_prompt(
        PageId::Clipboard, &preview_rows, 0, "", 0, false, None, None,
    );
    write("raw-launcher-preview.png", &p_scene, 1.0, &mut icons, &mut text);

    let ctx = ActionContext { item_title: Some("Files".into()), is_app: true, ..Default::default() };
    let mut hint = HintState::default();
    let menu = ActionsMenu::open(ModkPage::Launcher, &ctx, &mut hint);
    let mut mk_scene = launcher_live_full(
        &proof_launcher_rows(), 0, &proof_favorites(), true, false, "", true,
        "Open", Some("Mod+K"), Some(&widgets), None,
    );
    let (mk_w, mk_h) = mk_scene.logical_size;
    let overlay = panels::modk_menu_titled(&menu.actions, 0, mk_w, mk_h, false, Some("Files"));
    if let Some(r) = overlay.input_regions.first().copied() {
        let mut ov_only = Surface {
            logical_size: (mk_w, mk_h),
            quads: overlay.quads.clone(),
            texts: overlay.texts.clone(),
            icons: overlay.icons.clone(),
            blur_regions: overlay.blur_regions.clone(),
            input_regions: overlay.input_regions.clone(),
            exclusive_zone: -1,
            overlays: Vec::new(),
        };
        let _ = (r, &mut ov_only);
        write("raw-modk-overlay.png", &ov_only, 1.0, &mut icons, &mut text);
    }
    panels::composite_overlay(&mut mk_scene, overlay);
    write("raw-modk.png", &mk_scene, 1.0, &mut icons, &mut text);

    // Big-polish proofs: provider tiles, emoji grid, OSD, session.
    let web_rows = pg::rows_for(PageId::InternetSearch, "matcha", "All",
                                &preview_store, &PageData::default(),
                                Today { year: 2026, month: 12, day: 25 });
    write("raw-internet-search.png",
          &panels::launcher_page(PageId::InternetSearch, &web_rows, 0, "matcha", 0, false, None),
          1.0, &mut icons, &mut text);
    let emoji_rows = pg::rows_for(PageId::Emoji, "", "All",
                                  &preview_store, &PageData::default(),
                                  Today { year: 2026, month: 12, day: 25 });
    write("raw-emoji.png",
          &panels::launcher_page(PageId::Emoji, &emoji_rows, 3, "", 0, false, None),
          1.0, &mut icons, &mut text);
    write("raw-osd-volume.png",
          &panels::osd(surfaces_core::osd::OsdState::new(
              surfaces_core::osd::OsdKind::Volume, 0.68, 1), false),
          2.0, &mut icons, &mut text);
    write("raw-osd-brightness.png",
          &panels::osd(surfaces_core::osd::OsdState::new(
              surfaces_core::osd::OsdKind::Brightness, 0.42, 1), false),
          2.0, &mut icons, &mut text);
    let mut session_menu = surfaces_core::session::SessionMenu::default();
    session_menu.select(4);
    let _ = session_menu.activate(); // armed Shut Down confirm state
    write("raw-session.png",
          &panels::session(&session_menu, "Brayan", None, false),
          1.0, &mut icons, &mut text);
    write("raw-launcher@2x.png", &l_scene, 2.0, &mut icons, &mut text);

    let solid_scene = launcher_live_full(
        &proof_launcher_rows(), 0, &proof_favorites(), true, true, "", true,
        "Open", Some("Mod+K"), Some(&widgets), None,
    );
    write("raw-glass-solid.png", &solid_scene, 1.0, &mut icons, &mut text);
}

#[cfg(test)]
mod dock_filter_tests {
    use super::*;
    fn app(id: &str, name: &str, exec: &str) -> DesktopApp {
        DesktopApp {
            id: id.into(), name: name.into(), generic_name: String::new(),
            comment: String::new(), exec: exec.into(),
            icon: IconRef::Generic, keywords: Vec::new(),
            categories: Vec::new(), path: PathBuf::new(), terminal: false,
        }
    }
    #[test]
    fn tray_and_background_helpers_excluded_from_dock() {
        // Brayan screenshot clutter: recorder, audio, mic, vpn helpers.
        for (id, name, exec) in [
            ("gpu-screen-recorder", "GPU Screen Recorder", "gpu-screen-recorder"),
            ("easyeffects", "Easy Effects", "easyeffects"),
            ("voxtype", "Voxtype", "voxtype"),
            ("surfshark", "Surfshark", "surfshark"),
            ("nm-applet", "Network", "nm-applet"),
            ("x", "Thing Tray", "thing"),
            ("y", "Thing", "thing --tray"),
        ] {
            assert!(is_dock_background(&app(id, name, exec), None), "{name}");
        }
        let bg = RunningInfo { count: 1, background_only: true };
        assert!(is_dock_background(&app("z", "Zed", "zed"), Some(&bg)),
                "all instances background-flagged");
    }
    #[test]
    fn compositor_windows_drive_dock() {
        let apps = vec![
            app("com.mitchellh.ghostty", "Ghostty", "ghostty"),
            app("steam", "Steam", "steam"),
            app("ardia", "Ardia", "ardia"),
            app("kate", "Kate", "kate"),
        ];
        let windows = vec![
            WindowInfo { app_id: "com.mitchellh.ghostty".into(), title: "a".into(),
                         minimized: false, activated: true, fullscreen: false },
            WindowInfo { app_id: "com.mitchellh.ghostty".into(), title: "b".into(),
                         minimized: false, activated: false, fullscreen: false },
            WindowInfo { app_id: "kate".into(), title: "notes".into(),
                         minimized: true, activated: false, fullscreen: false },
        ];
        let dock = build_dock(&apps, &HashMap::new(), Some(&windows));
        let ghostty = dock.iter().find(|d| d.name == "Ghostty").unwrap();
        assert!(ghostty.running && ghostty.windows == 2 && !ghostty.minimized);
        let steam = dock.iter().find(|d| d.name == "Steam").unwrap();
        assert!(!steam.running && steam.windows == 0,
                "pinned but no window: no dot, no /proc guessing");
        let kate = dock.iter().find(|d| d.name == "Kate").unwrap();
        assert!(kate.running && kate.minimized && kate.separator_before,
                "minimized after separator");
        assert_eq!(dock.last().unwrap().name, "Trash");
        // Empty compositor list: pinned only + trash.
        let dock = build_dock(&apps, &HashMap::new(), Some(&[]));
        assert!(dock.iter().all(|d| !d.running));
    }
    #[test]
    fn real_window_apps_stay_in_dock() {
        let fg = RunningInfo { count: 1, background_only: false };
        for (id, name, exec) in [
            ("steam", "Steam", "steam"),
            ("bloons", "Bloons TD 6", "bloons"),
            ("ardia", "Ardia", "ardia"),
            ("org.gnome.Settings", "Settings", "gnome-control-center"),
        ] {
            assert!(!is_dock_background(&app(id, name, exec), Some(&fg)), "{name}");
        }
    }
}

/// Sync `settings_win.highlight` and keyboard `selected` index to the
/// matching search hit so Enter always activates the highlighted control.
fn settings_apply_search(win: &mut SettingsWindow, query: &str, selected: &mut usize) {
    if query.is_empty() {
        win.highlight = None;
        *selected = 0;
        return;
    }
    if let Some(landing) = win.search_and_land(query) {
        let controls = matcha_settings_ui::registry::controls_on(landing.opened_page);
        if let Some(idx) = controls.iter().position(|c| c.id == landing.focus_id) {
            *selected = idx;
        }
    }
}

/// Honest empty state for the Calendar page, distinguishing search/filter
/// empties, connected empty calendars, awaiting/error private sync, invalid
/// local files, and truly unconfigured state.
#[derive(Clone, Debug, PartialEq)]
struct PrivateIcsUiOutcome {
    purge_state: Option<PrivateIcsState>,
    status: String,
    refresh: Option<bool>,
}

fn private_ics_clear_outcome(res: Result<(), PrivateIcsError>) -> PrivateIcsUiOutcome {
    match res {
        Ok(()) => PrivateIcsUiOutcome {
            purge_state: Some(PrivateIcsState::NotConfigured),
            status: "Private ICS URL removed".into(),
            refresh: Some(false),
        },
        Err(err) => PrivateIcsUiOutcome {
            // Partial or full storage failure still purges private events from the UI.
            purge_state: Some(PrivateIcsState::Error {
                error: err,
                cached_fetched_unix: None,
            }),
            status: err.redacted_label().into(),
            refresh: None,
        },
    }
}

fn private_ics_save_outcome<T>(res: Result<T, PrivateIcsError>) -> PrivateIcsUiOutcome {
    match res {
        Ok(_) => PrivateIcsUiOutcome {
            purge_state: Some(PrivateIcsState::ConfiguredNotSynced),
            status: "Private ICS URL saved (0600) \u{b7} Refreshing\u{2026}".into(),
            refresh: Some(true),
        },
        Err(err) => {
            // Storage failure may have partially altered URL/cache; purge UI regardless.
            let purge_state = matches!(
                err,
                PrivateIcsError::StorageFailed | PrivateIcsError::InsecurePermissions
            )
            .then_some(PrivateIcsState::Error {
                error: err,
                cached_fetched_unix: None,
            });
            PrivateIcsUiOutcome {
                purge_state,
                status: err.redacted_label().into(),
                refresh: None,
            }
        }
    }
}

fn calendar_empty_state_for(
    has_source: bool,
    invalid_files: usize,
    private_state: &PrivateIcsState,
    filter: &str,
    query: &str,
) -> (String, String) {
    let sp = pg::spec(PageId::Calendar);
    if !query.trim().is_empty() {
        return if filter == "Sources" {
            ("No matching sources".into(), "Try a different search query".into())
        } else {
            ("No matching events".into(), "Try a different search query".into())
        };
    }
    if filter == "Sources" {
        return ("No matching sources".into(), "Check calendar source settings".into());
    }
    if has_source {
        return match filter {
            "Today" => (
                "Nothing scheduled today".into(),
                "Switch to Agenda or Week to see more events".into(),
            ),
            "Week" => (
                "No events this week".into(),
                "Switch to Agenda to see later events".into(),
            ),
            _ => (
                "No upcoming events".into(),
                "Your connected calendars have no upcoming events".into(),
            ),
        };
    }
    match private_state {
        PrivateIcsState::Error { error, cached_fetched_unix: None } => (
            "Private ICS unavailable".into(),
            error.redacted_label().into(),
        ),
        PrivateIcsState::ConfiguredNotSynced => (
            "Private ICS awaiting refresh".into(),
            "Run Refresh or wait for the next sync".into(),
        ),
        _ if invalid_files > 0 => (
            "Calendar import failed".into(),
            "Check your local .ics files".into(),
        ),
        _ => (sp.empty_title.into(), sp.empty_subtitle.into()),
    }
}

/// Honest root calendar widget labels: warns when displaying stale events
/// and distinguishes awaiting/error private sync from unconfigured state.
fn calendar_widget_labels(
    cached_date: &str,
    has_upcoming: bool,
    has_source: bool,
    private_has_source: bool,
    private_stale: bool,
    invalid_files: usize,
    private_state: &PrivateIcsState,
) -> (String, String) {
    let date_label = if has_upcoming && private_has_source && private_stale {
        format!("{cached_date} \u{b7} stale")
    } else {
        cached_date.to_string()
    };
    let empty_label = if has_upcoming {
        String::new()
    } else if has_source {
        if private_has_source && private_stale {
            "No events coming up \u{b7} stale".to_string()
        } else {
            "No events coming up".to_string()
        }
    } else {
        match private_state {
            PrivateIcsState::ConfiguredNotSynced => {
                "Private ICS \u{b7} awaiting refresh".to_string()
            }
            PrivateIcsState::Error { error, cached_fetched_unix: None } => {
                format!("Private ICS \u{b7} {}", error.redacted_label())
            }
            _ if invalid_files > 0 => "Calendar import failed".to_string(),
            _ => "No calendar source".to_string(),
        }
    };
    (date_label, empty_label)
}


/// Notif/shot/clip proofs: real favicons, banner stack, screenshot UI,
/// clipboard images, tray real pixmaps. Full-size composites on a
/// wallpaper-like backdrop so 0.68 glass reads honestly.
fn notif_shot_clip_proofs(dir: &std::path::Path) {
    use matcha_shell_ui::notifications::RichNotification;
    std::fs::create_dir_all(dir).expect("proof dir");
    let mut text = TextEngine::new();
    let mut icons = IconCache::default();
    println!("proof fonts {}", text.font_report().summary());
    // Fetch real favicons into cache (provider domains) synchronously.
    let cache = matcha_shell_ui::favicon::cache_dir();
    for p in pg::SEARCH_PROVIDERS {
        if matcha_shell_ui::favicon::cached_path(p.host).is_none() {
            let got = matcha_shell_ui::favicon::fetch_to_cache(&cache, p.host, p.favicon_url);
            println!("favicon {} {} -> {:?}", p.name, p.favicon_url, got);
        } else {
            println!("favicon {} cached", p.name);
        }
    }
    let write = |name: &str, scene: &Surface, scale: f32,
                 icons: &mut IconCache, text: &mut TextEngine| {
        for e in cpu::prewarm_surface(scene, scale, icons) {
            eprintln!("icon warn: {e}");
        }
        let img = cpu::render_transparent(scene, scale, icons, text);
        let path = dir.join(name);
        img.write_png(&path).expect("write proof");
        println!("proof {} {}x{}", path.display(), img.w, img.h);
    };
    let backdrop = |w: f32, h: f32| -> Surface {
        let mut s = Surface { logical_size: (w, h), ..Default::default() };
        // Smooth dusk gradient (wallpaper stand-in, not artwork).
        let stops = [(29u8,43u8,36u8),(46,70,56),(71,107,82),(135,173,118),(217,230,200)];
        let bands = 96;
        for i in 0..bands {
            let t = i as f32 / (bands - 1) as f32 * (stops.len() - 1) as f32;
            let a = stops[(t.floor() as usize).min(stops.len() - 2)];
            let b = stops[(t.floor() as usize + 1).min(stops.len() - 1)];
            let f = t - t.floor();
            let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * f) / 255.0;
            s.quads.push(matcha_render::Quad::new(
                matcha_render::Rect::new(0.0, h * i as f32 / bands as f32, w, h / bands as f32 + 1.0),
                0.0,
                matcha_render::Color(mix(a.0,b.0), mix(a.1,b.1), mix(a.2,b.2), 1.0),
                matcha_render::QuadKind::Solid));
        }
        s
    };
    let composite = |base: &mut Surface, mut scene: Surface, x: f32, y: f32| {
        scene.offset(x, y);
        base.quads.extend(scene.quads);
        base.texts.extend(scene.texts);
        base.icons.extend(scene.icons);
        base.overlays.extend(scene.overlays);
    };
    let store = PageStore::default();
    let today = Today { year: 2026, month: 12, day: 25 };

    // 1. Internet Search with real favicons, 1760x1120 (880x560 @2x).
    let web_rows = pg::rows_for(PageId::InternetSearch, "matcha", "All",
                                &store, &PageData::default(), today);
    let mut s = backdrop(880.0, 560.0);
    composite(&mut s, panels::launcher_page(
        PageId::InternetSearch, &web_rows, 0, "matcha", 0, false, None), 0.0, 0.0);
    write("01-internet-search-real-favicons.png", &s, 2.0, &mut icons, &mut text);

    // 2. Banner stack over desktop, 1920x1080.
    let banners = vec![
        RichNotification { id: 3, app: "Chat".into(), title: "Ada".into(),
            body: "the render looks clean, ship the proof".into(),
            app_icon: owned_icon("launcher-music.svg").to_string_lossy().into_owned(), urgency: "normal".into(),
            arrived_at: 0, expires_after: Some(8),
            actions: vec![("default".into(), "Open".into()),
                          ("reply".into(), "Reply".into())],
            category: "im.received".into() },
        RichNotification { id: 2, app: "Mail".into(), title: "Grades posted".into(),
            body: "GEOG final grades are available".into(),
            app_icon: owned_icon("launcher-calendar.svg").to_string_lossy().into_owned(), urgency: "normal".into(),
            arrived_at: 0, expires_after: Some(8),
            actions: vec![], category: "email.arrived".into() },
        RichNotification { id: 1, app: "System".into(), title: "Battery critical".into(),
            body: "Plug in matcha soon".into(),
            app_icon: owned_icon("cc-sound.svg").to_string_lossy().into_owned(), urgency: "critical".into(),
            arrived_at: 0, expires_after: None,
            actions: vec![("default".into(), "Open".into())],
            category: "device".into() },
    ];
    let mut s = backdrop(1920.0, 1080.0);
    let bar = menu_bar_live(1920.0, false, false, "Files", "Thu Dec 24  8:30 PM");
    composite(&mut s, bar, 0.0, 0.0);
    composite(&mut s, panels::notification_banners(&banners, false),
              1920.0 - 12.0 - panels::BANNER_W, 40.0);
    write("02-notification-banners.png", &s, 1.0, &mut icons, &mut text);

    // 3. Notifications history panel @2x.
    let mut s = backdrop(380.0, 560.0);
    composite(&mut s, panels::notifications_rich(
        &banners, false, 0, false, None, None), 0.0, 0.0);
    write("03-notifications-panel.png", &s, 2.0, &mut icons, &mut text);

    // 4. Screenshot UI: region selected + toolbar, 1920x1080.
    let opts = surfaces_core::screenshot::CaptureOptions::default();
    let region = surfaces_core::screenshot::Region::from_drag(
        420.0, 220.0, 1420.0, 780.0);
    let mut s = backdrop(1920.0, 1080.0);
    composite(&mut s, panels::screenshot_ui(
        &opts, region, 1920.0, 1080.0, false, None), 0.0, 0.0);
    write("04-screenshot-region-toolbar.png", &s, 1.0, &mut icons, &mut text);
    // Save this render as the clipboard-image fixture (a real PNG).
    let fixture = dir.join("clipboard-fixture.png");
    {
        let img = cpu::render_transparent(&s, 0.5, &mut icons, &mut text);
        img.write_png(&fixture).expect("fixture png");
    }

    // 5. Clipboard history with image preview @2x.
    let fixture_bytes = std::fs::read(&fixture).unwrap_or_default();
    let (fw, fh) = matcha_shell_ui::capture::png_dimensions(&fixture_bytes)
        .unwrap_or((960, 540));
    let data = PageData {
        clipboard: vec![
            ClipEntry { id: "9".into(), text: String::new(), pinned: true,
                image_path: Some(fixture.to_string_lossy().into_owned()),
                image_mime: Some("image/png".into()),
                image_w: fw, image_h: fh,
                image_bytes: fixture_bytes.len() as u64 },
            ClipEntry::text("8".into(),
                "https://github.com/battlemountain2/matcha-shell".into(), false),
            ClipEntry::text("7".into(), "cargo test --manifest-path shell-ui/Cargo.toml".into(), false),
        ],
        ..Default::default()
    };
    let rows = pg::rows_for(PageId::Clipboard, "", "All Types", &store, &data, today);
    let mut s = backdrop(880.0, 560.0);
    composite(&mut s, panels::launcher_page_with_prompt(
        PageId::Clipboard, &rows, 0, "", 0, false, None,
        Some("Image copied · paste with Ctrl+V")), 0.0, 0.0);
    write("05-clipboard-images.png", &s, 2.0, &mut icons, &mut text);

    // 6. Tray: real pixmaps untouched + overlay badge + owned cluster.
    {
        use matcha_tray::model::Tooltip;
        use matcha_tray::{Pixmap, Status};
        use std::sync::Arc;
        let mk_px = |rgb: (u8, u8, u8)| Pixmap {
            width: 24, height: 24,
            argb: Arc::from([255u8, rgb.0, rgb.1, rgb.2].repeat(24 * 24)),
        };
        let mk_item = |id: &str, title: &str, px: Pixmap, overlay: Option<Pixmap>| TrayItem {
            key: format!("{id}/StatusNotifierItem"),
            bus_name: ":1.9".into(), path: "/StatusNotifierItem".into(),
            id: id.into(), title: title.into(),
            category: "ApplicationStatus".into(), status: Status::Active,
            icon_name: String::new(), icon_theme_path: String::new(),
            icon_pixmaps: vec![px], attention_icon_name: String::new(),
            attention_pixmaps: Vec::new(), overlay_icon_name: String::new(),
            overlay_pixmaps: overlay.into_iter().collect(),
            tooltip: Tooltip { icon_name: String::new(), title: title.into(),
                               text: String::new() },
            menu_path: None, item_is_menu: false, window_id: 0,
        };
        let items = vec![
            mk_item("chat", "Chat", mk_px((88, 101, 242)),
                    Some(mk_px((240, 71, 71)))),
            mk_item("vpn", "VPN", mk_px((20, 184, 166)), None),
            mk_item("music", "Music", mk_px((30, 215, 96)), None),
        ];
        let mut tracker = TrayIconTracker::default();
        let roots = default_icon_roots();
        let bar_tray = adapt_bar_tray(&items, &roots, &mut icons, &mut tracker, 2.0);
        let mut cc = ControlCenter::default();
        cc.wifi = true; cc.wifi_known = true;
        cc.network_state = NetworkState::WifiConnected;
        cc.volume = 0.54; cc.volume_known = true;
        let batt = Some(BatteryStatus {
            percent: 82,
            state: matcha_shell_ui::live_data::BatteryState::Discharging,
        });
        let status = status_cluster(&cc, batt);
        let mut widths = BarWidthCache::default();
        let content = build_bar_content(
            "Files", "Thu Dec 24  8:30 PM", bar_tray, status,
            &mut text, &mut widths, 2.0);
        let (bar_surf, _) = menu_bar_layout(
            960.0, BarGlass::Scrim, &content, &BarState::default());
        let mut s = backdrop(960.0, 120.0);
        composite(&mut s, bar_surf, 0.0, 0.0);
        write("06-tray-real-pixmaps-overlay.png", &s, 2.0, &mut icons, &mut text);
    }
}

#[cfg(test)]
mod interaction_regression_tests {
    use super::*;

    fn mk_app(id: &str, name: &str) -> DesktopApp {
        DesktopApp {
            id: id.into(), name: name.into(), generic_name: String::new(),
            comment: String::new(), exec: id.into(),
            icon: IconRef::Generic, keywords: Vec::new(),
            categories: Vec::new(), path: PathBuf::new(), terminal: false,
        }
    }

    fn tday() -> Today { Today { year: 2026, month: 12, day: 24 } }

    #[test]
    fn reconcile_selection_preserves_id_and_clamps() {
        let ids: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        // Same ID moved down after re-sort.
        assert_eq!(reconcile_selection(Some("b"), &["c".into(), "a".into(), "b".into()], 1), 2);
        // Last item deleted clamps to nearest survivor.
        assert_eq!(reconcile_selection(Some("c"), &["a".into(), "b".into()], 2), 1);
        // Empty list returns 0.
        assert_eq!(reconcile_selection(Some("a"), &[], 3), 0);
        // Existing list untouched.
        assert_eq!(reconcile_selection(Some("a"), &ids, 2), 0);
    }

    #[test]
    fn root_whitespace_duplicate_names_zero_favs_and_disabled_routes() {
        let apps = vec![
            mk_app("dup-1.desktop", "Notes"),
            mk_app("dup-2.desktop", "Notes"),
        ];
        let mut store = PageStore::default();
        store.favorites_initialized = true;
        store.favorites = vec!["dup-2.desktop".into()];
        let (favs, entries) = build_root_entries(&apps, &store, &PageData::default(),
                                                 &HashMap::new(), "   ", tday(), &UsageStore::default(), now_unix());
        assert_eq!(favs.len(), 1);
        assert_eq!(favs[0].0, "dup-2.desktop", "exact desktop id preserved for duplicate names");
        assert!(matches!(&entries[0].action, RootAction::App(id) if id == "dup-2.desktop"));

        // Zero favorites shifts suggestions up cleanly.
        assert_eq!(store.toggle_favorite("dup-2.desktop"), Ok(false));
        let (favs0, entries0) = build_root_entries(&apps, &store, &PageData::default(),
                                                   &HashMap::new(), " ", tday(), &UsageStore::default(), now_unix());
        assert!(favs0.is_empty());
        // Suggestions now lead with actual installed apps.
        assert!(matches!(&entries0[0].action, RootAction::App(_)));

        // Disabled calc / snippets / quicklinks never merge into root search.
        store.snippets.push(pg::SnippetEntry::new("s1", "Alpha", "alpha", "body", false));
        store.overlay_mut("page:calculator").enabled = false;
        store.overlay_mut("page:snippets").enabled = false;
        store.overlay_mut("page:quicklinks").enabled = false;
        let (_, calc) = build_root_entries(&apps, &store, &PageData::default(),
                                           &HashMap::new(), "2 x 2", tday(), &UsageStore::default(), now_unix());
        assert!(calc.iter().all(|e| e.row.kind != "Calculator"), "disabled calc must not claim root");
        assert!(calc.iter().all(|e| !e.row.action.starts_with("fallback:snippet:") && !e.row.action.starts_with("fallback:quicklink:")), "disabled pages must not claim fallbacks");
        let (_, snip) = build_root_entries(&apps, &store, &PageData::default(),
                                           &HashMap::new(), "alpha", tday(), &UsageStore::default(), now_unix());
        assert!(snip.iter().all(|e| !e.row.action.starts_with("snippet:")));
        let (_, ql) = build_root_entries(&apps, &store, &PageData::default(),
                                         &HashMap::new(), "github", tday(), &UsageStore::default(), now_unix());
        assert!(ql.iter().all(|e| !e.row.action.starts_with("quicklink:")));
    }

    #[test]
    fn alias_exact_beats_app_and_translate_miss_not_activatable() {
        let apps = vec![mk_app("clipper.desktop", "Clip")];
        let store = PageStore::default();
        let (_, entries) = build_root_entries(&apps, &store, &PageData::default(),
                                              &HashMap::new(), "clip", tday(), &UsageStore::default(), now_unix());
        assert_eq!(entries[0].row.action, "page:clipboard", "exact alias beats competing app");

        let (_, miss) = build_root_entries(&apps, &store, &PageData::default(),
                                           &HashMap::new(), "translate zzzzz", tday(), &UsageStore::default(), now_unix());
        let miss_row = miss.iter().find(|e| matches!(e.action, RootAction::Extra(_)))
            .expect("translate miss row present");
        assert!(matches!(miss_row.action, RootAction::Extra(false)));
        assert_eq!(miss_row.footer, "", "miss must not show Open/Copy footer");
    }


    #[test]
    fn root_suggestions_actual_apps_usage_reorders_calc_and_calendar_claim() {
        let apps = vec![
            mk_app("alpha.desktop", "Alpha"),
            mk_app("beta.desktop", "Beta"),
            mk_app("gamma.desktop", "Gamma"),
            mk_app("delta.desktop", "Delta"),
            mk_app("epsilon.desktop", "Epsilon"),
        ];
        let mut store = PageStore::default();
        store.favorites_initialized = true;
        store.favorites = vec!["alpha.desktop".into()];
        let now = now_unix();
        // No usage: suggestions are actual non-favorite apps.
        let (_, entries) = build_root_entries(&apps, &store, &PageData::default(),
            &HashMap::new(), "", tday(), &UsageStore::default(), now);
        let sugg_apps: Vec<&str> = entries.iter().filter_map(|e| match &e.action {
            RootAction::App(id) => Some(id.as_str()), _ => None }).collect();
        assert!(sugg_apps.contains(&"beta.desktop"), "actual apps in suggestions: {sugg_apps:?}");
        // Heavy recent usage floats epsilon to the first suggestion slot.
        let mut usage = UsageStore::default();
        for _ in 0..12 { usage.record("epsilon.desktop", now); }
        let (_, entries) = build_root_entries(&apps, &store, &PageData::default(),
            &HashMap::new(), "", tday(), &usage, now);
        let first_sugg = entries.iter().skip(1).find_map(|e| match &e.action {
            RootAction::App(id) => Some(id.as_str()), _ => None });
        assert_eq!(first_sugg, Some("epsilon.desktop"));
        // Inline calculator claims root search, tight spacing too.
        for q in ["2 x 2", "2x2", "15%of 80"] {
            let (_, entries) = build_root_entries(&apps, &store, &PageData::default(),
                &HashMap::new(), q, tday(), &UsageStore::default(), now);
            assert!(matches!(entries[0].action, RootAction::Extra(true)),
                "{q} calculator first: {:?}", entries[0].row.title);
        }
        // Upcoming calendar event surfaces in root search.
        let data = PageData {
            calendar: vec![pg::CalendarEntry {
                id: "e1".into(), title: "Dentist".into(),
                when_label: "Today 2:00 PM".into(), source: "ICS".into(),
                location: String::new(), days_from_today: 0 }],
            ..Default::default()
        };
        let (_, entries) = build_root_entries(&apps, &store, &data,
            &HashMap::new(), "dentist", tday(), &UsageStore::default(), now);
        assert!(entries.iter().any(|e| e.row.title == "Dentist"
            && e.row.action.starts_with("event:")), "calendar event in root search");
    }


    #[test]
    fn cold_start_suggestions_real_apps_no_junk() {
        let mk = |id: &str, name: &str, exec: &str, cats: &[&str], terminal: bool| {
            let mut a = mk_app(id, name);
            a.exec = exec.into();
            a.categories = cats.iter().map(|c| c.to_string()).collect();
            a.terminal = terminal;
            a
        };
        let apps = vec![
            mk("picom", "picom", "picom", &["Utility"], false),
            mk("display-im6.q16", "ImageMagick (color depth=q16)",
               "/usr/bin/display-im6.q16", &["Graphics"], false),
            mk("vim", "Vim", "vim", &["Utility", "TextEditor"], true),
            mk("libreoffice-startcenter", "LibreOffice",
               "libreoffice", &["Office"], false),
            mk("libreoffice-writer", "LibreOffice Writer",
               "libreoffice --writer", &["Office", "WordProcessor"], false),
            mk("steam", "Steam", "steam", &["Game"], false),
            mk("ardia", "Ardia", "ardia", &["Network", "WebBrowser"], false),
            mk("nm-applet", "Network", "nm-applet", &["Network"], false),
            mk("org.gnome.Settings", "Settings", "gnome-control-center",
               &["GNOME", "Settings", "System"], false),
        ];
        let mut store = PageStore::default();
        store.favorites_initialized = true;
        let (_, entries) = build_root_entries(&apps, &store, &PageData::default(),
            &HashMap::new(), "", tday(), &UsageStore::default(), now_unix());
        let sugg: Vec<&str> = entries.iter().filter_map(|e| match &e.action {
            RootAction::App(id) => Some(id.as_str()), _ => None }).collect();
        assert!(!sugg.contains(&"picom"), "no picom: {sugg:?}");
        assert!(!sugg.contains(&"display-im6.q16"), "no variants: {sugg:?}");
        assert!(!sugg.contains(&"vim"), "no terminal apps: {sugg:?}");
        assert!(!sugg.contains(&"nm-applet"), "no applets: {sugg:?}");
        assert!(!sugg.contains(&"org.gnome.Settings"), "no settings: {sugg:?}");
        // Real apps lead; one LibreOffice slot only.
        assert!(sugg.contains(&"steam") && sugg.contains(&"ardia"), "{sugg:?}");
        assert_eq!(sugg.iter().filter(|id| id.starts_with("libreoffice")).count(), 1,
                   "exec dedupe: {sugg:?}");
        // Actually launching a filtered app earns it a slot back.
        let mut usage = UsageStore::default();
        for _ in 0..3 { usage.record("vim", now_unix()); }
        let (_, entries) = build_root_entries(&apps, &store, &PageData::default(),
            &HashMap::new(), "", tday(), &usage, now_unix());
        let sugg: Vec<&str> = entries.iter().filter_map(|e| match &e.action {
            RootAction::App(id) => Some(id.as_str()), _ => None }).collect();
        assert!(sugg.contains(&"vim"), "frecency overrides filter: {sugg:?}");
    }

    #[test]
    fn usage_pause_clear_in_every_root_modk() {
        // App rows (actions_for Launcher), page rows + empty root
        // (page_actions Root), calculator extra row, translate row.
        let app_ctx = ActionContext { is_app: true, ..Default::default() };
        let sets: Vec<Vec<&str>> = vec![
            matcha_launcher_extras::modk::actions_for(ModkPage::Launcher, &app_ctx)
                .iter().map(|a| a.id).collect(),
            pg::page_actions_with_usage(PageId::Root, None, &PageStore::default(), true)
                .iter().map(|a| a.id).collect(),
            pg::page_actions_with_usage(PageId::Calculator, None, &PageStore::default(), true)
                .iter().map(|a| a.id).collect(),
            matcha_launcher_extras::modk::actions_for(
                ModkPage::Translate,
                &ActionContext { has_copy_text: true, ..Default::default() })
                .iter().map(|a| a.id).collect(),
        ];
        for ids in &sets {
            assert!(ids.contains(&"toggle-usage"), "{ids:?}");
            assert!(ids.contains(&"clear-usage"), "{ids:?}");
        }
        // Label follows persisted state.
        let paused = pg::page_actions_with_usage(
            PageId::Root, None, &PageStore::default(), false);
        assert!(paused.iter().any(|a| a.id == "toggle-usage"
            && a.label == "Resume Usage History"));
        let active = pg::page_actions_with_usage(
            PageId::Root, None, &PageStore::default(), true);
        assert!(active.iter().any(|a| a.id == "toggle-usage"
            && a.label == "Pause Usage History"));
    }

    #[test]
    fn store_load_preserves_corrupt_and_warning_files() {
        let tmp = std::env::temp_dir().join(format!("matcha-store-test-{}", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        // NotFound seeds writable default.
        let (_, ro_missing) = load_store_from(&tmp);
        assert!(!ro_missing);
        // Invalid header opened read-only.
        std::fs::write(&tmp, "not-a-valid-header\nstuff\n").unwrap();
        let (_, ro_bad) = load_store_from(&tmp);
        assert!(ro_bad);
        // Unknown record warning also opened read-only to preserve it.
        std::fs::write(&tmp, format!("{}\nfuture-v2\trow\n", pg::STORE_HEADER)).unwrap();
        let (_, ro_warn) = load_store_from(&tmp);
        assert!(ro_warn);
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn every_emitted_action_id_is_handled() {
        let handled = [
            "primary", "open", "copy", "copy-keep-open", "copy-expression", "copy-link",
            "pin", "unpin", "delete", "delete-clip", "save-snippet", "clear-history",
            "clear-calc", "create", "edit", "duplicate", "hide-root", "show-root",
            "set-alias", "enable", "disable", "reset-overlay", "configure",
            "maximize", "minimize", "fullscreen", "close-window",
            "favorite", "unfavorite", "app-grid", "settings", "swap", "copy-path",
            "copy-notification", "dismiss-notification", "clear-notifications",
            "refresh-calendar", "set-private-ics", "clear-private-ics", "open-ics-folder", "clear-usage",
            "toggle-usage",
        ];
        let mut store = PageStore::default();
        store.snippets.push(pg::SnippetEntry::new("s1", "S", "s", "b", false));
        let data = PageData {
            clipboard: vec![pg::ClipEntry::text("1".into(), "hi".into(), false)],
            windows: vec![WindowEntry { handle_id: Some("w1".into()), app_id: "term".into(),
                title: "t".into(), minimized: false, activated: true, fullscreen: false }],
            ..Default::default()
        };
        for sp in pg::PAGES {
            let filter = sp.filters.first().copied().unwrap_or("All");
            let rows = pg::rows_for(sp.id, "", filter, &store, &data, tday());
            for a in pg::page_actions(sp.id, rows.first(), &store) {
                let ok = handled.contains(&a.id)
                    || a.id.starts_with("page:")
                    || a.id.starts_with("tool:")
                    || a.id.starts_with("fn:");
                assert!(ok, "unhandled page_action id '{}' on {:?}", a.id, sp.id);
            }
        }
        for page in [ModkPage::Launcher, ModkPage::Clipboard, ModkPage::Translate, ModkPage::Notifications] {
            for is_app in [false, true] {
                let ctx = ActionContext {
                    item_title: Some("X".into()), is_app, has_copy_text: true,
                    has_file_path: true, ..Default::default()
                };
                for a in matcha_launcher_extras::modk::actions_for(page, &ctx) {
                    let ok = handled.contains(&a.id)
                        || a.id.starts_with("page:")
                        || a.id.starts_with("tool:")
                        || a.id.starts_with("fn:");
                    assert!(ok, "unhandled actions_for id '{}' on {:?}", a.id, page);
                }
            }
        }
    }

    #[test]
    fn window_reorder_and_gen_id_reuse_cannot_retarget() {
        let store = PageStore::default();
        // Initially two windows sorted by title: Alpha (gen 1), Beta (gen 2).
        let data_before = PageData {
            clipboard: Vec::new(),
            windows: vec![
                WindowEntry { handle_id: Some("1".into()), app_id: "term".into(),
                    title: "Alpha".into(), minimized: false, activated: true, fullscreen: false },
                WindowEntry { handle_id: Some("2".into()), app_id: "term".into(),
                    title: "Beta".into(), minimized: false, activated: false, fullscreen: false },
            ],
            ..Default::default()
        };
        let rows_before = pg::rows_for(PageId::Windows, "", "All", &store, &data_before, tday());
        let selected_before = rows_before[0].clone();
        assert_eq!(selected_before.id, "window:1");
        // Freeze target at Mod+K open.
        let frozen = ModkTarget::Window {
            gen_id: selected_before.id.strip_prefix("window:").unwrap().to_string(),
            title: selected_before.title.clone(),
        };
        // Window Alpha closes and a new window "AAA New" arrives (even reusing protocol id 1,
        // it receives monotonic generation id 3!).
        let data_after = PageData {
            clipboard: Vec::new(),
            windows: vec![
                WindowEntry { handle_id: Some("3".into()), app_id: "browser".into(),
                    title: "AAA New".into(), minimized: false, activated: true, fullscreen: false },
                WindowEntry { handle_id: Some("2".into()), app_id: "term".into(),
                    title: "Beta".into(), minimized: false, activated: false, fullscreen: false },
            ],
            ..Default::default()
        };
        let rows_after = pg::rows_for(PageId::Windows, "", "All", &store, &data_after, tday());
        // Row 0 is now AAA New (gen 3), NOT Alpha (gen 1).
        assert_eq!(rows_after[0].id, "window:3");
        // Frozen Mod+K target still refers to gen 1, which no longer exists in data_after.
        let ModkTarget::Window { gen_id, .. } = frozen else { unreachable!() };
        assert!(!rows_after.iter().any(|r| r.id == format!("window:{gen_id}")),
                "reordered/reused window must not match frozen generation id");
        // Live selection reconciliation tracks surviving Beta (gen 2) across reorder.
        let ids_after: Vec<String> = rows_after.iter().map(|r| r.id.clone()).collect();
        assert_eq!(reconcile_selection(Some("window:2"), &ids_after, 0), 1);
    }

    #[test]
    fn unavailable_favorite_seeds_share_store_and_grid_capacity() {
        let apps = vec![
            mk_app("ghostty", "Ghostty"),
            mk_app("steam", "Steam"),
            mk_app("ardia", "Ardia"),
        ];
        let installed = installed_app_ids(&apps);
        let mut store = PageStore::default();
        store.seed_installed_favorites(
            &["missing-1", "missing-2", "missing-3", "missing-4", "missing-5", "missing-6", "ghostty"],
            &installed,
        );
        let grid_apps: Vec<AppEntry> = apps.iter().map(|a| AppEntry::theme(&a.id, &a.name, &a.name)).collect();
        let grid = AppGrid::with_capacity(grid_apps, store.favorites.clone(), pg::MAX_FAVORITES);
        assert_eq!(store.favorites, vec!["ghostty".to_string()]);
        assert_eq!(grid.favorites(), store.favorites.as_slice());
        assert_eq!(grid.max_favorites(), pg::MAX_FAVORITES);
        assert!(!store.favorites_full_in(&installed));
    }

    #[test]
    fn failed_and_readonly_persistence_rollback_mutations() {
        let mut store = PageStore::default();
        let orig = store.clone();
        let path = std::env::temp_dir().join(format!("matcha-fail-store-{}", std::process::id()));
        // Read-only rejects before mutation.
        let err = apply_store_mutation_to(&path, &mut store, true, |s| {
            s.snippets.push(pg::SnippetEntry::new("s1", "A", "a", "b", false));
            Ok(())
        });
        assert!(err.is_err());
        assert_eq!(store, orig, "readonly mutation must not alter in-memory store");

        // Writing to a directory path fails rename/write and rolls back memory.
        let dir_path = std::env::temp_dir().join(format!("matcha-dir-store-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir_path);
        let err2 = apply_store_mutation_to(&dir_path, &mut store, false, |s| {
            s.calc.record("2 x 2", "4");
            Ok(())
        });
        assert!(err2.is_err());
        assert_eq!(store, orig, "failed write must roll back in-memory store");
        let _ = std::fs::remove_dir_all(&dir_path);
    }

    #[test]
    fn copy_outcome_delivery_semantics() {
        assert!(CopyOutcome::SystemAndHistory.delivered_to_clipboard());
        assert!(CopyOutcome::SystemOnly.delivered_to_clipboard());
        assert!(!CopyOutcome::HistoryOnly.delivered_to_clipboard());
        assert!(!CopyOutcome::Failed.delivered_to_clipboard());
    }

    #[test]
    fn disabled_translation_unreachable_in_root_and_calculator() {
        let apps = vec![mk_app("ghostty", "Ghostty")];
        let mut store = PageStore::default();
        store.overlay_mut("tool:translate").enabled = false;
        let calc_rows = pg::rows_for(PageId::Calculator, "thank you in spanish", "All",
                                     &store, &PageData::default(), tday());
        assert!(calc_rows.is_empty(), "disabled translation must not leak into Calculator");
        let (_, root_rows) = build_root_entries(&apps, &store, &PageData::default(),
                                                &HashMap::new(), "thank you in spanish", tday(), &UsageStore::default(), now_unix());
        assert!(root_rows.iter().all(|r| !matches!(r.action, RootAction::Extra(_))));
    }

    #[test]
    fn shortcut_parity_for_appgrid_and_windows_and_noncopyable() {
        let apps = vec![mk_app("ghostty", "Ghostty")];
        let installed = installed_app_ids(&apps);
        let store = PageStore::default();
        let app_ctx = ActionContext {
            item_title: Some("Ghostty".into()),
            is_app: true,
            is_favorite: false,
            favorites_full: store.favorites_full_in(&installed),
            disabled: store.disabled_commands(),
            ..Default::default()
        };
        let grid_actions = matcha_launcher_extras::modk::actions_for(ModkPage::Launcher, &app_ctx);
        assert_eq!(shortcut_action_id(&grid_actions, ShortcutChord::CtrlP), Some("favorite"));
        assert_eq!(shortcut_action_id(&grid_actions, ShortcutChord::CtrlC), None);

        let win_ro = PageRow {
            id: "window-ro:0".into(), title: "Docs".into(), subtitle: "ardia".into(),
            kind: "Window".into(), icon: "launcher-window.svg".into(), alias: None,
            copy_text: None, pinned: false, controllable: false, match_tier: 0,
            detail: Vec::new(), score: 0,
        };
        assert!(pg::page_actions(PageId::Windows, Some(&win_ro), &store).is_empty());
    }

    #[test]
    fn ctrl_s_resolves_swap_and_swaps_translate_direction() {
        let chord = shortcut_chord_for_key(true, Keysym::s);
        assert_eq!(chord, Some(ShortcutChord::CtrlS));
        let chord = chord.unwrap();

        let ctx = ActionContext {
            has_copy_text: true,
            ..Default::default()
        };
        // Both root extra row (actions_for) and open Mod+K (ActionsMenu) use the same action list.
        let actions = matcha_launcher_extras::modk::actions_for(ModkPage::Translate, &ctx);
        assert_eq!(shortcut_action_id(&actions, chord), Some("swap"));

        let mut hint = HintState::default();
        let menu = ActionsMenu::open_actions(actions, &mut hint);
        assert_eq!(shortcut_action_id(&menu.actions, chord), Some("swap"));

        // Direction swap covers en<->es suffix forms, accented forms, and translate/traduce prefixes.
        assert_eq!(swap_translate_query("thank you in spanish"), "thank you in english");
        assert_eq!(swap_translate_query("gracias in english"), "gracias in spanish");
        assert_eq!(swap_translate_query("gracias en ingles"), "gracias en espanol");
        assert_eq!(swap_translate_query("thank you en espanol"), "thank you en ingles");
        assert_eq!(swap_translate_query("hola en español"), "hola en inglés");
        assert_eq!(swap_translate_query("gracias en inglés"), "gracias en español");
        assert_eq!(swap_translate_query("translate thank you"), "thank you in english");
        assert_eq!(swap_translate_query("translate gracias"), "gracias in spanish");
        assert_eq!(swap_translate_query("traduce gracias"), "gracias en espanol");
        assert_eq!(swap_translate_query("traduce thank you"), "thank you en ingles");
        // Non-translate query passes through unchanged.
        assert_eq!(swap_translate_query("firefox"), "firefox");
    }

    #[test]
    fn wlr_snapshot_reconcile_preserves_selection_across_title_reorder_and_close() {
        let store = PageStore::default();
        let mk_win = |title: &str, app_id: &str| WindowInfo {
            app_id: app_id.into(),
            title: title.into(),
            minimized: false,
            activated: false,
            fullscreen: false,
        };
        // Last displayed snapshot: Alpha (gen 1) at idx 0, Beta (gen 2) at idx 1.
        let (prev_ids, prev_wins) = sort_wlr_snapshot(vec![
            (1, mk_win("Alpha", "term")),
            (2, mk_win("Beta", "editor")),
        ]);
        assert_eq!(prev_ids, vec!["1", "2"]);

        // Compositor renames Alpha (gen 1) -> Zeta (gen 1) so Beta (gen 2) moves to idx 0.
        // Reading prev_id from the last displayed snapshot keeps selection on Beta (gen 2),
        // NOT Zeta (gen 1) which now sits at the old index 1.
        let (next_ids, next_wins) = sort_wlr_snapshot(vec![
            (1, mk_win("Zeta", "term")),
            (2, mk_win("Beta", "editor")),
        ]);
        assert_eq!(next_ids, vec!["2", "1"]);

        let sel_page = reconcile_wlr_selection(
            PageId::Windows, Panel::Launcher, "", "All", &store, tday(),
            1, &prev_wins, &prev_ids, &next_wins, &next_ids,
        );
        assert_eq!(sel_page, 0);
        assert_eq!(next_ids[sel_page], "2", "Windows page selection must stay on Beta (gen 2)");

        let sel_overview = reconcile_wlr_selection(
            PageId::Root, Panel::Overview, "", "All", &store, tday(),
            1, &prev_wins, &prev_ids, &next_wins, &next_ids,
        );
        assert_eq!(sel_overview, 0);
        assert_eq!(next_ids[sel_overview], "2", "Overview selection must stay on Beta (gen 2)");

        // Closing Alpha (gen 1) before Beta (gen 2) shifts Beta to idx 0.
        let (after_close_ids, after_close_wins) = sort_wlr_snapshot(vec![
            (2, mk_win("Beta", "editor")),
        ]);
        let sel_after_close = reconcile_wlr_selection(
            PageId::Windows, Panel::Launcher, "", "All", &store, tday(),
            1, &prev_wins, &prev_ids, &after_close_wins, &after_close_ids,
        );
        assert_eq!(sel_after_close, 0);
        assert_eq!(after_close_ids[sel_after_close], "2");
    }

    #[test]
    fn private_ics_ui_masking_and_settings_redaction() {
        let secret = "https://calendar.example.org/private/ULTRA_SECRET_999/basic.ics";
        let masked = mask_secret_input(secret);
        assert!(!masked.contains("calendar") && !masked.contains("ULTRA_SECRET_999"));
        assert!(masked.chars().all(|c| c == '\u{2022}'));
        assert!(masked.chars().count() <= 16);

        let mut cap = Capture::plain("Paste Private ICS URL", secret, CaptureKind::SetPrivateIcsUrl);
        cap.update_mask();
        assert_eq!(cap.masked, masked);

        // Settings panel renders redacted status subtitle and masked prompt, never URL.
        let win = SettingsWindow { page: "launcher", ..Default::default() };
        let surf = panels::settings_with_state(
            &win, 5, "", false,
            Some("Connected (redacted) \u{b7} Stale \u{b7} 2h old"),
            Some(HeaderPrompt::Edit(&cap.prompt, &cap.masked)),
            Some("Private ICS URL saved (0600)"),
        );
        let texts: String = surf.texts.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join("\n");
        assert!(texts.contains("Private ICS URL"), "control title rendered");
        assert!(texts.contains("Connected (redacted)"), "redacted status rendered");
        assert!(!texts.contains("ULTRA_SECRET_999"), "secret never rendered");
        assert!(!texts.contains("calendar.example.org"), "host never rendered");
    }

    #[test]
    fn private_ics_events_appear_in_calendar_page_and_root_search() {
        let store = PageStore::default();
        let data = PageData {
            calendar: vec![pg::CalendarEntry {
                id: "priv1".into(),
                title: "Private Board Review".into(),
                when_label: "Today 3:00 PM".into(),
                source: "Private ICS".into(),
                location: "Remote".into(),
                days_from_today: 0,
            }],
            default_apps: Vec::new(),
            calendar_sources: vec![
                ("Private ICS URL".into(), "Connected (redacted) \u{b7} Updated 2m ago".into()),
                ("Local ICS".into(), "No .ics files".into()),
            ],
            ..Default::default()
        };
        let agenda = pg::rows_for(PageId::Calendar, "", "Agenda", &store, &data, tday());
        assert_eq!(agenda.len(), 1);
        assert_eq!(agenda[0].id, "event:priv1");
        let sources = pg::rows_for(PageId::Calendar, "", "Sources", &store, &data, tday());
        assert_eq!(sources[0].id, "cal:private");
        assert!(sources[0].subtitle.contains("redacted"));
        let (_, root) = build_root_entries(&[], &store, &data, &HashMap::new(), "board", tday(),
                                           &UsageStore::default(), now_unix());
        assert!(root.iter().any(|e| e.row.title == "Private Board Review"));
    }

    #[test]
    fn capture_debug_redacts_private_ics_url() {
        let secret = "https://secret.example.org/ical/DO_NOT_LOG_TOKEN/basic.ics";
        let mut cap = Capture::plain("Paste Private ICS URL", secret, CaptureKind::SetPrivateIcsUrl);
        cap.update_mask();
        let dbg = format!("{cap:?}");
        assert!(dbg.contains("[redacted]"), "debug must mark buffer redacted: {dbg}");
        assert!(!dbg.contains("DO_NOT_LOG_TOKEN"), "secret leaked in Debug: {dbg}");
        assert!(!dbg.contains("secret.example.org"), "host leaked in Debug: {dbg}");
        // Non-secret captures still debug normally.
        let alias = Capture::plain("Alias", "myalias", CaptureKind::Alias("x".into()));
        assert!(format!("{alias:?}").contains("myalias"));
    }

    #[test]
    fn settings_hit_test_matches_render_and_search_syncs_selected() {
        let page_count = matcha_settings_ui::registry::PAGES.len();
        let launcher_controls = matcha_settings_ui::registry::controls_on("launcher");
        let set_idx = launcher_controls.iter().position(|c| c.id == "launcher.calendar_private_url").unwrap();
        let clear_idx = launcher_controls.iter().position(|c| c.id == "launcher.calendar_private_url_clear").unwrap();
        // Clicking the top of the Private ICS URL row must hit set_idx, never clear_idx.
        let set_top_y = panels::SETTINGS_CONTROLS_TOP + set_idx as f32 * panels::SETTINGS_CONTROLS_STEP;
        let hit = panels::settings_hit_test(panels::SETTINGS_CX + 10.0, set_top_y + 1.0, page_count, launcher_controls.len());
        assert_eq!(hit, Some(panels::SettingsHit::Control(set_idx)));
        assert_ne!(hit, Some(panels::SettingsHit::Control(clear_idx)));
        // Clicking above controls (header/search area) hits nothing.
        assert_eq!(panels::settings_hit_test(panels::SETTINGS_CX + 10.0, 150.0, page_count, launcher_controls.len()), None);
        // Sidebar hit starts at SETTINGS_SIDEBAR_TOP (156), not 64.
        assert_eq!(panels::settings_hit_test(40.0, 100.0, page_count, launcher_controls.len()), None);
        assert_eq!(
            panels::settings_hit_test(40.0, panels::SETTINGS_SIDEBAR_TOP + 5.0, page_count, launcher_controls.len()),
            Some(panels::SettingsHit::Sidebar(0)),
        );
        // Search lands and syncs `selected` to the exact highlighted control index.
        let mut win = SettingsWindow::default();
        let mut selected = 0usize;
        settings_apply_search(&mut win, "Private ICS URL", &mut selected);
        assert_eq!(win.page, "launcher");
        assert_eq!(win.highlight, Some("launcher.calendar_private_url"));
        assert_eq!(selected, set_idx);
        assert_eq!(launcher_controls[selected].id, "launcher.calendar_private_url");
    }

    #[test]
    fn calendar_empty_state_and_widget_labels_are_honest() {
        // Connected with no events today -> not "No calendar source".
        let (t, sub) = calendar_empty_state_for(
            true, 0, &PrivateIcsState::Synced { fetched_unix: 100, stale: false }, "Today", "",
        );
        assert_eq!(t, "Nothing scheduled today");
        assert!(!sub.contains("No calendar source"));
        // Connected with empty search -> "No matching events".
        let (t, _) = calendar_empty_state_for(
            true, 0, &PrivateIcsState::Synced { fetched_unix: 100, stale: false }, "Agenda", "zzz",
        );
        assert_eq!(t, "No matching events");
        // Failed initial sync -> shows redacted error, not "No calendar source".
        let err_state = PrivateIcsState::Error { error: PrivateIcsError::Timeout, cached_fetched_unix: None };
        let (t, sub) = calendar_empty_state_for(false, 0, &err_state, "Agenda", "");
        assert_eq!(t, "Private ICS unavailable");
        assert!(sub.contains("timed out"));
        // Widget: stale events include stale indicator in date_label.
        let (dl, el) = calendar_widget_labels("24 Dec", true, true, true, true, 0, &PrivateIcsState::Synced { fetched_unix: 100, stale: true });
        assert!(dl.contains("stale"), "{dl}");
        assert!(el.is_empty());
        // Widget: failed initial sync does not say "No calendar source".
        let (_, el) = calendar_widget_labels("24 Dec", false, false, false, false, 0, &err_state);
        assert!(el.contains("Private ICS") && el.contains("timed out"), "{el}");
        assert!(!el.contains("No calendar source"));
    }

    #[cfg(unix)]
    #[test]
    fn clipboard_paste_wait_is_bounded_by_deadline() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("matcha-paste-deadline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("wl-paste");
        // Closes stdout immediately, then sleeps 30s before exiting.
        std::fs::write(&fake, "#!/bin/sh\nexec 1>&-\nsleep 30\n").unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let t0 = Instant::now();
        assert_eq!(read_clipboard_paste_from(fake.to_str().unwrap(), 2048, Duration::from_millis(200)), None);
        assert!(t0.elapsed() < Duration::from_secs(5), "paste wait hung: {:?}", t0.elapsed());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn private_ics_partial_storage_failure_purges_ui_regardless() {
        let clear_ok = private_ics_clear_outcome(Ok(()));
        assert_eq!(clear_ok.purge_state, Some(PrivateIcsState::NotConfigured));
        assert_eq!(clear_ok.refresh, Some(false));

        let clear_err = private_ics_clear_outcome(Err(PrivateIcsError::StorageFailed));
        assert_eq!(
            clear_err.purge_state,
            Some(PrivateIcsState::Error {
                error: PrivateIcsError::StorageFailed,
                cached_fetched_unix: None,
            })
        );
        assert_eq!(clear_err.refresh, None);
        assert_eq!(clear_err.status, PrivateIcsError::StorageFailed.redacted_label());

        let save_ok = private_ics_save_outcome(Ok(()));
        assert_eq!(save_ok.purge_state, Some(PrivateIcsState::ConfiguredNotSynced));
        assert_eq!(save_ok.refresh, Some(true));

        for err in [PrivateIcsError::StorageFailed, PrivateIcsError::InsecurePermissions] {
            let out = private_ics_save_outcome::<()>(Err(err));
            assert_eq!(
                out.purge_state,
                Some(PrivateIcsState::Error {
                    error: err,
                    cached_fetched_unix: None,
                }),
                "storage error {err:?} must purge UI"
            );
            assert_eq!(out.refresh, None);
        }

        // Validation error does not touch storage and must not purge existing UI state.
        let save_bad = private_ics_save_outcome::<()>(Err(PrivateIcsError::InsecureScheme));
        assert_eq!(save_bad.purge_state, None);
        assert_eq!(save_bad.refresh, None);
    }
}
