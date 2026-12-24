//! CLI for the proof surfaces.
//!
//!   matcha-settings-ui render <dir>   write the four HTML proofs
//!   matcha-settings-ui search <query> print ranked hits + landing plan
//!   matcha-settings-ui apply <id>     print the wallpaper apply plan

use std::process::ExitCode;

use matcha_settings_ui::model::{search, Mode, SettingsWindow};
use matcha_settings_ui::render;
use matcha_settings_ui::wallpaper::Picker;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        Some("render") => {
            let dir = args.get(1).map(|s| s.as_str()).unwrap_or(".");
            if let Err(e) = std::fs::create_dir_all(dir) {
                eprintln!("cannot create {dir}: {e}");
                return ExitCode::FAILURE;
            }
            let files = [
                ("settings-dark.html", render::settings_html(Mode::Dark)),
                ("settings-light.html", render::settings_html(Mode::Light)),
                ("wallpaper-picker.html", render::wallpaper_html()),
                ("lock-screen.html", render::lock_html()),
            ];
            for (name, html) in files {
                let path = format!("{dir}/{name}");
                match std::fs::write(&path, html) {
                    Ok(()) => println!("{path}"),
                    Err(e) => {
                        eprintln!("cannot write {path}: {e}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            ExitCode::SUCCESS
        }
        Some("search") => {
            let query = args[1..].join(" ");
            let hits = search(&query);
            if hits.is_empty() {
                println!("no hits for {query:?}");
                return ExitCode::SUCCESS;
            }
            for hit in &hits {
                println!("{:>5}  {}  ({})", hit.score, hit.control_id, hit.path);
            }
            let mut window = SettingsWindow::default();
            window.collapsed_groups.insert("personal");
            window.collapsed_groups.insert("shell");
            window.collapsed_groups.insert("extensions");
            if let Some(landing) = window.search_and_land(&query) {
                println!(
                    "land: expand={:?} page={} more={} focus={}",
                    landing.expanded_group, landing.opened_page, landing.opened_more, landing.focus_id
                );
            }
            ExitCode::SUCCESS
        }
        Some("apply") => {
            let mut picker = Picker::default();
            if let Some(id) = args.get(1) {
                // Leak is fine for a short-lived CLI arg matched to 'static ids.
                let id: &'static str = Box::leak(id.clone().into_boxed_str());
                if !picker.select(id) {
                    eprintln!("unknown wallpaper {id}");
                    return ExitCode::FAILURE;
                }
            }
            let plan = picker.apply();
            println!("apply {}", plan.wallpaper);
            for step in &plan.steps {
                println!("  {step:?}");
            }
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("usage: matcha-settings-ui render <dir> | search <query> | apply <wallpaper-id>");
            ExitCode::FAILURE
        }
    }
}
