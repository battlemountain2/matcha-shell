//! Daemon state: one exclusive panel, dock, clipboard, notifications,
//! control-center tiles, wallpaper picker, revision counter.
//!
//! Panel exclusivity is structural: `panel` holds at most one name, so
//! opening any surface closes the rest (launcher/clipboard included).
//! Every mutation bumps `revision`; subscribers (shell-ui) wait on it
//! instead of polling `status`. Named visibility in `status_fields`
//! is the contract shell-ui renders from.

use crate::error;
use matcha_settings_ui::{registry, wallpaper, Picker};
use surfaces_core::control_center::{ControlCenter, KeyboardState, NetworkState, Tile};
use surfaces_core::notifications::{Action, CloseReason, FreedesktopPost, NotificationCenter, Presentation};
use surfaces_core::osd::{OsdKind, OsdState};
use surfaces_core::system_controls::{ControlError, Controls, RadioOp, RadioState};

/// Mutually exclusive panel group. Dock/menu bar are chrome, not panels.
pub const PANELS: [&str; 10] = [
    "launcher", "clipboard", "control-center", "notifications",
    "wallpaper", "app-grid", "settings", "overview", "lock", "session",
];
const VIS: &str = "toggle|show|hide|status";
pub const COMMANDS: &[(&str, &str, &str, &str)] = &[
    ("ping", "", "Check connectivity", ""),
    ("status", "", "Show daemon state and revision", ""),
    ("help", "", "List commands", ""),
    ("commands", "list", "List actions", "Mod+K"),
    ("launcher", VIS, "Control launcher", "Mod+Space"),
    ("clipboard", "toggle|show|hide|status|list [OFFSET] [LIMIT]|limit [N]|add TEXT|add-image PATH MIME W H BYTES|pin ID|unpin ID|remove ID|clear", "Manage history (text + images)", "Super/Mod+V"),
    ("control-center", "toggle|show|hide|status|snapshot|tile TILE on|off|toggle|brightness PCT|volume PCT|mute on|off|toggle|keyboard cycle|PCT|localsend launch|status", "Control settings panel + real system controls", ""),
    ("notifications", "toggle|show|hide|status|clear|post TEXT|list [LIMIT]|list-rich [LIMIT]|banners|action ID KEY|dismiss ID|dnd on|off|toggle", "Manage notifications (freedesktop D-Bus fed)", ""),
    ("wallpaper", "toggle|show|hide|status|next|set ID_OR_PATH|list|tint", "Control wallpaper", ""),
    ("dock", VIS, "Control dock", ""),
    ("lock", "[toggle|show|hide|status]", "Delegate lock (no unlock verb, ever)", ""),
    ("files", "open", "Delegate Files", "Mod+E"),
    ("calculator", "query EXPR", "Calculate expression", ""),
    ("translate", "en-es|es-en TEXT", "Translate offline (stub)", ""),
    ("panel-toggle", "PANEL", "Toggle panel", ""),
    ("panel-show", "PANEL", "Show panel", ""),
    ("panel-hide", "PANEL", "Hide panel", ""),
    ("dock-toggle", "", "Toggle dock", ""),
    ("dock-show", "", "Show dock", ""),
    ("dock-hide", "", "Hide dock", ""),
    ("wallpaper-next", "", "Advance wallpaper", ""),
    ("settings", "toggle|show|hide|status|open [PAGE]|search QUERY", "Open Settings", ""),
    ("app-grid", VIS, "App grid from the dock launcher button", ""),
    ("overview", "toggle|show|hide|status|workspace N", "Workspace overview (Umbriel)", ""),
    ("session", VIS, "Session/power menu (lock, sleep, log out, restart, shut down)", ""),
    ("screenshot", "toggle|show|hide|status", "Screenshot UI (region/full/window, copy/save)", "Print"),
    ("osd", "show KIND PCT|hide [SEQ]|status", "Level capsule overlay (volume|muted|brightness|keyboard); auto-shows on media-key control verbs", ""),
    ("subscribe", "[SINCE_REVISION]", "Stream status events on revision change", ""),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ControlsKnown {
    brightness: bool,
    volume: bool,
    muted: bool,
    wifi: bool,
    bluetooth: bool,
    dark: bool,
    keyboard: bool,
    localsend: bool,
}

pub struct State {
    panel: Option<&'static str>,
    dock: bool,
    revision: u64,
    cc: ControlCenter,
    known: ControlsKnown,
    nc: NotificationCenter,
    picker: Picker,
    wallpaper_path: Option<String>,
    wallpaper_counter: u64,
    workspace: u32,
    controls: Controls,
    serial: u64,
    history: Vec<Entry>,
    clipboard_limit: usize,
    osd: Option<OsdState>,
    osd_seq: u64,
    notif_signals: Vec<NotifSignal>,
    screenshot: bool,
}

/// Outbound freedesktop signals queued for the D-Bus service thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotifSignal {
    Closed { id: u64, reason: CloseReason },
    Action { id: u64, key: String },
}
impl Default for State {
    fn default() -> Self {
        Self {
            panel: None, dock: true, revision: 0,
            cc: ControlCenter::default(), known: ControlsKnown::default(),
            nc: NotificationCenter::new(),
            picker: Picker::default(), wallpaper_path: None, controls: Controls::dry_run(),
            wallpaper_counter: 0, workspace: 1, serial: 0, history: Vec::new(), osd: None, osd_seq: 0, notif_signals: Vec::new(), screenshot: false,
            clipboard_limit: std::env::var("MATCHA_CLIPBOARD_LIMIT").ok().and_then(|v| v.parse().ok()).filter(|n| (10..=1000).contains(n)).unwrap_or(100),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ImageEntry {
    pub path: String,
    pub mime: String,
    pub w: u32,
    pub h: u32,
    pub bytes: u64,
}
struct Entry {
    id: u64,
    pinned: bool,
    text: String,
    image: Option<ImageEntry>,
}
impl Entry {
    fn text(id: u64, text: String) -> Self {
        Self { id, pinned: false, text, image: None }
    }
}
fn delete_clip_image(e: &Entry) {
    // Only ever delete files inside Matcha's own clipboard cache.
    if let Some(img) = &e.image {
        if img.path.contains("/matcha/clipboard/") {
            let _ = std::fs::remove_file(&img.path);
        }
    }
}
/// Percent-encode one rich-list subfield (tab/semicolon/equals safe).
pub fn rich_enc(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '%' => out.push_str("%25"),
            '\t' => out.push_str("%09"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            ';' => out.push_str("%3B"),
            '=' => out.push_str("%3D"),
            _ => out.push(c),
        }
    }
    out
}
fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64).unwrap_or(0)
}
type Failure = (&'static str, String);
type Reply = Result<Vec<String>, Failure>;
fn bad() -> Failure { ("E_BAD_ARGS", "invalid arguments".into()) }
fn missing() -> Failure { ("E_NOT_FOUND", "entry not found".into()) }
fn control_err(e: ControlError) -> Failure { ("E_CONTROL", e.to_string()) }

fn one(value: impl ToString) -> Reply {
    Ok(vec![value.to_string()])
}

fn increment(n: &mut u64) -> Result<u64, Failure> {
    *n = n.checked_add(1).ok_or(("E_INTERNAL", "counter exhausted".into()))?;
    Ok(*n)
}

fn number(s: &str) -> Option<u64> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok()).flatten()
}

