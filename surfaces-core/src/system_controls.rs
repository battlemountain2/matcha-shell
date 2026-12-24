//! Real system controls behind the control-center sliders/toggles.
//!
//! Every control shells out to the standard tool for its job (no shell,
//! argv only, 3s timeout): brightnessctl (display + keyboard backlight),
//! pactl (PipeWire/Pulse volume + mute), nmcli with rfkill fallback
//! (Wi-Fi / airplane), bluetoothctl with rfkill fallback, gsettings +
//! plasma-apply-colorscheme (dark), LocalSend launch. Focus is Matcha's
//! own notification DND, so it is internal by design. Dark state can
//! also be read through the xdg-desktop-portal Settings D-Bus API
//! (`busctl --user`) when gsettings is absent.
//!
//! Safety gate: nothing executes unless the process opted in with
//! `MATCHA_CONTROLS=live` (set by the matcha autostart, never on the
//! VM) or a test injected a mock runner. The default is dry-run:
//! setters report the argv they *would* run and touch nothing, so the
//! VM, tests, and proof renders can never change a live system.

use std::collections::HashMap;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::control_center::Tile;
use crate::geometry::clamp01;

pub const LIVE_ENV: &str = "MATCHA_CONTROLS";
const TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq)]
pub enum ControlError {
    /// Tool/hardware absent: show the control as unavailable, not broken.
    Unavailable(String),
    /// Tool ran and failed; carries its stderr (trimmed, capped).
    Failed(String),
    /// Tool output did not parse.
    Parse(String),
}
impl std::fmt::Display for ControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(m) => write!(f, "unavailable: {m}"),
            Self::Failed(m) => write!(f, "failed: {m}"),
            Self::Parse(m) => write!(f, "unparseable output: {m}"),
        }
    }
}
impl std::error::Error for ControlError {}
type Result<T> = std::result::Result<T, ControlError>;

#[derive(Clone, Debug, Default)]
pub struct Output {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Command execution seam. `SystemRunner` is real; tests inject
/// `MockRunner` and assert exact argv without touching the machine.
pub trait Runner: Send {
    fn run(&mut self, program: &str, args: &[&str]) -> Result<Output>;
    fn spawn_detached(&mut self, program: &str, args: &[&str]) -> Result<()>;
    fn which(&mut self, program: &str) -> bool;
}

pub struct SystemRunner;

fn wait_timeout(mut child: Child, program: &str) -> Result<Output> {
    // Drain pipes on threads so a chatty tool cannot deadlock us, and
    // kill on timeout so a hung nmcli/bluetoothctl never wedges the
    // daemon's state lock.
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_t = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(p) = out_pipe.as_mut() { let _ = p.read_to_string(&mut s); }
        s
    });
    let err_t = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(p) = err_pipe.as_mut() { let _ = p.read_to_string(&mut s); }
        s
    });
    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ControlError::Failed(format!(
                    "{program} timed out after {}s", TIMEOUT.as_secs())));
            }
            Err(e) => return Err(ControlError::Failed(format!("{program}: {e}"))),
        }
    };
    Ok(Output {
        success: status.success(),
        stdout: out_t.join().unwrap_or_default(),
        stderr: err_t.join().unwrap_or_default(),
    })
}

impl Runner for SystemRunner {
    fn run(&mut self, program: &str, args: &[&str]) -> Result<Output> {
        let child = Command::new(program).args(args)
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn()
            .map_err(|e| ControlError::Unavailable(format!("{program}: {e}")))?;
        wait_timeout(child, program)
    }
    fn spawn_detached(&mut self, program: &str, args: &[&str]) -> Result<()> {
        Command::new(program).args(args)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|e| ControlError::Unavailable(format!("{program}: {e}")))
    }
    fn which(&mut self, program: &str) -> bool {
        if program.contains('/') {
            return std::path::Path::new(program).is_file();
        }
        std::env::var_os("PATH").is_some_and(|paths| {
            std::env::split_paths(&paths).any(|dir| {
                let p = dir.join(program);
                p.is_file() && {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        std::fs::metadata(&p)
                            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
                    }
                    #[cfg(not(unix))]
                    { true }
                }
            })
        })
    }
}

