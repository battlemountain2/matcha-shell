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
//! Safety gate (dry-run contract):
//! - Mutating commands (`Runner::run`, `Runner::spawn_detached`) NEVER
//!   execute unless the process opted in with exact `MATCHA_CONTROLS=live`
//!   (set by the matcha autostart, never on the VM) or a test injected a
//!   mock runner. In dry-run mode, setters return the argv plan untouched.
//! - Read-only snapshot probes (`Runner::run_readonly`) are permitted in
//!   dry-run mode so Control Center reflects real hardware state instead of
//!   defaults, **but only** for a closed allowlist of exact probe programs
//!   and validated argument patterns enforced inside `SystemRunner`. Any
//!   other program or argument list is rejected unconditionally.

use std::collections::HashMap;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::control_center::{NetworkState, Tile};
use crate::geometry::clamp01;

pub const LIVE_ENV: &str = "MATCHA_CONTROLS";
const TIMEOUT: Duration = Duration::from_secs(3);
const DDC_TIMEOUT: Duration = Duration::from_millis(1200);
const DDC_DEADLINE_BUDGET: Duration = Duration::from_millis(2400);
const DDC_DETECT_TTL: Duration = Duration::from_secs(60);
const DDC_ABSENT_TTL: Duration = Duration::from_secs(10);
const SNAPSHOT_BUDGET: Duration = Duration::from_millis(2500);

/// Exact live-gate predicate: only `Some("live")` enables real execution.
pub fn is_live_env_value(val: Option<&str>) -> bool {
    matches!(val, Some("live"))
}

fn env_is_live() -> bool {
    is_live_env_value(std::env::var(LIVE_ENV).ok().as_deref())
}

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

/// Command execution seam. The real runner (`SystemRunner`) is crate-private
/// and additionally gated by `MATCHA_CONTROLS=live`; tests inject `MockRunner`
/// to record calls without touching the machine.
pub trait Runner: Send {
    fn run(&mut self, program: &str, args: &[&str]) -> Result<Output>;
    fn run_with_timeout(&mut self, program: &str, args: &[&str], _timeout: Duration) -> Result<Output> {
        self.run(program, args)
    }
    /// Execute a strictly read-only probe command. Unlike `run()`, the real
    /// system runner permits allowlisted probe patterns even when
    /// `MATCHA_CONTROLS!=live` so the control-center snapshot reflects real
    /// hardware state in dry-run mode. Non-allowlisted commands are rejected
    /// unconditionally by `SystemRunner`. Test runners default to `run()`.
    fn run_readonly(&mut self, program: &str, args: &[&str]) -> Result<Output> {
        self.run(program, args)
    }
    fn run_readonly_with_timeout(
        &mut self,
        program: &str,
        args: &[&str],
        _timeout: Duration,
    ) -> Result<Output> {
        self.run_readonly(program, args)
    }
    fn spawn_detached(&mut self, program: &str, args: &[&str]) -> Result<()>;
    fn which(&mut self, program: &str) -> bool;
    /// Only the real system runner may fall back to reading real hardware
    /// state from sysfs (`crate::probe`); injected test runners must stay
    /// hermetic so tests never observe the host machine.
    fn reads_real_hardware(&self) -> bool { false }
}

/// Validate a positive decimal display number for `ddcutil --display <N>`.
fn is_valid_display_id(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(|b| b.is_ascii_digit())
        && s.parse::<u32>().is_ok_and(|n| n > 0)
}

/// Validate a backlight/LED device identifier for `brightnessctl -d <dev>`.
fn is_valid_device_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('-')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
}

/// Closed allowlist of strictly read-only probe commands permitted via
/// `SystemRunner::run_readonly` regardless of `MATCHA_CONTROLS`.
fn is_allowed_readonly(program: &str, args: &[&str]) -> bool {
    match (program, args) {
        ("brightnessctl", ["-c", "backlight", "-m", "info"]) => true,
        ("brightnessctl", ["-c", "backlight", "--list", "-m"]) => true,
        ("brightnessctl", ["--list", "-m"]) => true,
        ("brightnessctl", ["-d", dev, "-m", "info"]) => is_valid_device_id(dev),
        ("ddcutil", ["detect"]) => true,
        ("ddcutil", ["--display", disp, "getvcp", "10"]) => is_valid_display_id(disp),
        ("pactl", ["get-sink-mute", "@DEFAULT_SINK@"]) => true,
        ("pactl", ["get-sink-volume", "@DEFAULT_SINK@"]) => true,
        ("nmcli", ["radio", "wifi"]) => true,
        ("nmcli", ["-t", "-f", "TYPE,STATE", "device", "status"]) => true,
        ("rfkill", ["list", "wlan"]) => true,
        ("bluetoothctl", ["show"]) => true,
        ("gsettings", ["get", "org.gnome.desktop.interface", "color-scheme"]) => true,
        (
            "busctl",
            [
                "--user",
                "call",
                "org.freedesktop.portal.Desktop",
                "/org/freedesktop/portal/desktop",
                "org.freedesktop.portal.Settings",
                "ReadOne",
                "ss",
                "org.freedesktop.appearance",
                "color-scheme",
            ],
        ) => true,
        ("flatpak", ["list", "--app", "--columns=application"]) => true,
        _ => false,
    }
}

fn remaining_budget(deadline: Instant, cap: Duration) -> Result<Duration> {
    let rem = deadline.saturating_duration_since(Instant::now());
    if rem.is_zero() {
        return Err(ControlError::Failed("deadline budget exceeded".into()));
    }
    Ok(rem.min(cap))
}

fn is_no_backlight_error(err: &ControlError) -> bool {
    match err {
        ControlError::Unavailable(_) => true,
        ControlError::Failed(msg) => {
            let low = msg.to_lowercase();
            low.contains("no devices")
                || low.contains("no backlight")
                || low.contains("not found")
                || low.contains("can't find")
                || low.contains("no such device")
                || low.contains("failed to read any devices of class 'backlight'")
        }
        ControlError::Parse(_) => false,
    }
}

struct SystemRunner;

fn build_command(program: &str, args: &[&str]) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(args)
        // Parsed tools (nmcli, pactl, bluetoothctl, ...) localize strings.
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

fn wait_timeout_with(mut child: Child, program: &str, timeout: Duration) -> Result<Output> {
    // Drain pipes on threads via bounded channels so a chatty tool cannot
    // deadlock us AND a descendant holding pipes open after parent exit
    // cannot hang the daemon past `timeout`.
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let (out_tx, out_rx) = std::sync::mpsc::channel();
    let (err_tx, err_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(p) = out_pipe.as_mut() { let _ = p.read_to_string(&mut s); }
        let _ = out_tx.send(s);
    });
    std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(p) = err_pipe.as_mut() { let _ = p.read_to_string(&mut s); }
        let _ = err_tx.send(s);
    });
    let deadline = Instant::now() + timeout;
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
                    "{program} timed out after {}ms", timeout.as_millis())));
            }
            Err(e) => return Err(ControlError::Failed(format!("{program}: {e}"))),
        }
    };
    let rem = || deadline.saturating_duration_since(Instant::now());
    let stdout = out_rx.recv_timeout(rem()).map_err(|_| {
        ControlError::Failed(format!(
            "{program} timed out draining stdout after {}ms", timeout.as_millis()))
    })?;
    let stderr = err_rx.recv_timeout(rem()).map_err(|_| {
        ControlError::Failed(format!(
            "{program} timed out draining stderr after {}ms", timeout.as_millis()))
    })?;
    Ok(Output {
        success: status.success(),
        stdout,
        stderr,
    })
}