fn text_ok(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.len() <= max && !s.chars().any(|c| c.is_control())
}

pub fn rich_notification(n: &surfaces_core::notifications::Notification) -> String {
    let actions = n.fd_actions.iter()
        .map(|a| format!("{}={}", rich_enc(&a.key), rich_enc(&a.label)))
        .collect::<Vec<_>>().join(";");
    [
        n.id.to_string(), rich_enc(&n.app), rich_enc(&n.title),
        rich_enc(&n.body), rich_enc(&n.app_icon),
        n.urgency.label().to_string(), n.arrived_at.to_string(),
        n.expires_after.map(|v| v.to_string()).unwrap_or_else(|| "-1".into()),
        actions, rich_enc(&n.category),
    ].join("\t")
}
fn tile_named(name: &str) -> Option<Tile> {
    match name {
        "wifi" | "wi-fi" => Some(Tile::Wifi),
        "bluetooth" => Some(Tile::Bluetooth),
        "focus" | "dnd" => Some(Tile::Focus),
        "dark" => Some(Tile::Dark),
        "airplane" => Some(Tile::Airplane),
        _ => None,
    }
}
fn tile_name(tile: Tile) -> &'static str {
    match tile {
        Tile::Wifi => "wifi",
        Tile::Bluetooth => "bluetooth",
        Tile::Focus => "focus",
        Tile::Dark => "dark",
        Tile::Airplane => "airplane",
    }
}

fn percent(s: &str) -> Option<f32> {
    let n: f32 = s.parse().ok()?;
    (n.is_finite() && (0.0..=100.0).contains(&n)).then_some(n / 100.0)
}

fn opt_bool_field(v: Option<bool>) -> &'static str {
    match v {
        Some(true) => "1",
        Some(false) => "0",
        None => "unknown",
    }
}

impl State {
    /// Inject controls (tests use a mock runner; production uses
    /// `from_env`, live only under MATCHA_CONTROLS=live).
    pub fn with_controls(mut self, controls: Controls) -> Self {
        self.controls = controls;
        self
    }
    pub fn from_env() -> Self {
        Self::default().with_controls(Controls::from_env())
    }
    pub fn revision(&self) -> u64 { self.revision }

    /// Pull live system state into the model (panel show / snapshot).
    /// Failed probes clear their `known` flag instead of masquerading as
    /// fresh readings; returns true on change.
    fn refresh_controls(&mut self) -> bool {
        let before = self.status_fields();
        let snap = self.controls.snapshot();
        if let Some(b) = snap.brightness { self.cc.brightness = b; }
        self.known.brightness = snap.brightness.is_some();
        if let Some(v) = snap.volume { self.cc.volume = v; }
        self.known.volume = snap.volume.is_some();
        if let Some(m) = snap.muted { self.cc.muted = m; }
        self.known.muted = snap.muted.is_some();
        // Under airplane the radios read off; that must not overwrite
        // the remembered pre-airplane states restored on exit.
        if !self.cc.airplane {
            if let Some(w) = snap.wifi { self.cc.wifi = w; }
            if let Some(b) = snap.bluetooth { self.cc.bluetooth = b; }
        }
        self.cc.network_state = snap.network_state;
        self.known.wifi = snap.wifi.is_some();
        self.known.bluetooth = snap.bluetooth.is_some();
        if let Some(d) = snap.dark { self.cc.dark = d; }
        self.known.dark = snap.dark.is_some();
        if let Some(k) = snap.keyboard {
            self.cc.keyboard_backlight = Some(k);
            self.cc.keyboard_state = KeyboardState::Known;
            self.known.keyboard = true;
        } else if snap.keyboard_absent {
            self.cc.keyboard_backlight = None;
            self.cc.keyboard_state = KeyboardState::Absent;
            self.known.keyboard = true;
        } else {
            self.cc.keyboard_backlight = None;
            self.cc.keyboard_state = KeyboardState::Unknown;
            self.known.keyboard = false;
        }
        if snap.localsend_known {
            self.cc.localsend_available = snap.localsend_available;
        }
        self.known.localsend = snap.localsend_known;
        self.status_fields() != before
    }
    fn bump(&mut self) { self.revision = self.revision.wrapping_add(1); }

    fn panel_visible(&self, name: &str) -> bool { self.panel == Some(name) }