/// Test double: canned replies keyed by `"program arg arg"`, records
/// every call/spawn. Cloning shares the same recording.
#[derive(Clone, Default)]
pub struct MockRunner {
    inner: std::sync::Arc<std::sync::Mutex<MockInner>>,
}
#[derive(Default)]
struct MockInner {
    replies: HashMap<String, std::result::Result<Output, ControlError>>,
    available: Vec<String>,
    calls: Vec<String>,
    spawned: Vec<String>,
}
impl MockRunner {
    pub fn new() -> Self { Self::default() }
    pub fn on(self, argv: &str, stdout: &str) -> Self {
        self.inner.lock().unwrap().replies.insert(argv.to_string(), Ok(Output {
            success: true, stdout: stdout.to_string(), stderr: String::new(),
        }));
        self
    }
    pub fn on_fail(self, argv: &str, stderr: &str) -> Self {
        self.inner.lock().unwrap().replies.insert(argv.to_string(), Ok(Output {
            success: false, stdout: String::new(), stderr: stderr.to_string(),
        }));
        self
    }
    pub fn available(self, program: &str) -> Self {
        self.inner.lock().unwrap().available.push(program.to_string());
        self
    }
    pub fn calls(&self) -> Vec<String> { self.inner.lock().unwrap().calls.clone() }
    pub fn spawned(&self) -> Vec<String> { self.inner.lock().unwrap().spawned.clone() }
}
impl Runner for MockRunner {
    fn run(&mut self, program: &str, args: &[&str]) -> Result<Output> {
        let key = argv_string(program, args);
        let mut inner = self.inner.lock().unwrap();
        inner.calls.push(key.clone());
        match inner.replies.get(&key) {
            Some(r) => r.clone(),
            // Uncanned commands succeed empty: setters need no fixture,
            // getters that need data must be canned explicitly.
            None => Ok(Output { success: true, stdout: String::new(), stderr: String::new() }),
        }
    }
    fn spawn_detached(&mut self, program: &str, args: &[&str]) -> Result<()> {
        self.inner.lock().unwrap().spawned.push(argv_string(program, args));
        Ok(())
    }
    fn which(&mut self, program: &str) -> bool {
        let inner = self.inner.lock().unwrap();
        inner.available.iter().any(|p| p == program)
            || inner.replies.keys().any(|k| k.split(' ').next() == Some(program))
    }
}

fn argv_string(program: &str, args: &[&str]) -> String {
    std::iter::once(program).chain(args.iter().copied())
        .collect::<Vec<_>>().join(" ")
}

/// What a setter did: executed for real, or the dry-run plan.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub executed: bool,
    pub plan: Vec<String>,
}
impl Outcome {
    fn ran(plan: Vec<String>) -> Self { Self { executed: true, plan } }
    fn dry(plan: Vec<String>) -> Self { Self { executed: false, plan } }
}

/// Best-effort live state for panel show; `None` = unknown/unavailable,
/// the UI keeps its model value instead of showing a fake reading.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub brightness: Option<f32>,
    pub volume: Option<f32>,
    pub muted: Option<bool>,
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    pub dark: Option<bool>,
    pub keyboard: Option<f32>,
    pub localsend_available: bool,
}

pub struct Controls {
    runner: Box<dyn Runner>,
    live: bool,
    keyboard_device: Option<Option<String>>,
}

impl Default for Controls {
    fn default() -> Self { Self::dry_run() }
}

impl Controls {
    /// Safe default: plan only, execute nothing.
    pub fn dry_run() -> Self {
        Self { runner: Box::new(SystemRunner), live: false, keyboard_device: None }
    }
    pub fn live() -> Self {
        Self { runner: Box::new(SystemRunner), live: true, keyboard_device: None }
    }
    /// Live only when the autostart opted in (`MATCHA_CONTROLS=live`).
    pub fn from_env() -> Self {
        if std::env::var(LIVE_ENV).is_ok_and(|v| v == "live" || v == "1" || v == "true") {
            Self::live()
        } else {
            Self::dry_run()
        }
    }
    /// Inject a runner (tests). `live=false` proves dry-run never calls it.
    pub fn with_runner(runner: Box<dyn Runner>, live: bool) -> Self {
        Self { runner, live, keyboard_device: None }
    }
    pub fn is_live(&self) -> bool { self.live }

