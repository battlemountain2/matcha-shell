mod calc;
mod state;
pub use state::{State, COMMANDS};
use std::{env, fs, io::{self, Read, Write, ErrorKind}, os::unix::{fs::{DirBuilderExt, PermissionsExt, FileTypeExt}, net::{UnixListener, UnixStream}}, path::{Path, PathBuf}, sync::{Arc, Mutex}, thread, time::Duration};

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

fn connection(stream: UnixStream, state: Arc<Mutex<State>>) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    handle(&stream, &stream, state)
}

fn handle(mut reader: impl Read, mut stream: impl Write, state: Arc<Mutex<State>>) -> io::Result<()> {
    loop {
        let req = match read_frame(&mut reader) {
            Ok(Some(f)) => f,
            Ok(None) => return Ok(()),
            // Malformed framing gets a reply; timeout/reset/EOF just close.
            Err(e) if e.kind() == ErrorKind::InvalidData => return write_frame(&mut stream, &error("0", "E_FRAME", &e.to_string())),
            Err(_) => return Ok(())
        };
        let reply = state.lock().map(|mut s|s.request(&req)).unwrap_or_else(|_| error(req.get(1).map(String::as_str).unwrap_or("0"), "E_INTERNAL", "state unavailable"));
        if let Err(e) = write_frame(&mut stream, &reply) {
            if e.kind() != ErrorKind::InvalidData {
                return Err(e);
            }
            write_frame(&mut stream, &error(&reply[1], "E_FRAME", "reply too large"))?;
        }
    }
}

pub fn serve(listener: UnixListener) -> io::Result<()> {
    let state = Arc::new(Mutex::new(State::default()));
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

pub fn client(path: &Path, args: &[&str]) -> io::Result<Vec<String>> {
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut req = vec!["1", "1"];
    req.extend_from_slice(args);
    write_frame(&mut stream, &req)?;
    let reply = read_frame(stream)?.ok_or_else(|| invalid("missing reply"))?;
    match reply.as_slice() {
        [v, id, status, fields @ ..] if v == "1" && id == "1" && status == "ok" => Ok(fields.to_vec()),
        [v, id, status, code, msg] if v == "1" && (id == "1" || id == "0") && status == "err" => Err(io::Error::other(format!("{code} {msg}"))),
        _ => Err(invalid("invalid reply"))
    }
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
        for line in ["ping", "status", "help", "commands list", "launcher toggle", "clipboard list", "control-center hide", "notifications clear", "wallpaper next", "dock show", "lock", "files open", "calculator query 1", "translate en-es hello", "panel-toggle launcher", "panel-show clipboard", "panel-hide wallpaper", "dock-toggle", "dock-show", "dock-hide", "wallpaper-next"] {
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
    handle(&client[..], &mut replies, Arc::default()).unwrap();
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
