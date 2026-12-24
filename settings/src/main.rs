use matcha_settings::config::{default_path, Config};
use matcha_settings::registry::CONTROLS;
use matcha_settings::search::{landing_plan, search};
use std::path::Path;
use std::process::ExitCode;

fn usage() -> ExitCode {
    eprintln!(
        "matcha-settings <command>\n\
         \n  print-default          print the default settings.toml\n\
         \x20 validate <path>        parse + validate a settings.toml\n\
         \x20 init <path>            write defaults if missing (never overwrites)\n\
         \x20 search <query...>      search controls, print landing plan for top hit\n\
         \x20 render <out.html> [config.toml]   render interactive proof\n\
         \x20 path                   print the default config path"
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first().map(|s| s.as_str()) else {
        return usage();
    };
    match cmd {
        "print-default" => {
            print!("{}", Config::default().to_toml());
            ExitCode::SUCCESS
        }
        "path" => {
            println!("{}", default_path().display());
            ExitCode::SUCCESS
        }
        "validate" => {
            let Some(path) = args.get(1) else { return usage() };
            match Config::load(Path::new(path)) {
                Ok(cfg) => {
                    println!(
                        "ok: {} ({} controls registered, effective opacity {})",
                        path,
                        CONTROLS.len(),
                        cfg.effective_opacity()
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("invalid: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        "init" => {
            let Some(path) = args.get(1) else { return usage() };
            let path = Path::new(path);
            if path.exists() {
                eprintln!("refusing to overwrite {}", path.display());
                return ExitCode::FAILURE;
            }
            match Config::default().save(path) {
                Ok(()) => {
                    println!("wrote {}", path.display());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        "search" => {
            if args.len() < 2 {
                return usage();
            }
            let query = args[1..].join(" ");
            let hits = search(&query);
            if hits.is_empty() {
                println!("no results for {query:?}");
                return ExitCode::SUCCESS;
            }
            for hit in &hits {
                println!(
                    "{:>5}  {:<42} {}",
                    hit.score, hit.control_id, hit.path
                );
            }
            let top = &hits[0];
            let plan = landing_plan(top, false, &["personal".into(), "shell".into(), "extensions".into()]);
            println!(
                "\nlanding: expand_group={:?} page={} open_more={} highlight={} focus={}",
                plan.expand_sidebar_group,
                plan.open_page,
                plan.open_more_menu,
                plan.highlight_id,
                plan.focus_id
            );
            ExitCode::SUCCESS
        }
        "render" => {
            let Some(out) = args.get(1) else { return usage() };
            let cfg = match args.get(2) {
                Some(path) => match Config::load(Path::new(path)) {
                    Ok(cfg) => cfg,
                    Err(e) => {
                        eprintln!("invalid config: {e}");
                        return ExitCode::FAILURE;
                    }
                },
                None => Config::default(),
            };
            let html = matcha_settings::render::render_html(&cfg);
            match std::fs::write(out, html) {
                Ok(()) => {
                    println!("wrote {out}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("cannot write {out}: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => usage(),
    }
}
