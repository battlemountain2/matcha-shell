mod calc;
pub mod notifications_dbus;
mod state;
pub use state::{NotifSignal, State, COMMANDS, PANELS};
use std::{env, fs, io::{self, Read, Write, ErrorKind}, os::unix::{fs::{DirBuilderExt, PermissionsExt, FileTypeExt}, net::{UnixListener, UnixStream}}, path::{Path, PathBuf}, sync::{Arc, Condvar, Mutex}, thread, time::Duration};

pub fn resolve(explicit: Option<PathBuf>, socket: Option<PathBuf>, runtime: Option<PathBuf>, uid: u32) -> PathBuf {
    explicit.or(socket)
        .or_else(|| runtime.filter(|p| p.is_absolute()).map(|p| p.join("matcha/daemon.sock")))
        .unwrap_or_else(|| format!("/tmp/matcha-{uid}/daemon.sock").into())
}

pub fn socket_path(path: Option<PathBuf>) -> io::Result<PathBuf> {
    let var = |key|env::var_os(key).filter(|s| !s.is_empty()).map(PathBuf::from);
    let socket = var("MATCHA_SOCKET");
    let runtime = var("XDG_RUNTIME_DIR");
    let uid = if path.is_none() && socket.is_none() && !runtime.as_ref().is_some_and(|p| p.is_absolute()) {
        fs::read_to_string("/proc/self/status")?
            .lines().find_map(|s| s.strip_prefix("Uid:"))
            .and_then(|s| s.split_whitespace().next()?.parse().ok())
            .ok_or_else(|| io::Error::other("missing uid"))?
    } else {
        0
    };
    Ok(resolve(path, socket, runtime, uid))
}

pub fn bind(path: &Path) -> io::Result<UnixListener> {
    if let Some(dir) = path.parent() {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    }
    match fs::symlink_metadata(path) {
        Ok(m) if !m.file_type().is_socket() => return Err(io::Error::new(ErrorKind::AlreadyExists, "refusing non-socket")),
        Ok(_) => match UnixStream::connect(path) {
            Ok(_) => return Err(io::Error::new(ErrorKind::AddrInUse, "already running")),
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Err(io::Error::new(ErrorKind::AddrInUse, "already running (backlog full)")),
            Err(e) if e.kind() == ErrorKind::NotFound => (), // vanished between stat and probe; bind below
            Err(e) if e.kind() == ErrorKind::ConnectionRefused => fs::remove_file(path)?,
            Err(e) => return Err(e)
        },
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => return Err(e)
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}
pub const MAX: usize = 65536;

fn invalid(msg: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, msg)
}

pub fn write_frame(mut w: impl Write, fields: &[impl AsRef<str>]) -> io::Result<()> {
    let payload = fields.iter().map(|s| {
        s.as_ref().replace('%', "%25").replace('\t', "%09").replace('\n', "%0A").replace('\r', "%0D")
    }).collect::<Vec<_>>().join("\t");
    if payload.len() > MAX {
        return Err(invalid("frame too large"));
    }
    w.write_all(&(payload.len() as u32).to_be_bytes())?;
    w.write_all(payload.as_bytes())
}

fn decode(s: &str) -> io::Result<String> {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '%' => match (chars.next(), chars.next()) {
                (Some('2'), Some('5')) => '%',
                (Some('0'), Some('9')) => '\t',
                (Some('0'), Some('A' | 'a')) => '\n',
                (Some('0'), Some('D' | 'd')) => '\r',
                _ => return Err(invalid("bad escape"))
            },
            '\r' | '\n' => return Err(invalid("unescaped newline")),
            c => c
        })
    }
    Ok(out)
}

pub fn read_frame(mut r: impl Read) -> io::Result<Option<Vec<String>>> {
    let mut head = [0;4];
    if r.read(&mut head[..1])? == 0 {
        return Ok(None);
    }
    r.read_exact(&mut head[1..])?;
    let n = u32::from_be_bytes(head) as usize;
    if n > MAX {
        return Err(invalid("frame too large"));
    }
    let mut bytes = vec![0; n];
    r.read_exact(&mut bytes)?;
    std::str::from_utf8(&bytes).map_err(|_| invalid("invalid UTF-8"))?.split('\t').map(decode).collect::<Result<_, _>>().map(Some)
}

fn error(id: &str, code: &str, msg: &str) -> Vec<String> {
    ["1", id, "err", code, msg].map(String::from).into()
}

/// Shared daemon state. `changed` fires whenever a request bumps the
/// state revision, waking every `subscribe` connection so shell-ui
/// never polls `status`.
#[derive(Default)]
pub struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

fn connection(stream: UnixStream, shared: Arc<Shared>) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    handle(&stream, &stream, shared)
}

fn handle(mut reader: impl Read, mut stream: impl Write, shared: Arc<Shared>) -> io::Result<()> {
    loop {
        let req = match read_frame(&mut reader) {
            Ok(Some(f)) => f,
            Ok(None) => return Ok(()),
            // Malformed framing gets a reply; timeout/reset/EOF just close.
            Err(e) if e.kind() == ErrorKind::InvalidData => return write_frame(&mut stream, &error("0", "E_FRAME", &e.to_string())),
            Err(_) => return Ok(())
        };
        if req.get(2).map(String::as_str) == Some("subscribe") && req.first().map(String::as_str) == Some("1") {
            return subscribe(&mut stream, &shared, &req);
        }
        let (reply, mutated) = match shared.state.lock() {
            Ok(mut s) => {
                let before = s.revision();
                let reply = s.request(&req);
                (reply, s.revision() != before)
            }
            Err(_) => (error(req.get(1).map(String::as_str).unwrap_or("0"), "E_INTERNAL", "state unavailable"), false),
        };
        if mutated {
            shared.changed.notify_all();
        }
        if let Err(e) = write_frame(&mut stream, &reply) {
            if e.kind() != ErrorKind::InvalidData {
                return Err(e);
            }
            write_frame(&mut stream, &error(&reply[1], "E_FRAME", "reply too large"))?;
        }
    }
}

