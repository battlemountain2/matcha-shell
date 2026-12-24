use matcha_daemon_ipc::{bind, serve, socket_path};
use std::{env, io, process};
const HELP: &str = "Usage: matcha-daemon [--socket PATH] [--check] | --help | --version";

fn main() {
    if let Err(e) = run() {
        eprintln!("matcha-daemon: {e}");
        process::exit(1)
    }
}

fn run() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let mut path = None;
    let mut check = false;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help") => {
                println!("{HELP}");
                return Ok(());
            }
            Some("--version") => {
                println!("matcha-daemon {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("--check") => check = true,
            Some("--socket") if path.is_none() && args.len()>0 => path = args.next().map(Into::into),
            _ => {
                eprintln!("{HELP}");
                process::exit(2)
            }
        }
    }
    let path = socket_path(path)?;
    if check {
        std::os::unix::net::SocketAddr::from_pathname(&path)?;
        println!("protocol=1 socket={}", path.display());
        return Ok(());
    }
    let listener = bind(&path)?;
    println!("listening on {}", path.display());
    serve(listener)
}