    fn run_ok(&mut self, program: &str, args: &[&str]) -> Result<Output> {
        let out = self.runner.run(program, args)?;
        if out.success {
            Ok(out)
        } else {
            let msg = out.stderr.trim();
            let msg: String = msg.chars().take(200).collect();
            Err(ControlError::Failed(format!(
                "{}: {}", argv_string(program, args),
                if msg.is_empty() { "exit failure" } else { &msg })))
        }
    }

    /// Setter helper: dry-run returns the plan untouched; live runs the
    /// primary command, then the fallback only if the primary failed.
    fn apply(&mut self, primary: (&str, Vec<&str>),
             fallback: Option<(&str, Vec<&str>)>) -> Result<Outcome> {
        let plan = vec![argv_string(primary.0, &primary.1)];
        if !self.live {
            return Ok(Outcome::dry(plan));
        }
        match self.run_ok(primary.0, &primary.1) {
            Ok(_) => Ok(Outcome::ran(plan)),
            Err(primary_err) => match fallback {
                Some((prog, args)) => {
                    let mut plan = plan;
                    plan.push(argv_string(prog, &args));
                    self.run_ok(prog, &args)
                        .map(|_| Outcome::ran(plan))
                        .map_err(|_| primary_err)
                }
                None => Err(primary_err),
            },
        }
    }

    // ------------------------------------------------------------ display
    pub fn brightness(&mut self) -> Result<f32> {
        if !self.live {
            return crate::probe::brightness()
                .ok_or_else(|| ControlError::Unavailable("no backlight".into()));
        }
        match self.run_ok("brightnessctl", &["-m", "info"]) {
            Ok(out) => parse_brightnessctl_percent(&out.stdout),
            // Read-only sysfs probe still works without brightnessctl.
            Err(_) => crate::probe::brightness()
                .ok_or_else(|| ControlError::Unavailable("no backlight".into())),
        }
    }
    pub fn set_brightness(&mut self, v: f32) -> Result<Outcome> {
        // 5% floor mirrors the model: never black out the panel in use.
        let pct = format!("{}%", (clamp01(v).max(0.05) * 100.0).round() as u32);
        self.apply(("brightnessctl", vec!["set", &pct]), None)
    }

    // -------------------------------------------------------------- audio
    pub fn volume(&mut self) -> Result<(f32, bool)> {
        if !self.live {
            return Err(ControlError::Unavailable("dry-run".into()));
        }
        let vol = self.run_ok("pactl", &["get-sink-volume", "@DEFAULT_SINK@"])?;
        let mute = self.run_ok("pactl", &["get-sink-mute", "@DEFAULT_SINK@"])?;
        Ok((parse_pactl_percent(&vol.stdout)?, parse_pactl_mute(&mute.stdout)?))
    }
    pub fn set_volume(&mut self, v: f32) -> Result<Outcome> {
        let pct_u32 = (clamp01(v) * 100.0).round() as u32;
        let pct = format!("{pct_u32}%");
        let out = self.apply(
            ("pactl", vec!["set-sink-volume", "@DEFAULT_SINK@", &pct]), None)?;
        if out.executed && pct_u32 > 0 {
            // Raising volume unmutes (model rule, now also real).
            let _ = self.run_ok("pactl", &["set-sink-mute", "@DEFAULT_SINK@", "0"]);
        }
        Ok(out)
    }
    pub fn set_muted(&mut self, muted: bool) -> Result<Outcome> {
        self.apply(("pactl", vec!["set-sink-mute", "@DEFAULT_SINK@",
                                  if muted { "1" } else { "0" }]), None)
    }

