//! Demo CLI: scans the VM's real .desktop dirs and runs one query
//! through the sync providers, printing the ranked list the launcher
//! would show. Usage: matcha-launcher-demo [query...]

use matcha_launcher::calc::CalculatorProvider;
use matcha_launcher::desktop::{default_app_dirs, scan_apps, AppsProvider, CommandsProvider};
use matcha_launcher::state::{Launcher, PersistedState};
use matcha_launcher::{Provider, QueryCtx};

fn main() {
    let query: String = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
    let apps = scan_apps(&default_app_dirs());
    eprintln!("apps found: {}", apps.len());
    for app in &apps {
        eprintln!("  app:{} {} ({:?})", app.id, app.name, app.icon);
    }
    if query.is_empty() {
        println!("(empty query: favorites row of 6 + suggestions)");
        return;
    }
    // Fixed "today" for reproducible demo output.
    let ctx = QueryCtx::new(query.clone(), (2026, 12, 23));
    let providers: Vec<Box<dyn Provider>> = vec![
        Box::new(CalculatorProvider),
        Box::new(AppsProvider { apps }),
        Box::new(CommandsProvider::builtin()),
    ];
    let mut hits = Vec::new();
    for p in &providers {
        hits.extend(p.query(&ctx));
    }
    let mut launcher = Launcher::new(PersistedState::default());
    launcher.set_query(query, hits);
    for (i, hit) in launcher.hits.iter().enumerate() {
        let marker = if launcher.selected_index() == Some(i) { ">" } else { " " };
        println!(
            "{marker} [{:>5}] {:<28} {:<40} {}",
            hit.score,
            hit.item.title,
            hit.item.subtitle,
            hit.item.provider.label()
        );
    }
    if launcher.hits.is_empty() {
        println!("(no results)");
    }
}
