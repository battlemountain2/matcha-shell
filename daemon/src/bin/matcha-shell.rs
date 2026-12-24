use matcha_daemon_ipc::{client, socket_path, COMMANDS};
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
        ["calculator", "query", _, ..] | ["clipboard", "add", _, ..] | ["notifications", "post", _, ..] | ["translate", _, _, ..] => {
            joined = args[2..].join(" ");
            args.truncate(2);
            args.push(&joined);
        }
        [verb] if COMMANDS.iter().any(|c| c.0 == *verb && !c.1.is_empty()) => usage(),
        _ => ()
    }
    match socket_path(path).and_then(|p| client(&p, &args)) {
        Ok(fields) => if !fields.is_empty() {
            let sep = if matches!(args.as_slice(), ["clipboard", "list"] | ["commands", "list"] | ["help"]) {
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