    // ------------------------------------------------------------- radios
    pub fn wifi(&mut self) -> Result<bool> {
        if !self.live {
            return crate::probe::wifi_up()
                .ok_or_else(|| ControlError::Unavailable("no wireless".into()));
        }
        match self.run_ok("nmcli", &["radio", "wifi"]) {
            Ok(out) => parse_nmcli_radio(&out.stdout),
            Err(_) => crate::probe::wifi_up()
                .ok_or_else(|| ControlError::Unavailable("no wireless".into())),
        }
    }
    pub fn set_wifi(&mut self, on: bool) -> Result<Outcome> {
        self.apply(
            ("nmcli", vec!["radio", "wifi", if on { "on" } else { "off" }]),
            Some(("rfkill", vec![if on { "unblock" } else { "block" }, "wlan"])))
    }
    pub fn bluetooth(&mut self) -> Result<bool> {
        if !self.live {
            return Err(ControlError::Unavailable("dry-run".into()));
        }
        let out = self.run_ok("bluetoothctl", &["show"])?;
        parse_bluetooth_powered(&out.stdout)
    }
    pub fn set_bluetooth(&mut self, on: bool) -> Result<Outcome> {
        self.apply(
            ("bluetoothctl", vec!["power", if on { "on" } else { "off" }]),
            Some(("rfkill", vec![if on { "unblock" } else { "block" }, "bluetooth"])))
    }
    pub fn set_airplane(&mut self, on: bool) -> Result<Outcome> {
        // rfkill all cuts Wi-Fi + Bluetooth together (nmcli radio all
        // misses Bluetooth); nmcli is the fallback where rfkill is absent.
        // The daemon re-applies remembered radio states on exit.
        self.apply(
            ("rfkill", vec![if on { "block" } else { "unblock" }, "all"]),
            Some(("nmcli", vec!["radio", "all", if on { "off" } else { "on" }])))
    }

    // ------------------------------------------------------- dark / focus
    pub fn dark(&mut self) -> Result<bool> {
        if !self.live {
            return Err(ControlError::Unavailable("dry-run".into()));
        }
        if self.runner.which("gsettings") {
            if let Ok(out) = self.run_ok("gsettings",
                &["get", "org.gnome.desktop.interface", "color-scheme"]) {
                if let Ok(dark) = parse_color_scheme(&out.stdout) {
                    return Ok(dark);
                }
            }
        }
        // xdg-desktop-portal Settings over D-Bus: 1=dark, 2=light, 0=none.
        let out = self.run_ok("busctl", &["--user", "call",
            "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings", "ReadOne", "ss",
            "org.freedesktop.appearance", "color-scheme"])?;
        parse_portal_color_scheme(&out.stdout)
    }
    pub fn set_dark(&mut self, on: bool) -> Result<Outcome> {
        let scheme = if on { "prefer-dark" } else { "default" };
        let gtk = if on { "Adwaita-dark" } else { "Adwaita" };
        let plasma = if on { "BreezeDark" } else { "BreezeLight" };
        let plan = vec![
            argv_string("gsettings", &["set", "org.gnome.desktop.interface",
                                       "color-scheme", scheme]),
            argv_string("plasma-apply-colorscheme", &[plasma]),
        ];
        if !self.live {
            return Ok(Outcome::dry(plan));
        }
        // Apply to every toolkit present (GTK/portal + KDE); one success
        // is enough, none present is an honest unavailable.
        let mut applied = false;
        let mut ran = Vec::new();
        let mut last_err = None;
        if self.runner.which("gsettings") {
            match self.run_ok("gsettings", &["set", "org.gnome.desktop.interface",
                                             "color-scheme", scheme]) {
                Ok(_) => {
                    applied = true;
                    ran.push(argv_string("gsettings", &["set", "org.gnome.desktop.interface",
                                                        "color-scheme", scheme]));
                    let _ = self.run_ok("gsettings",
                        &["set", "org.gnome.desktop.interface", "gtk-theme", gtk]);
                }
                Err(e) => last_err = Some(e),
            }
        }
        if self.runner.which("plasma-apply-colorscheme") {
            match self.run_ok("plasma-apply-colorscheme", &[plasma]) {
                Ok(_) => {
                    applied = true;
                    ran.push(argv_string("plasma-apply-colorscheme", &[plasma]));
                }
                Err(e) => last_err = Some(e),
            }
        }
        if applied {
            Ok(Outcome::ran(ran))
        } else {
            Err(last_err.unwrap_or_else(|| ControlError::Unavailable(
                "no gsettings or plasma-apply-colorscheme".into())))
        }
    }

    /// Focus = Matcha notification DND (daemon-owned). No external tool
    /// to run; the outcome says so instead of faking a command.
    pub fn set_focus(&mut self, _on: bool) -> Result<Outcome> {
        Ok(Outcome { executed: true, plan: vec!["internal: notifications dnd".into()] })
    }