/// `subscribe [SINCE]`: one `ok` snapshot frame, then an `event` frame
/// (id 0, same named fields as `status`) on every revision change.
/// A heartbeat frame every 30s proves the pipe and reaps dead peers.
fn subscribe(stream: &mut impl Write, shared: &Shared, req: &[String]) -> io::Result<()> {
    let id = req.get(1).cloned().unwrap_or_else(|| "0".into());
    let valid_since = match req.get(3) {
        None => true,
        Some(s) => !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && req.len() == 4,
    };
    if !valid_since || req.len() > 4 {
        return write_frame(&mut *stream, &error(&id, "E_BAD_ARGS", "invalid arguments"));
    }
    let mut last = {
        let state = shared.state.lock().map_err(|_| invalid("state unavailable"))?;
        let mut reply = vec!["1".to_string(), id, "ok".to_string()];
        reply.extend(state.status_fields());
        write_frame(&mut *stream, &reply)?;
        state.revision()
    };
    loop {
        let state = shared.state.lock().map_err(|_| invalid("state unavailable"))?;
        let (state, timeout) = shared.changed
            .wait_timeout_while(state, Duration::from_secs(30), |s| s.revision() == last)
            .map_err(|_| invalid("state unavailable"))?;
        if state.revision() != last {
            last = state.revision();
            let mut event = vec!["1".to_string(), "0".to_string(), "event".to_string()];
            event.extend(state.status_fields());
            drop(state);
            write_frame(&mut *stream, &event)?;
        } else if timeout.timed_out() {
            let beat = ["1", "0", "heartbeat", &format!("revision={last}")];
            drop(state);
            write_frame(&mut *stream, &beat)?;
        }
    }
}

/// Incremental frame parser for event-loop clients (shell-ui polls the
/// subscribe socket next to the Wayland fd and feeds chunks here).
#[derive(Default)]
pub struct FrameReader {
    buf: Vec<u8>,
}
impl FrameReader {
    pub fn new() -> Self { Self::default() }
    pub fn push(&mut self, bytes: &[u8]) -> io::Result<Vec<Vec<String>>> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        loop {
            if self.buf.len() < 4 { break; }
            let n = u32::from_be_bytes(self.buf[..4].try_into().unwrap()) as usize;
            if n > MAX { return Err(invalid("frame too large")); }
            if self.buf.len() < 4 + n { break; }
            let payload: Vec<u8> = self.buf.drain(..4 + n).skip(4).collect();
            let text = std::str::from_utf8(&payload).map_err(|_| invalid("invalid UTF-8"))?;
            out.push(text.split('\t').map(decode).collect::<Result<_, _>>()?);
        }
        Ok(out)
    }
}

/// Open a subscribe connection: sends the request, reads the snapshot
/// reply, returns the stream set nonblocking plus the snapshot fields.
/// Event frames then arrive as `1 0 event <status fields...>`.
pub fn subscribe_stream(path: &Path) -> io::Result<(UnixStream, Vec<String>)> {
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    write_frame(&mut stream, &["1", "1", "subscribe"])?;
    let reply = read_frame(&stream)?.ok_or_else(|| invalid("missing reply"))?;
    let fields = match reply.as_slice() {
        [v, id, status, fields @ ..] if v == "1" && id == "1" && status == "ok" => fields.to_vec(),
        [v, _, status, code, msg] if v == "1" && status == "err" =>
            return Err(io::Error::other(format!("{code} {msg}"))),
        _ => return Err(invalid("invalid reply")),
    };
    stream.set_nonblocking(true)?;
    Ok((stream, fields))
}

impl Shared {
    /// Production state: real controls only under MATCHA_CONTROLS=live
    /// (matcha autostart); everywhere else dry-run planning.
    fn from_env() -> Self {
        Self { state: Mutex::new(State::from_env()), changed: Condvar::new() }
    }
    fn mutate<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let (out, changed) = {
            let mut state = self.state.lock().expect("daemon state lock");
            let before = state.revision();
            let out = f(&mut state);
            (out, state.revision() != before)
        };
        if changed {
            self.changed.notify_all();
        }
        out
    }
    pub fn ingest_freedesktop(
        &self,
        post: surfaces_core::notifications::FreedesktopPost,
    ) -> (u64, surfaces_core::notifications::Presentation) {
        self.mutate(|s| s.ingest_freedesktop(post))
    }
    pub fn close_notification(
        &self,
        id: u64,
        reason: surfaces_core::notifications::CloseReason,
    ) -> bool {
        self.mutate(|s| s.close_notification(id, reason))
    }
    pub fn expire_notifications(&self) -> bool {
        self.mutate(|s| s.expire_notifications())
    }
    pub fn drain_notif_signals(&self) -> Vec<NotifSignal> {
        self.mutate(|s| s.drain_notif_signals())
    }
}

pub fn serve(listener: UnixListener) -> io::Result<()> {
    let state = Arc::new(Shared::from_env());
    notifications_dbus::spawn(state.clone());
    for stream in listener.incoming() {
        // Transient accept/spawn errors (EMFILE, ECONNABORTED, ...) must not kill the daemon.
        let stream = match stream {
            Ok(s) => s,
            Err(e) => { eprintln!("accept: {e}"); thread::sleep(Duration::from_millis(10)); continue; }
        };
        let shared = state.clone();
        if let Err(e) = thread::Builder::new().spawn(move || { let _ = connection(stream, shared); }) {
            eprintln!("spawn: {e}");
            thread::sleep(Duration::from_millis(10));
        }
    }
    Ok(())
}

/// Outcome class for daemon IPC requests. Distinguishes pre-delivery
/// connect failure (safe to fall back locally) from protocol refusals and
/// indeterminate post-delivery failures (MUST NOT retry mutating verbs).
#[derive(Debug)]
pub enum ClientError {
    Connect(io::Error),
    Protocol { code: String, message: String },
    Indeterminate(io::Error),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Connect(e) => write!(f, "connect failed: {e}"),
            Self::Protocol { code, message } => write!(f, "{code} {message}"),
            Self::Indeterminate(e) => write!(f, "indeterminate after send: {e}"),
        }
    }
}
impl std::error::Error for ClientError {}

