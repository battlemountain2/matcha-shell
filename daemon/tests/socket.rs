use matcha_daemon_ipc::*;
use std::{fs, io::{ErrorKind, Write}, os::unix::{fs::PermissionsExt, net::UnixStream}, path::PathBuf, thread};

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let dir = PathBuf::from(format!("target/socket-{}-{name}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> PathBuf {
        self.0.join("matcha/daemon.sock")
    }

    fn start(&self) {
        let listener = bind(&self.path()).unwrap();
        thread::spawn(move || serve(listener).unwrap());
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}

#[test]
fn round_trip() {
    let dir = Temp::new("round");
    dir.start();
    let call = |args: &[&str]|client(&dir.path(), args).unwrap();
    assert_eq!(call(&["ping"]), ["pong"]);
    assert_eq!(call(&["calculator", "query", "2 x 2"]), ["4"]);
    assert_eq!(call(&["clipboard", "add", "hello\t%\r\nworld"]), ["1"]);
    assert_eq!(call(&["clipboard", "list"]), ["1 unpinned hello\t%\r\nworld"]);
    assert_eq!(call(&["lock"]), ["delegated=matcha-lock", "executed=false"]);
}

#[test]
fn pipeline() {
    let dir = Temp::new("pipe");
    dir.start();
    let mut stream = UnixStream::connect(dir.path()).unwrap();
    for id in ["1", "2"] {
        write_frame(&mut stream, &["1", id, "dock", "toggle"]).unwrap()
    }
    for (id, value) in [("1", "hidden"), ("2", "shown")] {
        assert_eq!(read_frame(&mut stream).unwrap().unwrap(), ["1", id, "ok", value])
    }
}

#[test]
fn malformed() {
    let dir = Temp::new("bad");
    dir.start();
    for raw in [&b"\0\x01\0\x01"[..], b"\0\0\0\x01\xff"] {
        let mut stream = UnixStream::connect(dir.path()).unwrap();
        stream.write_all(raw).unwrap();
        assert_eq!(read_frame(&mut stream).unwrap().unwrap()[3], "E_FRAME");
        assert_eq!(read_frame(stream).unwrap(), None)
    }
}

#[test]
fn stale_and_live() {
    let dir = Temp::new("stale");
    let path = dir.path();
    drop(bind(&path).unwrap());
    let _listener = bind(&path).unwrap();
    assert_eq!(bind(&path).unwrap_err().kind(), ErrorKind::AddrInUse);
    for (p, mode) in [(path.as_path(), 0o600), (path.parent().unwrap(), 0o700)] {
        assert_eq!(fs::metadata(p).unwrap().permissions().mode()&0o777, mode)
    }
}

#[test]
fn preserve_file() {
    let dir = Temp::new("file");
    let path = dir.0.join("file");
    fs::write(&path, "keep").unwrap();
    assert_eq!(bind(&path).unwrap_err().kind(), ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(path).unwrap(), "keep")
}