    pub fn set_tile(&mut self, tile: Tile, on: bool) -> Result<Outcome> {
        match tile {
            Tile::Wifi => self.set_wifi(on),
            Tile::Bluetooth => self.set_bluetooth(on),
            Tile::Focus => self.set_focus(on),
            Tile::Dark => self.set_dark(on),
            Tile::Airplane => self.set_airplane(on),
        }
    }

    // ---------------------------------------------------- keyboard light
    fn keyboard_device(&mut self) -> Result<String> {
        if let Some(cached) = &self.keyboard_device {
            return cached.clone().ok_or_else(|| {
                ControlError::Unavailable("no keyboard backlight".into())
            });
        }
        if !self.live {
            return Err(ControlError::Unavailable("no keyboard backlight".into()));
        }
        let out = self.run_ok("brightnessctl", &["--list", "-m"])?;
        let found = parse_keyboard_device(&out.stdout);
        // Only cache after a successful listing so a transient error
        // does not permanently disable keyboard backlight control.
        self.keyboard_device = Some(found.clone());
        found.ok_or_else(|| ControlError::Unavailable("no keyboard backlight".into()))
    }
    pub fn keyboard_backlight(&mut self) -> Result<f32> {
        let dev = self.keyboard_device()?;
        let out = self.run_ok("brightnessctl", &["-d", &dev, "-m", "info"])?;
        parse_brightnessctl_percent(&out.stdout)
    }
    pub fn set_keyboard_backlight(&mut self, v: f32) -> Result<Outcome> {
        let pct = format!("{}%", (clamp01(v) * 100.0).round() as u32);
        if !self.live {
            return Ok(Outcome::dry(vec![
                format!("brightnessctl -d <kbd_backlight> set {pct}")]));
        }
        let dev = self.keyboard_device()?;
        self.apply(("brightnessctl", vec!["-d", &dev, "set", &pct]), None)
    }
    /// Pill tap cycles off -> half -> full -> off. Returns new level.
    pub fn cycle_keyboard_backlight(&mut self) -> Result<(f32, Outcome)> {
        if !self.live {
            let out = self.set_keyboard_backlight(0.5)?;
            return Ok((0.5, out));
        }
        let cur = self.keyboard_backlight()?;
        let next = if cur < 0.25 { 0.5 } else if cur < 0.75 { 1.0 } else { 0.0 };
        let out = self.set_keyboard_backlight(next)?;
        Ok((next, out))
    }

    // ----------------------------------------------------------- LocalSend
    pub fn localsend_available(&mut self) -> bool {
        if self.runner.which("localsend") || self.runner.which("localsend_app") {
            return true;
        }
        // Flatpak install: read-only listing, live only (never in dry-run
        // proof renders; which() above is a PATH stat, always safe).
        self.live && self.runner.which("flatpak")
            && self.run_ok("flatpak", &["list", "--app", "--columns=application"])
                .is_ok_and(|out| out.stdout.lines()
                    .any(|l| l.trim() == "org.localsend.localsend_app"))
    }
    pub fn launch_localsend(&mut self) -> Result<Outcome> {
        for prog in ["localsend", "localsend_app"] {
            if self.runner.which(prog) {
                if !self.live {
                    return Ok(Outcome::dry(vec![prog.to_string()]));
                }
                self.runner.spawn_detached(prog, &[])?;
                return Ok(Outcome::ran(vec![prog.to_string()]));
            }
        }
        if self.localsend_available() {
            let plan = vec!["flatpak run org.localsend.localsend_app".to_string()];
            if !self.live {
                return Ok(Outcome::dry(plan));
            }
            self.runner.spawn_detached("flatpak",
                &["run", "org.localsend.localsend_app"])?;
            return Ok(Outcome::ran(plan));
        }
        Err(ControlError::Unavailable("LocalSend not installed".into()))
    }

    /// Panel-show refresh. Each probe fails independently to `None`.
    pub fn snapshot(&mut self) -> Snapshot {
        let (volume, muted) = match self.volume() {
            Ok((v, m)) => (Some(v), Some(m)),
            Err(_) => (None, None),
        };
        Snapshot {
            brightness: self.brightness().ok(),
            volume,
            muted,
            wifi: self.wifi().ok(),
            bluetooth: self.bluetooth().ok(),
            dark: self.dark().ok(),
            keyboard: self.keyboard_backlight().ok(),
            localsend_available: self.localsend_available(),
        }
    }
}

