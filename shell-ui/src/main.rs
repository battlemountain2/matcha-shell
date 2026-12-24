//! Matcha Shell layer-shell UI process.
//! Chrome: matcha-bar (clear, exclusive 32), matcha-dock (frosted 0.88,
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
use matcha_launcher_extras::modk::{ActionContext, ActionsMenu, HintState, MenuEffect, MenuKey, Page as ModkPage};
use matcha_launcher_extras::rows::Today;
use matcha_settings_ui::lock::LockScreen;
use matcha_settings_ui::model::SettingsWindow;
use matcha_settings_ui::wallpaper::{self as wp_catalog, Picker};
use matcha_shell_ui::menubar::{
    adapt_bar_tray, axis_to_sni_delta, bar_glass_base_from_config, build_app_menu,
    build_bar_content, build_overflow_menu, build_window_menu, default_icon_roots,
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
use surfaces_core::control_center::{ControlCenter, Tile};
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
enum Kind { Bar, Dock, Panel(Panel), Menu }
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
    clipboard: Vec<(String, bool)>,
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
    notifications: Vec<(u64, String, String)>,
    dnd: bool,
    settings_win: SettingsWindow,
    settings_query: String,
    picker: Picker,
    wallpaper_sel: usize,
    lock_screen: LockScreen,
    grid: AppGrid,
    modk: Option<ActionsMenu>,
    hint: HintState,
    // Daemon subscribe (revision events, no status polling).
    subscribe: Option<UnixStream>,
    frame_reader: matcha_daemon_ipc::FrameReader,
    last_subscribe_try: Instant,
    revision: u64,
    workspace: u32,
    // Compositor window truth.
    windows: Vec<WindowInfo>,
    window_source: WindowSource,
    ext_toplevels: ForeignToplevelList,
    wlr_handles: HashMap<ObjectId, (zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1, WindowInfo)>,
    focused_app: String,
    last_dock: Instant,
    last_clock_check: Instant,
    dock_hide_at: Option<Instant>,
    /// Icon paths resolved once at startup (stat storm was per rebuild).
    icon_paths: HashMap<String, PathBuf>,
    /// Launcher rows/favorites cache keyed by query.
    rows_cache: Option<(String, Vec<LauncherRow>, Vec<(String, PathBuf)>)>,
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

fn favorites(apps: &[DesktopApp], icon_paths: &HashMap<String, PathBuf>) -> Vec<(String, PathBuf)> {
    let by_id: HashMap<&str, &DesktopApp> = apps.iter().map(|a| (a.id.as_str(), a)).collect();
    PINNED_DESKTOP_IDS.iter().filter_map(|id| by_id.get(id))
        .take(6).map(|a| (a.name.clone(), icon_paths.get(&a.id).cloned().unwrap_or_else(|| icon_path(&a.icon, &a.name)))).collect()
}

impl App {
    fn scene_for(&mut self, kind: Kind, width: u32, height: u32) -> Surface {
        match kind {
            Kind::Bar => {
                let tray = self.bar_tray.clone();
                let content = build_bar_content(
                    &self.focused_app,
                    &self.clock,
                    tray,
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
                // Rows/favorites cached per query: sorting apps and
                // resolving icons is not per-frame work. Calculator /
                // translate row claims the top slot when it applies.
                let stale = self.rows_cache.as_ref()
                    .map(|(q, _, _)| q != &self.state.query).unwrap_or(true);
                if stale {
                    let rows = launcher_rows(&self.apps, &self.state.query, &self.icon_paths);
                    let favs = if self.state.query.is_empty() {
                        favorites(&self.apps, &self.icon_paths)
                    } else { Vec::new() };
                    self.rows_cache = Some((self.state.query.clone(), rows, favs));
                }
                let (_, rows, favs) = self.rows_cache.as_ref().unwrap();
                let mut rows = rows.clone();
                let mut footer = "Open";
                if let Some((extra, _)) = panels::extra_launcher_row(&self.state.query, today()) {
                    rows.insert(0, extra);
                    rows.truncate(7);
                    footer = "Copy";
                }
                launcher_live(&rows, self.state.selected, favs,
                              self.state.query.is_empty(), solid, &self.state.query,
                              footer, self.state.modk_label())
            }
            Panel::Clipboard => clipboard(&self.clipboard, self.state.selected, solid),
            Panel::ControlCenter => panels::control_center(&self.cc, solid),
            Panel::Notifications => panels::notifications(
                &self.notifications, self.dnd, self.state.selected, solid),
            Panel::Settings => panels::settings(
                &self.settings_win, self.state.selected, &self.settings_query, solid),
            Panel::Wallpaper => panels::wallpaper(&self.picker, self.wallpaper_sel, solid),
            Panel::Lock => return panels::lock(&self.lock_screen, surf_w, surf_h),
            Panel::AppGrid => {
                let icon_paths = &self.icon_paths;
                let apps = &self.apps;
                panels::app_grid(&self.grid, &|id| {
                    icon_paths.get(id).cloned().unwrap_or_else(||
                        apps.iter().find(|a| a.id == id)
                            .map(|a| icon_path(&a.icon, &a.name))
                            .unwrap_or_else(|| owned_icon("launcher.svg")))
                }, solid)
            }
            Panel::Overview => panels::overview(
                &self.windows, self.workspace, self.window_source.label(),
                self.state.selected, solid),
            Panel::None => Surface::default(),
        };
        let (pw, ph) = panel.size();
        if let Some(menu) = &self.modk {
            let overlay = panels::modk_menu(&menu.actions, menu.selected, pw, ph, solid);
            scene.quads.extend(overlay.quads);
            scene.texts.extend(overlay.texts);
            scene.icons.extend(overlay.icons);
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
        if want != Panel::None {
            self.close_menu(qh);
            self.on_panel_show(want);
            self.make_surface(qh, Kind::Panel(want));
        } else {
            self.modk = None;
        }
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
            .find(|(_, (_, info))| info.activated)
            .map(|(id, (h, _))| (id.clone(), h.clone()))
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
                        .map(|(obj_id, (handle, info))| {
                            (obj_id.clone(), handle.clone(), info.clone())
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
        match panel {
            Panel::Clipboard => self.refresh_clipboard(),
            Panel::Notifications => self.refresh_notifications(),
            Panel::ControlCenter => {
                if let Some(b) = surfaces_core::probe::brightness() {
                    self.cc.set_brightness(b);
                }
                if let Some(up) = surfaces_core::probe::wifi_up() {
                    self.cc.wifi = up;
                }
            }
            Panel::Launcher => self.hint.on_open(),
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
            self.revision = rev;
        }
        if let Some(ws) = get("workspace=").and_then(|v| v.parse().ok()) {
            self.workspace = ws;
        }
        self.dnd = get("dnd=") == Some("1");
        self.cc.focus = self.dnd;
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
        self.drain_tray(qh);
        self.ensure_subscribe(qh);
        if self.menu.is_none() && !self.pending_menu.is_pending() && self.tooltip_shown.is_none() {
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
        if self.state.panel == Panel::Overview {
            self.mark_panel_dirty();
        }
    }

    fn refresh_notifications(&mut self) {
        self.notifications.clear();
        if let Some(fields) = self.daemon(&["notifications", "list", "20"]) {
            for f in fields {
                let mut parts = f.splitn(3, ' ');
                let id = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                let app = parts.next().unwrap_or("Matcha").to_string();
                let title = parts.next().unwrap_or("").to_string();
                self.notifications.push((id, app, title));
            }
        }
    }

    fn refresh_clipboard(&mut self) {
        self.clipboard.clear();
        if let Some(fields) = self.daemon(&["clipboard", "list", "0", "20"]) {
            for f in fields {
                let mut parts = f.splitn(3, ' ');
                let _id = parts.next();
                let pinned = parts.next() == Some("pinned");
                if let Some(text) = parts.next() {
                    self.clipboard.push((text.to_string(), pinned));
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
        for i in 0..self.surfaces.len() {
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

    fn launch_app(&self, id: &str) {
        if let Some(app) = self.apps.iter().find(|a| a.id == id) {
            // Strip desktop field codes (%U, %f, ...) before spawn.
            let parts: Vec<&str> = app.exec.split_whitespace()
                .filter(|p| !p.starts_with('%')).collect();
            if let Some((cmd, args)) = parts.split_first() {
                let _ = Command::new(cmd).args(args).spawn();
            }
        }
    }

    fn toggle_tile(&mut self, tile: Tile) {
        let name = match tile {
            Tile::Wifi => "wifi", Tile::Bluetooth => "bluetooth",
            Tile::Focus => "focus", Tile::Dark => "dark",
            Tile::Airplane => "airplane",
        };
        // Daemon owns tile state; subscribe event mirrors it back.
        // Local toggle keeps the panel responsive if daemon is down.
        if self.daemon(&["control-center", "tile", name, "toggle"]).is_none() {
            self.cc.toggle(tile);
            self.dnd = self.cc.focus;
        }
        self.mark_panel_dirty();
    }

    fn activate_selected(&mut self, qh: &QueueHandle<Self>) {
        match self.state.panel {
            Panel::Launcher => {
                if let Some((_, row)) = panels::extra_launcher_row(&self.state.query, today()) {
                    if self.state.selected == 0 {
                        if let Some(copy) = &row.copy_text {
                            let _ = self.daemon(&["clipboard", "add", copy]);
                        }
                        self.hide_panel(qh);
                        return;
                    }
                }
                let rows = launcher_rows(&self.apps, &self.state.query, &self.icon_paths);
                let offset = if panels::extra_launcher_row(&self.state.query, today()).is_some() { 1 } else { 0 };
                if let Some(row) = rows.get(self.state.selected.saturating_sub(offset)) {
                    self.launch_app(&row.action.clone());
                }
                self.hide_panel(qh);
            }
            Panel::Clipboard => self.hide_panel(qh),
            Panel::ControlCenter => {
                if let Some(tile) = Tile::ALL.get(self.state.selected) {
                    self.toggle_tile(*tile);
                }
            }
            Panel::Notifications => {
                if let Some((id, _, _)) = self.notifications.get(self.state.selected).cloned() {
                    let _ = self.daemon(&["notifications", "dismiss", &id.to_string()]);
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
            Panel::None => {}
        }
    }

    fn activate_window(&mut self, index: usize) {
        // wlr handles can activate; ext list cannot (no request in
        // protocol), so there this is a no-op beyond hiding overview.
        let Some(win) = self.windows.get(index).cloned() else { return };
        let seat = self.seat_state.seats().next();
        if let Some(seat) = seat {
            for (handle, info) in self.wlr_handles.values() {
                if info.app_id == win.app_id && info.title == win.title {
                    handle.activate(&seat);
                    break;
                }
            }
        }
    }

    fn modk_page(&self) -> Option<ModkPage> {
        match self.state.panel {
            Panel::Launcher => Some(ModkPage::Launcher),
            Panel::Clipboard => Some(ModkPage::Clipboard),
            Panel::AppGrid => Some(ModkPage::Launcher),
            Panel::Notifications => Some(ModkPage::Clipboard),
            _ => None,
        }
    }

    fn open_modk(&mut self) {
        let Some(page) = self.modk_page() else { return };
        let ctx = match self.state.panel {
            Panel::Launcher => {
                let extra = panels::extra_launcher_row(&self.state.query, today());
                if extra.is_some() && self.state.selected == 0 {
                    ActionContext {
                        has_copy_text: extra.as_ref()
                            .map(|(_, r)| r.copy_text.is_some()).unwrap_or(false),
                        ..Default::default()
                    }
                } else {
                    let rows = launcher_rows(&self.apps, &self.state.query, &self.icon_paths);
                    let offset = if extra.is_some() { 1 } else { 0 };
                    let row = rows.get(self.state.selected.saturating_sub(offset));
                    ActionContext {
                        item_title: row.map(|r| r.title.clone()),
                        is_app: row.is_some(),
                        is_favorite: row.map(|r|
                            PINNED_DESKTOP_IDS.contains(&r.action.as_str())).unwrap_or(false),
                        ..Default::default()
                    }
                }
            }
            Panel::Clipboard => ActionContext {
                is_pinned_clip: self.clipboard.get(self.state.selected)
                    .map(|(_, pinned)| *pinned).unwrap_or(false),
                has_copy_text: true,
                ..Default::default()
            },
            Panel::AppGrid => ActionContext {
                item_title: self.grid.selected_app().map(|a| a.name.clone()),
                is_app: self.grid.selected_app().is_some(),
                is_favorite: self.grid.selected_app()
                    .map(|a| self.grid.is_favorite(&a.id)).unwrap_or(false),
                ..Default::default()
            },
            Panel::Notifications => ActionContext {
                is_pinned_clip: false, has_copy_text: true, ..Default::default()
            },
            _ => ActionContext::default(),
        };
        self.state.modk_used = true;
        self.modk = Some(ActionsMenu::open(page, &ctx, &mut self.hint));
        self.mark_panel_dirty();
    }

    fn run_modk_action(&mut self, id: &str, qh: &QueueHandle<Self>) {
        match id {
            "open" | "paste" | "copy" => self.activate_selected(qh),
            "app-grid" => { let _ = self.daemon(&["app-grid", "show"]); }
            "clipboard" => { let _ = self.daemon(&["clipboard", "show"]); }
            "settings" | "clipboard-settings" | "files-settings" => {
                let _ = self.daemon(&["settings", "show"]);
            }
            "pin" | "unpin" | "delete-clip" => {
                let verb = if id == "delete-clip" { "remove" } else { id };
                if self.state.panel == Panel::Notifications {
                    if let Some((nid, _, _)) = self.notifications.get(self.state.selected).cloned() {
                        let _ = self.daemon(&["notifications", "dismiss", &nid.to_string()]);
                    }
                    self.refresh_notifications();
                } else if let Some(fields) = self.daemon(&["clipboard", "list", "0", "20"]) {
                    if let Some(entry_id) = fields.get(self.state.selected)
                        .and_then(|f| f.split_whitespace().next().map(String::from)) {
                        let _ = self.daemon(&["clipboard", verb, &entry_id]);
                    }
                    self.refresh_clipboard();
                }
                self.mark_panel_dirty();
            }
            "clear-history" => {
                if self.state.panel == Panel::Notifications {
                    let _ = self.daemon(&["notifications", "clear"]);
                    self.refresh_notifications();
                } else {
                    let _ = self.daemon(&["clipboard", "clear"]);
                    self.refresh_clipboard();
                }
                self.mark_panel_dirty();
            }
            "favorite" | "unfavorite" => {
                if let Some(app) = self.grid.selected_app().cloned() {
                    let _ = self.grid.toggle_favorite(&app.id);
                }
                self.mark_panel_dirty();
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
        // Mod+K toggles the actions menu (layered: Esc closes menu first).
        if self.mods.logo && event.keysym == Keysym::k {
            if self.modk.is_some() {
                self.modk = None;
                self.mark_panel_dirty();
            } else {
                self.open_modk();
            }
            self.draw_dirty(qh);
            return;
        }
        if self.modk.is_some() {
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
                    MenuEffect::Close => self.modk = None,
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
        let panel = self.state.panel;
        if panel == Panel::None { return; }
        if event.keysym == Keysym::Escape {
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
            Panel::Launcher => {
                let extra = panels::extra_launcher_row(&self.state.query, today()).is_some();
                let len = self.rows_cache.as_ref().map(|(_, r, _)| r.len()).unwrap_or(7)
                    + extra as usize;
                match event.keysym {
                    Keysym::Down => self.state.move_selection(1, len.min(7)),
                    Keysym::Up => self.state.move_selection(-1, len.min(7)),
                    Keysym::Return | Keysym::KP_Enter => { self.activate_selected(qh); return; }
                    Keysym::BackSpace => { self.state.query.pop(); self.state.selected = 0; }
                    _ => if let Some(text) = typed {
                        self.state.query.push_str(&text);
                        self.state.selected = 0;
                    },
                }
            }
            Panel::Clipboard => match event.keysym {
                Keysym::Down => self.state.move_selection(1, self.clipboard.len()),
                Keysym::Up => self.state.move_selection(-1, self.clipboard.len()),
                Keysym::Return | Keysym::KP_Enter => { self.activate_selected(qh); return; }
                Keysym::Delete => self.run_modk_action("delete-clip", qh),
                _ => {}
            },
            Panel::ControlCenter => match event.keysym {
                Keysym::Down | Keysym::Right => self.state.move_selection(1, Tile::ALL.len()),
                Keysym::Up | Keysym::Left => self.state.move_selection(-1, Tile::ALL.len()),
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    self.activate_selected(qh); return;
                }
                Keysym::plus | Keysym::equal => {
                    self.cc.set_volume(self.cc.volume + 0.05);
                }
                Keysym::minus => self.cc.set_volume(self.cc.volume - 0.05),
                _ => {}
            },
            Panel::Notifications => match event.keysym {
                Keysym::Down => self.state.move_selection(1, self.notifications.len()),
                Keysym::Up => self.state.move_selection(-1, self.notifications.len()),
                Keysym::Return | Keysym::KP_Enter | Keysym::Delete => {
                    self.activate_selected(qh); return;
                }
                _ => {}
            },
            Panel::Settings => {
                let controls = matcha_settings_ui::registry::controls_on(self.settings_win.page);
                match event.keysym {
                    Keysym::Down => self.state.move_selection(1, controls.len()),
                    Keysym::Up => self.state.move_selection(-1, controls.len()),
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
                        self.state.selected = 0;
                    }
                    Keysym::Return | Keysym::KP_Enter => { self.activate_selected(qh); return; }
                    Keysym::BackSpace => {
                        self.settings_query.pop();
                        if !self.settings_query.is_empty() {
                            self.settings_win.search_and_land(&self.settings_query.clone());
                        }
                    }
                    _ => if let Some(text) = typed {
                        self.settings_query.push_str(&text);
                        self.settings_win.search_and_land(&self.settings_query.clone());
                        self.state.selected = 0;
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
                    if kind == Kind::Dock {
                        self.state.dock_pointer = Some(px);
                        self.dock_hide_at = None;
                        if !self.state.dock_visible {
                            self.state.dock_visible = true;
                            self.resize_dock();
                        }
                        self.mark_dirty(Kind::Dock);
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
                    if kind == Kind::Dock {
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
                            // Outside-click dismiss (catcher surface).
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
        match panel {
            Panel::Launcher => {
                let top = if self.state.query.is_empty() { 212.0 } else { 110.0 };
                if ly >= top {
                    let idx = ((ly - top) / 54.0) as usize;
                    if idx < 7 {
                        self.state.selected = idx;
                        self.activate_selected(qh);
                        return;
                    }
                }
            }
            Panel::Clipboard => {
                if ly >= 64.0 {
                    let idx = ((ly - 64.0) / 54.0) as usize;
                    if idx < self.clipboard.len() {
                        self.state.selected = idx;
                        self.activate_selected(qh);
                        return;
                    }
                }
            }
            Panel::ControlCenter => {
                let layout = surfaces_core::control_center::layout();
                for (i, (tile, r)) in layout.tiles.iter().enumerate() {
                    if lx >= r.x && lx < r.x + r.w && ly >= r.y && ly < r.y + r.h {
                        self.state.selected = i;
                        self.toggle_tile(*tile);
                        return;
                    }
                }
                // Slider cards: click sets value (local model; no
                // system setter wired yet).
                for (card, is_brightness) in
                    [(layout.brightness_card, true), (layout.volume_card, false)] {
                    if lx >= card.x && lx < card.x + card.w
                        && ly >= card.y && ly < card.y + card.h {
                        let v = ((lx - card.x - 16.0) / (card.w - 32.0)).clamp(0.0, 1.0); // capsule track
                        if is_brightness {
                            self.cc.set_brightness(v);
                        } else {
                            self.cc.set_volume(v);
                        }
                        self.mark_panel_dirty();
                        return;
                    }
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
                if lx < 248.0 && ly >= 64.0 {
                    let idx = ((ly - 64.0) / 46.0) as usize;
                    if let Some(page) = matcha_settings_ui::registry::PAGES.get(idx) {
                        self.settings_win.page = page.id;
                        self.state.selected = 0;
                    }
                } else if ly >= 120.0 {
                    let idx = ((ly - 120.0) / 56.0) as usize;
                    let controls = matcha_settings_ui::registry::controls_on(self.settings_win.page);
                    if idx < controls.len() {
                        self.state.selected = idx;
                        self.activate_selected(qh);
                        return;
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
                    if let Some(app) = self.grid.page_apps().get(idx).cloned() {
                        self.launch_app(&app.id);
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
        self.windows = self.wlr_handles.values().map(|(_, info)| info.clone()).collect();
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
                state.wlr_handles.entry(id)
                    .or_insert_with(|| (handle.clone(), WindowInfo::default()))
                    .1.title = title;
            }
            Event::AppId { app_id } => {
                state.wlr_handles.entry(id)
                    .or_insert_with(|| (handle.clone(), WindowInfo::default()))
                    .1.app_id = app_id;
            }
            Event::State { state: bytes } => {
                // Enum: maximized=0 minimized=1 activated=2 fullscreen=3.
                let info = &mut state.wlr_handles.entry(id)
                    .or_insert_with(|| (handle.clone(), WindowInfo::default())).1;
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
    let grid_apps: Vec<AppEntry> = apps.iter().map(|a| AppEntry {
        id: a.id.clone(),
        name: a.name.clone(),
        icon: matcha_launcher_extras::grid::IconRef::Theme(a.name.clone()),
    }).collect();
    let grid = AppGrid::new(grid_apps,
        PINNED_DESKTOP_IDS.iter().map(|s| s.to_string()).collect());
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
        notifications: Vec::new(), dnd: false,
        settings_win: SettingsWindow { solid_background: solid, ..Default::default() },
        settings_query: String::new(),
        picker: Picker::default(), wallpaper_sel: 0,
        lock_screen, grid, modk: None, hint: HintState::default(),
        subscribe: None,
        frame_reader: matcha_daemon_ipc::FrameReader::new(),
        last_subscribe_try: Instant::now() - Duration::from_secs(10),
        revision: 0, workspace: 1,
        windows: Vec::new(), window_source, ext_toplevels,
        wlr_handles: HashMap::new(), focused_app: "Files".into(),
        last_dock: Instant::now(),
        last_clock_check: Instant::now() - Duration::from_secs(2),
        dock_hide_at: None,
        icon_paths,
        rows_cache: None,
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
    };
    println!("matcha-shell-ui: {} apps, dock {} items, fonts {}",
             app.apps.len(), app.dock_apps.len(), app.text.font_report().summary());
    app.make_surface(&qh, Kind::Bar);
    app.make_surface(&qh, Kind::Dock);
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
    let rows = launcher_rows(&apps, "", &icon_paths);
    let rows = if rows.len() < 4 { proof_launcher_rows() } else { rows };
    let favs = favorites(&apps, &icon_paths);
    let favs = if favs.len() < 4 { proof_favorites() } else { favs };
    let mut l = launcher_live(&rows, 0, &favs, true, false, "", "Open", Some("Mod+K"));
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
    scene.quads.extend(overlay.quads);
    scene.texts.extend(overlay.texts);
    scene.icons.extend(overlay.icons);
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
    // Vicinae/Raycast page family proofs (unified page specs).
    for (name, title, rows_data, action) in [
        ("proof-page-emoji.png", "Emoji & Symbols", vec![("🍵  teacup", "matcha tea green", "emoji"), ("🔥  fire", "hot flame lit", "emoji"), ("🌿  herb", "leaf plant green", "emoji"), ("✨  sparkles", "star shine", "emoji")], "Paste"),
        ("proof-page-snippets.png", "Snippets", vec![("Email signature", "Brayan Quinonez · UNM Geography", "snippet"), ("Meeting notes", "{date} · {cursor}", "snippet"), ("Address", "Albuquerque, NM", "snippet")], "Paste Snippet"),
        ("proof-page-quicklinks.png", "Quicklinks", vec![("Search GitHub", "github.com/search?q={query}", "quicklink"), ("UNM Learn", "learn.unm.edu", "quicklink"), ("Maps", "maps · {query}", "quicklink")], "Open Link"),
        ("proof-page-windows.png", "Switch Windows", vec![("Ghostty", "matcha-shell · workspace 2", "window"), ("Ardia", "Raycast manual · workspace 1", "window"), ("Zed", "scene.rs · workspace 2", "window")], "Focus Window"),
        ("proof-page-extensions.png", "Extensions", vec![("Clipboard History", "alias clip · Mod+V", "command"), ("Emoji & Symbols", "alias emoji", "command"), ("Calculator", "root search", "command"), ("Switch Windows", "alias win", "command")], "Configure"),
    ] {
        let rows: Vec<LauncherRow> = rows_data.iter().map(|(t, sub, icon)| {
            let mut r = LauncherRow::new(*t, *sub, owned_icon(&format!("launcher-{icon}.svg")));
            r.kind = title.into(); r
        }).collect();
        let scene = launcher_live(&rows, 0, &[], false, false, title, action, Some("Mod+K"));
        write(name, &scene, 1.0, &mut icons, &mut text);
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
    let bar_tray = adapt_bar_tray(&tray_items, &roots, icons, &mut tracker, 2.0);
    let mut width_cache = BarWidthCache::default();
    let content = build_bar_content(
        "Files",
        "Thu Dec 24  10:12 PM",
        bar_tray,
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