    /// Named visibility + counts. This exact field set is what
    /// `status`, the subscribe snapshot, and every subscribe event carry.
    pub fn status_fields(&self) -> Vec<String> {
        let vis = |name: &str| self.panel_visible(name) as u8;
        vec![
            "protocol=1".into(),
            format!("revision={}", self.revision),
            format!("panel={}", self.panel.unwrap_or("none")),
            format!("panels={}", self.panel.is_some() as u8),
            format!("launcher={}", vis("launcher")),
            format!("clipboard_panel={}", vis("clipboard")),
            format!("control_center={}", vis("control-center")),
            format!("notifications_panel={}", vis("notifications")),
            format!("wallpaper_panel={}", vis("wallpaper")),
            format!("app_grid={}", vis("app-grid")),
            format!("settings_panel={}", vis("settings")),
            format!("overview={}", vis("overview")),
            format!("lock_panel={}", vis("lock")),
            format!("session_panel={}", vis("session")),
            format!("osd={}", self.osd.map(|o| o.field()).unwrap_or_else(|| "none".into())),
            format!("dock={}", self.dock as u8),
            format!("clipboard={}", self.history.len()),
            format!("notifications={}", self.nc.count()),
            format!("banners={}", self.nc.banners(now_secs()).len()),
            format!("banner_ids={}", self.nc.banners(now_secs()).iter()
                .map(|n| n.id.to_string()).collect::<Vec<_>>().join(",")),
            format!("dnd={}", self.nc.do_not_disturb as u8),
            format!("screenshot={}", self.screenshot as u8),
            format!("wallpaper={}", self.wallpaper_counter),
            format!("wallpaper_current={}",
                    self.wallpaper_path.as_deref().unwrap_or(self.picker.applied)),
            format!("accent={}", self.picker.palette().accent.hex()),
            format!("workspace={}", self.workspace),
            format!("tile_wifi={}", self.cc.is_on(Tile::Wifi) as u8),
            format!("tile_bluetooth={}", self.cc.is_on(Tile::Bluetooth) as u8),
            format!("tile_focus={}", self.cc.is_on(Tile::Focus) as u8),
            format!("tile_dark={}", self.cc.is_on(Tile::Dark) as u8),
            format!("tile_airplane={}", self.cc.is_on(Tile::Airplane) as u8),
            format!("airplane_wifi_before={}", opt_bool_field(self.cc.remembered_radios().0)),
            format!("airplane_bluetooth_before={}", opt_bool_field(self.cc.remembered_radios().1)),
            format!("brightness={}", (self.cc.brightness * 100.0).round() as i32),
            format!("brightness_known={}", self.known.brightness as u8),
            format!("volume={}", (self.cc.volume * 100.0).round() as i32),
            format!("volume_known={}", self.known.volume as u8),
            format!("muted={}", self.cc.muted as u8),
            format!("muted_known={}", self.known.muted as u8),
            format!("wifi_known={}", self.known.wifi as u8),
            format!("network_state={}", match self.cc.network_state {
                NetworkState::Unknown => "unknown",
                NetworkState::WifiConnected => "wifi_connected",
                NetworkState::WifiDisconnected => "wifi_disconnected",
                NetworkState::Ethernet => "ethernet",
                NetworkState::Off => "off",
                NetworkState::Unavailable => "unavailable",
            }),
            format!("bluetooth_known={}", self.known.bluetooth as u8),
            format!("dark_known={}", self.known.dark as u8),
            format!("keyboard={}", self.cc.keyboard_backlight
                .map(|v| ((v * 100.0).round() as i32).to_string())
                .unwrap_or_else(|| "unknown".into())),
            format!("keyboard_known={}", self.known.keyboard as u8),
            format!("keyboard_state={}", match self.cc.keyboard_state {
                KeyboardState::Unknown => "unknown",
                KeyboardState::Absent => "absent",
                KeyboardState::Known => "known",
            }),
            format!("localsend={}", self.cc.localsend_available as u8),
            format!("localsend_known={}", self.known.localsend as u8),
            format!("controls_live={}", self.controls.is_live() as u8),
        ]
    }

    /// Freedesktop Notify ingest (D-Bus thread). Bumps revision so
    /// shell-ui wakes and shows the banner surface.
    pub fn ingest_freedesktop(&mut self, post: FreedesktopPost) -> (u64, Presentation) {
        let out = self.nc.post_freedesktop(post, now_secs());
        self.bump();
        out
    }
    pub fn close_notification(&mut self, id: u64, reason: CloseReason) -> bool {
        if self.nc.remove(id).is_some() {
            self.notif_signals.push(NotifSignal::Closed { id, reason });
            self.bump();
            true
        } else { false }
    }
    pub fn invoke_notification_action(&mut self, id: u64, key: &str) -> bool {
        let resident = self.nc.items().iter().find(|n| n.id == id)
            .map(|n| n.resident).unwrap_or(false);
        if !self.nc.invoke_fd_action(id, key) { return false; }
        self.notif_signals.push(NotifSignal::Action { id, key: key.to_string() });
        if !resident {
            self.notif_signals.push(NotifSignal::Closed {
                id, reason: CloseReason::Dismissed });
        }
        self.bump();
        true
    }
    /// Banner TTL sweep (D-Bus thread tick + list verbs). Transient
    /// items are removed; history items stay banner-hidden. Either
    /// way the sender gets NotificationClosed(expired).
    pub fn expire_notifications(&mut self) -> bool {
        let expired = self.nc.expire_banners(now_secs());
        if expired.is_empty() { return false; }
        for id in expired {
            let transient = self.nc.items().iter().find(|n| n.id == id)
                .map(|n| n.transient).unwrap_or(false);
            if transient { self.nc.remove(id); }
            self.notif_signals.push(NotifSignal::Closed {
                id, reason: CloseReason::Expired });
        }
        self.bump();
        true
    }
    pub fn drain_notif_signals(&mut self) -> Vec<NotifSignal> {
        std::mem::take(&mut self.notif_signals)
    }
    pub fn notification_count(&self) -> usize { self.nc.count() }