pub fn client_checked_with_timeout(
    path: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<Vec<String>, ClientError> {
    let mut stream = UnixStream::connect(path).map_err(ClientError::Connect)?;
    stream.set_read_timeout(Some(timeout)).map_err(ClientError::Connect)?;
    stream.set_write_timeout(Some(timeout)).map_err(ClientError::Connect)?;
    let mut req = vec!["1", "1"];
    req.extend_from_slice(args);
    write_frame(&mut stream, &req).map_err(ClientError::Indeterminate)?;
    let reply = read_frame(stream)
        .map_err(ClientError::Indeterminate)?
        .ok_or_else(|| ClientError::Indeterminate(invalid("missing reply")))?;
    match reply.as_slice() {
        [v, id, status, fields @ ..] if v == "1" && id == "1" && status == "ok" => Ok(fields.to_vec()),
        [v, id, status, code, msg] if v == "1" && (id == "1" || id == "0") && status == "err" => {
            Err(ClientError::Protocol { code: code.clone(), message: msg.clone() })
        }
        _ => Err(ClientError::Indeterminate(invalid("invalid reply"))),
    }
}

pub fn client_checked(path: &Path, args: &[&str]) -> Result<Vec<String>, ClientError> {
    client_checked_with_timeout(path, args, Duration::from_secs(5))
}

pub fn client(path: &Path, args: &[&str]) -> io::Result<Vec<String>> {
    client_checked(path, args).map_err(|e| match e {
        ClientError::Connect(err) | ClientError::Indeterminate(err) => err,
        ClientError::Protocol { code, message } => io::Error::other(format!("{code} {message}")),
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic() {
        for (s, result) in [("2 x 2", "4"), ("what is 3 plus 2 times 4 minus 1?", "10"), ("-(.5+1.5)*3/2", "-3"), ("8/2/2", "2")] {
            assert_eq!(calc::query(s).as_deref(), Some(result))
        }
        for s in ["1/0", "1 2", "1+", "(2", "🙂", &"-".repeat(50000)] {
            assert!(calc::query(s).is_none())
        }
    }

    #[test]
    fn framing() {
        let mut bytes = vec![];
        let fields = ["%09\t\n\r🌸", ""];
        write_frame(&mut bytes, &fields).unwrap();
        assert_eq!(&bytes[4..], "%2509%09%0A%0D🌸\t".as_bytes());
        assert_eq!(read_frame(&bytes[..]).unwrap().unwrap(), fields);
        assert!(write_frame(vec![], &["x".repeat(MAX+1)]).is_err());
        assert!(read_frame(&b"\0\0\0\x01%"[..]).is_err())
    }

    fn send(state: &mut State, s: &str) -> Vec<String> {
        state.request(&format!("1 42 {s}").split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn registry() {
        let mut state = State::default();
        let mut verbs = vec![];
        for line in ["ping", "status", "help", "commands list", "launcher toggle", "clipboard list", "control-center hide", "notifications clear", "wallpaper next", "dock show", "lock", "files open", "calculator query 1", "translate en-es hello", "panel-toggle launcher", "panel-show clipboard", "panel-hide wallpaper", "dock-toggle", "dock-show", "dock-hide", "wallpaper-next", "settings open", "app-grid toggle", "overview show", "session toggle", "screenshot show", "osd show volume 50", "subscribe"] {
            assert_eq!(send(&mut state, line)[2], "ok", "{line}");
            verbs.push(line.split_whitespace().next().unwrap())
        }
        assert_eq!(verbs, COMMANDS.iter().map(|c| c.0).collect::<Vec<_>>());
        assert_eq!(send(&mut state, "help"), send(&mut state, "commands list"))
    }

    #[test]
    fn visibility() {
        let mut s = State::default();
        for (cmd, result) in [("launcher toggle", "shown"), ("panel-toggle launcher", "hidden"), ("dock-show", "shown"), ("dock toggle", "hidden"), ("notifications post hi", "1"), ("notifications clear", "0"), ("wallpaper-next", "1"), ("wallpaper next", "2")] {
            assert_eq!(send(&mut s, cmd)[3], result)
        }
    }

    #[test]
    fn clipboard() {
        let mut s = State::default();
        send(&mut s, "clipboard add first");
        send(&mut s, "clipboard pin 1");
        for i in 0..100 {
            send(&mut s, &format!("clipboard add {i}"));
        }
        let list = send(&mut s, "clipboard list 0 100");
        assert_eq!(list.len(), 103);
        assert_eq!(list[102], "1 pinned first");assert_eq!(list[101], "3 unpinned 1");
        assert_eq!(send(&mut s, "clipboard add first")[3], "1");
        assert_eq!(send(&mut s, "clipboard list")[3], "1 pinned first");
        send(&mut s, "clipboard clear");
        assert_eq!(&send(&mut s, "clipboard list")[3..], ["1 pinned first"]);
        send(&mut s, "clipboard unpin 1");
        send(&mut s, "clipboard remove 1");
        assert_eq!(send(&mut s, "clipboard add new")[3], "102")
    }

    #[test]
    fn full_pinned() {
        let mut s = State::default();
        for n in 1..=100 {
            send(&mut s, &format!("clipboard add {n}"));
            send(&mut s, &format!("clipboard pin {n}"));
        }
        assert_eq!(send(&mut s, "clipboard add extra")[3], "E_BAD_ARGS");
        assert_eq!(send(&mut s, "clipboard list 0 100").len(), 103);
    }

    #[test]
    fn errors() {
        let mut s = State::default();
        for (cmd, code) in [("", "E_FRAME"), ("bogus", "E_UNKNOWN_VERB"), ("dock bad", "E_BAD_ARGS"), ("clipboard pin 1", "E_NOT_FOUND"), ("calculator query 1/0", "E_CALC")] {
            assert_eq!(&send(&mut s, cmd)[2..4], ["err", code])
        }
        assert_eq!(s.request(&["2".into(), "7".into(), "ping".into()])[3], "E_VERSION");
    }

    #[test]
    fn paths() {
        assert_eq!(resolve(None, None, Some("relative".into()), 12), Path::new("/tmp/matcha-12/daemon.sock"));
        assert_eq!(resolve(None, None, Some("/run".into()), 12), Path::new("/run/matcha/daemon.sock"));
        assert_eq!(resolve(None, Some("env".into()), None, 12), Path::new("env"));
        assert_eq!(resolve(Some("cli".into()), Some("env".into()), None, 12), Path::new("cli"))
    }

    #[test]
    fn panel_exclusivity_and_named_visibility() {
        let mut s = State::default();
        send(&mut s, "launcher show");
        send(&mut s, "control-center show");
        let status = send(&mut s, "status");
        let has = |f: &str| status.iter().any(|x| x == f);
        assert!(has("panel=control-center") && has("launcher=0")
            && has("control_center=1") && has("panels=1"), "{status:?}");
        // Every panel name round-trips through panel-toggle and status.
        for panel in PANELS {
            assert_eq!(send(&mut s, &format!("panel-show {panel}"))[3], "shown");
            assert!(send(&mut s, "status").iter()
                .any(|x| x == &format!("panel={panel}")));
            assert_eq!(send(&mut s, &format!("panel-hide {panel}"))[3], "hidden");
        }
        assert_eq!(send(&mut s, "panel-show bogus")[3], "E_BAD_ARGS");
        assert_eq!(send(&mut s, "lock status")[3], "unlocked");
        send(&mut s, "lock");
        assert_eq!(send(&mut s, "lock status")[3], "locked");
        assert_eq!(send(&mut s, "lock unlock")[3], "E_BAD_ARGS");
    }

    #[test]
    fn osd_verbs_and_media_key_auto_show() {
        let mut s = State::default();
        assert_eq!(send(&mut s, "osd status")[3], "osd=none");
        assert_eq!(send(&mut s, "osd show volume 68")[3], "osd=volume:68:1");
        // Repeat coalesces: seq bumps so the shell resets its timer.
        assert_eq!(send(&mut s, "osd show volume 72")[3], "osd=volume:72:2");
        assert!(send(&mut s, "status").iter().any(|x| x == "osd=volume:72:2"));
        assert_eq!(send(&mut s, "osd show bogus 1")[3], "E_BAD_ARGS");
        // Conditional hide with a stale seq must not kill a newer
        // capsule; matching seq clears it (shell expiry path).
        assert_eq!(send(&mut s, "osd hide 1")[3], "osd=volume:72:2");
        assert_eq!(send(&mut s, "osd hide 2")[3], "osd=none");
        assert_eq!(send(&mut s, "osd hide")[3], "osd=none");
        // Media-key path: volume verb auto-shows the capsule.
        send(&mut s, "control-center volume 40");
        assert!(send(&mut s, "status").iter()
            .any(|x| x.starts_with("osd=volume:40:")), "auto osd");
        // While Control Center is open its sliders are the feedback:
        // no OSD stacked on top.
        send(&mut s, "osd hide");
        send(&mut s, "control-center show");
        send(&mut s, "control-center brightness 55");
        assert!(send(&mut s, "status").iter().any(|x| x == "osd=none"));
        // Session is a normal exclusive panel.
        assert_eq!(send(&mut s, "session show")[3], "shown");
        assert!(send(&mut s, "status").iter().any(|x| x == "session_panel=1"));
    }

    #[test]
    fn clipboard_add_image_jpeg_webp_real_dims() {
        // JPEG/WebP history entries carry real dims from shell-ui
        // (SOF/VP8 parse); daemon accepts them, still rejects 0x0.
        let dir = std::env::temp_dir()
            .join(format!("matcha-daemon-clip-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let jpg = dir.join("clip.jpg");
        fs::write(&jpg, [0xff, 0xd8, 0xff, 0xe0, 0, 0, 0, 0]).unwrap();
        let webp = dir.join("clip.webp");
        fs::write(&webp, b"RIFF\x04\0\0\0WEBPVP8L").unwrap();
        let mut s = State::default();
        let r = send(&mut s, &format!(
            "clipboard add-image {} image/jpeg 800 600 8", jpg.display()));
        assert_eq!(r[2], "ok", "{r:?}");
        let r = send(&mut s, &format!(
            "clipboard add-image {} image/webp 640 480 16", webp.display()));
        assert_eq!(r[2], "ok", "{r:?}");
        let r = send(&mut s, &format!(
            "clipboard add-image {} image/jpeg 0 0 8", jpg.display()));
        assert_eq!(r[2], "err", "0x0 still rejected: {r:?}");
        let list = send(&mut s, "clipboard list 0 10");
        assert!(list.iter().any(|f| f.contains("image/jpeg 800x600")), "{list:?}");
        assert!(list.iter().any(|f| f.contains("image/webp 640x480")), "{list:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn revision_bumps_only_on_mutation() {
        let mut s = State::default();
        let r0 = s.revision();
        send(&mut s, "status");
        send(&mut s, "ping");
        send(&mut s, "launcher hide"); // already hidden: no change
        assert_eq!(s.revision(), r0);
        send(&mut s, "launcher show");
        assert_eq!(s.revision(), r0 + 1);
        send(&mut s, "notifications post hi");
        assert_eq!(s.revision(), r0 + 2);
    }

    #[test]
    fn spec_verbs_and_validation() {
        let mut s = State::default();
        assert_eq!(&send(&mut s, "control-center tile wifi off")[3..],
                   ["tile=wifi", "state=off", "executed=false"]); // dry-run default
        assert_eq!(send(&mut s, "control-center tile bogus on")[3], "E_NOT_FOUND");
        assert_eq!(send(&mut s, "control-center tile wifi sideways")[3], "E_BAD_ARGS");
        assert_eq!(send(&mut s, "notifications dnd on")[3], "dnd=on");
        assert!(send(&mut s, "status").iter().any(|x| x == "tile_focus=1"));
        send(&mut s, "notifications post hello");
        let list = send(&mut s, "notifications list 5");
        assert_eq!(list[3], "1 Matcha hello");
        assert_eq!(send(&mut s, "notifications dismiss 1")[3], "1");
        assert_eq!(send(&mut s, "notifications dismiss 1")[3], "E_NOT_FOUND");
        assert_eq!(send(&mut s, "notifications list 0")[3], "E_BAD_ARGS");
        assert_eq!(send(&mut s, "notifications list 999")[3], "E_BAD_ARGS");
        let set = send(&mut s, "wallpaper set plum-night");
        assert_eq!(set[3], "wallpaper=plum-night");
        assert!(set[4].starts_with("accent=#"), "{set:?}");
        assert_eq!(send(&mut s, "wallpaper set /no/such/file.png")[3], "E_NOT_FOUND");
        assert!(send(&mut s, "wallpaper tint")[3].starts_with("accent=#"));
        assert_eq!(send(&mut s, "wallpaper list").len(), 3 + 6);
        assert_eq!(send(&mut s, "settings open appearance")[5], "page=appearance");
        assert_eq!(send(&mut s, "settings open bogus")[3], "E_NOT_FOUND");
        assert_eq!(send(&mut s, "overview workspace 9")[3], "workspace=9");
        assert_eq!(send(&mut s, "overview workspace 10")[3], "E_BAD_ARGS");
        assert_eq!(send(&mut s, "overview workspace x")[3], "E_BAD_ARGS");
        assert_eq!(send(&mut s, "app-grid status")[3], "hidden");
        let long = "x".repeat(600);
        assert_eq!(send(&mut s, &format!("notifications post {long}"))[3], "E_BAD_ARGS");
    }

    #[test]
    fn real_controls_execute_through_mock_and_fail_honestly() {
        use surfaces_core::system_controls::{Controls, MockRunner};
        let mock = MockRunner::new().available("localsend")
            .on("brightnessctl -c backlight --list -m",
                "intel_backlight,backlight,720,72%,1000\n")
            .on("brightnessctl --list -m",
                "tpacpi::kbd_backlight,leds,0,0%,2\n")
            .on("brightnessctl -d tpacpi::kbd_backlight -m info",
                "tpacpi::kbd_backlight,leds,0,0%,2\n");
        let mut s = State::default()
            .with_controls(Controls::with_runner(Box::new(mock.clone()), true));
        assert_eq!(&send(&mut s, "control-center tile wifi off")[3..],
                   ["tile=wifi", "state=off", "executed=true"]);
        assert_eq!(&send(&mut s, "control-center brightness 72")[3..],
                   ["brightness=72", "executed=true"]);
        assert_eq!(&send(&mut s, "control-center volume 40")[3..],
                   ["volume=40", "muted=0", "executed=true"]);
        assert_eq!(&send(&mut s, "control-center keyboard cycle")[3..],
                   ["keyboard=50", "executed=true"]);
        let rev_before = s.revision();
        assert_eq!(&send(&mut s, "control-center localsend status")[3..],
                   ["localsend=1", "localsend_known=1"]);
        assert!(s.revision() > rev_before, "localsend availability change must bump revision");
        assert_eq!(&send(&mut s, "control-center localsend launch")[3..],
                   ["localsend=launch", "executed=true"]);
        assert_eq!(mock.spawned(), ["localsend"]);
        assert_eq!(send(&mut s, "control-center mute on")[3], "muted=1");
        assert_eq!(&send(&mut s, "control-center volume 0.1")[3..],
                   ["volume=0", "muted=1", "executed=true"]);
        assert_eq!(&send(&mut s, "control-center volume 40")[3..],
                   ["volume=40", "muted=0", "executed=true"]);
        let status = send(&mut s, "status");
        for f in ["brightness=72", "brightness_known=1", "volume=40", "volume_known=1",
                  "muted_known=1", "wifi_known=1", "keyboard=50", "keyboard_known=1",
                  "keyboard_state=known", "localsend=1", "localsend_known=1",
                  "controls_live=1"] {
            assert!(status.iter().any(|x| x == f), "{f} in {status:?}");
        }
        assert_eq!(send(&mut s, "control-center brightness 101")[3], "E_BAD_ARGS");

        // Tool failure: error reply, model unchanged.
        let mock = MockRunner::new()
            .on_fail("nmcli radio wifi off", "boom")
            .on_fail("rfkill block wlan", "denied");
        let mut s = State::default()
            .with_controls(Controls::with_runner(Box::new(mock), true));
        let reply = send(&mut s, "control-center tile wifi off");
        assert_eq!(&reply[2..4], ["err", "E_CONTROL"]);
        assert!(reply[4].contains("boom"), "{reply:?}");
        assert!(send(&mut s, "status").iter().any(|x| x == "tile_wifi=1"));
    }

    #[test]
    fn client_checked_distinguishes_connect_protocol_and_indeterminate() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let base = env::temp_dir().join(format!("matcha-m1-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        // Missing socket -> Connect (pre-delivery, local fallback allowed).
        let missing = base.join("missing.sock");
        assert!(matches!(
            client_checked_with_timeout(&missing, &["ping"], Duration::from_millis(100)),
            Err(ClientError::Connect(_))
        ));

        // Fake daemon accepts request, records execution, then drops stream -> Indeterminate.
        let drop_sock = base.join("drop.sock");
        let listener = UnixListener::bind(&drop_sock).unwrap();
        let executed = Arc::new(AtomicUsize::new(0));
        let ex_bg = executed.clone();
        let t = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let _ = read_frame(&stream);
            ex_bg.fetch_add(1, Ordering::SeqCst);
            drop(stream);
        });
        assert!(matches!(
            client_checked_with_timeout(&drop_sock, &["control-center", "keyboard", "cycle"], Duration::from_millis(200)),
            Err(ClientError::Indeterminate(_))
        ));
        t.join().unwrap();
        assert_eq!(executed.load(Ordering::SeqCst), 1);

        // Fake daemon accepts request, delays past client timeout -> Indeterminate.
        let slow_sock = base.join("slow.sock");
        let listener = UnixListener::bind(&slow_sock).unwrap();
        let executed = Arc::new(AtomicUsize::new(0));
        let ex_bg = executed.clone();
        let t = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let _ = read_frame(&stream);
            ex_bg.fetch_add(1, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(250));
            drop(stream);
        });
        assert!(matches!(
            client_checked_with_timeout(&slow_sock, &["control-center", "localsend", "launch"], Duration::from_millis(80)),
            Err(ClientError::Indeterminate(_))
        ));
        t.join().unwrap();
        assert_eq!(executed.load(Ordering::SeqCst), 1);

        // Fake daemon returns explicit E_* error -> Protocol.
        let err_sock = base.join("err.sock");
        let listener = UnixListener::bind(&err_sock).unwrap();
        let t = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = read_frame(&stream);
            write_frame(&mut stream, &["1", "1", "err", "E_CONTROL", "denied"]).unwrap();
        });
        match client_checked_with_timeout(&err_sock, &["control-center", "mute", "on"], Duration::from_millis(200)) {
            Err(ClientError::Protocol { code, message }) => {
                assert_eq!(code, "E_CONTROL");
                assert_eq!(message, "denied");
            }
            other => panic!("expected Protocol error, got {other:?}"),
        }
        t.join().unwrap();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn live_tiles_and_mute_ignore_stale_defaults_without_snapshot() {
        use surfaces_core::system_controls::{Controls, MockRunner};
        // Hardware is opposite State::default() (wifi=off, bt=off, dark=off, muted=yes).
        // NO prior snapshot issued.
        let mock = MockRunner::new()
            .available("gsettings")
            .on("nmcli radio wifi", "disabled\n")
            .on("bluetoothctl show", "Controller AA\n\tPowered: no\n")
            .on("gsettings get org.gnome.desktop.interface color-scheme", "'default'\n")
            .on("pactl get-sink-mute @DEFAULT_SINK@", "Mute: yes\n");
        let mut s = State::default()
            .with_controls(Controls::with_runner(Box::new(mock.clone()), true));

        // Explicit `wifi on` executes even though cached model default is already on.
        assert_eq!(&send(&mut s, "control-center tile wifi on")[3..],
                   ["tile=wifi", "state=on", "executed=true"]);
        assert!(mock.calls().contains(&"nmcli radio wifi on".to_string()));

        // Toggle bluetooth reads fresh `Powered: no` and turns it ON (not off).
        assert_eq!(&send(&mut s, "control-center tile bluetooth toggle")[3..],
                   ["tile=bluetooth", "state=on", "executed=true"]);
        assert!(mock.calls().contains(&"bluetoothctl power on".to_string()));

        // Toggle dark reads fresh `'default'` and sets `prefer-dark`.
        assert_eq!(&send(&mut s, "control-center tile dark toggle")[3..],
                   ["tile=dark", "state=on", "executed=true"]);
        assert!(mock.calls().contains(
            &"gsettings set org.gnome.desktop.interface color-scheme prefer-dark".to_string()));

        // Mute toggle reads fresh `Mute: yes` and unmutes.
        assert_eq!(&send(&mut s, "control-center mute toggle")[3..],
                   ["muted=0", "executed=true"]);
        assert!(mock.calls().contains(
            &"pactl set-sink-mute @DEFAULT_SINK@ 0".to_string()));

        // Focus remains model-internal (no external command).
        let calls_before = mock.calls().len();
        assert_eq!(&send(&mut s, "control-center tile focus toggle")[3..],
                   ["tile=focus", "state=on", "executed=true"]);
        assert_eq!(mock.calls().len(), calls_before);

        // Unreadable live toggle returns E_CONTROL without mutating model.
        let mock = MockRunner::new()
            .on_fail("bluetoothctl show", "no controller");
        let mut s = State::default()
            .with_controls(Controls::with_runner(Box::new(mock), true));
        let reply = send(&mut s, "control-center tile bluetooth toggle");
        assert_eq!(&reply[2..4], ["err", "E_CONTROL"]);
        assert!(send(&mut s, "status").iter().any(|x| x == "tile_bluetooth=1"));
        assert!(send(&mut s, "status").iter().any(|x| x == "bluetooth_known=0"));
    }

    #[test]
    fn daemon_airplane_is_idempotent_and_safe() {
        use surfaces_core::system_controls::{Controls, MockRunner};
        // N1: fresh live mock daemon, radios disabled, explicit `airplane off`
        // with no prior entry executes ZERO radio setters.
        let mock = MockRunner::new()
            .on("nmcli radio wifi", "disabled\n")
            .on("bluetoothctl show", "Controller AA\n\tPowered: no\n");
        let mut s = State::default()
            .with_controls(Controls::with_runner(Box::new(mock.clone()), true));
        assert_eq!(&send(&mut s, "control-center tile airplane off")[3..],
                   ["tile=airplane", "state=off", "executed=false"]);
        assert!(mock.calls().is_empty(), "airplane off with no entry must run no commands: {:?}", mock.calls());

        // N2/N3: enter twice with initial wifi=on, bt=on, exit once -> restores
        // original states without ever calling `rfkill block all` or `nmcli radio all`.
        let mock = MockRunner::new()
            .on("nmcli radio wifi", "enabled\n")
            .on("bluetoothctl show", "Controller AA\n\tPowered: yes\n");
        let mut s = State::default()
            .with_controls(Controls::with_runner(Box::new(mock.clone()), true));
        assert_eq!(&send(&mut s, "control-center tile airplane on")[3..],
                   ["tile=airplane", "state=on", "executed=true"]);
        let st = send(&mut s, "status");
        assert!(st.iter().any(|x| x == "airplane_wifi_before=1"), "{st:?}");
        assert!(st.iter().any(|x| x == "airplane_bluetooth_before=1"), "{st:?}");
        // Even if hardware now reads disabled, repeated `airplane on` is a no-op
        // and preserves the initial capture.
        let calls_after_first = mock.calls().len();
        assert_eq!(&send(&mut s, "control-center tile airplane on")[3..],
                   ["tile=airplane", "state=on", "executed=false"]);
        assert_eq!(mock.calls().len(), calls_after_first, "repeated enter must be a no-op");
        assert_eq!(&send(&mut s, "control-center tile airplane off")[3..],
                   ["tile=airplane", "state=off", "executed=true"]);
        assert!(mock.calls().iter().all(|c| !c.contains("block all") && !c.contains("radio all")),
                "airplane must stay scoped to wifi+bluetooth: {:?}", mock.calls());
        let exit_calls = &mock.calls()[calls_after_first..];
        assert_eq!(exit_calls, ["nmcli radio wifi on", "bluetoothctl power on"]);
        let st = send(&mut s, "status");
        assert!(st.iter().any(|x| x == "tile_wifi=1"), "{st:?}");
        assert!(st.iter().any(|x| x == "tile_bluetooth=1"), "{st:?}");
        assert!(st.iter().any(|x| x == "airplane_wifi_before=unknown"), "{st:?}");
        assert!(st.iter().any(|x| x == "airplane_bluetooth_before=unknown"), "{st:?}");

        // M4: failed wifi capture preserves unknown (never falls back to default true),
        // exit skips wifi setter and returns E_CONTROL honestly.
        let mock = MockRunner::new()
            .on_fail("nmcli radio wifi", "nm down")
            .on_fail("rfkill list wlan", "no rfkill")
            .on("bluetoothctl show", "Controller AA\n\tPowered: no\n");
        let mut s = State::default()
            .with_controls(Controls::with_runner(Box::new(mock.clone()), true));
        assert_eq!(&send(&mut s, "control-center tile airplane on")[3..],
                   ["tile=airplane", "state=on", "executed=true"]);
        let st = send(&mut s, "status");
        assert!(st.iter().any(|x| x == "airplane_wifi_before=unknown"), "{st:?}");
        assert!(st.iter().any(|x| x == "airplane_bluetooth_before=0"), "{st:?}");
        let calls_before_exit = mock.calls().len();
        let reply = send(&mut s, "control-center tile airplane off");
        assert_eq!(&reply[2..4], ["err", "E_CONTROL"], "{reply:?}");
        assert!(reply[4].contains("wifi"), "{reply:?}");
        let exit_calls = &mock.calls()[calls_before_exit..];
        assert!(exit_calls.iter().all(|c| !c.starts_with("nmcli radio wifi ") && !c.contains("rfkill unblock wlan")),
                "must never restore unknown wifi: {exit_calls:?}");
        assert!(exit_calls.contains(&"bluetoothctl power off".to_string()), "{exit_calls:?}");
        let st = send(&mut s, "status");
        assert!(st.iter().any(|x| x == "tile_airplane=0"), "{st:?}");
        assert!(st.iter().any(|x| x == "wifi_known=0"), "{st:?}");

        // M4: partial entry failure keeps airplane off and reconciles actual state.
        let mock = MockRunner::new()
            .on("nmcli radio wifi", "enabled\n")
            .on("bluetoothctl show", "Controller AA\n\tPowered: yes\n")
            .on_fail("bluetoothctl power off", "bt down")
            .on_fail("rfkill block bluetooth", "no rfkill");
        let mut s = State::default()
            .with_controls(Controls::with_runner(Box::new(mock), true));
        let reply = send(&mut s, "control-center tile airplane on");
        assert_eq!(&reply[2..4], ["err", "E_CONTROL"], "{reply:?}");
        let st = send(&mut s, "status");
        assert!(st.iter().any(|x| x == "tile_airplane=0"), "{st:?}");
        assert!(st.iter().any(|x| x == "tile_wifi=0"), "{st:?}");
        assert!(st.iter().any(|x| x == "tile_bluetooth=1"), "{st:?}");

        // M4: total exit failure with readback confirming radios still on MUST
        // leave airplane mode and expose actual active radio state (never mask it).
        let mock = MockRunner::new()
            .on("nmcli radio wifi", "enabled\n")
            .on("bluetoothctl show", "Controller AA\n\tPowered: yes\n")
            .on_fail("nmcli radio wifi on", "denied")
            .on_fail("rfkill unblock wlan", "denied")
            .on_fail("bluetoothctl power on", "denied")
            .on_fail("rfkill unblock bluetooth", "denied");
        let mut s = State::default()
            .with_controls(Controls::with_runner(Box::new(mock), true));
        assert_eq!(&send(&mut s, "control-center tile airplane on")[3..],
                   ["tile=airplane", "state=on", "executed=true"]);
        let reply = send(&mut s, "control-center tile airplane off");
        assert_eq!(&reply[2..4], ["err", "E_CONTROL"], "{reply:?}");
        assert!(reply[4].contains("active radio"), "{reply:?}");
        let st = send(&mut s, "status");
        assert!(st.iter().any(|x| x == "tile_airplane=0"), "{st:?}");
        assert!(st.iter().any(|x| x == "tile_wifi=1"), "{st:?}");
        assert!(st.iter().any(|x| x == "tile_bluetooth=1"), "{st:?}");
        assert!(st.iter().any(|x| x == "wifi_known=1"), "{st:?}");
        assert!(st.iter().any(|x| x == "bluetooth_known=1"), "{st:?}");
        assert!(st.iter().any(|x| x == "airplane_wifi_before=unknown"), "{st:?}");
        assert!(st.iter().any(|x| x == "airplane_bluetooth_before=unknown"), "{st:?}");

        // M4: total exit failure with only one radio confirmed on still exits
        // airplane and exposes actual state for both radios.
        let mock = MockRunner::new()
            .on("nmcli radio wifi", "enabled\n")
            .on("bluetoothctl show", "Controller AA\n\tPowered: yes\n")
            .on_fail("nmcli radio wifi on", "denied")
            .on_fail("rfkill unblock wlan", "denied")
            .on_fail("bluetoothctl power on", "denied")
            .on_fail("rfkill unblock bluetooth", "denied");
        let mut s = State::default()
            .with_controls(Controls::with_runner(Box::new(mock.clone()), true));
        assert_eq!(&send(&mut s, "control-center tile airplane on")[3..],
                   ["tile=airplane", "state=on", "executed=true"]);
        // Flip bluetooth readback to off while wifi remains on during exit failure.
        mock.clone().on("bluetoothctl show", "Controller AA\n\tPowered: no\n");
        let reply = send(&mut s, "control-center tile airplane off");
        assert_eq!(&reply[2..4], ["err", "E_CONTROL"], "{reply:?}");
        let st = send(&mut s, "status");
        assert!(st.iter().any(|x| x == "tile_airplane=0"), "{st:?}");
        assert!(st.iter().any(|x| x == "tile_wifi=1"), "{st:?}");
        assert!(st.iter().any(|x| x == "tile_bluetooth=0"), "{st:?}");
        assert!(st.iter().any(|x| x == "wifi_known=1"), "{st:?}");
        assert!(st.iter().any(|x| x == "bluetooth_known=1"), "{st:?}");
        assert!(st.iter().any(|x| x == "airplane_wifi_before=unknown"), "{st:?}");
        assert!(st.iter().any(|x| x == "airplane_bluetooth_before=unknown"), "{st:?}");

        // M4: total exit failure with readback confirming radios still off stays
        // in airplane and preserves remembered radios for retry.
        let mock = MockRunner::new()
            .on("nmcli radio wifi", "enabled\n")
            .on("bluetoothctl show", "Controller AA\n\tPowered: yes\n")
            .on_fail("nmcli radio wifi on", "denied")
            .on_fail("rfkill unblock wlan", "denied")
            .on_fail("bluetoothctl power on", "denied")
            .on_fail("rfkill unblock bluetooth", "denied");
        let mut s = State::default()
            .with_controls(Controls::with_runner(Box::new(mock.clone()), true));
        assert_eq!(&send(&mut s, "control-center tile airplane on")[3..],
                   ["tile=airplane", "state=on", "executed=true"]);
        mock.clone()
            .on("nmcli radio wifi", "disabled\n")
            .on("bluetoothctl show", "Controller AA\n\tPowered: no\n");
        let reply = send(&mut s, "control-center tile airplane off");
        assert_eq!(&reply[2..4], ["err", "E_CONTROL"], "{reply:?}");
        let st = send(&mut s, "status");
        assert!(st.iter().any(|x| x == "tile_airplane=1"), "{st:?}");
        assert!(st.iter().any(|x| x == "tile_wifi=0"), "{st:?}");
        assert!(st.iter().any(|x| x == "tile_bluetooth=0"), "{st:?}");
        assert!(st.iter().any(|x| x == "wifi_known=1"), "{st:?}");
        assert!(st.iter().any(|x| x == "bluetooth_known=1"), "{st:?}");
        assert!(st.iter().any(|x| x == "airplane_wifi_before=1"), "{st:?}");
        assert!(st.iter().any(|x| x == "airplane_bluetooth_before=1"), "{st:?}");

        // M4: total exit failure with unknown readback stays in airplane, preserves
        // remembered radios, and reports known=0 honestly.
        let mock = MockRunner::new()
            .on("nmcli radio wifi", "enabled\n")
            .on("bluetoothctl show", "Controller AA\n\tPowered: yes\n")
            .on_fail("nmcli radio wifi on", "denied")
            .on_fail("rfkill unblock wlan", "denied")
            .on_fail("bluetoothctl power on", "denied")
            .on_fail("rfkill unblock bluetooth", "denied");
        let mut s = State::default()
            .with_controls(Controls::with_runner(Box::new(mock.clone()), true));
        assert_eq!(&send(&mut s, "control-center tile airplane on")[3..],
                   ["tile=airplane", "state=on", "executed=true"]);
        mock.clone()
            .on_fail("nmcli radio wifi", "nm down")
            .on_fail("rfkill list wlan", "no rfkill")
            .on_fail("bluetoothctl show", "no controller");
        let reply = send(&mut s, "control-center tile airplane off");
        assert_eq!(&reply[2..4], ["err", "E_CONTROL"], "{reply:?}");
        let st = send(&mut s, "status");
        assert!(st.iter().any(|x| x == "tile_airplane=1"), "{st:?}");
        assert!(st.iter().any(|x| x == "wifi_known=0"), "{st:?}");
        assert!(st.iter().any(|x| x == "bluetooth_known=0"), "{st:?}");
        assert!(st.iter().any(|x| x == "airplane_wifi_before=1"), "{st:?}");
        assert!(st.iter().any(|x| x == "airplane_bluetooth_before=1"), "{st:?}");

        // M4: partial exit failure (wifi restored, bluetooth failed) exits airplane
        // so wifi=on is never masked, and reconciles both radios.
        let mock = MockRunner::new()
            .on("nmcli radio wifi", "enabled\n")
            .on("bluetoothctl show", "Controller AA\n\tPowered: yes\n")
            .on_fail("bluetoothctl power on", "denied")
            .on_fail("rfkill unblock bluetooth", "denied");
        let mut s = State::default()
            .with_controls(Controls::with_runner(Box::new(mock), true));
        assert_eq!(&send(&mut s, "control-center tile airplane on")[3..],
                   ["tile=airplane", "state=on", "executed=true"]);
        let reply = send(&mut s, "control-center tile airplane off");
        assert_eq!(&reply[2..4], ["err", "E_CONTROL"], "{reply:?}");
        let st = send(&mut s, "status");
        assert!(st.iter().any(|x| x == "tile_airplane=0"), "{st:?}");
        assert!(st.iter().any(|x| x == "tile_wifi=1"), "{st:?}");
        assert!(st.iter().any(|x| x == "wifi_known=1"), "{st:?}");
    }

    #[test]
    fn daemon_airplane_and_volume_unmute_failures() {
        use surfaces_core::system_controls::{Controls, MockRunner};
        // Enter airplane with wifi=off, bt=on; exit restores wifi=off, bt=on.
        let mock = MockRunner::new()
            .on("nmcli radio wifi", "disabled\n")
            .on("bluetoothctl show", "Controller AA\n\tPowered: yes\n");
        let mut s = State::default()
            .with_controls(Controls::with_runner(Box::new(mock.clone()), true));
        assert_eq!(&send(&mut s, "control-center tile airplane on")[3..],
                   ["tile=airplane", "state=on", "executed=true"]);
        assert_eq!(&send(&mut s, "control-center tile airplane off")[3..],
                   ["tile=airplane", "state=off", "executed=true"]);
        assert!(mock.calls().contains(&"nmcli radio wifi off".to_string()));
        assert!(mock.calls().contains(&"bluetoothctl power on".to_string()));
        let status = send(&mut s, "status");
        assert!(status.iter().any(|x| x == "tile_wifi=0"), "{status:?}");
        assert!(status.iter().any(|x| x == "tile_bluetooth=1"), "{status:?}");

        // Volume ok + unmute denied -> E_CONTROL, reconciles real muted=1.
        let mock = MockRunner::new()
            .on_fail("pactl set-sink-mute @DEFAULT_SINK@ 0", "denied")
            .on("pactl get-sink-volume @DEFAULT_SINK@",
                "Volume: front-left: 1 / 40% / -1 dB\n")
            .on("pactl get-sink-mute @DEFAULT_SINK@", "Mute: yes\n");
        let mut s = State::default()
            .with_controls(Controls::with_runner(Box::new(mock), true));
        let reply = send(&mut s, "control-center volume 40");
        assert_eq!(&reply[2..4], ["err", "E_CONTROL"]);
        let status = send(&mut s, "status");
        assert!(status.iter().any(|x| x == "volume=40"), "{status:?}");
        assert!(status.iter().any(|x| x == "muted=1"), "{status:?}");
    }

    #[test]
    fn daemon_tracks_known_flags_and_keyboard_absent_vs_unknown() {
        use surfaces_core::system_controls::{Controls, MockRunner};
        let s0 = State::default();
        let st = s0.status_fields();
        for f in ["brightness_known=0", "volume_known=0", "muted_known=0",
                  "wifi_known=0", "bluetooth_known=0", "dark_known=0",
                  "keyboard_known=0", "keyboard_state=unknown", "localsend_known=0"] {
            assert!(st.iter().any(|x| x == f), "{f} in {st:?}");
        }
        // Snapshot with failing probes keeps unknown flags = 0 and keyboard_state=unknown.
        let mock = MockRunner::new()
            .on_fail("brightnessctl --list -m", "io err")
            .on_fail("brightnessctl -c backlight -m info", "err")
            .on_fail("pactl get-sink-volume @DEFAULT_SINK@", "err")
            .on_fail("nmcli radio wifi", "err")
            .on_fail("rfkill list wlan", "err")
            .on_fail("bluetoothctl show", "err")
            .on_fail("busctl --user call org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop org.freedesktop.portal.Settings ReadOne ss org.freedesktop.appearance color-scheme", "err")
            .on_fail("flatpak list --app --columns=application", "err");
        let mut s = State::default()
            .with_controls(Controls::with_runner(Box::new(mock), true));
        send(&mut s, "control-center snapshot");
        let st = send(&mut s, "status");
        assert!(st.iter().any(|x| x == "keyboard_state=unknown"), "{st:?}");
        assert!(st.iter().any(|x| x == "keyboard_known=0"), "{st:?}");
        assert!(st.iter().any(|x| x == "bluetooth_known=0"), "{st:?}");

        // Snapshot where backlight listing succeeded with no kbd LED -> absent + known=1.
        let mock = MockRunner::new()
            .on("brightnessctl --list -m", "intel_backlight,backlight,720,72%,1000\n");
        let mut s = State::default()
            .with_controls(Controls::with_runner(Box::new(mock), true));
        send(&mut s, "control-center snapshot");
        let st = send(&mut s, "status");
        assert!(st.iter().any(|x| x == "keyboard_state=absent"), "{st:?}");
        assert!(st.iter().any(|x| x == "keyboard_known=1"), "{st:?}");
    }

    #[test]
    fn frame_reader_incremental() {
        let mut bytes = vec![];
        write_frame(&mut bytes, &["1", "0", "event", "panel=launcher"]).unwrap();
        write_frame(&mut bytes, &["1", "0", "heartbeat", "revision=3"]).unwrap();
        let mut reader = FrameReader::new();
        let mut frames = vec![];
        for chunk in bytes.chunks(3) {
            frames.extend(reader.push(chunk).unwrap());
        }
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0][3], "panel=launcher");
        assert_eq!(frames[1][2], "heartbeat");
    }

    #[test]
    fn translation() {
        let mut s = State::default();
        assert_eq!(&send(&mut s, "translate es-en hola")[3..], ["hello", "stub=true"]);
        let req = ["1", "1", "translate", "en-es", "good morning Alex"].map(String::from);
        assert_eq!(s.request(&req)[3], "buenos dias [Alex]")
    }
}
#[cfg(test)]
#[test]
fn pipelined_frames() {
    let mut client = Vec::new();
    for args in [
    &["1", "1", "ping"][..],
    &["1", "2", "clipboard", "add", "a\tb\n%"],
    &["1", "3", "clipboard", "list"],
    &["1", "4", "calculator", "query", "2 x 2"],
    &["1", "5", "lock"],
    ] {
        write_frame(&mut client, args).unwrap();
    }
    client.write_all(&[0, 0, 0, 1, 255]).unwrap();
    let mut replies = Vec::new();
    handle(&client[..], &mut replies, Arc::new(Shared::default())).unwrap();
    let mut client = &replies[..];
    for expected in [
    &["1", "1", "ok", "pong"][..],
    &["1", "2", "ok", "1"],
    &["1", "3", "ok", "1 unpinned a\tb\n%"],
    &["1", "4", "ok", "4"],
    &["1", "5", "ok", "delegated=matcha-lock", "executed=false"],
    ] {
        assert_eq!(read_frame(&mut client).unwrap().unwrap(), expected);
    }
    assert_eq!(read_frame(&mut client).unwrap().unwrap()[3], "E_FRAME");
    assert!(read_frame(client).unwrap().is_none());
}