// ------------------------------------------------------------- parsers
/// brightnessctl -m: `device,class,current,percent%,max`
pub fn parse_brightnessctl_percent(text: &str) -> Result<f32> {
    for line in text.lines() {
        let fields: Vec<&str> = line.trim().split(',').collect();
        if fields.len() >= 4 {
            if let Some(pct) = fields[3].strip_suffix('%') {
                if let Ok(n) = pct.parse::<f32>() {
                    return Ok(clamp01(n / 100.0));
                }
            }
        }
    }
    Err(ControlError::Parse(format!("brightnessctl: {text:?}")))
}

/// First `kbd` LED device from `brightnessctl --list -m`, if any.
pub fn parse_keyboard_device(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let fields: Vec<&str> = line.trim().split(',').collect();
        (fields.len() >= 2 && fields[1] == "leds"
            && fields[0].to_lowercase().contains("kbd"))
            .then(|| fields[0].to_string())
    })
}

/// pactl get-sink-volume: `Volume: front-left: 39321 / 60% / -13.29 dB, ...`
pub fn parse_pactl_percent(text: &str) -> Result<f32> {
    let pct = text.split('%').next()
        .and_then(|s| s.rsplit('/').next())
        .and_then(|s| s.trim().parse::<f32>().ok())
        .ok_or_else(|| ControlError::Parse(format!("pactl volume: {text:?}")))?;
    Ok(clamp01(pct / 100.0))
}
pub fn parse_pactl_mute(text: &str) -> Result<bool> {
    match text.trim() {
        "Mute: yes" => Ok(true),
        "Mute: no" => Ok(false),
        other => Err(ControlError::Parse(format!("pactl mute: {other:?}"))),
    }
}
pub fn parse_nmcli_radio(text: &str) -> Result<bool> {
    match text.trim() {
        "enabled" => Ok(true),
        "disabled" => Ok(false),
        other => Err(ControlError::Parse(format!("nmcli radio: {other:?}"))),
    }
}
pub fn parse_bluetooth_powered(text: &str) -> Result<bool> {
    for line in text.lines() {
        match line.trim() {
            "Powered: yes" => return Ok(true),
            "Powered: no" => return Ok(false),
            _ => {}
        }
    }
    Err(ControlError::Parse("bluetoothctl show: no Powered line".into()))
}
pub fn parse_color_scheme(text: &str) -> Result<bool> {
    match text.trim().trim_matches('\'') {
        "prefer-dark" => Ok(true),
        "default" | "prefer-light" => Ok(false),
        other => Err(ControlError::Parse(format!("color-scheme: {other:?}"))),
    }
}
/// busctl portal ReadOne reply: `v u 1`
pub fn parse_portal_color_scheme(text: &str) -> Result<bool> {
    match text.split_whitespace().last() {
        Some("1") => Ok(true),
        Some("0" | "2") => Ok(false),
        _ => Err(ControlError::Parse(format!("portal color-scheme: {text:?}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live(mock: MockRunner) -> Controls {
        Controls::with_runner(Box::new(mock), true)
    }

    #[test]
    fn parsers() {
        assert_eq!(parse_brightnessctl_percent(
            "intel_backlight,backlight,720,72%,1000\n").unwrap(), 0.72);
        assert!(parse_brightnessctl_percent("junk").is_err());
        assert_eq!(parse_keyboard_device(
            "intel_backlight,backlight,720,72%,1000\n\
             tpacpi::kbd_backlight,leds,1,50%,2\n").as_deref(),
            Some("tpacpi::kbd_backlight"));
        assert_eq!(parse_keyboard_device("input3::capslock,leds,0,0%,1\n"), None);
        assert_eq!(parse_pactl_percent(
            "Volume: front-left: 39321 /  60% / -13.29 dB,   front-right: 39321 /  60% / -13.29 dB\n")
            .unwrap(), 0.60);
        assert!(parse_pactl_mute("Mute: yes\n").unwrap());
        assert!(!parse_pactl_mute("Mute: no\n").unwrap());
        assert!(parse_nmcli_radio("enabled\n").unwrap());
        assert!(!parse_nmcli_radio("disabled\n").unwrap());
        assert!(parse_bluetooth_powered("Controller AA (public)\n\tPowered: yes\n").unwrap());
        assert!(!parse_bluetooth_powered("\tPowered: no\n").unwrap());
        assert!(parse_color_scheme("'prefer-dark'\n").unwrap());
        assert!(!parse_color_scheme("'default'\n").unwrap());
        assert!(parse_portal_color_scheme("v u 1\n").unwrap());
        assert!(!parse_portal_color_scheme("v u 2\n").unwrap());
    }

    #[test]
    fn sliders_run_exact_argv_and_clamp() {
        let mock = MockRunner::new();
        let mut c = live(mock.clone());
        assert!(c.set_brightness(0.0).unwrap().executed);
        assert!(c.set_brightness(0.72).unwrap().executed);
        assert!(c.set_volume(0.4).unwrap().executed);
        assert!(c.set_muted(true).unwrap().executed);
        assert_eq!(mock.calls(), [
            "brightnessctl set 5%", // floor, never black
            "brightnessctl set 72%",
            "pactl set-sink-volume @DEFAULT_SINK@ 40%",
            "pactl set-sink-mute @DEFAULT_SINK@ 0", // raise unmutes
            "pactl set-sink-mute @DEFAULT_SINK@ 1",
        ]);
    }

    #[test]
    fn radios_fall_back_to_rfkill() {
        let mock = MockRunner::new()
            .on_fail("nmcli radio wifi off", "NetworkManager not running")
            .on_fail("bluetoothctl power on", "No default controller");
        let mut c = live(mock.clone());
        c.set_wifi(false).unwrap();
        c.set_bluetooth(true).unwrap();
        c.set_airplane(true).unwrap();
        assert_eq!(mock.calls(), [
            "nmcli radio wifi off", "rfkill block wlan",
            "bluetoothctl power on", "rfkill unblock bluetooth",
            "rfkill block all", // airplane cuts every radio
        ]);
    }

    #[test]
    fn radio_failure_surfaces_and_never_fakes_success() {
        let mock = MockRunner::new()
            .on_fail("nmcli radio wifi on", "boom")
            .on_fail("rfkill unblock wlan", "denied");
        let mut c = live(mock);
        let err = c.set_wifi(true).unwrap_err();
        assert!(err.to_string().contains("boom"), "{err}");
    }

    #[test]
    fn dark_applies_to_present_toolkits() {
        let mock = MockRunner::new().available("gsettings")
            .available("plasma-apply-colorscheme");
        let mut c = live(mock.clone());
        c.set_dark(true).unwrap();
        c.set_dark(false).unwrap();
        assert_eq!(mock.calls(), [
            "gsettings set org.gnome.desktop.interface color-scheme prefer-dark",
            "gsettings set org.gnome.desktop.interface gtk-theme Adwaita-dark",
            "plasma-apply-colorscheme BreezeDark",
            "gsettings set org.gnome.desktop.interface color-scheme default",
            "gsettings set org.gnome.desktop.interface gtk-theme Adwaita",
            "plasma-apply-colorscheme BreezeLight",
        ]);
        // Neither toolkit present: honest unavailable.
        let mut c = live(MockRunner::new());
        assert!(matches!(c.set_dark(true),
                         Err(ControlError::Unavailable(_))));
    }

    #[test]
    fn keyboard_cycle_and_absent_hardware() {
        let mock = MockRunner::new()
            .on("brightnessctl --list -m",
                "intel_backlight,backlight,720,72%,1000\n\
                 tpacpi::kbd_backlight,leds,0,0%,2\n")
            .on("brightnessctl -d tpacpi::kbd_backlight -m info",
                "tpacpi::kbd_backlight,leds,0,0%,2\n");
        let mut c = live(mock.clone());
        let (level, out) = c.cycle_keyboard_backlight().unwrap();
        assert_eq!(level, 0.5);
        assert!(out.executed);
        assert!(mock.calls().contains(
            &"brightnessctl -d tpacpi::kbd_backlight set 50%".to_string()));

        let mock = MockRunner::new()
            .on("brightnessctl --list -m", "intel_backlight,backlight,1,1%,100\n");
        let mut c = live(mock);
        assert!(matches!(c.cycle_keyboard_backlight(),
                         Err(ControlError::Unavailable(_))));
    }

    #[test]
    fn localsend_launch_paths() {
        let mock = MockRunner::new().available("localsend");
        let mut c = live(mock.clone());
        assert!(c.localsend_available());
        c.launch_localsend().unwrap();
        assert_eq!(mock.spawned(), ["localsend"]);

        let mock = MockRunner::new().available("flatpak")
            .on("flatpak list --app --columns=application",
                "org.mozilla.firefox\norg.localsend.localsend_app\n");
        let mut c = live(mock.clone());
        c.launch_localsend().unwrap();
        assert_eq!(mock.spawned(), ["flatpak run org.localsend.localsend_app"]);

        let mut c = live(MockRunner::new());
        assert!(!c.localsend_available());
        assert!(matches!(c.launch_localsend(),
                         Err(ControlError::Unavailable(_))));
    }

    #[test]
    fn dry_run_never_calls_the_runner() {
        let mock = MockRunner::new().available("localsend");
        let mut c = Controls::with_runner(Box::new(mock.clone()), false);
        for out in [
            c.set_brightness(0.5).unwrap(),
            c.set_volume(0.5).unwrap(),
            c.set_wifi(false).unwrap(),
            c.set_bluetooth(false).unwrap(),
            c.set_dark(false).unwrap(),
            c.set_airplane(true).unwrap(),
            c.set_keyboard_backlight(0.5).unwrap(),
            c.launch_localsend().unwrap(),
        ] {
            assert!(!out.executed);
            assert!(!out.plan.is_empty());
        }
        assert!(mock.calls().is_empty(), "dry-run executed: {:?}", mock.calls());
        assert!(mock.spawned().is_empty());
        // Focus is internal DND even in dry-run: no command exists.
        assert!(c.set_focus(true).unwrap().executed);
    }

    #[test]
    fn snapshot_is_best_effort_per_control() {
        let mock = MockRunner::new().available("localsend")
            .on("brightnessctl -m info", "intel_backlight,backlight,720,72%,1000\n")
            .on("pactl get-sink-volume @DEFAULT_SINK@",
                "Volume: front-left: 1 / 40% / -1 dB\n")
            .on("pactl get-sink-mute @DEFAULT_SINK@", "Mute: no\n")
            .on("nmcli radio wifi", "enabled\n")
            .on_fail("bluetoothctl show", "no controller")
            .on("gsettings get org.gnome.desktop.interface color-scheme",
                "'prefer-dark'\n")
            .on("brightnessctl --list -m",
                "tpacpi::kbd_backlight,leds,1,50%,2\n")
            .on("brightnessctl -d tpacpi::kbd_backlight -m info",
                "tpacpi::kbd_backlight,leds,1,50%,2\n");
        let mut c = live(mock);
        let s = c.snapshot();
        assert_eq!(s.brightness, Some(0.72));
        assert_eq!(s.volume, Some(0.40));
        assert_eq!(s.muted, Some(false));
        assert_eq!(s.wifi, Some(true));
        assert_eq!(s.bluetooth, None, "failed probe is unknown, not off");
        assert_eq!(s.dark, Some(true));
        assert_eq!(s.keyboard, Some(0.5));
        assert!(s.localsend_available);
    }

    #[test]
    fn dark_read_falls_back_to_portal_when_gsettings_fails() {
        let mock = MockRunner::new()
            .on_fail("gsettings get org.gnome.desktop.interface color-scheme",
                     "No such schema")
            .on("busctl --user call org.freedesktop.portal.Desktop \
                 /org/freedesktop/portal/desktop org.freedesktop.portal.Settings \
                 ReadOne ss org.freedesktop.appearance color-scheme",
                "v u 1\n");
        let mut c = live(mock);
        assert!(c.dark().unwrap());
    }

    #[test]
    fn volume_rounding_to_zero_does_not_unmute() {
        let mock = MockRunner::new();
        let mut c = live(mock.clone());
        c.set_volume(0.001).unwrap();
        assert_eq!(mock.calls(), ["pactl set-sink-volume @DEFAULT_SINK@ 0%"]);
    }

    #[test]
    fn keyboard_listing_failure_is_not_cached() {
        let mock = MockRunner::new()
            .on_fail("brightnessctl --list -m", "temporary error");
        let mut c = live(mock);
        assert!(matches!(c.keyboard_backlight(), Err(ControlError::Failed(_))));
        assert!(c.keyboard_device.is_none());
    }
}