    pub fn request(&mut self, fields: &[String]) -> Vec<String> {
        let id = fields.get(1).and_then(|s| number(s)).map(|n| n.to_string());
        let Some(id) = id else {
            return error("0", "E_FRAME", "invalid request id");
        };
        if fields[0] != "1" {
            return error(&id, "E_VERSION", "expected protocol 1");
        }
        if fields.len() < 3 || fields[2].is_empty() {
            return error(&id, "E_FRAME", "missing verb");
        }
        let args = fields[2..].iter().map(String::as_str).collect::<Vec<_>>();
        match self.run(&args) {
            Ok(values) => {
                let mut out = vec!["1".into(), id, "ok".into()];
                out.extend(values);
                out
            }
            Err((code, msg)) => error(&id, code, &msg)
        }
    }

    /// Set the exclusive panel. Returns the resulting visibility word.
    fn set_panel(&mut self, name: &'static str, action: &str) -> &'static str {
        let want = match action {
            "toggle" => !self.panel_visible(name),
            "show" => true,
            _ => false,
        };
        let next = if want { Some(name) } else { None };
        if next != self.panel {
            self.panel = next;
            self.bump();
        }
        if want { "shown" } else { "hidden" }
    }

    fn sync_focus_dnd(&mut self) {
        // Focus tile and notification DND are one switch (surfaces-core).
        self.nc.set_do_not_disturb(self.cc.focus);
    }

    /// Show/coalesce the OSD capsule. Seq bumps every update so the
    /// shell resets its hide timer (media-key repeat debounce).
    /// Skipped while Control Center is open: its sliders already
    /// show the level, an OSD on top would be noise (macOS rule).
    fn show_osd(&mut self, kind: OsdKind, level: f32) {
        if self.panel_visible("control-center") {
            return;
        }
        self.osd_seq = self.osd_seq.wrapping_add(1);
        self.osd = Some(OsdState::new(kind, level, self.osd_seq));
    }

    fn run(&mut self, args: &[&str]) -> Reply {
        match args {
            ["ping"] => one("pong"),
            ["status"] | ["subscribe"] => Ok(self.status_fields()),
            ["subscribe", since] => {
                number(since).ok_or_else(bad)?;
                Ok(self.status_fields())
            }
            ["help"] | ["commands", "list"] => Ok(COMMANDS.iter()
                .map(|(v, u, d, k)| format!("{v}\t{u}\t{d}\t{k}")).collect()),
            ["panel-toggle" | "panel-hide" | "panel-show", panel] => {
                let name = PANELS.iter().copied().find(|p| p == panel).ok_or_else(bad)?;
                one(self.set_panel(name, &args[0][6..]))
            }
            ["dock-toggle" | "dock-hide" | "dock-show"] => self.run(&["dock", &args[0][5..]]),
            ["lock", "status"] => one(if self.panel_visible("lock") {
                "locked"
            } else {
                "unlocked"
            }),
            [name, "status"] if *name == "dock" || PANELS.contains(name) => {
                let shown = if *name == "dock" { self.dock } else { self.panel_visible(name) };
                one(if shown { "shown" } else { "hidden" })
            }
            ["dock", action @ ("toggle" | "show" | "hide")] => {
                let want = match *action {
                    "toggle" => !self.dock,
                    "show" => true,
                    _ => false,
                };
                if want != self.dock {
                    self.dock = want;
                    self.bump();
                }
                one(if want { "shown" } else { "hidden" })
            }
            [name, action @ ("toggle" | "show" | "hide")] if PANELS.contains(name) => {
                let name = PANELS.iter().copied().find(|p| p == name).unwrap();
                one(self.set_panel(name, action))
            }
            ["control-center", "tile", tile, action @ ("on" | "off" | "toggle")] => {
                let tile = tile_named(tile).ok_or(("E_NOT_FOUND", "unknown tile".into()))?;
                let mut executed = false;
                if tile == Tile::Focus {
                    // Focus is Matcha's internal notification DND switch.
                    let want = match *action {
                        "on" => true,
                        "off" => false,
                        _ => !self.cc.focus,
                    };
                    let outcome = self.controls.set_focus(want).map_err(control_err)?;
                    executed = outcome.executed;
                    if want != self.cc.focus {
                        self.cc.focus = want;
                        self.sync_focus_dnd();
                        self.bump();
                    }
                } else if tile == Tile::Airplane {
                    let want = match *action {
                        "on" => true,
                        "off" => false,
                        _ => !self.cc.airplane,
                    };
                    // Idempotent transitions: `airplane off` with no prior entry
                    // executes zero setters; repeated `airplane on` preserves the
                    // initial pre-airplane capture until exit.
                    if want != self.cc.airplane {
                        if want {
                            let rep = self.controls.apply_airplane(
                                true,
                                RadioState {
                                    wifi: Some(self.cc.wifi),
                                    bluetooth: Some(self.cc.bluetooth),
                                },
                            );
                            if let Some(msg) = rep.error {
                                // Partial/failed entry: keep airplane off and
                                // reconcile actual hardware state honestly.
                                if let RadioOp::Applied(w) = rep.wifi {
                                    self.cc.wifi = w;
                                    self.known.wifi = true;
                                } else if let Ok(w) = self.controls.wifi() {
                                    self.cc.wifi = w;
                                    self.known.wifi = true;
                                } else {
                                    self.known.wifi = false;
                                }
                                if let RadioOp::Applied(b) = rep.bluetooth {
                                    self.cc.bluetooth = b;
                                    self.known.bluetooth = true;
                                } else if let Ok(b) = self.controls.bluetooth() {
                                    self.cc.bluetooth = b;
                                    self.known.bluetooth = true;
                                } else {
                                    self.known.bluetooth = false;
                                }
                                self.bump();
                                return Err(("E_CONTROL", format!("failed: {msg}")));
                            }
                            executed = rep.outcome.executed;
                            self.cc.set_airplane_state(
                                true,
                                rep.radios.wifi,
                                rep.radios.bluetooth,
                            );
                            if executed {
                                self.known.wifi = true;
                                self.known.bluetooth = true;
                            }
                            self.bump();
                        } else {
                            let (rw, rb) = self.cc.remembered_radios();
                            let rep = self.controls.apply_airplane(
                                false,
                                RadioState { wifi: rw, bluetooth: rb },
                            );
                            if let Some(ref msg) = rep.error {
                                let rec = self.controls.reconcile_airplane_exit(&rep);
                                if !rec.stay_in_airplane {
                                    self.cc.airplane = false;
                                    self.cc.set_remembered_radios(None, None);
                                }
                                if let Some(w) = rec.wifi {
                                    self.cc.wifi = w;
                                    self.known.wifi = true;
                                } else {
                                    self.known.wifi = false;
                                }
                                if let Some(b) = rec.bluetooth {
                                    self.cc.bluetooth = b;
                                    self.known.bluetooth = true;
                                } else {
                                    self.known.bluetooth = false;
                                }
                                self.bump();
                                let detail = if rec.readback_confirmed_on {
                                    format!("failed: {msg}; readback confirmed active radio(s), exited airplane")
                                } else {
                                    format!("failed: {msg}")
                                };
                                return Err(("E_CONTROL", detail));
                            }
                            executed = rep.outcome.executed;
                            self.cc.set_airplane_state(false, rep.radios.wifi, rep.radios.bluetooth);
                            if executed {
                                if rw.is_some() { self.known.wifi = true; }
                                if rb.is_some() { self.known.bluetooth = true; }
                            }
                            self.bump();
                        }
                    }
                } else if self.cc.tile_enabled(tile) {
                    if self.controls.is_live() {
                        // Explicit on/off always executes even if cached state matches.
                        // Live toggle resolves direction from a fresh hardware reading.
                        let want = match *action {
                            "on" => true,
                            "off" => false,
                            _ => !self.controls.read_tile(tile).map_err(control_err)?,
                        };
                        let outcome = self.controls.set_tile(tile, want)
                            .map_err(control_err)?;
                        executed = outcome.executed;
                        match tile {
                            Tile::Wifi => {
                                self.cc.wifi = want;
                                self.known.wifi = true;
                                self.cc.network_state = self.controls.network_state(Some(want));
                            }
                            Tile::Bluetooth => { self.cc.bluetooth = want; self.known.bluetooth = true; }
                            Tile::Dark => { self.cc.dark = want; self.known.dark = true; }
                            Tile::Focus | Tile::Airplane => {}
                        }
                        self.bump();
                    } else {
                        let want = match *action {
                            "on" => true,
                            "off" => false,
                            _ => !self.cc.is_on(tile),
                        };
                        if want != self.cc.is_on(tile) {
                            let outcome = self.controls.set_tile(tile, want)
                                .map_err(control_err)?;
                            executed = outcome.executed;
                            self.cc.toggle(tile);
                            if tile == Tile::Wifi && self.cc.network_state != NetworkState::Ethernet {
                                self.cc.network_state = if want {
                                    if self.cc.network_state == NetworkState::Unavailable {
                                        NetworkState::Unavailable
                                    } else {
                                        NetworkState::WifiDisconnected
                                    }
                                } else {
                                    NetworkState::Off
                                };
                            }
                            self.bump();
                        }
                    }
                }
                Ok(vec![
                    format!("tile={}", tile_name(tile)),
                    format!("state={}", if self.cc.is_on(tile) { "on" } else { "off" }),
                    format!("executed={executed}"),
                ])
            }
            ["control-center", "snapshot"] => {
                if self.refresh_controls() { self.bump(); }
                Ok(self.status_fields())
            }
            ["control-center", "brightness", pct] => {
                let v = percent(pct).ok_or_else(bad)?;
                let outcome = self.controls.set_brightness(v).map_err(control_err)?;
                self.cc.set_brightness(v);
                if outcome.executed { self.known.brightness = true; }
                self.show_osd(OsdKind::Brightness, self.cc.brightness);
                self.bump();
                Ok(vec![format!("brightness={}",
                                 (self.cc.brightness * 100.0).round() as i32),
                        format!("executed={}", outcome.executed)])
            }
            ["control-center", "volume", pct] => {
                let v = percent(pct).ok_or_else(bad)?;
                let q = (v * 100.0).round() / 100.0;
                match self.controls.set_volume(q) {
                    Ok(outcome) => {
                        self.cc.set_volume(q);
                        if outcome.executed {
                            self.known.volume = true;
                            if (q * 100.0).round() as u32 > 0 {
                                self.known.muted = true;
                            }
                        }
                        self.show_osd(if self.cc.muted { OsdKind::Muted } else { OsdKind::Volume },
                                      self.cc.volume);
                        self.bump();
                        Ok(vec![format!("volume={}",
                                         (self.cc.volume * 100.0).round() as i32),
                                format!("muted={}", self.cc.muted as u8),
                                format!("executed={}", outcome.executed)])
                    }
                    Err(e) => {
                        // Partial success (volume set, unmute denied): reconcile actual state.
                        if let Ok((rv, rm)) = self.controls.volume() {
                            self.cc.volume = rv;
                            self.cc.muted = rm;
                            self.known.volume = true;
                            self.known.muted = true;
                            self.bump();
                        }
                        Err(control_err(e))
                    }
                }
            }
            ["control-center", "mute", action @ ("on" | "off" | "toggle")] => {
                let want = match *action {
                    "on" => true,
                    "off" => false,
                    _ if self.controls.is_live() => {
                        !self.controls.muted().map_err(control_err)?
                    }
                    _ => !self.cc.muted,
                };
                let outcome = self.controls.set_muted(want).map_err(control_err)?;
                self.cc.muted = want;
                if outcome.executed { self.known.muted = true; }
                self.show_osd(if want { OsdKind::Muted } else { OsdKind::Volume },
                              self.cc.volume);
                self.bump();
                Ok(vec![format!("muted={}", want as u8),
                        format!("executed={}", outcome.executed)])
            }
            ["control-center", "keyboard", "cycle"] => {
                match self.controls.cycle_keyboard_backlight() {
                    Ok((level, outcome)) => {
                        if outcome.executed {
                            self.cc.keyboard_backlight = Some(level);
                            self.cc.keyboard_state = KeyboardState::Known;
                            self.known.keyboard = true;
                            self.show_osd(OsdKind::Keyboard, level);
                            self.bump();
                        }
                        Ok(vec![format!("keyboard={}",
                                         (level * 100.0).round() as i32),
                                format!("executed={}", outcome.executed)])
                    }
                    Err(e) => {
                        if matches!(e, ControlError::Unavailable(_))
                            && self.controls.keyboard_confirmed_absent()
                        {
                            self.cc.keyboard_backlight = None;
                            self.cc.keyboard_state = KeyboardState::Absent;
                            self.known.keyboard = true;
                            self.bump();
                        }
                        Err(control_err(e))
                    }
                }
            }
            ["control-center", "keyboard", pct] => {
                let v = percent(pct).ok_or_else(bad)?;
                match self.controls.set_keyboard_backlight(v) {
                    Ok(outcome) => {
                        if outcome.executed {
                            self.cc.keyboard_backlight = Some(v);
                            self.cc.keyboard_state = KeyboardState::Known;
                            self.known.keyboard = true;
                            self.show_osd(OsdKind::Keyboard, v);
                            self.bump();
                        }
                        Ok(vec![format!("keyboard={}", (v * 100.0).round() as i32),
                                format!("executed={}", outcome.executed)])
                    }
                    Err(e) => {
                        if matches!(e, ControlError::Unavailable(_))
                            && self.controls.keyboard_confirmed_absent()
                        {
                            self.cc.keyboard_backlight = None;
                            self.cc.keyboard_state = KeyboardState::Absent;
                            self.known.keyboard = true;
                            self.bump();
                        }
                        Err(control_err(e))
                    }
                }
            }
            ["control-center", "localsend", "launch"] => {
                let outcome = self.controls.launch_localsend()
                    .map_err(control_err)?;
                if outcome.executed {
                    self.known.localsend = true;
                }
                if !self.cc.localsend_available {
                    self.cc.localsend_available = true;
                    self.bump();
                }
                Ok(vec!["localsend=launch".into(),
                        format!("executed={}", outcome.executed)])
            }
            ["control-center", "localsend", "status"] => {
                let before_avail = self.cc.localsend_available;
                let before_known = self.known.localsend;
                match self.controls.localsend_status() {
                    Ok(avail) => {
                        self.cc.localsend_available = avail;
                        self.known.localsend = true;
                    }
                    Err(_) => {
                        self.known.localsend = false;
                    }
                }
                if self.cc.localsend_available != before_avail
                    || self.known.localsend != before_known
                {
                    self.bump();
                }
                Ok(vec![format!("localsend={}",
                                 self.cc.localsend_available as u8),
                        format!("localsend_known={}", self.known.localsend as u8)])
            }
            ["notifications", "post", text] if text_ok(text, 512) => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64).unwrap_or(0);
                self.nc.post("Matcha", text, "", now, vec![]);
                self.bump();
                one(self.nc.count())
            }
            ["notifications", "list"] => self.run(&["notifications", "list", "20"]),
            ["notifications", "list", limit] => {
                let limit = number(limit).ok_or_else(bad)? as usize;
                if limit == 0 || limit > 50 { return Err(bad()); }
                self.expire_notifications();
                Ok(self.nc.items().iter().take(limit)
                    .map(|n| format!("{} {} {}", n.id, n.app, n.title)).collect())
            }
            ["notifications", "list-rich"] => self.run(&["notifications", "list-rich", "20"]),
            ["notifications", "list-rich", limit] => {
                let limit = number(limit).ok_or_else(bad)? as usize;
                if limit == 0 || limit > 50 { return Err(bad()); }
                self.expire_notifications();
                Ok(self.nc.items().iter().take(limit).map(rich_notification).collect())
            }
            ["notifications", "banners"] => {
                self.expire_notifications();
                Ok(self.nc.banners(now_secs()).iter().take(3)
                    .map(|n| rich_notification(n)).collect())
            }
            ["notifications", "action", id, key] => {
                let id = number(id).ok_or_else(bad)?;
                if !self.invoke_notification_action(id, key) {
                    return Err(missing());
                }
                one(id)
            }
            ["notifications", "dismiss", id] => {
                let id = number(id).ok_or_else(bad)?;
                if self.nc.act(id, &Action::Dismiss).is_none() {
                    return Err(missing());
                }
                self.notif_signals.push(NotifSignal::Closed {
                    id, reason: CloseReason::Dismissed });
                self.bump();
                one(id)
            }
            ["notifications", "dnd", action @ ("on" | "off" | "toggle")] => {
                let want = match *action {
                    "on" => true,
                    "off" => false,
                    _ => !self.nc.do_not_disturb,
                };
                if want != self.nc.do_not_disturb {
                    self.cc.focus = want;
                    self.sync_focus_dnd();
                    self.bump();
                }
                one(format!("dnd={}", if want { "on" } else { "off" }))
            }
            ["notifications", "clear"] => {
                if self.nc.count() > 0 {
                    for n in self.nc.items() {
                        self.notif_signals.push(NotifSignal::Closed {
                            id: n.id, reason: CloseReason::Dismissed });
                    }
                    self.nc.clear_all();
                    self.bump();
                }
                one(0)
            }
            ["wallpaper", "next"] | ["wallpaper-next"] => {
                let ids: Vec<&str> = wallpaper::WALLPAPERS.iter().map(|w| w.id).collect();
                let cur = ids.iter().position(|id| *id == self.picker.applied).unwrap_or(0);
                let next = ids[(cur + 1) % ids.len()];
                self.picker.select(next);
                self.picker.apply();
                self.wallpaper_path = None;
                let n = increment(&mut self.wallpaper_counter)?;
                self.bump();
                one(n)
            }
            ["wallpaper", "set", target] if text_ok(target, 1024) => {
                if let Some(w) = wallpaper::wallpaper(target) {
                    self.picker.select(w.id);
                    let plan = self.picker.apply();
                    self.wallpaper_path = None;
                    self.bump();
                    let _ = plan; // shell tint first; templates are shell-side
                    Ok(vec![
                        format!("wallpaper={}", w.id),
                        format!("accent={}", self.picker.palette().accent.hex()),
                    ])
                } else if std::path::Path::new(target).is_file() {
                    self.wallpaper_path = Some(target.to_string());
                    self.bump();
                    Ok(vec![
                        format!("wallpaper={target}"),
                        format!("accent={}", self.picker.palette().accent.hex()),
                    ])
                } else {
                    Err(("E_NOT_FOUND", "unknown wallpaper id or missing file".into()))
                }
            }
            ["wallpaper", "list"] => Ok(wallpaper::WALLPAPERS.iter()
                .map(|w| format!("{} {}", w.id, w.name)).collect()),
            ["wallpaper", "tint"] => Ok(vec![
                format!("accent={}", self.picker.palette().accent.hex()),
                format!("wallpaper={}",
                        self.wallpaper_path.as_deref().unwrap_or(self.picker.applied)),
            ]),
            ["settings", "open"] => self.run(&["settings", "open", "appearance"]),
            ["settings", "open", page] => {
                if !text_ok(page, 64) { return Err(bad()); }
                let page = registry::page(page)
                    .ok_or(("E_NOT_FOUND", "unknown settings page".into()))?;
                self.set_panel("settings", "show");
                Ok(vec![
                    "delegated=matcha-settings".into(),
                    "executed=false".into(),
                    format!("page={}", page.id),
                ])
            }
            ["settings", "search", query] if text_ok(query, 128) => {
                self.set_panel("settings", "show");
                Ok(vec![
                    "delegated=matcha-settings".into(),
                    "executed=false".into(),
                    format!("query={query}"),
                ])
            }
            ["overview", "workspace", n] => {
                let n = number(n).ok_or_else(bad)?;
                if n == 0 || n > 9 { return Err(bad()); }
                if n as u32 != self.workspace {
                    self.workspace = n as u32;
                    self.bump();
                }
                Ok(vec![
                    format!("workspace={n}"),
                    "delegated=umbriel".into(),
                    "executed=false".into(),
                ])
            }
            ["osd", "show", kind, pct] => {
                let kind = OsdKind::from_name(kind).ok_or_else(bad)?;
                let v = percent(pct).ok_or_else(bad)?;
                // Explicit show always displays, even over CC.
                self.osd_seq = self.osd_seq.wrapping_add(1);
                self.osd = Some(OsdState::new(kind, v, self.osd_seq));
                self.bump();
                one(format!("osd={}", self.osd.unwrap().field()))
            }
            ["osd", "hide"] => {
                if self.osd.take().is_some() { self.bump(); }
                one("osd=none")
            }
            // Conditional hide: the shell expires a capsule locally
            // and asks the daemon to clear exactly that seq, so a
            // newer media-key press that landed in between is not
            // killed by the stale expiry (and the cleared state
            // cannot resurrect on the next status snapshot).
            ["osd", "hide", seq] => {
                let seq: u64 = seq.parse().map_err(|_| bad())?;
                if self.osd.map(|o| o.seq) == Some(seq) {
                    self.osd = None;
                    self.bump();
                }
                one(format!("osd={}",
                    self.osd.map(|o| o.field()).unwrap_or_else(|| "none".into())))
            }
            ["osd", "status"] => one(format!("osd={}",
                self.osd.map(|o| o.field()).unwrap_or_else(|| "none".into()))),
            ["screenshot", action @ ("toggle" | "show" | "hide" | "status")] => {
                let want = match *action {
                    "toggle" => !self.screenshot,
                    "show" => true,
                    "hide" => false,
                    _ => self.screenshot,
                };
                if want != self.screenshot {
                    self.screenshot = want;
                    if want { self.panel = None; }
                    self.bump();
                }
                one(if self.screenshot { "shown" } else { "hidden" })
            }
            ["lock"] => {
                // Delegation record + panel state for the shell's lock
                // surface. The daemon executes nothing and there is
                // deliberately no unlock verb.
                self.set_panel("lock", "show");
                Ok(vec!["delegated=matcha-lock".into(), "executed=false".into()])
            }
            ["files", "open"] => Ok(vec![
                "delegated=matcha-files".into(), "executed=false".into()]),
            ["calculator", "query", expr] if text_ok(expr, 256) => {
                one(crate::calc::query(expr).ok_or(("E_CALC", "invalid calculation".into()))?)
            }
            ["translate", dir @ ("en-es" | "es-en"), text] if text_ok(text, 512) => {
                Ok(vec![translate(dir, text), "stub=true".into()])
            }
            ["clipboard", "list"] => self.run(&["clipboard", "list", "0", "20"]),
            ["clipboard", "list", offset] => self.run(&["clipboard", "list", offset, "20"]),
            ["clipboard", "list", offset, limit] => {
                let (offset, limit) = (number(offset).ok_or_else(bad)? as usize,
                                       number(limit).ok_or_else(bad)? as usize);
                if limit == 0 || limit > 1000 { return Err(bad()); }
                Ok(self.history.iter().skip(offset).take(limit).map(|e| {
                    let label = if e.pinned { "pinned" } else { "unpinned" };
                    match &e.image {
                        Some(img) => format!("{} {} image {} {}x{} {} {}",
                            e.id, label, img.mime, img.w, img.h, img.bytes,
                            img.path.replace('%', "%25").replace(' ', "%20")),
                        None => format!("{} {} {}", e.id, label, e.text),
                    }
                }).collect())
            }
            ["clipboard", "limit"] => one(self.clipboard_limit),
            ["clipboard", "limit", n] => {
                let n = number(n).ok_or_else(bad)? as usize;
                if !(10..=1000).contains(&n) { return Err(bad()); }
                self.clipboard_limit = n;
                while self.history.len() > n {
                    let Some(i) = self.history.iter().rposition(|e| !e.pinned) else { break };
                    delete_clip_image(&self.history[i]);
                    self.history.remove(i);
                }
                self.bump(); one(n)
            }
            ["clipboard", "clear"] => {
                let before = self.history.len();
                for e in self.history.iter().filter(|e| !e.pinned) {
                    delete_clip_image(e);
                }
                self.history.retain(|e| e.pinned);
                if self.history.len() != before { self.bump(); }
                one(self.history.len())
            }
            ["clipboard", "add", text] if !text.is_empty() && text.len() <= 8192 => {
                let entry = if let Some(i) = self.history.iter()
                    .position(|e| e.image.is_none() && e.text == *text) {
                    self.history.remove(i)
                } else {
                    if self.history.len() >= self.clipboard_limit {
                        let i = self.history.iter().rposition(|e| !e.pinned)
                            .ok_or(("E_BAD_ARGS", "all entries pinned".into()))?;
                        delete_clip_image(&self.history[i]);
                        self.history.remove(i);
                    }
                    Entry::text(increment(&mut self.serial)?, text.to_string())
                };
                let id = entry.id;
                self.history.insert(0, entry);
                self.bump();
                one(id)
            }
            ["clipboard", "add-image", path, mime, w, h, bytes] => {
                let (w, h, bytes) = (number(w).ok_or_else(bad)? as u32,
                    number(h).ok_or_else(bad)? as u32,
                    number(bytes).ok_or_else(bad)?);
                if !path.starts_with('/') || w == 0 || h == 0
                    || w > 16384 || h > 16384 || bytes == 0 || bytes > 25_000_000
                    || !matches!(*mime, "image/png" | "image/jpeg" | "image/webp") {
                    return Err(bad());
                }
                // Validate the real file: size + magic must match mime,
                // so history never points at a text file or a lie.
                let meta = std::fs::metadata(path).map_err(|_| missing())?;
                if !meta.is_file() || meta.len() != bytes {
                    return Err(bad());
                }
                let mut head = [0u8; 12];
                {
                    use std::io::Read;
                    let mut f = std::fs::File::open(path).map_err(|_| missing())?;
                    let _ = f.read(&mut head);
                }
                let magic_ok = match *mime {
                    "image/png" => head.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]),
                    "image/jpeg" => head.starts_with(&[0xff, 0xd8, 0xff]),
                    _ => head.starts_with(b"RIFF") && &head[8..12] == b"WEBP",
                };
                if !magic_ok { return Err(bad()); }
                if let Some(i) = self.history.iter().position(|e| {
                    e.image.as_ref().is_some_and(|img| img.path == *path)
                }) {
                    let entry = self.history.remove(i);
                    let id = entry.id;
                    self.history.insert(0, entry);
                    self.bump();
                    return one(id);
                }
                if self.history.len() >= self.clipboard_limit {
                    let i = self.history.iter().rposition(|e| !e.pinned)
                        .ok_or(("E_BAD_ARGS", "all entries pinned".into()))?;
                    delete_clip_image(&self.history[i]);
                    self.history.remove(i);
                }
                let id = increment(&mut self.serial)?;
                self.history.insert(0, Entry {
                    id, pinned: false, text: String::new(),
                    image: Some(ImageEntry {
                        path: path.to_string(), mime: mime.to_string(),
                        w, h, bytes }),
                });
                self.bump();
                one(id)
            }
            ["clipboard", action @ ("pin" | "unpin" | "remove"), s] => {
                let id = number(s).ok_or_else(bad)?;
                let i = self.history.iter().position(|e| e.id == id).ok_or_else(missing)?;
                if *action == "remove" {
                    delete_clip_image(&self.history[i]);
                    self.history.remove(i);
                } else {
                    self.history[i].pinned = *action == "pin";
                }
                self.bump();
                one(id)
            }
            [verb, ..] if COMMANDS.iter().any(|c| c.0 == *verb) => Err(bad()),
            _ => Err(("E_UNKNOWN_VERB", "unknown verb".into()))
        }
    }
}

fn translate(dir: &str, text: &str) -> String {
    let dict = [("good morning", "buenos dias"), ("hello", "hola"), ("thanks", "gracias"), ("goodbye", "adios"), ("yes", "si"), ("friend", "amigo"), ("water", "agua")];
    let words = text.split_whitespace().collect::<Vec<_>>();
    let mut rest = &words[..];
    let mut out = Vec::new();
    while let Some(first) = rest.first() {
        let mut consumed = 1;
        let mut translated = None;
        for (en, es) in dict {
            let (from, to) = if dir == "en-es" {
                (en, es)
            } else {
                (es, en)
            };
            let n = from.split_whitespace().count();
            if rest.len() >= n && rest[..n].join(" ").eq_ignore_ascii_case(from) {
                translated = Some(to.to_string());
                consumed = n;
                break;
            }
        }
        out.push(translated.unwrap_or_else(|| format!("[{first}]")));
        rest = &rest[consumed..];
    }
    out.join(" ")
}