impl Runner for SystemRunner {
    fn reads_real_hardware(&self) -> bool { true }
    fn run(&mut self, program: &str, args: &[&str]) -> Result<Output> {
        self.run_with_timeout(program, args, TIMEOUT)
    }
    fn run_with_timeout(&mut self, program: &str, args: &[&str], timeout: Duration) -> Result<Output> {
        if !env_is_live() {
            return Err(ControlError::Unavailable(
                "live controls disabled (MATCHA_CONTROLS!=live)".into()));
        }
        let child = build_command(program, args)
            .spawn()
            .map_err(|e| ControlError::Unavailable(format!("{program}: {e}")))?;
        wait_timeout_with(child, program, timeout)
    }
    fn run_readonly(&mut self, program: &str, args: &[&str]) -> Result<Output> {
        self.run_readonly_with_timeout(program, args, TIMEOUT)
    }
    fn run_readonly_with_timeout(
        &mut self,
        program: &str,
        args: &[&str],
        timeout: Duration,
    ) -> Result<Output> {
        if !is_allowed_readonly(program, args) {
            return Err(ControlError::Unavailable(format!(
                "readonly allowlist rejected: {}",
                argv_string(program, args)
            )));
        }
        let child = build_command(program, args)
            .spawn()
            .map_err(|e| ControlError::Unavailable(format!("{program}: {e}")))?;
        wait_timeout_with(child, program, timeout)
    }
    fn spawn_detached(&mut self, program: &str, args: &[&str]) -> Result<()> {
        if !env_is_live() {
            return Err(ControlError::Unavailable(
                "live controls disabled (MATCHA_CONTROLS!=live)".into()));
        }
        let mut child = Command::new(program).args(args)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .spawn()
            .map_err(|e| ControlError::Unavailable(format!("{program}: {e}")))?;
        // Reap asynchronously so long-running processes do not accumulate zombies.
        let _ = std::thread::Builder::new()
            .name(format!("reap-{program}"))
            .spawn(move || { let _ = child.wait(); });
        Ok(())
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

/// Remembered Wi-Fi/Bluetooth power states across airplane transitions.
/// `None` means unknown (never captured, or live probe failed) — exit skips
/// restoring that radio rather than inventing a state that could re-enable it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RadioState {
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
}

/// Per-radio outcome for an airplane enter/exit transition.
#[derive(Clone, Debug, PartialEq)]
pub enum RadioOp {
    DryRun,
    /// Pre-airplane state was unknown, so exit safely skipped this radio.
    SkippedUnknown,
    Applied(bool),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct AirplaneReport {
    pub outcome: Outcome,
    /// On enter: freshly captured pre-airplane states (`None` if probe failed).
    /// On exit: the remembered states requested.
    pub radios: RadioState,
    pub wifi: RadioOp,
    pub bluetooth: RadioOp,
    pub warnings: Vec<String>,
    pub error: Option<String>,
}

/// Reconciled state after a failed airplane exit transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AirplaneExitReconcile {
    /// True when airplane mode must remain on (total setter failure and no
    /// radio readback confirmed on); false when airplane mode must be exited.
    pub stay_in_airplane: bool,
    /// Fresh/applied Wi-Fi state (`None` if unknown/readback failed).
    pub wifi: Option<bool>,
    /// Fresh/applied Bluetooth state (`None` if unknown/readback failed).
    pub bluetooth: Option<bool>,
    /// True when a total setter failure read back at least one active radio.
    pub readback_confirmed_on: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AirplaneOutcome {
    pub outcome: Outcome,
    /// On enter: freshly captured pre-airplane states (`None` if probe failed).
    /// On exit: the restored states.
    pub radios: RadioState,
}

/// Best-effort live state for panel show; `None` = unknown/unavailable,
/// the UI keeps its model value instead of showing a fake reading.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub brightness: Option<f32>,
    pub volume: Option<f32>,
    pub muted: Option<bool>,
    pub wifi: Option<bool>,
    pub network_state: NetworkState,
    pub bluetooth: Option<bool>,
    pub dark: Option<bool>,
    pub keyboard: Option<f32>,
    /// True only when a live backlight listing succeeded and confirmed no
    /// `*kbd*` LED exists (distinct from probe failure / dry-run unknown).
    pub keyboard_absent: bool,
    pub localsend_available: bool,
    /// True when LocalSend availability was actually determined (not dry-run
    /// or a failed flatpak listing).
    pub localsend_known: bool,
}

#[derive(Clone, Debug)]
enum DdcCache {
    Unknown,
    Absent { probed_at: Instant },
    Present { ids: Vec<u32>, probed_at: Instant },
}

pub struct Controls {
    runner: Box<dyn Runner>,
    live: bool,
    keyboard_device: Option<Option<String>>,
    /// Cached `ddcutil detect` display numbers with freshness TTL.
    ddc_displays: DdcCache,
    /// Cached max value from `getvcp 10` per DDC/CI display number.
    ddc_max: HashMap<u32, u32>,
    /// Last snapshot returned (used for remaining fields when a snapshot
    /// hits `SNAPSHOT_BUDGET`).
    last_snapshot: Option<Snapshot>,
    /// Active shared deadline while executing `snapshot_with_budget`.
    snapshot_deadline: Option<Instant>,
}

impl Default for Controls {
    fn default() -> Self { Self::dry_run() }
}

impl Controls {
    /// Safe default: plan only, execute nothing (allowlisted read-only probes
    /// still run during snapshot).
    pub fn dry_run() -> Self {
        Self {
            runner: Box::new(SystemRunner),
            live: false,
            keyboard_device: None,
            ddc_displays: DdcCache::Unknown,
            ddc_max: HashMap::new(),
            last_snapshot: None,
            snapshot_deadline: None,
        }
    }
    fn live() -> Self {
        Self {
            runner: Box::new(SystemRunner),
            live: true,
            keyboard_device: None,
            ddc_displays: DdcCache::Unknown,
            ddc_max: HashMap::new(),
            last_snapshot: None,
            snapshot_deadline: None,
        }
    }
    /// Live only when the autostart opted in with exact `MATCHA_CONTROLS=live`.
    pub fn from_env() -> Self {
        if env_is_live() {
            Self::live()
        } else {
            Self::dry_run()
        }
    }
    /// Construct controls with an explicit env value and injected runner (tests).
    pub fn from_env_value(val: Option<&str>, runner: Box<dyn Runner>) -> Self {
        Self::with_runner(runner, is_live_env_value(val))
    }
    /// Inject a runner (tests). `SystemRunner` is crate-private, so external
    /// callers cannot bypass `MATCHA_CONTROLS=live`.
    pub fn with_runner(runner: Box<dyn Runner>, live: bool) -> Self {
        Self {
            runner,
            live,
            keyboard_device: None,
            ddc_displays: DdcCache::Unknown,
            ddc_max: HashMap::new(),
            last_snapshot: None,
            snapshot_deadline: None,
        }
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

    fn run_ok_with_deadline(
        &mut self,
        program: &str,
        args: &[&str],
        deadline: Instant,
        cap: Duration,
    ) -> Result<Output> {
        let timeout = remaining_budget(deadline, cap)?;
        let out = self.runner.run_with_timeout(program, args, timeout)?;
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

    fn run_readonly_ok(&mut self, program: &str, args: &[&str]) -> Result<Output> {
        let out = if let Some(deadline) = self.snapshot_deadline {
            let cap = if program == "ddcutil" { DDC_TIMEOUT } else { TIMEOUT };
            let timeout = remaining_budget(deadline, cap)?;
            self.runner.run_readonly_with_timeout(program, args, timeout)?
        } else {
            self.runner.run_readonly(program, args)?
        };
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

    fn run_readonly_ok_with_deadline(
        &mut self,
        program: &str,
        args: &[&str],
        deadline: Instant,
        cap: Duration,
    ) -> Result<Output> {
        let timeout = remaining_budget(deadline, cap)?;
        let out = self.runner.run_readonly_with_timeout(program, args, timeout)?;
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

    fn probe_brightness(&self) -> Result<f32> {
        if !self.runner.reads_real_hardware() {
            return Err(ControlError::Unavailable("no backlight".into()));
        }
        crate::probe::brightness()
            .ok_or_else(|| ControlError::Unavailable("no backlight".into()))
    }
    fn probe_wifi(&self) -> Result<bool> {
        if !self.runner.reads_real_hardware() {
            return Err(ControlError::Unavailable("no wireless".into()));
        }
        crate::probe::wifi_rfkill()
            .ok_or_else(|| ControlError::Unavailable("no wireless".into()))
    }
    fn probe_ethernet_up(&self) -> Option<bool> {
        if !self.runner.reads_real_hardware() {
            return None;
        }
        crate::probe::ethernet_up()
    }

    // ------------------------------------------------------------ display
    fn invalidate_ddc_cache(&mut self) {
        self.ddc_displays = DdcCache::Unknown;
        self.ddc_max.clear();
    }

    fn ddc_displays(&mut self, deadline: Instant) -> Result<Vec<u32>> {
        match &self.ddc_displays {
            DdcCache::Present { ids, probed_at } if probed_at.elapsed() < DDC_DETECT_TTL => {
                return Ok(ids.clone());
            }
            DdcCache::Absent { probed_at } if probed_at.elapsed() < DDC_ABSENT_TTL => {
                return Err(ControlError::Unavailable("no DDC/CI display".into()));
            }
            _ => {}
        }
        if !self.runner.which("ddcutil") {
            self.ddc_displays = DdcCache::Absent { probed_at: Instant::now() };
            return Err(ControlError::Unavailable("no backlight device or ddcutil".into()));
        }
        let out = match self.run_readonly_ok_with_deadline("ddcutil", &["detect"], deadline, DDC_TIMEOUT) {
            Ok(out) => out,
            Err(e) => {
                self.invalidate_ddc_cache();
                return Err(e);
            }
        };
        let found = parse_ddcutil_displays(&out.stdout);
        if found.is_empty() {
            self.ddc_displays = DdcCache::Absent { probed_at: Instant::now() };
            self.ddc_max.clear();
            Err(ControlError::Unavailable("no DDC/CI display".into()))
        } else {
            self.ddc_max.retain(|k, _| found.contains(k));
            self.ddc_displays = DdcCache::Present { ids: found.clone(), probed_at: Instant::now() };
            Ok(found)
        }
    }

    fn ddc_get_vcp(&mut self, disp: u32, deadline: Instant) -> Result<(u32, u32)> {
        let disp_arg = disp.to_string();
        let out = self.run_readonly_ok_with_deadline(
            "ddcutil",
            &["--display", &disp_arg, "getvcp", "10"],
            deadline,
            DDC_TIMEOUT,
        ).map_err(|e| {
            self.ddc_max.remove(&disp);
            e
        })?;
        let (cur, max) = parse_ddcutil_vcp_brightness(&out.stdout).map_err(|e| {
            self.ddc_max.remove(&disp);
            e
        })?;
        self.ddc_max.insert(disp, max);
        Ok((cur, max))
    }

    fn ddc_brightness_with_deadline(&mut self, deadline: Instant) -> Result<f32> {
        let displays = self.ddc_displays(deadline)?;
        let primary = displays[0];
        let (cur, max) = match self.ddc_get_vcp(primary, deadline) {
            Ok(pair) => pair,
            Err(e) => {
                self.invalidate_ddc_cache();
                return Err(e);
            }
        };
        Ok(clamp01(cur as f32 / max as f32))
    }

    fn ddc_brightness(&mut self) -> Result<f32> {
        let deadline = Instant::now() + DDC_DEADLINE_BUDGET;
        self.ddc_brightness_with_deadline(deadline)
    }

    fn set_ddc_brightness(&mut self, v: f32) -> Result<Outcome> {
        let deadline = Instant::now() + DDC_DEADLINE_BUDGET;
        let displays = self.ddc_displays(deadline)?;
        let clamped = clamp01(v).max(0.05);
        let mut plan = Vec::new();
        let mut failures = Vec::new();
        for &disp in &displays {
            // Ensure each target display has its own known VCP max before writing.
            let max = match self.ddc_max.get(&disp).copied() {
                Some(m) if m > 0 => m,
                _ => match self.ddc_get_vcp(disp, deadline) {
                    Ok((_, m)) => m,
                    Err(e) => {
                        failures.push(format!("display {disp}: {e}"));
                        continue;
                    }
                },
            };
            let raw = ((clamped * max as f32).round() as u32).clamp(1, max);
            let disp_arg = disp.to_string();
            let raw_arg = raw.to_string();
            let args = ["--display", disp_arg.as_str(), "setvcp", "10", raw_arg.as_str()];
            match self.run_ok_with_deadline("ddcutil", &args, deadline, DDC_TIMEOUT) {
                Ok(_) => plan.push(argv_string("ddcutil", &args)),
                Err(e) => {
                    self.ddc_max.remove(&disp);
                    failures.push(format!("display {disp}: {e}"));
                }
            }
        }
        if !failures.is_empty() {
            // Invalidate cached detection so stale display numbers are re-probed.
            self.invalidate_ddc_cache();
            let prefix = if plan.is_empty() {
                "ddc brightness failed".to_string()
            } else {
                format!("partial ddc brightness (succeeded: {})", plan.join(", "))
            };
            return Err(ControlError::Failed(format!(
                "{prefix}; failed: {}",
                failures.join("; ")
            )));
        }
        Ok(Outcome::ran(plan))
    }

    fn brightness_with_deadline(&mut self, deadline: Option<Instant>) -> Result<f32> {
        let mut confirmed_no_backlight = !self.runner.which("brightnessctl");
        if !confirmed_no_backlight {
            let info_res = match deadline {
                Some(d) => self.run_readonly_ok_with_deadline(
                    "brightnessctl",
                    &["-c", "backlight", "-m", "info"],
                    d,
                    TIMEOUT,
                ),
                None => self.run_readonly_ok("brightnessctl", &["-c", "backlight", "-m", "info"]),
            };
            match info_res {
                Ok(out) => {
                    if parse_backlight_device(&out.stdout).is_some() {
                        return parse_brightnessctl_percent(&out.stdout);
                    }
                    confirmed_no_backlight = true;
                }
                Err(e) => {
                    if is_no_backlight_error(&e) {
                        confirmed_no_backlight = true;
                    } else if let Ok(v) = self.probe_brightness() {
                        return Ok(v);
                    } else {
                        return Err(e);
                    }
                }
            }
        }
        // Read-only sysfs probe works without brightnessctl (backlight class only).
        if let Ok(v) = self.probe_brightness() {
            return Ok(v);
        }
        if !confirmed_no_backlight {
            return Err(ControlError::Unavailable("backlight probe failed".into()));
        }
        // Confirmed no /sys/class/backlight device (or brightnessctl missing): fall back to DDC/CI.
        match deadline {
            Some(d) => self.ddc_brightness_with_deadline(d.min(Instant::now() + DDC_DEADLINE_BUDGET)),
            None => self.ddc_brightness(),
        }
    }

    pub fn brightness(&mut self) -> Result<f32> {
        self.brightness_with_deadline(None)
    }
    pub fn set_brightness(&mut self, v: f32) -> Result<Outcome> {
        // 5% floor mirrors the model: never black out the panel in use.
        let clamped = clamp01(v).max(0.05);
        let pct = format!("{}%", (clamped * 100.0).round() as u32);
        if !self.live {
            if let DdcCache::Present { ids, .. } = &self.ddc_displays {
                let mut plan = Vec::new();
                for &disp in ids {
                    if let Some(&max) = self.ddc_max.get(&disp) {
                        let raw = ((clamped * max as f32).round() as u32).clamp(1, max);
                        plan.push(format!("ddcutil --display {disp} setvcp 10 {raw}"));
                    } else {
                        plan.push(format!("ddcutil --display {disp} setvcp 10 <{pct} of max>"));
                    }
                }
                return Ok(Outcome::dry(plan));
            }
            return Ok(Outcome::dry(vec![
                argv_string("brightnessctl", &["-c", "backlight", "set", &pct])
            ]));
        }
        // Explicitly verify a backlight-class device exists so an LED-only
        // machine never changes a keyboard/indicator LED as the display.
        // Only fall back to external DDC/CI monitors on confirmed absence or
        // missing brightnessctl — never on a transient probe error.
        if self.runner.which("brightnessctl") {
            match self.run_ok("brightnessctl", &["-c", "backlight", "--list", "-m"]) {
                Ok(list) => {
                    if parse_backlight_device(&list.stdout).is_some() {
                        return self.apply(("brightnessctl", vec!["-c", "backlight", "set", &pct]), None);
                    }
                    // Listing succeeded with no backlight device: confirmed absence.
                }
                Err(e) if is_no_backlight_error(&e) => {
                    // Confirmed no backlight device or brightnessctl unavailable.
                }
                Err(e) => {
                    // Transient probe error: do not redirect writes to external DDC monitors.
                    return Err(e);
                }
            }
        }
        self.set_ddc_brightness(v)
    }

    // -------------------------------------------------------------- audio
    pub fn muted(&mut self) -> Result<bool> {
        let mute = self.run_readonly_ok("pactl", &["get-sink-mute", "@DEFAULT_SINK@"])?;
        parse_pactl_mute(&mute.stdout)
    }
    pub fn volume(&mut self) -> Result<(f32, bool)> {
        let vol = self.run_readonly_ok("pactl", &["get-sink-volume", "@DEFAULT_SINK@"])?;
        let mute = self.run_readonly_ok("pactl", &["get-sink-mute", "@DEFAULT_SINK@"])?;
        Ok((parse_pactl_percent(&vol.stdout)?, parse_pactl_mute(&mute.stdout)?))
    }
    pub fn set_volume(&mut self, v: f32) -> Result<Outcome> {
        let pct_u32 = (clamp01(v) * 100.0).round() as u32;
        let pct = format!("{pct_u32}%");
        let mut plan = vec![argv_string("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &pct])];
        if pct_u32 > 0 {
            plan.push(argv_string("pactl", &["set-sink-mute", "@DEFAULT_SINK@", "0"]));
        }
        if !self.live {
            return Ok(Outcome::dry(plan));
        }
        self.run_ok("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &pct])?;
        if pct_u32 > 0 {
            // Raising volume unmutes (model rule, now also real).
            // Propagate failure so callers never claim audible volume while muted.
            self.run_ok("pactl", &["set-sink-mute", "@DEFAULT_SINK@", "0"])?;
        }
        Ok(Outcome::ran(plan))
    }
    pub fn set_muted(&mut self, muted: bool) -> Result<Outcome> {
        self.apply(("pactl", vec!["set-sink-mute", "@DEFAULT_SINK@",
                                  if muted { "1" } else { "0" }]), None)
    }

    // ------------------------------------------------------------- radios
    pub fn wifi(&mut self) -> Result<bool> {
        match self.run_readonly_ok("nmcli", &["radio", "wifi"]) {
            Ok(out) => parse_nmcli_radio(&out.stdout),
            Err(_) => match self.run_readonly_ok("rfkill", &["list", "wlan"]) {
                Ok(out) => parse_rfkill_wlan_unblocked(&out.stdout),
                Err(_) => self.probe_wifi(),
            },
        }
    }
    pub fn network_state(&mut self, wifi_radio: Option<bool>) -> NetworkState {
        let dev = self
            .run_readonly_ok("nmcli", &["-t", "-f", "TYPE,STATE", "device", "status"])
            .ok()
            .and_then(|out| parse_nmcli_device_status(&out.stdout));
        let sysfs_eth_up = self.probe_ethernet_up() == Some(true);
        let Some(dev) = dev else {
            // Device status query failed or unparseable: preserve uncertainty
            // rather than claiming Wi-Fi is disconnected without evidence.
            return if sysfs_eth_up {
                NetworkState::Ethernet
            } else if wifi_radio == Some(false) {
                NetworkState::Off
            } else {
                NetworkState::Unknown
            };
        };
        let eth_up = dev.ethernet_connected || sysfs_eth_up;
        if dev.wifi_connected && wifi_radio != Some(false) {
            NetworkState::WifiConnected
        } else if eth_up {
            NetworkState::Ethernet
        } else if dev.wifi_unavailable || !dev.wifi_present {
            NetworkState::Unavailable
        } else if wifi_radio == Some(true) {
            NetworkState::WifiDisconnected
        } else if wifi_radio == Some(false) {
            NetworkState::Off
        } else {
            NetworkState::Unknown
        }
    }
    pub fn set_wifi(&mut self, on: bool) -> Result<Outcome> {
        self.apply(
            ("nmcli", vec!["radio", "wifi", if on { "on" } else { "off" }]),
            Some(("rfkill", vec![if on { "unblock" } else { "block" }, "wlan"])))
    }
    pub fn bluetooth(&mut self) -> Result<bool> {
        let out = self.run_readonly_ok("bluetoothctl", &["show"])?;
        parse_bluetooth_powered(&out.stdout)
    }
    pub fn set_bluetooth(&mut self, on: bool) -> Result<Outcome> {
        self.apply(
            ("bluetoothctl", vec!["power", if on { "on" } else { "off" }]),
            Some(("rfkill", vec![if on { "unblock" } else { "block" }, "bluetooth"])))
    }
    /// Centralized airplane transition shared by daemon and UI local fallback.
    /// Manages Wi-Fi and Bluetooth only (same scope on enter and exit; never
    /// `rfkill block all` or `nmcli radio all`).
    /// - Enter: in live mode, captures actual Wi-Fi/Bluetooth power with no
    ///   fallback to cached/default values (`None` if probe fails), then turns
    ///   both managed radios off.
    /// - Exit: restores only radios whose remembered state is `Some(...)`,
    ///   safely skipping `None` (unknown) radios and reporting an error.
    pub fn apply_airplane(
        &mut self,
        on: bool,
        radios: RadioState,
    ) -> AirplaneReport {
        if on {
            if !self.live {
                return AirplaneReport {
                    outcome: Outcome::dry(vec![
                        "nmcli radio wifi off".into(),
                        "bluetoothctl power off".into(),
                    ]),
                    radios,
                    wifi: RadioOp::DryRun,
                    bluetooth: RadioOp::DryRun,
                    warnings: Vec::new(),
                    error: None,
                };
            }
            let mut warnings = Vec::new();
            let wifi_cap = match self.wifi() {
                Ok(v) => Some(v),
                Err(e) => {
                    warnings.push(format!("wifi capture unknown: {e}"));
                    None
                }
            };
            let bt_cap = match self.bluetooth() {
                Ok(v) => Some(v),
                Err(e) => {
                    warnings.push(format!("bluetooth capture unknown: {e}"));
                    None
                }
            };
            let remembered = RadioState { wifi: wifi_cap, bluetooth: bt_cap };
            let mut plan = Vec::new();
            let mut errs = Vec::new();
            let mut ok_parts = Vec::new();
            let wifi_op = match self.set_wifi(false) {
                Ok(w) => {
                    plan.extend(w.plan);
                    ok_parts.push("wifi");
                    RadioOp::Applied(false)
                }
                Err(e) => {
                    errs.push(format!("wifi: {e}"));
                    RadioOp::Failed(e.to_string())
                }
            };
            let bt_op = match self.set_bluetooth(false) {
                Ok(b) => {
                    plan.extend(b.plan);
                    ok_parts.push("bluetooth");
                    RadioOp::Applied(false)
                }
                Err(e) => {
                    errs.push(format!("bluetooth: {e}"));
                    RadioOp::Failed(e.to_string())
                }
            };
            let error = if errs.is_empty() {
                None
            } else if ok_parts.is_empty() {
                Some(format!("airplane enter failed ({})", errs.join("; ")))
            } else {
                Some(format!(
                    "partial airplane enter (off: {}; failed: {})",
                    ok_parts.join(", "),
                    errs.join("; "),
                ))
            };
            AirplaneReport {
                outcome: Outcome::ran(plan),
                radios: remembered,
                wifi: wifi_op,
                bluetooth: bt_op,
                warnings,
                error,
            }
        } else {
            if !self.live {
                let mut plan = Vec::new();
                let mut skipped = Vec::new();
                let wifi_op = match radios.wifi {
                    Some(w) => {
                        if let Ok(out) = self.set_wifi(w) { plan.extend(out.plan); }
                        RadioOp::DryRun
                    }
                    None => {
                        skipped.push("wifi");
                        RadioOp::SkippedUnknown
                    }
                };
                let bt_op = match radios.bluetooth {
                    Some(b) => {
                        if let Ok(out) = self.set_bluetooth(b) { plan.extend(out.plan); }
                        RadioOp::DryRun
                    }
                    None => {
                        skipped.push("bluetooth");
                        RadioOp::SkippedUnknown
                    }
                };
                let error = if skipped.is_empty() {
                    None
                } else {
                    Some(format!(
                        "airplane exit skipped unknown radio(s): {}",
                        skipped.join(", "),
                    ))
                };
                return AirplaneReport {
                    outcome: Outcome::dry(plan),
                    radios,
                    wifi: wifi_op,
                    bluetooth: bt_op,
                    warnings: Vec::new(),
                    error,
                };
            }
            let mut plan = Vec::new();
            let mut errs = Vec::new();
            let mut skipped = Vec::new();
            let wifi_op = match radios.wifi {
                Some(w) => match self.set_wifi(w) {
                    Ok(out) => {
                        plan.extend(out.plan);
                        RadioOp::Applied(w)
                    }
                    Err(e) => {
                        errs.push(format!("wifi: {e}"));
                        RadioOp::Failed(e.to_string())
                    }
                },
                None => {
                    skipped.push("wifi");
                    RadioOp::SkippedUnknown
                }
            };
            let bt_op = match radios.bluetooth {
                Some(b) => match self.set_bluetooth(b) {
                    Ok(out) => {
                        plan.extend(out.plan);
                        RadioOp::Applied(b)
                    }
                    Err(e) => {
                        errs.push(format!("bluetooth: {e}"));
                        RadioOp::Failed(e.to_string())
                    }
                },
                None => {
                    skipped.push("bluetooth");
                    RadioOp::SkippedUnknown
                }
            };
            let error = if errs.is_empty() && skipped.is_empty() {
                None
            } else {
                let mut parts = Vec::new();
                if !errs.is_empty() {
                    parts.push(format!("failed: {}", errs.join("; ")));
                }
                if !skipped.is_empty() {
                    parts.push(format!("skipped unknown radio(s): {}", skipped.join(", ")));
                }
                Some(format!("airplane exit restore incomplete ({})", parts.join("; ")))
            };
            AirplaneReport {
                outcome: Outcome::ran(plan),
                radios,
                wifi: wifi_op,
                bluetooth: bt_op,
                warnings: Vec::new(),
                error,
            }
        }
    }
    /// Reconcile a failed airplane exit report against actual radio readback.
    /// Keeps airplane mode (and remembered states) only on total setter failure
    /// when readback confirms radios are still off or unknown.
    pub fn reconcile_airplane_exit(&mut self, rep: &AirplaneReport) -> AirplaneExitReconcile {
        let any_applied = matches!(rep.wifi, RadioOp::Applied(_))
            || matches!(rep.bluetooth, RadioOp::Applied(_));
        let any_failed = matches!(rep.wifi, RadioOp::Failed(_))
            || matches!(rep.bluetooth, RadioOp::Failed(_));
        let wifi = match rep.wifi {
            RadioOp::Applied(w) => Some(w),
            _ => self.wifi().ok(),
        };
        let bluetooth = match rep.bluetooth {
            RadioOp::Applied(b) => Some(b),
            _ => self.bluetooth().ok(),
        };
        let readback_confirmed_on = any_failed
            && !any_applied
            && (wifi == Some(true) || bluetooth == Some(true));
        let stay_in_airplane = any_failed && !any_applied && !readback_confirmed_on;
        AirplaneExitReconcile {
            stay_in_airplane,
            wifi,
            bluetooth,
            readback_confirmed_on,
        }
    }
    pub fn transition_airplane(
        &mut self,
        on: bool,
        radios: RadioState,
    ) -> Result<AirplaneOutcome> {
        let rep = self.apply_airplane(on, radios);
        match rep.error {
            None => Ok(AirplaneOutcome { outcome: rep.outcome, radios: rep.radios }),
            Some(msg) => Err(ControlError::Failed(msg)),
        }
    }
    pub fn set_airplane(&mut self, on: bool) -> Result<Outcome> {
        self.transition_airplane(on, RadioState { wifi: Some(true), bluetooth: Some(true) })
            .map(|a| a.outcome)
    }

    // ------------------------------------------------------- dark / focus
    pub fn dark(&mut self) -> Result<bool> {
        if self.runner.which("gsettings") {
            if let Ok(out) = self.run_readonly_ok("gsettings",
                &["get", "org.gnome.desktop.interface", "color-scheme"]) {
                if let Ok(dark) = parse_color_scheme(&out.stdout) {
                    return Ok(dark);
                }
            }
        }
        // xdg-desktop-portal Settings over D-Bus: 1=dark, 2=light, 0=none.
        let out = self.run_readonly_ok("busctl", &["--user", "call",
            "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings", "ReadOne", "ss",
            "org.freedesktop.appearance", "color-scheme"])?;
        parse_portal_color_scheme(&out.stdout)
    }
    pub fn set_dark(&mut self, on: bool) -> Result<Outcome> {
        let scheme = if on { "prefer-dark" } else { "default" };
        let plasma = if on { "BreezeDark" } else { "BreezeLight" };
        // Do NOT force `gtk-theme`: it would overwrite custom user themes
        // (GTK4/libadwaita and modern apps follow `color-scheme` / portal).
        let plan = vec![
            argv_string("gsettings", &["set", "org.gnome.desktop.interface",
                                       "color-scheme", scheme]),
            argv_string("plasma-apply-colorscheme", &[plasma]),
        ];
        if !self.live {
            return Ok(Outcome::dry(plan));
        }
        // Apply to every toolkit present (GTK/portal + KDE) and report any
        // partial failure explicitly instead of masking it.
        let mut ran = Vec::new();
        let mut errs = Vec::new();
        if self.runner.which("gsettings") {
            match self.run_ok("gsettings", &["set", "org.gnome.desktop.interface",
                                             "color-scheme", scheme]) {
                Ok(_) => {
                    ran.push(argv_string("gsettings", &["set", "org.gnome.desktop.interface",
                                                        "color-scheme", scheme]));
                }
                Err(e) => errs.push(format!("gsettings: {e}")),
            }
        }
        if self.runner.which("plasma-apply-colorscheme") {
            match self.run_ok("plasma-apply-colorscheme", &[plasma]) {
                Ok(_) => {
                    ran.push(argv_string("plasma-apply-colorscheme", &[plasma]));
                }
                Err(e) => errs.push(format!("plasma-apply-colorscheme: {e}")),
            }
        }
        if ran.is_empty() && errs.is_empty() {
            Err(ControlError::Unavailable(
                "no gsettings or plasma-apply-colorscheme".into()))
        } else if !errs.is_empty() {
            let prefix = if ran.is_empty() {
                String::new()
            } else {
                format!("partial dark apply (succeeded: {}); ", ran.join(", "))
            };
            Err(ControlError::Failed(format!("{prefix}failed: {}", errs.join("; "))))
        } else {
            Ok(Outcome::ran(ran))
        }
    }

    /// Focus = Matcha notification DND (daemon-owned). No external tool
    /// to run; the outcome says so instead of faking a command.
    pub fn set_focus(&mut self, _on: bool) -> Result<Outcome> {
        Ok(Outcome { executed: true, plan: vec!["internal: notifications dnd".into()] })
    }

    /// Fresh read for live toggle direction (Wi-Fi, Bluetooth, Dark).
    pub fn read_tile(&mut self, tile: Tile) -> Result<bool> {
        match tile {
            Tile::Wifi => self.wifi(),
            Tile::Bluetooth => self.bluetooth(),
            Tile::Dark => self.dark(),
            Tile::Focus | Tile::Airplane => {
                Err(ControlError::Unavailable("no hardware probe for tile".into()))
            }
        }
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
        let out = self.run_readonly_ok("brightnessctl", &["--list", "-m"])?;
        let found = parse_keyboard_device(&out.stdout);
        // Only cache after a successful listing so a transient error
        // does not permanently disable keyboard backlight control.
        self.keyboard_device = Some(found.clone());
        found.ok_or_else(|| ControlError::Unavailable("no keyboard backlight".into()))
    }
    pub fn keyboard_backlight(&mut self) -> Result<f32> {
        let dev = self.keyboard_device()?;
        let out = self.run_readonly_ok("brightnessctl", &["-d", &dev, "-m", "info"])?;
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

    /// Returns `true` if a live `brightnessctl --list -m` succeeded and
    /// confirmed no `*kbd*` LED exists.
    pub fn keyboard_confirmed_absent(&self) -> bool {
        matches!(self.keyboard_device, Some(None))
    }

    // ----------------------------------------------------------- LocalSend
    /// Distinguishes confirmed available/absent from unknown (failed
    /// flatpak listing). Read-only so it populates snapshot in dry-run too.
    pub fn localsend_status(&mut self) -> Result<bool> {
        if self.runner.which("localsend") || self.runner.which("localsend_app") {
            return Ok(true);
        }
        if !self.runner.which("flatpak") {
            return Ok(false);
        }
        let out = self.run_readonly_ok("flatpak", &["list", "--app", "--columns=application"])?;
        Ok(out.stdout.lines().any(|l| l.trim() == "org.localsend.localsend_app"))
    }
    pub fn localsend_available(&mut self) -> bool {
        self.localsend_status().unwrap_or(false)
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

    /// Panel-show refresh bounded by `SNAPSHOT_BUDGET`. Each probe fails
    /// independently to `None`; if the shared budget expires, remaining
    /// controls keep their cached snapshot value (or `None`/unknown if never
    /// probed) instead of stacking sequential timeouts.
    pub fn snapshot(&mut self) -> Snapshot {
        self.snapshot_with_budget(SNAPSHOT_BUDGET)
    }

    fn snapshot_with_budget(&mut self, budget: Duration) -> Snapshot {
        let deadline = Instant::now() + budget;
        let cached = self.last_snapshot.clone().unwrap_or_default();
        self.snapshot_deadline = Some(deadline);
        // Re-probe confirmed keyboard absence on snapshot so newly exposed
        // `*kbd*` LEDs are discovered without restarting the daemon.
        if matches!(self.keyboard_device, Some(None)) {
            self.keyboard_device = None;
        }
        let has_time = || Instant::now() < deadline;

        let (volume, muted) = if has_time() {
            match self.volume() {
                Ok((v, m)) => (Some(v), Some(m)),
                Err(_) => (None, None),
            }
        } else {
            (cached.volume, cached.muted)
        };
        let wifi = if has_time() { self.wifi().ok() } else { cached.wifi };
        let network_state = if has_time() {
            self.network_state(wifi)
        } else {
            cached.network_state
        };
        let (keyboard, keyboard_absent) = if has_time() {
            let k = self.keyboard_backlight().ok();
            let absent = k.is_none() && self.keyboard_confirmed_absent();
            (k, absent)
        } else {
            (cached.keyboard, cached.keyboard_absent)
        };
        let (localsend_available, localsend_known) = if has_time() {
            match self.localsend_status() {
                Ok(avail) => (avail, true),
                Err(_) => (false, false),
            }
        } else {
            (cached.localsend_available, cached.localsend_known)
        };
        let bluetooth = if has_time() { self.bluetooth().ok() } else { cached.bluetooth };
        let dark = if has_time() { self.dark().ok() } else { cached.dark };
        let brightness = if has_time() {
            self.brightness_with_deadline(Some(deadline)).ok()
        } else {
            cached.brightness
        };
        self.snapshot_deadline = None;
        let snap = Snapshot {
            brightness,
            volume,
            muted,
            wifi,
            network_state,
            bluetooth,
            dark,
            keyboard,
            keyboard_absent,
            localsend_available,
            localsend_known,
        };
        self.last_snapshot = Some(snap.clone());
        snap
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

/// First `backlight` class device from `brightnessctl -c backlight --list -m`.
pub fn parse_backlight_device(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let fields: Vec<&str> = line.trim().split(',').collect();
        (fields.len() >= 2 && fields[1] == "backlight")
            .then(|| fields[0].to_string())
    })
}

/// Valid display numbers from `ddcutil detect` (standard or `--brief`).
/// Skips `Invalid display` sections and non-numeric headers.
pub fn parse_ddcutil_displays(text: &str) -> Vec<u32> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Display ") {
            if let Some(tok) = rest.split_whitespace().next() {
                if let Ok(n) = tok.parse::<u32>() {
                    if n > 0 && !out.contains(&n) {
                        out.push(n);
                    }
                }
            }
        }
    }
    out
}

/// Parse `ddcutil getvcp 10` (both verbose and `--brief`) into `(current, max)`.
pub fn parse_ddcutil_vcp_brightness(text: &str) -> Result<(u32, u32)> {
    for line in text.lines() {
        let t = line.trim();
        // Brief format: `VCP 10 C 45 100`
        let parts: Vec<&str> = t.split_whitespace().collect();
        if parts.len() >= 5
            && parts[0] == "VCP"
            && parts[1].eq_ignore_ascii_case("10")
            && parts[2] == "C"
        {
            if let (Ok(cur), Ok(max)) = (parts[3].parse::<u32>(), parts[4].parse::<u32>()) {
                if max > 0 {
                    return Ok((cur.min(max), max));
                }
                return Err(ControlError::Parse(format!("ddcutil max=0: {text:?}")));
            }
        }
        // Verbose format: `VCP code 0x10 (...): current value =   45, max value =  100`
        if let (Some(ci), Some(mi)) = (t.find("current value ="), t.find("max value =")) {
            let cur_s = t[ci + "current value =".len()..]
                .split(',')
                .next()
                .map(str::trim)
                .unwrap_or("");
            let max_s = t[mi + "max value =".len()..]
                .split(',')
                .next()
                .map(str::trim)
                .unwrap_or("");
            if let (Ok(cur), Ok(max)) = (cur_s.parse::<u32>(), max_s.parse::<u32>()) {
                if max > 0 {
                    return Ok((cur.min(max), max));
                }
                return Err(ControlError::Parse(format!("ddcutil max=0: {text:?}")));
            }
        }
    }
    Err(ControlError::Parse(format!("ddcutil getvcp 10: {text:?}")))
}

/// Summary of `nmcli -t -f TYPE,STATE device status`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NmcliDevices {
    pub wifi_present: bool,
    pub wifi_connected: bool,
    pub wifi_unavailable: bool,
    pub ethernet_connected: bool,
}

/// Parse `nmcli -t -f TYPE,STATE device status` (C locale).
/// Returns `None` when no valid `type:state` lines are present.
pub fn parse_nmcli_device_status(text: &str) -> Option<NmcliDevices> {
    let mut info = NmcliDevices::default();
    let mut any = false;
    for line in text.lines() {
        let Some((ty, state)) = line.trim().split_once(':') else { continue };
        let state = state.trim();
        any = true;
        match ty.trim() {
            "wifi" => {
                info.wifi_present = true;
                if state == "connected" {
                    info.wifi_connected = true;
                } else if state == "unavailable" {
                    info.wifi_unavailable = true;
                }
            }
            "ethernet" => {
                if state == "connected" {
                    info.ethernet_connected = true;
                }
            }
            _ => {}
        }
    }
    any.then_some(info)
}

/// Parse `rfkill list wlan` (C locale): `Ok(true)` if at least one wlan
/// block section exists and none are soft- or hard-blocked.
pub fn parse_rfkill_wlan_unblocked(text: &str) -> Result<bool> {
    let mut found = false;
    let mut blocked = false;
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Soft blocked:") {
            found = true;
            match rest.trim() {
                "yes" => blocked = true,
                "no" => {}
                other => return Err(ControlError::Parse(format!("rfkill soft: {other:?}"))),
            }
        } else if let Some(rest) = t.strip_prefix("Hard blocked:") {
            found = true;
            match rest.trim() {
                "yes" => blocked = true,
                "no" => {}
                other => return Err(ControlError::Parse(format!("rfkill hard: {other:?}"))),
            }
        }
    }
    if !found {
        return Err(ControlError::Parse(format!("rfkill list wlan: {text:?}")));
    }
    Ok(!blocked)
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
    fn live_gate_requires_exact_live_value() {
        for bad in [None, Some(""), Some("0"), Some("1"), Some("true"),
                    Some("LIVE"), Some(" live"), Some("live "), Some("junk")] {
            let mock = MockRunner::new().available("localsend")
                .on("brightnessctl -c backlight --list -m",
                    "intel_backlight,backlight,720,72%,1000\n");
            let mut c = Controls::from_env_value(bad, Box::new(mock.clone()));
            assert!(!c.is_live(), "gate leaked for {bad:?}");
            assert!(!c.set_brightness(0.5).unwrap().executed);
            assert!(!c.set_volume(0.5).unwrap().executed);
            assert!(!c.set_muted(true).unwrap().executed);
            assert!(!c.set_wifi(false).unwrap().executed);
            assert!(!c.set_bluetooth(false).unwrap().executed);
            assert!(!c.set_dark(false).unwrap().executed);
            assert!(!c.set_airplane(true).unwrap().executed);
            assert!(!c.set_keyboard_backlight(0.5).unwrap().executed);
            assert!(!c.launch_localsend().unwrap().executed);
            assert!(mock.calls().is_empty(), "calls leaked for {bad:?}: {:?}", mock.calls());
            assert!(mock.spawned().is_empty(), "spawn leaked for {bad:?}: {:?}", mock.spawned());
        }
        let mock = MockRunner::new().available("localsend");
        let c = Controls::from_env_value(Some("live"), Box::new(mock));
        assert!(c.is_live());
    }

    #[test]
    fn build_command_sets_c_locale() {
        let cmd = build_command("nmcli", &["radio", "wifi"]);
        let has_lc_all_c = cmd.get_envs().any(|(k, v)| {
            k == std::ffi::OsStr::new("LC_ALL") && v == Some(std::ffi::OsStr::new("C"))
        });
        assert!(has_lc_all_c, "parsed commands must run with LC_ALL=C");
    }

    #[test]
    fn wait_timeout_bounds_descendant_holding_stdout() {
        // Read-only test process: parent exits immediately while a short-lived
        // descendant inherits stdout. Pipe draining must time out cleanly.
        let child = Command::new("sh")
            .args(["-c", "(sleep 1) & exit 0"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let start = Instant::now();
        let err = wait_timeout_with(child, "sh", Duration::from_millis(150)).unwrap_err();
        assert!(start.elapsed() < Duration::from_millis(750),
                "pipe drain exceeded bound: {:?}", start.elapsed());
        assert!(err.to_string().contains("timed out"), "{err}");
    }

    #[test]
    fn sliders_run_exact_argv_and_clamp() {
        let mock = MockRunner::new()
            .on("brightnessctl -c backlight --list -m",
                "intel_backlight,backlight,720,72%,1000\n");
        let mut c = live(mock.clone());
        assert!(c.set_brightness(0.0).unwrap().executed);
        assert!(c.set_brightness(0.72).unwrap().executed);
        let vol_out = c.set_volume(0.4).unwrap();
        assert!(vol_out.executed);
        assert_eq!(vol_out.plan, [
            "pactl set-sink-volume @DEFAULT_SINK@ 40%",
            "pactl set-sink-mute @DEFAULT_SINK@ 0",
        ]);
        assert!(c.set_muted(true).unwrap().executed);
        assert_eq!(mock.calls(), [
            "brightnessctl -c backlight --list -m",
            "brightnessctl -c backlight set 5%", // floor, never black
            "brightnessctl -c backlight --list -m",
            "brightnessctl -c backlight set 72%",
            "pactl set-sink-volume @DEFAULT_SINK@ 40%",
            "pactl set-sink-mute @DEFAULT_SINK@ 0", // raise unmutes
            "pactl set-sink-mute @DEFAULT_SINK@ 1",
        ]);
    }

    #[test]
    fn display_brightness_rejects_led_only_machine() {
        let mock = MockRunner::new()
            .on("brightnessctl -c backlight --list -m",
                "tpacpi::kbd_backlight,leds,1,50%,2\n")
            .on("brightnessctl -c backlight -m info",
                "tpacpi::kbd_backlight,leds,1,50%,2\n");
        let mut c = live(mock.clone());
        assert!(matches!(c.set_brightness(0.5), Err(ControlError::Unavailable(_))));
        assert!(mock.calls().iter().all(|call| !call.contains(" set ")),
                "must never invoke set on LED-only machine: {:?}", mock.calls());
        // Empty listing also returns Unavailable with zero set calls.
        let mock = MockRunner::new()
            .on("brightnessctl -c backlight --list -m", "");
        let mut c = live(mock.clone());
        assert!(matches!(c.set_brightness(0.5), Err(ControlError::Unavailable(_))));
        assert!(mock.calls().iter().all(|call| !call.contains(" set ")));
    }

    #[test]
    fn volume_unmute_failure_propagates() {
        let mock = MockRunner::new()
            .on_fail("pactl set-sink-mute @DEFAULT_SINK@ 0", "access denied");
        let mut c = live(mock.clone());
        let err = c.set_volume(0.4).unwrap_err();
        assert!(matches!(err, ControlError::Failed(_)));
        assert!(err.to_string().contains("access denied"), "{err}");
        assert_eq!(mock.calls(), [
            "pactl set-sink-volume @DEFAULT_SINK@ 40%",
            "pactl set-sink-mute @DEFAULT_SINK@ 0",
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
            "nmcli radio wifi", "bluetoothctl show", // capture pre-airplane state
            "nmcli radio wifi off", "rfkill block wlan",
            "bluetoothctl power off", // scoped airplane: wifi + bluetooth only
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
    fn airplane_transition_captures_restores_and_propagates_errors() {
        // Enter captures live hardware (wifi off, bt on) ignoring caller fallback,
        // and only toggles managed radios (never `rfkill block all` / `nmcli radio all`).
        let mock = MockRunner::new()
            .on("nmcli radio wifi", "disabled\n")
            .on("bluetoothctl show", "Controller AA\n\tPowered: yes\n");
        let mut c = live(mock.clone());
        let enter = c.transition_airplane(
            true,
            RadioState { wifi: Some(true), bluetooth: Some(false) },
        ).unwrap();
        assert_eq!(enter.radios, RadioState { wifi: Some(false), bluetooth: Some(true) });
        assert!(enter.outcome.executed);
        assert_eq!(mock.calls(), [
            "nmcli radio wifi",
            "bluetoothctl show",
            "nmcli radio wifi off",
            "bluetoothctl power off",
        ]);
        assert!(mock.calls().iter().all(|call| !call.contains("block all") && !call.contains("radio all")));

        // Exit restores only remembered radios (same managed scope).
        let mock = MockRunner::new();
        let mut c = live(mock.clone());
        let exit = c.transition_airplane(false, enter.radios).unwrap();
        assert!(exit.outcome.executed);
        assert_eq!(mock.calls(), [
            "nmcli radio wifi off",
            "bluetoothctl power on",
        ]);

        // Partial entry failure (wifi off ok, bluetooth off fails) reports both.
        let mock = MockRunner::new()
            .on("nmcli radio wifi", "enabled\n")
            .on("bluetoothctl show", "Controller AA\n\tPowered: yes\n")
            .on_fail("bluetoothctl power off", "bt down")
            .on_fail("rfkill block bluetooth", "no rfkill");
        let mut c = live(mock);
        let err = c.transition_airplane(
            true,
            RadioState { wifi: Some(true), bluetooth: Some(true) },
        ).unwrap_err();
        assert!(err.to_string().contains("partial"), "{err}");
        assert!(err.to_string().contains("bluetooth"), "{err}");

        // Exit restore failure propagates error instead of silent ignore.
        let mock = MockRunner::new()
            .on_fail("bluetoothctl power on", "blocked")
            .on_fail("rfkill unblock bluetooth", "denied");
        let mut c = live(mock);
        let err = c.transition_airplane(
            false,
            RadioState { wifi: Some(true), bluetooth: Some(true) },
        ).unwrap_err();
        assert!(err.to_string().contains("bluetooth"), "{err}");
    }

    #[test]
    fn airplane_failed_capture_preserves_unknown_and_skips_unsafe_restore() {
        // Failed wifi capture MUST remain None (never fall back to caller Some(true)).
        let mock = MockRunner::new()
            .on_fail("nmcli radio wifi", "nm down")
            .on_fail("rfkill list wlan", "no rfkill")
            .on("bluetoothctl show", "Controller AA\n\tPowered: no\n");
        let mut c = live(mock.clone());
        let rep = c.apply_airplane(
            true,
            RadioState { wifi: Some(true), bluetooth: Some(true) },
        );
        assert!(rep.error.is_none(), "{rep:?}");
        assert_eq!(rep.radios, RadioState { wifi: None, bluetooth: Some(false) });
        assert!(rep.warnings.iter().any(|w| w.contains("wifi")), "{rep:?}");

        // Exit with unknown wifi skips wifi setter completely and errors honestly.
        let mock = MockRunner::new();
        let mut c = live(mock.clone());
        let err = c.transition_airplane(false, rep.radios).unwrap_err();
        assert!(err.to_string().contains("wifi"), "{err}");
        assert_eq!(mock.calls(), ["bluetoothctl power off"]);

        // Exit with both unknown runs zero setters and errors honestly.
        let mock = MockRunner::new();
        let mut c = live(mock.clone());
        let err = c.transition_airplane(
            false,
            RadioState { wifi: None, bluetooth: None },
        ).unwrap_err();
        assert!(err.to_string().contains("wifi") && err.to_string().contains("bluetooth"), "{err}");
        assert!(mock.calls().is_empty(), "must not run setters for unknown radios: {:?}", mock.calls());
    }

    #[test]
    fn airplane_exit_reconcile_handles_readback_on_vs_off_vs_unknown() {
        // Total exit failure with readback confirming wifi on -> leave airplane.
        let mock = MockRunner::new()
            .on_fail("nmcli radio wifi on", "denied")
            .on_fail("rfkill unblock wlan", "denied")
            .on_fail("bluetoothctl power on", "denied")
            .on_fail("rfkill unblock bluetooth", "denied")
            .on("nmcli radio wifi", "enabled\n")
            .on("bluetoothctl show", "Controller AA\n\tPowered: no\n");
        let mut c = live(mock);
        let rep = c.apply_airplane(false, RadioState { wifi: Some(true), bluetooth: Some(true) });
        assert!(rep.error.is_some());
        let rec = c.reconcile_airplane_exit(&rep);
        assert_eq!(rec, AirplaneExitReconcile {
            stay_in_airplane: false,
            wifi: Some(true),
            bluetooth: Some(false),
            readback_confirmed_on: true,
        });

        // Total exit failure with readback confirming both off -> stay in airplane.
        let mock = MockRunner::new()
            .on_fail("nmcli radio wifi on", "denied")
            .on_fail("rfkill unblock wlan", "denied")
            .on_fail("bluetoothctl power on", "denied")
            .on_fail("rfkill unblock bluetooth", "denied")
            .on("nmcli radio wifi", "disabled\n")
            .on("bluetoothctl show", "Controller AA\n\tPowered: no\n");
        let mut c = live(mock);
        let rep = c.apply_airplane(false, RadioState { wifi: Some(true), bluetooth: Some(true) });
        let rec = c.reconcile_airplane_exit(&rep);
        assert_eq!(rec, AirplaneExitReconcile {
            stay_in_airplane: true,
            wifi: Some(false),
            bluetooth: Some(false),
            readback_confirmed_on: false,
        });

        // Total exit failure with unknown readback -> stay in airplane with None states.
        let mock = MockRunner::new()
            .on_fail("nmcli radio wifi on", "denied")
            .on_fail("rfkill unblock wlan", "denied")
            .on_fail("bluetoothctl power on", "denied")
            .on_fail("rfkill unblock bluetooth", "denied")
            .on_fail("nmcli radio wifi", "nm down")
            .on_fail("rfkill list wlan", "no rfkill")
            .on_fail("bluetoothctl show", "no controller");
        let mut c = live(mock);
        let rep = c.apply_airplane(false, RadioState { wifi: Some(true), bluetooth: Some(true) });
        let rec = c.reconcile_airplane_exit(&rep);
        assert_eq!(rec, AirplaneExitReconcile {
            stay_in_airplane: true,
            wifi: None,
            bluetooth: None,
            readback_confirmed_on: false,
        });

        // Single-side readback on + other side unknown -> still leave airplane.
        let mock = MockRunner::new()
            .on_fail("nmcli radio wifi on", "denied")
            .on_fail("rfkill unblock wlan", "denied")
            .on_fail("bluetoothctl power on", "denied")
            .on_fail("rfkill unblock bluetooth", "denied")
            .on_fail("nmcli radio wifi", "nm down")
            .on_fail("rfkill list wlan", "no rfkill")
            .on("bluetoothctl show", "Controller AA\n\tPowered: yes\n");
        let mut c = live(mock);
        let rep = c.apply_airplane(false, RadioState { wifi: Some(true), bluetooth: Some(true) });
        let rec = c.reconcile_airplane_exit(&rep);
        assert_eq!(rec, AirplaneExitReconcile {
            stay_in_airplane: false,
            wifi: None,
            bluetooth: Some(true),
            readback_confirmed_on: true,
        });
    }

    #[test]
    fn keyboard_confirmed_absence_reprobes_on_snapshot() {
        let mock = MockRunner::new()
            .on("brightnessctl --list -m", "intel_backlight,backlight,720,72%,1000\n");
        let mut c = live(mock.clone());
        let s1 = c.snapshot();
        assert_eq!(s1.keyboard, None);
        assert!(s1.keyboard_absent);

        // Device later appears; next snapshot must re-probe and discover it.
        mock.inner.lock().unwrap().replies.insert(
            "brightnessctl --list -m".to_string(),
            Ok(Output {
                success: true,
                stdout: "intel_backlight,backlight,720,72%,1000\n\
                         tpacpi::kbd_backlight,leds,1,50%,2\n".to_string(),
                stderr: String::new(),
            }),
        );
        mock.inner.lock().unwrap().replies.insert(
            "brightnessctl -d tpacpi::kbd_backlight -m info".to_string(),
            Ok(Output {
                success: true,
                stdout: "tpacpi::kbd_backlight,leds,1,50%,2\n".to_string(),
                stderr: String::new(),
            }),
        );
        let s2 = c.snapshot();
        assert_eq!(s2.keyboard, Some(0.5));
        assert!(!s2.keyboard_absent);
    }

    #[test]
    fn wifi_fallback_uses_rfkill_not_operstate() {
        // Enabled-but-disconnected wlan via rfkill reads Ok(true).
        let mock = MockRunner::new()
            .on_fail("nmcli radio wifi", "NetworkManager not running")
            .on("rfkill list wlan",
                "0: phy0: Wireless LAN\n\tSoft blocked: no\n\tHard blocked: no\n");
        let mut c = live(mock);
        assert_eq!(c.wifi().unwrap(), true);

        // Soft-blocked reads Ok(false).
        let mock = MockRunner::new()
            .on_fail("nmcli radio wifi", "NetworkManager not running")
            .on("rfkill list wlan",
                "0: phy0: Wireless LAN\n\tSoft blocked: yes\n\tHard blocked: no\n");
        let mut c = live(mock);
        assert_eq!(c.wifi().unwrap(), false);

        // Localized / malformed nmcli stays Parse error (unknown), does not fake.
        let mock = MockRunner::new()
            .on("nmcli radio wifi", "activado\n");
        let mut c = live(mock);
        assert!(matches!(c.wifi(), Err(ControlError::Parse(_))));

        // Malformed rfkill output stays Parse error.
        let mock = MockRunner::new()
            .on_fail("nmcli radio wifi", "missing")
            .on("rfkill list wlan", "garbage\n");
        let mut c = live(mock);
        assert!(matches!(c.wifi(), Err(ControlError::Parse(_))));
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
            "plasma-apply-colorscheme BreezeDark",
            "gsettings set org.gnome.desktop.interface color-scheme default",
            "plasma-apply-colorscheme BreezeLight",
        ]);
        // Partial failure reports which toolkit failed instead of masking it.
        let mock = MockRunner::new().available("gsettings")
            .on_fail("plasma-apply-colorscheme BreezeDark", "no plasma session");
        let mut c = live(mock);
        let err = c.set_dark(true).unwrap_err();
        assert!(err.to_string().contains("partial"), "{err}");
        assert!(err.to_string().contains("plasma-apply-colorscheme"), "{err}");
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
            .on("brightnessctl -c backlight -m info", "intel_backlight,backlight,720,72%,1000\n")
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
        assert!(!s.keyboard_absent);
        assert!(s.localsend_available);
        assert!(s.localsend_known);

        // Confirmed absent keyboard vs failed flatpak listing (unknown).
        let mock = MockRunner::new()
            .on("brightnessctl --list -m", "intel_backlight,backlight,720,72%,1000\n")
            .on_fail("flatpak list --app --columns=application", "dbus error");
        let mut c = live(mock);
        let s = c.snapshot();
        assert_eq!(s.keyboard, None);
        assert!(s.keyboard_absent);
        assert!(!s.localsend_available);
        assert!(!s.localsend_known);

        // Failed keyboard listing is unknown, NOT confirmed absent.
        let mock = MockRunner::new()
            .on_fail("brightnessctl --list -m", "temporary error");
        let mut c = live(mock);
        let s = c.snapshot();
        assert_eq!(s.keyboard, None);
        assert!(!s.keyboard_absent);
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

    #[test]
    fn ddcutil_parsers_verbose_brief_and_invalid() {
        let detect = "\
Display 1\n\
   I2C bus:  /dev/i2c-4\n\
   DRM connector:           card1-DP-4\n\
   EDID synopsis:\n\
      Mfg id:               AOC\n\
\n\
Invalid display\n\
   I2C bus:  /dev/i2c-9\n\
\n\
Display 2\n\
   I2C bus:  /dev/i2c-5\n\
   DRM connector:           card1-DP-5\n\
   Monitor:                 GSM:LG:1234\n";
        assert_eq!(parse_ddcutil_displays(detect), vec![1, 2]);
        assert!(parse_ddcutil_displays("Invalid display\n   I2C bus: /dev/i2c-1\n").is_empty());

        // Verbose output matching matcha facts (AOC 45/100, LG 100/100).
        assert_eq!(
            parse_ddcutil_vcp_brightness(
                "VCP code 0x10 (Brightness                    ): current value =    45, max value =   100\n"
            ).unwrap(),
            (45, 100)
        );
        assert_eq!(
            parse_ddcutil_vcp_brightness(
                "VCP code 0x10 (Brightness                    ): current value =   100, max value =   100\n"
            ).unwrap(),
            (100, 100)
        );
        // Brief format + non-100 max.
        assert_eq!(parse_ddcutil_vcp_brightness("VCP 10 C 64 200\n").unwrap(), (64, 200));
        assert!(parse_ddcutil_vcp_brightness("VCP 10 C 0 0\n").is_err());
        assert!(parse_ddcutil_vcp_brightness("Unsupported feature code\n").is_err());
    }

    #[test]
    fn ddcutil_fallback_reads_each_max_caches_detect_and_reports_partial_failure() {
        let detect_out = "Display 1\n   DRM connector: card1-DP-4\nDisplay 2\n   DRM connector: card1-DP-5\n";
        let mock = MockRunner::new()
            .available("ddcutil")
            .available("brightnessctl")
            .on_fail("brightnessctl -c backlight -m info", "No devices")
            .on_fail("brightnessctl -c backlight --list -m", "No devices")
            .on("ddcutil detect", detect_out)
            .on("ddcutil --display 1 getvcp 10",
                "VCP code 0x10 (Brightness): current value =    45, max value =   100\n")
            .on("ddcutil --display 2 getvcp 10",
                "VCP code 0x10 (Brightness): current value =   128, max value =   255\n");
        let mut c = live(mock.clone());
        assert!((c.brightness().unwrap() - 0.45).abs() < 1e-6);
        // Second read reuses cached display detection (no second `ddcutil detect`).
        assert!((c.brightness().unwrap() - 0.45).abs() < 1e-6);
        assert_eq!(mock.calls().iter().filter(|x| x.as_str() == "ddcutil detect").count(), 1);

        // Write reads display 2's max (255) before writing and scales each display independently.
        let out = c.set_brightness(0.0).unwrap();
        assert!(out.executed);
        assert_eq!(out.plan, [
            "ddcutil --display 1 setvcp 10 5",   // 5% of 100
            "ddcutil --display 2 setvcp 10 13",  // round(0.05 * 255) = 13
        ]);
        let out = c.set_brightness(0.75).unwrap();
        assert_eq!(out.plan, [
            "ddcutil --display 1 setvcp 10 75",  // 75% of 100
            "ddcutil --display 2 setvcp 10 191", // round(0.75 * 255) = 191
        ]);
        assert_eq!(
            mock.calls().iter().filter(|x| x.as_str() == "ddcutil --display 2 getvcp 10").count(),
            1,
            "display 2 max must be fetched once and cached"
        );

        // Partial failure on display 2 returns Err naming display 2 and invalidates cache.
        let mock = MockRunner::new()
            .available("ddcutil")
            .available("brightnessctl")
            .on_fail("brightnessctl -c backlight --list -m", "No devices")
            .on("ddcutil detect", detect_out)
            .on("ddcutil --display 1 getvcp 10", "VCP 10 C 45 100\n")
            .on("ddcutil --display 2 getvcp 10", "VCP 10 C 128 255\n")
            .on_fail("ddcutil --display 2 setvcp 10 128", "I2C NAK");
        let mut c = live(mock);
        let err = c.set_brightness(0.5).unwrap_err();
        assert!(err.to_string().contains("display 2"), "{err}");
        assert!(err.to_string().contains("partial"), "{err}");
        assert!(matches!(c.ddc_displays, DdcCache::Unknown), "cache must invalidate on failure");

        // Transient brightnessctl probe failure must NOT redirect writes to DDC monitors.
        let mock = MockRunner::new()
            .available("ddcutil")
            .available("brightnessctl")
            .on_fail("brightnessctl -c backlight --list -m", "permission denied")
            .on("ddcutil detect", detect_out);
        let mut c = live(mock.clone());
        let err = c.set_brightness(0.5).unwrap_err();
        assert!(err.to_string().contains("permission denied"), "{err}");
        assert!(mock.calls().iter().all(|x| !x.starts_with("ddcutil")),
                "must not fall back to DDC on probe error: {:?}", mock.calls());

        // Missing ddcutil + no backlight -> honest Unavailable.
        let mock = MockRunner::new()
            .on_fail("brightnessctl -c backlight -m info", "No devices")
            .on_fail("brightnessctl -c backlight --list -m", "No devices");
        let mut c = live(mock);
        assert!(matches!(c.brightness(), Err(ControlError::Unavailable(_))));
        assert!(matches!(c.set_brightness(0.5), Err(ControlError::Unavailable(_))));
    }

    #[test]
    fn no_backlight_error_matches_brightnessctl_class_backlight_stderr() {
        const STDERR: &str = "Failed to read any devices of class 'backlight'.";
        assert!(is_no_backlight_error(&ControlError::Failed(STDERR.into())));
        assert!(!is_no_backlight_error(&ControlError::Failed("permission denied".into())));

        let mock = MockRunner::new()
            .available("ddcutil")
            .available("brightnessctl")
            .on_fail("brightnessctl -c backlight -m info", STDERR)
            .on_fail("brightnessctl -c backlight --list -m", STDERR)
            .on("ddcutil detect", "Display 1\n   DRM connector: card1-DP-4\n")
            .on("ddcutil --display 1 getvcp 10", "VCP 10 C 45 100\n");
        let mut c = live(mock);
        assert!((c.brightness().unwrap() - 0.45).abs() < 1e-6);
        let out = c.set_brightness(0.5).unwrap();
        assert!(out.executed);
        assert_eq!(out.plan, ["ddcutil --display 1 setvcp 10 50"]);
    }

    #[test]
    fn readonly_allowlist_rejects_mutating_and_invalid_commands() {
        let mut sys = SystemRunner;
        let rejected: &[(&str, &[&str])] = &[
            ("brightnessctl", &["-c", "backlight", "set", "50%"]),
            ("brightnessctl", &["-d", "tpacpi::kbd_backlight", "set", "50%"]),
            ("brightnessctl", &["-d", "--bad", "-m", "info"]),
            ("brightnessctl", &["-d", "../etc/passwd", "-m", "info"]),
            ("ddcutil", &["--display", "1", "setvcp", "10", "50"]),
            ("ddcutil", &["--display", "0", "getvcp", "10"]),
            ("ddcutil", &["--display", "1;id", "getvcp", "10"]),
            ("ddcutil", &["--display", "1", "getvcp", "12"]),
            ("pactl", &["set-sink-volume", "@DEFAULT_SINK@", "50%"]),
            ("pactl", &["set-sink-mute", "@DEFAULT_SINK@", "1"]),
            ("nmcli", &["radio", "wifi", "off"]),
            ("nmcli", &["device", "disconnect", "wlan0"]),
            ("rfkill", &["block", "wlan"]),
            ("rfkill", &["unblock", "all"]),
            ("bluetoothctl", &["power", "off"]),
            ("gsettings", &["set", "org.gnome.desktop.interface", "color-scheme", "prefer-dark"]),
            ("flatpak", &["run", "org.localsend.localsend_app"]),
            ("sh", &["-c", "echo hi"]),
        ];
        for (prog, args) in rejected {
            assert!(!is_allowed_readonly(prog, args), "must disallow {prog} {args:?}");
            let err = sys.run_readonly(prog, args).unwrap_err();
            assert!(err.to_string().contains("readonly allowlist rejected"), "{err}");
        }
        // Allowed probe patterns pass validation.
        for (prog, args) in [
            ("brightnessctl", &["-c", "backlight", "-m", "info"][..]),
            ("brightnessctl", &["-c", "backlight", "--list", "-m"][..]),
            ("brightnessctl", &["--list", "-m"][..]),
            ("brightnessctl", &["-d", "tpacpi::kbd_backlight", "-m", "info"][..]),
            ("ddcutil", &["detect"][..]),
            ("ddcutil", &["--display", "1", "getvcp", "10"][..]),
            ("pactl", &["get-sink-mute", "@DEFAULT_SINK@"][..]),
            ("pactl", &["get-sink-volume", "@DEFAULT_SINK@"][..]),
            ("nmcli", &["radio", "wifi"][..]),
            ("nmcli", &["-t", "-f", "TYPE,STATE", "device", "status"][..]),
            ("rfkill", &["list", "wlan"][..]),
            ("bluetoothctl", &["show"][..]),
            ("gsettings", &["get", "org.gnome.desktop.interface", "color-scheme"][..]),
            ("flatpak", &["list", "--app", "--columns=application"][..]),
        ] {
            assert!(is_allowed_readonly(prog, args), "must allow {prog} {args:?}");
        }
    }

    #[test]
    fn snapshot_budget_returns_cached_without_stacking_timeouts() {
        let mock = MockRunner::new()
            .on("pactl get-sink-volume @DEFAULT_SINK@",
                "Volume: front-left: 1 / 40% / -1 dB\n")
            .on("pactl get-sink-mute @DEFAULT_SINK@", "Mute: no\n")
            .on("nmcli radio wifi", "enabled\n")
            .on("nmcli -t -f TYPE,STATE device status", "wifi:connected\n")
            .on("brightnessctl -c backlight -m info", "intel_backlight,backlight,720,72%,1000\n");
        let mut c = live(mock.clone());
        let first = c.snapshot();
        assert_eq!(first.volume, Some(0.40));
        assert_eq!(first.brightness, Some(0.72));

        let calls_before = mock.calls().len();
        // Zero budget must skip further subprocess probes and reuse cached snapshot.
        let cached = c.snapshot_with_budget(Duration::from_millis(0));
        assert_eq!(cached.volume, Some(0.40));
        assert_eq!(cached.brightness, Some(0.72));
        assert_eq!(mock.calls().len(), calls_before, "zero budget must invoke no commands");
    }

    #[test]
    fn nmcli_device_status_and_ethernet_wifi_state() {
        let matcha = "ethernet:connected\nwifi:unavailable\nloopback:connected (externally)\n";
        let dev = parse_nmcli_device_status(matcha).unwrap();
        assert!(dev.ethernet_connected && dev.wifi_present && dev.wifi_unavailable && !dev.wifi_connected);
        assert_eq!(parse_nmcli_device_status(""), None);

        let mock = MockRunner::new()
            .on("nmcli radio wifi", "disabled\n")
            .on("nmcli -t -f TYPE,STATE device status", matcha);
        let mut c = live(mock);
        let s = c.snapshot();
        assert_eq!(s.wifi, Some(false));
        assert_eq!(s.network_state, NetworkState::Ethernet);

        // Connected Wi-Fi wins.
        let mock = MockRunner::new()
            .on("nmcli radio wifi", "enabled\n")
            .on("nmcli -t -f TYPE,STATE device status", "wifi:connected\nethernet:unavailable\n");
        let mut c = live(mock);
        let s = c.snapshot();
        assert_eq!(s.wifi, Some(true));
        assert_eq!(s.network_state, NetworkState::WifiConnected);

        // Enabled but disconnected Wi-Fi without ethernet -> WifiDisconnected.
        let mock = MockRunner::new()
            .on("nmcli radio wifi", "enabled\n")
            .on("nmcli -t -f TYPE,STATE device status", "wifi:disconnected\nethernet:unavailable\n");
        let mut c = live(mock);
        let s = c.snapshot();
        assert_eq!(s.wifi, Some(true));
        assert_eq!(s.network_state, NetworkState::WifiDisconnected);

        // Radio enabled but no Wi-Fi adapter / unavailable -> Unavailable (not Not connected).
        let mock = MockRunner::new()
            .on("nmcli radio wifi", "enabled\n")
            .on("nmcli -t -f TYPE,STATE device status", "ethernet:unavailable\n");
        let mut c = live(mock);
        assert_eq!(c.snapshot().network_state, NetworkState::Unavailable);

        // Failed device status query while radio enabled -> Unknown (not WifiDisconnected).
        let mock = MockRunner::new()
            .on("nmcli radio wifi", "enabled\n")
            .on_fail("nmcli -t -f TYPE,STATE device status", "nm unavailable");
        let mut c = live(mock);
        assert_eq!(c.snapshot().network_state, NetworkState::Unknown);
    }

    #[test]
    fn dry_run_snapshot_reads_real_state_while_writes_stay_gated() {
        let mock = MockRunner::new()
            .available("ddcutil")
            .available("localsend")
            .on_fail("brightnessctl -c backlight -m info", "No devices")
            .on("ddcutil detect", "Display 1\n   DRM connector: card1-DP-4\n")
            .on("ddcutil --display 1 getvcp 10", "VCP 10 C 45 100\n")
            .on("pactl get-sink-volume @DEFAULT_SINK@",
                "Volume: front-left: 65536 / 100% / 0.00 dB\n")
            .on("pactl get-sink-mute @DEFAULT_SINK@", "Mute: no\n")
            .on("nmcli radio wifi", "disabled\n")
            .on("nmcli -t -f TYPE,STATE device status",
                "ethernet:connected\nwifi:unavailable\n")
            .on("bluetoothctl show", "Controller AA\n\tPowered: yes\n")
            .on("gsettings get org.gnome.desktop.interface color-scheme",
                "'prefer-dark'\n")
            .on("brightnessctl --list -m", "");
        let mut c = Controls::with_runner(Box::new(mock.clone()), false);
        let s = c.snapshot();
        assert_eq!(s.brightness, Some(0.45));
        assert_eq!(s.volume, Some(1.0));
        assert_eq!(s.muted, Some(false));
        assert_eq!(s.wifi, Some(false));
        assert_eq!(s.network_state, NetworkState::Ethernet);
        assert_eq!(s.bluetooth, Some(true));
        assert_eq!(s.dark, Some(true));
        assert_eq!(s.keyboard, None);
        assert!(s.keyboard_absent);
        assert!(s.localsend_available && s.localsend_known);

        // Writes remain dry-run and record zero additional calls.
        let calls_before = mock.calls().len();
        assert!(!c.set_brightness(0.8).unwrap().executed);
        assert!(!c.set_volume(0.2).unwrap().executed);
        assert!(!c.set_wifi(true).unwrap().executed);
        assert!(!c.set_bluetooth(false).unwrap().executed);
        assert!(!c.launch_localsend().unwrap().executed);
        assert_eq!(mock.calls().len(), calls_before);
        assert!(mock.spawned().is_empty());
    }
}
