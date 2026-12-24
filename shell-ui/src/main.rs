//! Matcha Shell layer-shell UI process.
//! Surfaces: matcha-bar (clear, exclusive 32), matcha-dock (frosted 0.88,
//! magnification 1.4, smart auto-hide trigger), matcha-launcher and
//! matcha-clipboard (exclusive keyboard, created on show).
//! Presentation is wgpu swapchain directly on each layer surface
//! (transparent clear, frame-callback paced, dirty-only), replacing
//! the wl_shm CPU raster that lagged in the nested test. wl_shm stays
//! as a logged fallback only if no wgpu adapter/surface is available.
//! Daemon owns panel state: Umbriel binds call `matcha-shell msg ...`,
//! this process polls daemon status and shows/hides to match.

use matcha_launcher::desktop::{scan_apps, DesktopApp};
use matcha_launcher::{fuzzy_score, IconRef};
use matcha_render::icons::IconCache;
use matcha_render::scene::*;
use matcha_render::text::TextEngine;
use matcha_render::gpu::{GpuRenderer, PresentOutcome, PresentTarget};
use matcha_render::{cpu, Surface};
use matcha_shell_ui::{Panel, ShellState};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer,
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
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
    Connection, Proxy, QueueHandle,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind { Bar, Dock, Launcher, Clipboard }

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
    frame_pending: bool,
    last_present: Instant,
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
    last_poll: Instant,
    last_dock: Instant,
    dock_hide_at: Option<Instant>,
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

fn running_comms() -> HashMap<String, u32> {
    let mut map: HashMap<String, u32> = HashMap::new();
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().chars().all(|c| c.is_ascii_digit()) {
                if let Ok(comm) = std::fs::read_to_string(e.path().join("comm")) {
                    *map.entry(comm.trim().to_lowercase()).or_default() += 1;
                }
            }
        }
    }
    map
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

/// Pinned always + running appended + minimized separator + Trash last.
fn build_dock(apps: &[DesktopApp]) -> Vec<DockApp> {
    let comms = running_comms();
    let by_id: HashMap<&str, &DesktopApp> = apps.iter().map(|a| (a.id.as_str(), a)).collect();
    let mut pinned = Vec::new();
    for id in PINNED_DESKTOP_IDS {
        if let Some(app) = by_id.get(id) {
            let base = exec_base(&app.exec);
            let wins = comms.get(&base).copied().unwrap_or(0)
                .max(comms.get(&app.name.to_lowercase()).copied().unwrap_or(0));
            let mut d = DockApp::new(&app.name, icon_path(&app.icon, &app.name), wins > 0);
            d.action = app.id.clone();
            d.windows = if wins > 0 { 1 } else { 0 };
            d.tooltip = Some(app.name.clone());
            pinned.push(d);
        }
    }
    let pinned_ids: HashSet<&str> = PINNED_DESKTOP_IDS.iter().copied().collect();
    let mut running = Vec::new();
    let mut seen_base: HashSet<String> = HashSet::new();
    for app in apps {
        if pinned_ids.contains(app.id.as_str()) { continue; }
        let base = exec_base(&app.exec);
        if base.len() < 3 || base == "noctalia" || base.starts_with("matcha-") { continue; }
        if !seen_base.insert(base.clone()) { continue; }
        if let Some(&wins) = comms.get(&base) {
            let mut d = DockApp::new(&app.name, icon_path(&app.icon, &app.name), true);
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

fn launcher_rows(apps: &[DesktopApp], query: &str) -> Vec<LauncherRow> {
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
            icon_path(&a.icon, &a.name));
        r.action = a.id.clone();
        r
    }).collect()
}

fn favorites(apps: &[DesktopApp]) -> Vec<(String, PathBuf)> {
    let by_id: HashMap<&str, &DesktopApp> = apps.iter().map(|a| (a.id.as_str(), a)).collect();
    PINNED_DESKTOP_IDS.iter().filter_map(|id| by_id.get(id))
        .take(6).map(|a| (a.name.clone(), icon_path(&a.icon, &a.name))).collect()
}

