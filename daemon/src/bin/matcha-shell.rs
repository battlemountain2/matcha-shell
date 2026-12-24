use matcha_daemon_ipc::{client, socket_path, subscribe_stream, FrameReader, COMMANDS};
use std::io::Read;
use std::{env, process};
const HELP: &str = "Usage: matcha-shell msg [--socket PATH] VERB [ARGS...] | --help | --version";

fn usage() -> ! {
    eprintln!("{HELP}");
    process::exit(2)
}

fn main() {
    let mut args = env::args_os().skip(1).peekable();
    match args.next().as_deref().and_then(|s| s.to_str()) {
        Some("--help") => {
            println!("{HELP}");
            return;
        }
        Some("--version") => {
            println!("matcha-shell {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Some("msg") => (),
        _ => usage()
    }
    let path = if args.peek().is_some_and(|a| a == "--socket") {
        args.next();
        Some(args.next().unwrap_or_else(|| usage()).into())
    } else {
        None
    };
    let words = args.map(|a| a.into_string().unwrap_or_else(|_| usage())).collect::<Vec<_>>();
    let mut args = words.iter().map(String::as_str).collect::<Vec<_>>();
    let joined;
    match args.as_slice() {
        [] => usage(),
        ["--help"] => {
            println!("{HELP}");
            return;
        }
        ["calculator", "query", _, ..] | ["clipboard", "add", _, ..] | ["notifications", "post", _, ..] | ["translate", _, _, ..] | ["settings", "search", _, ..] | ["wallpaper", "set", _, ..] => {
            joined = args[2..].join(" ");
            args.truncate(2);
            args.push(&joined);
        }
        [verb] if COMMANDS.iter().any(|c| c.0 == *verb && !c.1.is_empty() && !c.1.starts_with('[')) => usage(),
        _ => ()
    }
    if args == ["subscribe"] {
        // Stream snapshot + events until killed (Ctrl-C / SIGTERM).
        let run = socket_path(path).and_then(|p| subscribe_stream(&p));
        match run {
            Ok((mut stream, fields)) => {
                println!("{}", fields.join(" "));
                stream.set_nonblocking(false).ok();
                let mut reader = FrameReader::new();
                let mut buf = [0u8; 4096];
                loop {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => match reader.push(&buf[..n]) {
                            Ok(frames) => for f in frames {
                                println!("{}", f[2..].join(" "));
                            },
                            Err(e) => { eprintln!("{e}"); process::exit(1); }
                        },
                    }
                }
            }
            Err(e) => { eprintln!("{e}"); process::exit(1); }
        }
    }
    match socket_path(path).and_then(|p| client(&p, &args)) {
        Ok(fields) => if !fields.is_empty() {
            let sep = if matches!(args.as_slice(), ["clipboard", "list"] | ["commands", "list"] | ["help"] | ["notifications", "list", ..] | ["wallpaper", "list"]) {
                "\n"
            } else {
                " "
            };
            println!("{}", fields.join(sep))
        },
        Err(e) => {
            eprintln!("{e}");
            process::exit(1)
        }
    }
}