impl App {
    fn scene_for(&self, kind: Kind, width: u32) -> Surface {
        match kind {
            Kind::Bar => menu_bar_live(width as f32, false, self.solid, "Files", &self.clock),
            Kind::Dock => dock(&self.dock_apps, self.state.dock_pointer,
                               self.state.dock_visible, false, self.solid),
            Kind::Launcher => {
                let rows = launcher_rows(&self.apps, &self.state.query);
                let favs = if self.state.query.is_empty() {
                    favorites(&self.apps)
                } else { Vec::new() };
                launcher_live(&rows, self.state.selected, &favs,
                              self.state.query.is_empty(), self.solid, &self.state.query,
                              "Open", self.state.modk_label())
            }
            Kind::Clipboard => clipboard(&self.clipboard, self.state.selected, self.solid),
        }
    }

    fn make_surface(&mut self, qh: &QueueHandle<Self>, kind: Kind) {
        if self.surfaces.iter().any(|s| s.kind == kind) { return; }
        let surface = self.compositor.create_surface(qh);
        let (ns, layer) = match kind {
            Kind::Bar => ("matcha-bar", Layer::Top),
            Kind::Dock => ("matcha-dock", Layer::Top),
            Kind::Launcher => ("matcha-launcher", Layer::Overlay),
            Kind::Clipboard => ("matcha-clipboard", Layer::Overlay),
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
            Kind::Launcher | Kind::Clipboard => {
                ls.set_anchor(Anchor::TOP);
                ls.set_margin(110, 0, 0, 0);
                ls.set_exclusive_zone(-1);
                ls.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
                (LAUNCHER_W as u32, LAUNCHER_H as u32)
            }
        };
        ls.set_size(w, h);
        ls.commit();
        // wgpu swapchain on this wl_surface; first surface also picks
        // the adapter (compatible-surface guarantee). SHM pool is only
        // allocated if GPU presentation is unavailable.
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
            Some(SlotPool::new(1920 * 600 * 4, &self.shm).expect("shm pool"))
        } else { None };
        self.surfaces.push(Surf { kind, target, layer: ls, pool, width: w.max(1),
                                  height: h, configured: false, dirty: true, scale: 1,
                                  frame_pending: false,
                                  last_present: Instant::now() - Duration::from_secs(1) });
    }

    fn drop_surface(&mut self, kind: Kind) {
        self.surfaces.retain(|s| s.kind != kind);
    }

    fn sync_panels(&mut self, qh: &QueueHandle<Self>) {
        match self.state.panel {
            Panel::Launcher => { self.drop_surface(Kind::Clipboard); self.make_surface(qh, Kind::Launcher); }
            Panel::Clipboard => { self.drop_surface(Kind::Launcher); self.make_surface(qh, Kind::Clipboard); }
            Panel::None => { self.drop_surface(Kind::Launcher); self.drop_surface(Kind::Clipboard); }
        }
        for s in &mut self.surfaces {
            if matches!(s.kind, Kind::Launcher | Kind::Clipboard) { s.dirty = true; }
        }
    }

    fn daemon(&self, args: &[&str]) -> Option<Vec<String>> {
        let path = matcha_daemon_ipc::socket_path(None).ok()?;
        matcha_daemon_ipc::client(&path, args).ok()
    }

    fn poll_daemon(&mut self, qh: &QueueHandle<Self>) {
        if self.last_poll.elapsed() < Duration::from_millis(250) { return; }
        self.last_poll = Instant::now();
        if let Some(fields) = self.daemon(&["status"]) {
            let get = |k: &str| fields.iter().find(|f| f.starts_with(k))
                .map(|f| f.ends_with("=1")).unwrap_or(false);
            let want = if get("launcher=") { Panel::Launcher }
                else if get("clipboard_panel=") { Panel::Clipboard }
                else { Panel::None };
            if want != self.state.panel {
                self.state.set_panel(want);
                if want == Panel::Clipboard { self.refresh_clipboard(); }
                self.sync_panels(qh);
            }
        }
        if let Ok(out) = Command::new("date").arg("+%a %b %-d  %-I:%M %p").output() {
            let c = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if c != self.clock {
                self.clock = c;
                for s in &mut self.surfaces { if s.kind == Kind::Bar { s.dirty = true; } }
            }
        }
        if self.last_dock.elapsed() > Duration::from_secs(3) {
            self.last_dock = Instant::now();
            let fresh = build_dock(&self.apps);
            let sig = |d: &[DockApp]| d.iter().map(|a| format!("{}:{}:{}:{:?}", a.action, a.running, a.windows, a.tooltip)).collect::<Vec<_>>();
            if sig(&fresh) != sig(&self.dock_apps) {
                self.dock_apps = fresh;
                self.resize_dock();
            }
        }
        if let Some(at) = self.dock_hide_at {
            if Instant::now() >= at && self.state.dock_pointer.is_none() {
                self.state.dock_visible = false;
                self.dock_hide_at = None;
                self.resize_dock();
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
        let (kind, width, scale) = {
            let s = &self.surfaces[idx];
            (s.kind, s.width, s.scale.max(1) as f32)
        };
        let scene = self.scene_for(kind, width);
        if self.surfaces[idx].target.is_some() && self.gpu.is_some() {
            for e in cpu::prewarm_surface(&scene, scale, &mut self.icons) {
                eprintln!("icon: {e}");
            }
            let surf = &mut self.surfaces[idx];
            let wl = surf.layer.wl_surface().clone();
            if let Ok(region) = Region::new(&self.compositor) {
                for r in &scene.input_regions {
                    region.add(r.x as i32, r.y as i32, r.w as i32, r.h as i32);
                }
                wl.set_input_region(Some(region.wl_region()));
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
                    // Keep dirty; frame callback (or the 8ms retry
                    // throttle in draw_dirty) re-drives it.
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
                            s.pool = SlotPool::new(1920 * 600 * 4, &self.shm).ok();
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
        let img = cpu::render_transparent(&scene, scale, &mut self.icons, &mut self.text);
        let surf = &mut self.surfaces[idx];
        let (bw, bh) = (img.w as i32, img.h as i32);
        let Some(pool) = surf.pool.as_mut() else { return };
        let Ok((buffer, canvas)) = pool.create_buffer(bw, bh, bw * 4, wl_shm::Format::Argb8888)
        else { return };
        for (dst, src) in canvas.chunks_exact_mut(4).zip(img.rgba.chunks_exact(4)) {
            let a = src[3] as u32;
            dst[0] = (src[2] as u32 * a / 255) as u8;
            dst[1] = (src[1] as u32 * a / 255) as u8;
            dst[2] = (src[0] as u32 * a / 255) as u8;
            dst[3] = src[3];
        }
        let wl = surf.layer.wl_surface();
        if let Ok(region) = Region::new(&self.compositor) {
            for r in &scene.input_regions {
                region.add(r.x as i32, r.y as i32, r.w as i32, r.h as i32);
            }
            wl.set_input_region(Some(region.wl_region()));
        }
        let _ = surf.layer.set_buffer_scale(scale as u32);
        wl.damage_buffer(0, 0, bw, bh);
        wl.frame(qh, wl.clone());
        if buffer.attach_to(wl).is_ok() {
            surf.layer.commit();
        }
        surf.dirty = false;
    }

    fn draw_dirty(&mut self, qh: &QueueHandle<Self>) {
        for i in 0..self.surfaces.len() {
            let s = &self.surfaces[i];
            // Dirty-only, frame-callback paced: zero idle redraws,
            // hover magnification capped at display refresh.
            let retry = s.frame_pending
                && s.last_present.elapsed() > Duration::from_millis(50);
            if s.configured && s.dirty && (!s.frame_pending || retry) {
                self.surfaces[i].frame_pending = false;
                self.draw(i, qh);
            }
        }
    }

    fn activate_selected(&mut self, qh: &QueueHandle<Self>) {
        match self.state.panel {
            Panel::Launcher => {
                let rows = launcher_rows(&self.apps, &self.state.query);
                if let Some(row) = rows.get(self.state.selected) {
                    if let Some(app) = self.apps.iter().find(|a| a.id == row.action) {
                        let mut parts = app.exec.split_whitespace();
                        if let Some(cmd) = parts.next() {
                            let _ = Command::new(cmd).args(parts).spawn();
                        }
                    }
                }
                let _ = self.daemon(&["launcher", "hide"]);
                self.state.set_panel(Panel::None);
                self.sync_panels(qh);
            }
            Panel::Clipboard => {
                let _ = self.daemon(&["clipboard", "hide"]);
                self.state.set_panel(Panel::None);
                self.sync_panels(qh);
            }
            Panel::None => {}
        }
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>,
                            surface: &wl_surface::WlSurface, factor: i32) {
        for s in &mut self.surfaces {
            if s.layer.wl_surface() == surface { s.scale = factor; s.dirty = true; }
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
        self.surfaces.retain(|s| &s.layer != layer);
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
        let len = match self.state.panel {
            Panel::Launcher => launcher_rows(&self.apps, &self.state.query).len(),
            Panel::Clipboard => self.clipboard.len(),
            Panel::None => 0,
        };
        if self.mods.logo && event.keysym == Keysym::k {
            self.state.modk_used = true;
            for s in &mut self.surfaces {
                if matches!(s.kind, Kind::Launcher | Kind::Clipboard) { s.dirty = true; }
            }
            self.draw_dirty(qh);
            return;
        }
        match event.keysym {
            Keysym::Escape => {
                let verb = match self.state.panel {
                    Panel::Launcher => "launcher", Panel::Clipboard => "clipboard",
                    Panel::None => return,
                };
                let _ = self.daemon(&[verb, "hide"]);
                self.state.set_panel(Panel::None);
                self.sync_panels(qh);
            }
            Keysym::Down => { self.state.move_selection(1, len); }
            Keysym::Up => { self.state.move_selection(-1, len); }
            Keysym::Return | Keysym::KP_Enter => { self.activate_selected(qh); return; }
            Keysym::BackSpace => { self.state.query.pop(); self.state.selected = 0; }
            _ => {
                if let Some(text) = &event.utf8 {
                    if !self.mods.ctrl && !self.mods.alt && !self.mods.logo
                        && text.chars().all(|c| !c.is_control()) {
                        self.state.query.push_str(text);
                        self.state.selected = 0;
                    }
                }
            }
        }
        for s in &mut self.surfaces {
            if matches!(s.kind, Kind::Launcher | Kind::Clipboard) { s.dirty = true; }
        }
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
            let kind = self.surfaces.iter()
                .find(|s| s.layer.wl_surface() == &event.surface).map(|s| s.kind);
            let Some(kind) = kind else { continue };
            match event.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    if kind == Kind::Dock {
                        self.state.dock_pointer = Some(event.position.0 as f32);
                        self.dock_hide_at = None;
                        if !self.state.dock_visible {
                            self.state.dock_visible = true;
                            self.resize_dock();
                        }
                        for s in &mut self.surfaces { if s.kind == Kind::Dock { s.dirty = true; } }
                    }
                }
                PointerEventKind::Leave { .. } => {
                    if kind == Kind::Dock {
                        self.state.dock_pointer = None;
                        self.dock_hide_at = Some(Instant::now() + Duration::from_millis(700));
                        for s in &mut self.surfaces { if s.kind == Kind::Dock { s.dirty = true; } }
                    }
                }
                PointerEventKind::Press { button, .. } if button == 0x110 => {
                    if kind == Kind::Dock {
                        if let Some(i) = dock_hit(&self.dock_apps,
                                                  event.position.0 as f32,
                                                  event.position.1 as f32) {
                            let action = self.dock_apps[i].action.clone();
                            if action == "trash" {
                                let _ = Command::new("xdg-open").arg("trash:///").spawn();
                            } else if let Some(app) =
                                self.apps.iter().find(|a| a.id == action) {
                                let mut parts = app.exec.split_whitespace();
                                if let Some(cmd) = parts.next() {
                                    let _ = Command::new(cmd).args(parts).spawn();
                                }
                            }
                        }
                    } else if kind == Kind::Launcher {
                        let y = event.position.1 as f32;
                        let top = if self.state.query.is_empty() { 212.0 } else { 110.0 };
                        if y >= top {
                            let idx = ((y - top) / 54.0) as usize;
                            if idx < launcher_rows(&self.apps, &self.state.query).len() {
                                self.state.selected = idx;
                                self.activate_selected(qh);
                                return;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        self.draw_dirty(qh);
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm { &mut self.shm }
}

delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_seat!(App);
delegate_keyboard!(App);
delegate_pointer!(App);
delegate_layer!(App);
delegate_registry!(App);
impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState { &mut self.registry_state }
    registry_handlers![OutputState, SeatState];
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--proof") {
        proof();
        return;
    }
    let conn = Connection::connect_to_env().expect("wayland connect");
    let (globals, mut event_queue) = registry_queue_init(&conn).expect("registry");
    let qh = event_queue.handle();
    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor");
    let layer_shell = LayerShell::bind(&globals, &qh).expect("zwlr_layer_shell_v1");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm");
    let apps = scan_apps(&app_dirs());
    let solid = matcha_settings::config::Config::load(
        &matcha_settings::config::default_path())
        .map(|c| c.solid_background).unwrap_or(false);
    let dock_apps = build_dock(&apps);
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
        last_poll: Instant::now() - Duration::from_secs(1),
        last_dock: Instant::now(),
        dock_hide_at: None,
    };
    println!("matcha-shell-ui: {} apps, dock {} items, fonts {}",
             app.apps.len(), app.dock_apps.len(), app.text.font_report().summary());
    app.make_surface(&qh, Kind::Bar);
    app.make_surface(&qh, Kind::Dock);
    loop {
        event_queue.flush().ok();
        if let Some(guard) = event_queue.prepare_read() {
            use std::os::fd::AsRawFd;
            let fd = guard.connection_fd().as_raw_fd();
            let mut pfd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
            let rc = unsafe { libc::poll(&mut pfd, 1, 200) };
            if rc > 0 && pfd.revents & libc::POLLIN != 0 {
                let _ = guard.read();
            } else {
                drop(guard);
            }
        }
        event_queue.dispatch_pending(&mut app).expect("dispatch");
        app.poll_daemon(&qh);
        app.draw_dirty(&qh);
        if app.exit { break; }
    }
}

/// Offscreen proof composite 2400x1500: bar + launcher + dock with
/// pinned/running/badge/trash, plus clipboard. No wayland needed.
fn proof() {
    let apps = scan_apps(&app_dirs());
    let mut dock_apps = build_dock(&apps);
    if let Some(d) = dock_apps.iter_mut().find(|d| d.name == "Ardia") {
        d.badge = Some(2); d.running = true; d.windows = 2;
    }
    let mut text = TextEngine::new();
    let mut icons = IconCache::default();
    println!("proof: {} apps dock={:?} fonts {}",
             apps.len(),
             dock_apps.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(),
             text.font_report().summary());
    let (w, h) = (2400.0f32, 1500.0f32);
    let mut s = Surface { logical_size: (w, h), ..Default::default() };
    s.quads.push(matcha_render::Quad::new(
        matcha_render::Rect::new(0.0, 0.0, w, h), 0.0,
        matcha_render::Color::hex(0x2e3b33, 1.0), matcha_render::QuadKind::Solid));
    let bar = menu_bar_live(w, false, false, "Files", "Thu Dec 24  1:15 AM");
    s.quads.extend(bar.quads); s.texts.extend(bar.texts); s.icons.extend(bar.icons);
    let rows = launcher_rows(&apps, "");
    let favs = favorites(&apps);
    let mut l = launcher_live(&rows, 0, &favs, true, false, "", "Open", Some("Mod+K"));
    l.offset((w - LAUNCHER_W) / 2.0, 90.0);
    s.quads.extend(l.quads); s.texts.extend(l.texts); s.icons.extend(l.icons);
    let mut d = dock(&dock_apps, Some(dock_width(&dock_apps) / 2.0), true, false, false);
    d.offset((w - d.logical_size.0) / 2.0, h - 24.0 - d.logical_size.1);
    s.quads.extend(d.quads); s.texts.extend(d.texts); s.icons.extend(d.icons);
    for e in cpu::prewarm_surface(&s, 1.0, &mut icons) { eprintln!("icon: {e}"); }
    let img = cpu::render_transparent(&s, 1.0, &mut icons, &mut text);
    img.write_png(std::path::Path::new("proof-layer-ui.png")).expect("write proof");
    let c = clipboard(&[("hello from clipboard".into(), true),
                        ("2 x 2 = 4".into(), false)], 0, false);
    for e in cpu::prewarm_surface(&c, 1.5, &mut icons) { eprintln!("icon: {e}"); }
    let img = cpu::render(&c, 1.5, &mut icons, &mut text);
    img.write_png(std::path::Path::new("proof-clipboard.png")).expect("write clipboard");
    println!("proof written proof-layer-ui.png proof-clipboard.png");
}
