//! HTML proof renderer. Every surface is generated from the same model
//! data the tests cover (registry, tiles, picker, lock state), so the
//! renders cannot drift from the model. The real front end replaces
//! this file; geometry comes from [`crate::layout`].
//!
//! Glass here is CSS approximation: `backdrop-filter` stands in for
//! Umbriel blur, and Geist falls back to Noto Sans on machines without
//! it. Both are called out in the README.

use crate::lock::{LockScreen, LOCK_BLUR_PX, LOCK_GLASS_OPACITY};
use crate::model::{Density, Mode, SettingsWindow, DENSITY_SAMPLE};
use crate::registry::{self, GROUPS, PAGES};
use crate::tiles::{self, Tile};
use crate::wallpaper::{Picker, TemplateApp, TemplateStatus, Wallpaper, WALLPAPERS};

fn shade(c: (u8, u8, u8), f: f32) -> String {
    let m = |x: u8| ((x as f32 * f).round()).clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", m(c.0), m(c.1), m(c.2))
}

fn rgb(c: (u8, u8, u8)) -> String {
    shade(c, 1.0)
}

fn rgba(c: (u8, u8, u8), a: f32) -> String {
    format!("rgba({},{},{},{a})", c.0, c.1, c.2)
}

/// One owned tile at `px`, plate rule and optical centering from the model.
pub fn tile_html(tile: &Tile, mode: Mode, px: u32) -> String {
    let paint = tiles::paint(tile, mode);
    let (_scale, tx, ty) = tiles::glyph_transform(tile, 32.0);
    let glyph = rgb(paint.glyph);
    let front = if paint.glyph_front {
        "filter:drop-shadow(0 1.5px 2px rgba(0,0,0,.6));"
    } else {
        ""
    };
    format!(
        "<span class=\"tile\" style=\"width:{px}px;height:{px}px;border-radius:{}px;\
         background:linear-gradient(180deg,{} 0%,{} 100%);color:{glyph}\">\
         <svg viewBox=\"0 0 32 32\" width=\"{px}\" height=\"{px}\" style=\"{front}\">\
         <g transform=\"translate({tx:.2} {ty:.2})\">{}</g></svg></span>",
        (px as f32 * 0.28).round(),
        shade(paint.plate, 1.22),
        shade(paint.plate, 0.86),
        tile.glyph_svg,
    )
}

fn tile_by_id(id: &str, mode: Mode, px: u32) -> String {
    tile_html(tiles::tile(id).expect("tile id from registry"), mode, px)
}

/// Calm ridge scene for a wallpaper, as inline SVG. `seed` shifts the
/// ridge lines so thumbs do not look stamped from one mold.
pub fn scene_svg(w: &Wallpaper, seed: usize) -> String {
    let s = seed as f32;
    let ridge = |base: f32, amp: f32, phase: f32| -> String {
        let mut d = format!("M0 750");
        for i in 0..=24 {
            let x = i as f32 * 50.0;
            let y = base
                + (x / 1200.0 * 6.28 + phase + s).sin() * amp
                + (x / 1200.0 * 12.56 + phase * 2.0).cos() * amp * 0.35;
            d.push_str(&format!(" L{x:.0} {y:.0}"));
        }
        d.push_str(" L1200 750 Z");
        d
    };
    format!(
        "<svg class=\"scene\" viewBox=\"0 0 1200 750\" preserveAspectRatio=\"xMidYMid slice\">\
         <defs><linearGradient id=\"sky-{id}-{seed}\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\">\
         <stop offset=\"0\" stop-color=\"{sky0}\"/><stop offset=\"1\" stop-color=\"{sky1}\"/></linearGradient>\
         <radialGradient id=\"glow-{id}-{seed}\" cx=\"0.72\" cy=\"0.30\" r=\"0.55\">\
         <stop offset=\"0\" stop-color=\"{sky1}\" stop-opacity=\".55\"/>\
         <stop offset=\"1\" stop-color=\"{sky1}\" stop-opacity=\"0\"/></radialGradient></defs>\
         <rect width=\"1200\" height=\"750\" fill=\"url(#sky-{id}-{seed})\"/>\
         <rect width=\"1200\" height=\"750\" fill=\"url(#glow-{id}-{seed})\"/>\
         <circle cx=\"{sun_x:.0}\" cy=\"{sun_y:.0}\" r=\"{sun_r:.0}\" fill=\"#f5efe2\" fill-opacity=\".85\"/>\
         <path d=\"{r0}\" fill=\"{c0}\"/><path d=\"{r1}\" fill=\"{c1}\"/><path d=\"{r2}\" fill=\"{c2}\"/></svg>",
        id = w.id,
        sky0 = w.sky.0.hex(),
        sky1 = w.sky.1.hex(),
        r0 = ridge(430.0, 46.0, 0.4),
        r1 = ridge(540.0, 38.0, 2.1),
        r2 = ridge(650.0, 30.0, 4.0),
        c0 = w.ridges[0].hex(),
        c1 = w.ridges[1].hex(),
        c2 = w.ridges[2].hex(),
        sun_x = 760.0 + (seed % 4) as f32 * 95.0,
        sun_y = 185.0 + (seed % 3) as f32 * 42.0,
        sun_r = 30.0 + (seed % 3) as f32 * 5.0,
    )
}

fn toggle_html(on: bool) -> String {
    format!("<span class=\"toggle{}\"><span class=\"knob\"></span></span>", if on { " on" } else { "" })
}

fn segmented_html(options: &[&str], selected: usize) -> String {
    let inner: String = options
        .iter()
        .enumerate()
        .map(|(i, o)| format!("<span class=\"{}\">{o}</span>", if i == selected { "sel" } else { "" }))
        .collect();
    format!("<span class=\"seg\">{inner}</span>")
}

const CSS: &str = r#"
*{margin:0;padding:0;box-sizing:border-box}
html,body{width:1200px;height:750px;overflow:hidden}
body{font-family:"Geist","Noto Sans",sans-serif;-webkit-font-smoothing:antialiased}
.scene{position:absolute;inset:0;width:100%;height:100%}
.mono{font-family:"Maple Mono","Noto Sans Mono",monospace;font-variant-numeric:tabular-nums}
.window{position:absolute;left:70px;top:25px;width:1060px;height:700px;border-radius:16px;
  display:flex;overflow:hidden;
  box-shadow:0 40px 90px rgba(0,0,0,.5),0 12px 28px rgba(0,0,0,.35),0 0 0 1px var(--win-edge)}
.sidebar{width:248px;flex:none;padding:18px 14px 16px;display:flex;flex-direction:column;
  background:var(--sidebar-bg);backdrop-filter:blur(44px) saturate(1.55);
  border-right:1px solid var(--edge);color:var(--text)}
.traffic{display:flex;gap:8px;padding:2px 6px 16px}
.traffic i{width:12px;height:12px;border-radius:50%;display:block;
  box-shadow:inset 0 1px 1px rgba(255,255,255,.45),0 1px 2px rgba(0,0,0,.25)}
.search{display:flex;align-items:center;gap:7px;height:34px;padding:0 11px;border-radius:9px;
  background:var(--search-bg);border:1px solid var(--edge);color:var(--muted);font-size:13px;
  box-shadow:inset 0 1px 2px rgba(0,0,0,.10)}
.group{margin:20px 8px 7px;font-size:11px;font-weight:600;letter-spacing:.07em;
  text-transform:uppercase;color:var(--muted);display:flex;justify-content:space-between}
.srow{display:flex;align-items:center;gap:10px;height:38px;padding:0 8px;border-radius:9px;
  font-size:13.5px;font-weight:500;color:var(--text)}
.srow.sel{background:var(--sel-bg);box-shadow:inset 0 1px 0 var(--sel-rim),0 1px 3px rgba(0,0,0,.14)}
.tile{display:inline-flex;flex:none;align-items:center;justify-content:center;
  box-shadow:inset 0 1px 0 rgba(255,255,255,.28),inset 0 -1px 1px rgba(0,0,0,.22),0 2px 5px rgba(0,0,0,.28)}
.userchip{margin-top:auto;display:flex;align-items:center;gap:10px;padding:8px;border-radius:11px;
  background:var(--search-bg);border:1px solid var(--edge)}
.avatar{width:32px;height:32px;border-radius:50%;flex:none;display:flex;align-items:center;justify-content:center;
  font-size:13px;font-weight:600;color:#f7f6f2;
  background:linear-gradient(160deg,#6e9a72,#3e5c42);
  box-shadow:inset 0 1px 1px rgba(255,255,255,.4),0 2px 5px rgba(0,0,0,.3)}
.content{flex:1;background:var(--content);color:var(--text);padding:26px 36px 22px;overflow:hidden}
.chead{display:flex;align-items:center;justify-content:space-between;margin-bottom:16px}
.chead h1{font-size:27px;font-weight:600;letter-spacing:-.015em}
.more{width:30px;height:30px;border-radius:50%;display:flex;align-items:center;justify-content:center;
  background:var(--card);border:1px solid var(--edge);color:var(--muted);font-size:15px;letter-spacing:1px;
  box-shadow:0 1px 3px rgba(0,0,0,.12)}
.card{background:var(--card);border:1px solid var(--edge);border-radius:14px;
  box-shadow:0 6px 18px rgba(0,0,0,.10),inset 0 1px 0 var(--card-rim)}
.row{display:flex;align-items:center;gap:14px;padding:0 18px}
.row+.row{border-top:1px solid var(--hairline)}
.row .grow{flex:1;min-width:0}
.row .t{font-size:14px;font-weight:500}
.row .s{font-size:12px;color:var(--muted);margin-top:2px}
.seg{display:inline-flex;background:var(--seg-bg);border-radius:9px;padding:2.5px;gap:2px;
  box-shadow:inset 0 1px 3px rgba(0,0,0,.16)}
.seg span{padding:5px 16px;border-radius:7px;font-size:13px;font-weight:500;color:var(--muted)}
.seg span.sel{background:var(--seg-sel);color:var(--text);
  box-shadow:0 1.5px 5px rgba(0,0,0,.22),inset 0 1px 0 var(--card-rim)}
.toggle{width:46px;height:27px;border-radius:14px;flex:none;position:relative;
  background:var(--toggle-off);box-shadow:inset 0 1px 3px rgba(0,0,0,.25)}
.toggle .knob{position:absolute;top:2.5px;left:3px;width:22px;height:22px;border-radius:50%;
  background:linear-gradient(180deg,#ffffff,#e9e7e1);box-shadow:0 2px 5px rgba(0,0,0,.3)}
.toggle.on{background:var(--accent)}
.toggle.on .knob{left:21px}
.swatches{display:flex;gap:10px}
.swatch{width:24px;height:24px;border-radius:50%;
  box-shadow:inset 0 1px 1px rgba(255,255,255,.45),0 2px 5px rgba(0,0,0,.25)}
.swatch.sel{box-shadow:0 0 0 2.5px var(--card),0 0 0 5px var(--accent),0 2px 5px rgba(0,0,0,.25)}
.value{font-size:14px;color:var(--muted)}
.section{font-size:12px;font-weight:600;letter-spacing:.06em;text-transform:uppercase;
  color:var(--muted);margin:18px 2px 10px}
"#;

fn mode_vars(mode: Mode, sidebar_opacity: f32) -> String {
    match mode {
        Mode::Dark => format!(
            "--content:#232529;--card:#2a2c31;--card-rim:rgba(255,255,255,.07);\
             --text:#f2efe9;--muted:#b0aca4;--edge:rgba(255,255,255,.10);\
             --hairline:rgba(255,255,255,.07);--win-edge:rgba(255,255,255,.16);\
             --sidebar-bg:{};--search-bg:rgba(255,255,255,.09);\
             --sel-bg:rgba(255,255,255,.13);--sel-rim:rgba(255,255,255,.16);\
             --seg-bg:rgba(0,0,0,.32);--seg-sel:#45484f;--toggle-off:#4a4d52;\
             --accent:#7d9c7a",
            rgba((0x1e, 0x1f, 0x23), sidebar_opacity)
        ),
        Mode::Light => format!(
            "--content:#f4f2ec;--card:#fdfcf8;--card-rim:rgba(255,255,255,.9);\
             --text:#1c1e20;--muted:#666a62;--edge:rgba(28,30,32,.11);\
             --hairline:rgba(28,30,32,.08);--win-edge:rgba(28,30,32,.20);\
             --sidebar-bg:{};--search-bg:rgba(255,255,255,.55);\
             --sel-bg:rgba(255,255,255,.72);--sel-rim:rgba(255,255,255,.95);\
             --seg-bg:rgba(28,30,32,.09);--seg-sel:#ffffff;--toggle-off:#c9c6bc;\
             --accent:#5f7d5c",
            rgba((0xec, 0xe9, 0xe1), sidebar_opacity)
        ),
    }
}

fn page_shell(title: &str, vars: &str, extra_css: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{title}</title>\
         <style>:root{{{vars}}}{CSS}{extra_css}</style></head><body>{body}</body></html>"
    )
}

fn sidebar_html(window: &SettingsWindow) -> String {
    let mut out = String::from(
        "<aside class=\"sidebar\"><div class=\"traffic\">\
         <i style=\"background:#e0655a\"></i><i style=\"background:#e0b45a\"></i>\
         <i style=\"background:#63b06a\"></i></div>\
         <div class=\"search\"><svg width=\"14\" height=\"14\" viewBox=\"0 0 24 24\" fill=\"none\" \
         stroke=\"currentColor\" stroke-width=\"2.6\" stroke-linecap=\"round\">\
         <circle cx=\"10.5\" cy=\"10.5\" r=\"6.5\"/><path d=\"M15.5 15.5 21 21\"/></svg>Search</div>",
    );
    for (group, group_title) in GROUPS {
        let collapsed = window.group_collapsed(group);
        out.push_str(&format!(
            "<div class=\"group\"><span>{group_title}</span><span>{}</span></div>",
            if collapsed { "›" } else { "⌄" }
        ));
        if collapsed {
            continue;
        }
        for page in PAGES.iter().filter(|p| p.group == *group) {
            out.push_str(&format!(
                "<div class=\"srow{}\">{}<span>{}</span></div>",
                if page.id == window.page { " sel" } else { "" },
                tile_by_id(page.tile, window.mode, 28),
                page.title,
            ));
        }
    }
    out.push_str(
        "<div class=\"userchip\"><span class=\"avatar\">B</span>\
         <span style=\"font-size:13.5px;font-weight:600\">Brayan</span></div></aside>",
    );
    out
}

fn window_html(window: &SettingsWindow, content: &str) -> String {
    let backdrop = crate::wallpaper::wallpaper("matcha-dusk").unwrap();
    format!(
        "{}<div class=\"window\">{}<main class=\"content\">{content}</main></div>",
        scene_svg(backdrop, 0),
        sidebar_html(window),
    )
}

const APPEARANCE_CSS: &str = r#"
.preview{position:relative;height:72px;border-radius:14px;overflow:hidden;
  border:1px solid var(--edge);box-shadow:0 8px 22px rgba(0,0,0,.18)}
.preview .menubar{position:absolute;top:0;left:0;right:0;height:20px;display:flex;
  align-items:center;justify-content:space-between;padding:0 14px;
  font-size:11px;font-weight:600;color:rgba(255,255,255,.92);
  text-shadow:0 1px 3px rgba(0,0,0,.45)}
.preview .panel{position:absolute;left:22px;top:28px;width:252px;height:36px;border-radius:11px;
  background:rgba(35,37,41,.88);backdrop-filter:blur(20px) saturate(1.4);
  border:1px solid rgba(255,255,255,.16);box-shadow:0 10px 24px rgba(0,0,0,.35),
  inset 0 1px 0 rgba(255,255,255,.14);display:flex;align-items:center;gap:10px;padding:0 14px;
  color:#f2efe9;font-size:12.5px;font-weight:500}
.preview .dock{position:absolute;right:22px;bottom:8px;display:flex;gap:7px;align-items:center;
  padding:6px 9px;border-radius:14px;background:rgba(30,31,35,.55);
  backdrop-filter:blur(20px) saturate(1.5);border:1px solid rgba(255,255,255,.18);
  box-shadow:0 10px 24px rgba(0,0,0,.35),inset 0 1px 0 rgba(255,255,255,.16)}
.density{display:flex;gap:16px}
.dcard{flex:1;padding:12px 14px 10px;position:relative}
.dcard.sel{box-shadow:0 0 0 2px var(--accent),0 8px 20px rgba(0,0,0,.14)}
.dhead{display:flex;justify-content:space-between;align-items:center;height:26px;padding:0 2px}
.dhead .t{font-size:13.5px;font-weight:600}
.dhead .s{font-size:11.5px;color:var(--muted)}
.drow{display:flex;align-items:center;gap:11px;padding:0 8px;border-radius:9px}
.drow.pick{background:var(--sel-bg)}
.drow .mono-letter{width:26px;height:26px;border-radius:7px;flex:none;display:flex;
  align-items:center;justify-content:center;font-size:12px;font-weight:600;
  background:var(--seg-bg);color:var(--muted);
  box-shadow:inset 0 1px 0 var(--card-rim)}
.drow .n{font-size:13.5px;font-weight:500}
.drow .d{font-size:11.5px;color:var(--muted);margin-top:1px}
.drow .right{margin-left:auto;font-size:11.5px;color:var(--muted)}
"#;

fn density_card_html(density: Density, selected: bool) -> String {
    let (title, sub) = match density {
        Density::Airy => ("Airy", "Two lines"),
        Density::Dense => ("Dense", "One line"),
    };
    let mut rows = String::new();
    for (i, (name, detail)) in DENSITY_SAMPLE.iter().take(density.preview_rows()).enumerate() {
        let letter = name.chars().next().unwrap();
        let pick = if i == 0 { " pick" } else { "" };
        let body = match density {
            Density::Airy => format!(
                "<span><div class=\"n\">{name}</div><div class=\"d\">{detail}</div></span>"
            ),
            Density::Dense => format!(
                "<span class=\"n\">{name}</span><span class=\"right\">{detail}</span>"
            ),
        };
        rows.push_str(&format!(
            "<div class=\"drow{pick}\" style=\"height:{}px\">\
             <span class=\"mono-letter\">{letter}</span>{body}</div>",
            density.row_height() as u32
        ));
    }
    format!(
        "<div class=\"card dcard{}\"><div class=\"dhead\"><span class=\"t\">{title}</span>\
         <span class=\"s\">{sub}</span></div>{rows}</div>",
        if selected { " sel" } else { "" }
    )
}

/// Settings window, Appearance page. Same layout both modes; only the
/// token set and tile plate rule change.
pub fn settings_html(mode: Mode) -> String {
    let window = SettingsWindow { mode, ..Default::default() };
    let backdrop = crate::wallpaper::wallpaper("matcha-dusk").unwrap();
    let solid = registry::control("appearance.solid_background").unwrap();
    let frost = registry::control("appearance.frosted_opacity").unwrap();
    let dock_tiles: String = ["appearance", "files", "launcher", "settings"]
        .iter()
        .map(|id| tile_by_id(id, mode, 22))
        .collect();
    let content = format!(
        "<div class=\"chead\"><h1>Appearance</h1><span class=\"more\">···</span></div>\
         <div class=\"preview\">{scene}\
           <div class=\"menubar\"><span>Matcha</span><span class=\"mono\">1:52 AM</span></div>\
           <div class=\"panel\">{panel_tile}<span>Appearance</span></div>\
           <div class=\"dock\">{dock_tiles}</div></div>\
         <div class=\"card\" style=\"margin-top:12px\">\
           <div class=\"row\" style=\"height:48px\"><div class=\"grow\"><div class=\"t\">Mode</div></div>{mode_seg}</div>\
           <div class=\"row\" style=\"height:48px\"><div class=\"grow\"><div class=\"t\">Accent color</div></div>\
             <span class=\"swatches\">{swatches}</span></div>\
           <div class=\"row\" style=\"height:54px\"><div class=\"grow\"><div class=\"t\">{solid_t}</div>\
             <div class=\"s\">{solid_s}</div></div>{solid_toggle}</div>\
           <div class=\"row\" style=\"height:46px\"><div class=\"grow\"><div class=\"t\">{frost_t}</div>\
             <div class=\"s\">Fixed. Solid background turns it off.</div></div>\
             <span class=\"value mono\">68%</span></div>\
           <div class=\"row\" style=\"height:48px\"><div class=\"grow\"><div class=\"t\">Menu bar</div></div>{menu_seg}</div>\
         </div>\
         <div class=\"section\">Launcher density</div>\
         <div class=\"density\">{airy}{dense}</div>",
        scene = scene_svg(backdrop, 7),
        panel_tile = tile_by_id("appearance", mode, 20),
        mode_seg = segmented_html(&["Dark", "Light"], if mode == Mode::Dark { 0 } else { 1 }),
        swatches = ["#7d9c7a", "#8e7ab8", "#5a84b8", "#c97a5a", "#c9b48a"]
            .iter()
            .enumerate()
            .map(|(i, c)| format!(
                "<span class=\"swatch{}\" style=\"background:linear-gradient(160deg,{c},{});\"></span>",
                if i == 0 { " sel" } else { "" },
                shade(hex_rgb(c), 0.78)
            ))
            .collect::<String>(),
        solid_t = solid.title,
        solid_s = solid.subtitle,
        solid_toggle = toggle_html(window.solid_background),
        frost_t = frost.title,
        menu_seg = segmented_html(&["Clear", "Frosted"], if window.menu_bar_clear { 0 } else { 1 }),
        airy = density_card_html(Density::Airy, window.density == Density::Airy),
        dense = density_card_html(Density::Dense, window.density == Density::Dense),
    );
    page_shell(
        "Matcha Settings",
        &mode_vars(mode, window.sidebar_opacity()),
        APPEARANCE_CSS,
        &window_html(&window, &content),
    )
}

fn hex_rgb(hex: &str) -> (u8, u8, u8) {
    let n = u32::from_str_radix(&hex[1..], 16).unwrap_or(0);
    ((n >> 16) as u8, (n >> 8) as u8, n as u8)
}

const WALLPAPER_CSS: &str = r#"
.grid{display:grid;grid-template-columns:repeat(3,1fr);gap:14px 16px}
.thumb{position:relative;height:148px;border-radius:13px;overflow:hidden;
  border:1px solid var(--edge);box-shadow:0 8px 20px rgba(0,0,0,.22)}
.thumb.sel{box-shadow:0 0 0 2.5px var(--accent),0 10px 24px rgba(0,0,0,.28)}
.thumb .badge{position:absolute;top:9px;right:9px;width:22px;height:22px;border-radius:50%;
  display:flex;align-items:center;justify-content:center;font-size:12px;font-weight:700;
  color:#fff;background:var(--accent);box-shadow:0 2px 6px rgba(0,0,0,.35),
  inset 0 1px 0 rgba(255,255,255,.4)}
.wname{font-size:12.5px;color:var(--muted);margin-top:7px;padding-left:2px}
.wname.sel{color:var(--text);font-weight:600}
.bottom{display:flex;gap:16px;margin-top:14px}
.palette-card{width:302px;flex:none;padding:14px 18px}
.pal-swatches{display:flex;gap:8px}
.pal-swatches i{flex:1;height:30px;border-radius:8px;display:block;
  box-shadow:inset 0 1px 0 rgba(255,255,255,.35),0 2px 6px rgba(0,0,0,.22)}
.accent-line{display:flex;align-items:center;gap:8px;margin-top:11px;font-size:12.5px;color:var(--muted)}
.accent-dot{width:14px;height:14px;border-radius:50%;
  box-shadow:inset 0 1px 1px rgba(255,255,255,.5),0 1px 4px rgba(0,0,0,.3)}
.minirow{display:flex;align-items:center;gap:12px;height:38px}
.minirow .t{font-size:13.5px;font-weight:500;flex:1}
.apply{margin-top:10px;height:37px;border-radius:10px;display:flex;align-items:center;
  justify-content:center;font-size:13.5px;font-weight:600;color:#f7f6f2;
  background:linear-gradient(180deg,#87a884,#68855f);
  box-shadow:0 4px 12px rgba(0,0,0,.28),inset 0 1px 0 rgba(255,255,255,.35)}
.templates-card{flex:1;padding:8px 6px}
.trow{display:flex;align-items:center;gap:12px;height:40px;padding:0 12px}
.trow+.trow{border-top:1px solid var(--hairline)}
.trow .t{font-size:13.5px;font-weight:500;flex:1}
.trow .status{font-size:12px;color:var(--muted)}
"#;

/// Settings window, Wallpaper page: grid, extracted palette, tint order,
/// per-app template toggles. Plum Night is selected, Matcha Dusk still
/// applied, so Pending states and the Apply action are visible.
pub fn wallpaper_html() -> String {
    let mode = Mode::Dark;
    let window = SettingsWindow { mode, page: "wallpaper", ..Default::default() };
    let mut picker = Picker::default();
    picker.select("plum-night");
    let palette = picker.palette();

    let mut grid = String::new();
    for (i, w) in WALLPAPERS.iter().enumerate() {
        let selected = w.id == picker.selected;
        let applied = w.id == picker.applied;
        let badge = if applied { "<span class=\"badge\">✓</span>" } else { "" };
        grid.push_str(&format!(
            "<div><div class=\"thumb{}\">{}{badge}</div>\
             <div class=\"wname{}\">{}</div></div>",
            if selected { " sel" } else { "" },
            scene_svg(w, i + 1),
            if selected { " sel" } else { "" },
            w.name,
        ));
    }

    let swatches: String = palette
        .swatches
        .iter()
        .map(|c| format!("<i style=\"background:{}\"></i>", c.hex()))
        .collect();
    let accent = palette.accent;

    let mut templates = String::new();
    for app in TemplateApp::ALL {
        let status = match picker.status(app) {
            TemplateStatus::Applied => "Applied",
            TemplateStatus::Pending => "Pending",
            TemplateStatus::Off => "Off",
        };
        templates.push_str(&format!(
            "<div class=\"trow\">{}<span class=\"t\">{}</span>\
             <span class=\"status\">{status}</span>{}</div>",
            tile_by_id(app.tile(), mode, 28),
            app.title(),
            toggle_html(picker.template_on(app)),
        ));
    }

    let content = format!(
        "<div class=\"chead\"><h1>Wallpaper</h1><span class=\"more\">···</span></div>\
         <div class=\"grid\">{grid}</div>\
         <div class=\"bottom\">\
           <div class=\"card palette-card\">\
             <div class=\"pal-swatches\">{swatches}</div>\
             <div class=\"accent-line\"><span class=\"accent-dot\" style=\"background:{accent_hex}\"></span>\
               <span>Accent</span><span class=\"mono\">{accent_hex}</span></div>\
             <div class=\"minirow\" style=\"margin-top:6px\"><span class=\"t\">Tint shell first</span>{tint_toggle}</div>\
             <div class=\"minirow\"><span class=\"t\">Apply templates automatically</span>{auto_toggle}</div>\
             <div class=\"apply\" style=\"background:linear-gradient(180deg,{apply_top},{apply_bottom})\">Apply {selected_name}</div>\
           </div>\
           <div class=\"card templates-card\">{templates}</div>\
         </div>",
        accent_hex = accent.hex(),
        tint_toggle = toggle_html(picker.tint_shell_first),
        auto_toggle = toggle_html(picker.auto_apply_templates),
        selected_name = picker.selected_wallpaper().name,
        apply_top = shade((accent.0, accent.1, accent.2), 1.08),
        apply_bottom = shade((accent.0, accent.1, accent.2), 0.82),
    );
    page_shell(
        "Matcha Wallpaper",
        &mode_vars(mode, window.sidebar_opacity()),
        WALLPAPER_CSS,
        &window_html(&window, &content),
    )
}

const LOCK_CSS: &str = r#"
.lock-bg{position:absolute;inset:-70px;filter:blur(34px) saturate(1.35) brightness(.90)}
.lock-tint{position:absolute;inset:0}
.lock-vignette{position:absolute;inset:0;
  background:radial-gradient(ellipse at 50% 42%,transparent 42%,rgba(0,0,0,.38) 100%)}
.lock{position:absolute;inset:0;color:#f7f5ef;text-align:center;
  text-shadow:0 2px 14px rgba(0,0,0,.4)}
.lock .date{margin-top:118px;font-size:18px;font-weight:500;letter-spacing:.01em;
  color:rgba(247,245,239,.92)}
.lock .clock{font-size:108px;font-weight:600;letter-spacing:-.025em;line-height:1.08;
  font-variant-numeric:tabular-nums}
.lock .avatar-lg{width:84px;height:84px;border-radius:50%;margin:96px auto 0;
  display:flex;align-items:center;justify-content:center;font-size:31px;font-weight:600;
  background:linear-gradient(160deg,rgba(140,175,146,.92),rgba(62,92,66,.95));
  border:1px solid rgba(255,255,255,.35);
  box-shadow:0 14px 34px rgba(0,0,0,.4),inset 0 1.5px 1px rgba(255,255,255,.5)}
.lock .name{margin-top:14px;font-size:19px;font-weight:600}
.lock .field{width:280px;height:44px;margin:18px auto 0;border-radius:22px;
  display:flex;align-items:center;padding:0 7px 0 20px;gap:5px;
  border:1px solid rgba(255,255,255,.34);
  box-shadow:0 12px 30px rgba(0,0,0,.32),inset 0 1px 0 rgba(255,255,255,.28);
  backdrop-filter:blur(24px) saturate(1.5)}
.lock .dot{width:9px;height:9px;border-radius:50%;background:#f7f5ef;
  box-shadow:0 1px 3px rgba(0,0,0,.4)}
.lock .go{margin-left:auto;width:31px;height:31px;border-radius:50%;flex:none;
  display:flex;align-items:center;justify-content:center;font-size:16px;font-weight:600;
  background:rgba(255,255,255,.24);border:1px solid rgba(255,255,255,.3)}
.lock .hint{margin-top:14px;font-size:12.5px;color:rgba(247,245,239,.72)}
.lock .power{position:absolute;bottom:32px;left:0;right:0;display:flex;
  justify-content:center;gap:26px}
.lock .power span{width:44px;height:44px;border-radius:50%;display:flex;
  align-items:center;justify-content:center;color:rgba(247,245,239,.92);
  background:rgba(20,22,24,.34);border:1px solid rgba(255,255,255,.22);
  backdrop-filter:blur(18px) saturate(1.4);
  box-shadow:0 8px 20px rgba(0,0,0,.3),inset 0 1px 0 rgba(255,255,255,.22)}
.lock .status{position:absolute;top:20px;right:28px;display:flex;gap:14px;align-items:center;
  color:rgba(247,245,239,.9)}
"#;

/// Lock screen over the applied wallpaper: blurred, tinted glass, clock,
/// user, password dots. Dots only; no credential exists in the model.
pub fn lock_html() -> String {
    let w = crate::wallpaper::wallpaper("matcha-dusk").unwrap();
    let mut lock = LockScreen::new("Brayan", 60 + 52, "Thursday, December 24", w.id, w.palette());
    for _ in 0..6 {
        lock.type_char();
    }
    let tint = lock.glass_tint();
    let dots: String = (0..lock.dots()).map(|_| "<span class=\"dot\"></span>").collect();
    let icon = |path: &str| {
        format!(
            "<svg width=\"19\" height=\"19\" viewBox=\"0 0 24 24\" fill=\"none\" \
             stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" \
             stroke-linejoin=\"round\">{path}</svg>"
        )
    };
    let body = format!(
        "<div class=\"lock-bg\">{scene}</div>\
         <div class=\"lock-tint\" style=\"background:{tint_rgba}\"></div>\
         <div class=\"lock-vignette\"></div>\
         <div class=\"lock\">\
           <div class=\"status\">{wifi}{battery}</div>\
           <div class=\"date\">{date}</div>\
           <div class=\"clock\">{clock}</div>\
           <div class=\"avatar-lg\">{initials}</div>\
           <div class=\"name\">{name}</div>\
           <div class=\"field\" style=\"background:{field_rgba}\">{dots}<span class=\"go\">→</span></div>\
           <div class=\"power\"><span>{moon}</span><span>{restart}</span><span>{power}</span></div>\
         </div>",
        scene = scene_svg(w, 0),
        tint_rgba = rgba((tint.0, tint.1, tint.2), 0.22),
        field_rgba = rgba((tint.0, tint.1, tint.2), LOCK_GLASS_OPACITY),
        wifi = icon("<path d=\"M4 10a12 12 0 0 1 16 0M7 13.5a7.5 7.5 0 0 1 10 0\"/><circle cx=\"12\" cy=\"17.5\" r=\"1.4\" fill=\"currentColor\" stroke=\"none\"/>"),
        battery = "<svg width=\"27\" height=\"14\" viewBox=\"0 0 27 14\"><rect x=\"0.8\" y=\"0.8\" width=\"21\" height=\"12.4\" rx=\"3.5\" fill=\"none\" stroke=\"currentColor\" stroke-opacity=\".55\"/><rect x=\"2.6\" y=\"2.6\" width=\"14\" height=\"8.8\" rx=\"2\" fill=\"currentColor\"/><path d=\"M24.5 5v4\" stroke=\"currentColor\" stroke-opacity=\".55\" stroke-width=\"2\" stroke-linecap=\"round\"/></svg>",
        date = lock.date_label,
        clock = lock.clock_label(),
        initials = lock.avatar_initials,
        name = lock.user_name,
        moon = icon("<path d=\"M19.5 15.5A8.5 8.5 0 1 1 8.5 4.5a7 7 0 0 0 11 11Z\"/>"),
        restart = icon("<path d=\"M20 12a8 8 0 1 1-2.3-5.6M20 3.5v4h-4\"/>"),
        power = icon("<path d=\"M12 3.5v7M7 6.5a7.5 7.5 0 1 0 10 0\"/>"),
    );
    // Blur token is compositor-side; the CSS value above approximates it.
    debug_assert!(LOCK_BLUR_PX > 0.0);
    page_shell("Matcha Lock", &mode_vars(Mode::Dark, 0.62), LOCK_CSS, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_opacity_picker_anywhere_in_renders() {
        for html in [settings_html(Mode::Dark), settings_html(Mode::Light), wallpaper_html(), lock_html()] {
            assert!(!html.contains("type=\"range\""), "range input found");
            assert!(!html.contains("<input"), "input element found");
            assert!(html.contains("Geist"));
        }
    }

    #[test]
    fn sidebar_opacity_baked_per_mode() {
        assert!(settings_html(Mode::Dark).contains("rgba(30,31,35,0.62)"));
        assert!(settings_html(Mode::Light).contains("rgba(236,233,225,0.55)"));
        assert!(settings_html(Mode::Dark).contains("68%"));
    }

    #[test]
    fn tile_plate_rule_visible_in_markup() {
        // Dark: black plate + bright glyph. Light: color plate + white glyph.
        let dark = settings_html(Mode::Dark);
        assert!(dark.contains(&shade(tiles::BLACK_PLATE, 1.22)));
        assert!(dark.contains("#9db89a")); // appearance glyph, pushed front
        let light = settings_html(Mode::Light);
        assert!(light.contains(&shade((0x4e, 0x7a, 0x52), 1.22)));
        assert!(light.contains("#f7f6f2")); // white glyph
    }

    #[test]
    fn wallpaper_render_shows_grid_palette_and_pending() {
        let html = wallpaper_html();
        for w in WALLPAPERS {
            assert!(html.contains(w.name), "{}", w.id);
        }
        assert!(html.contains("Tint shell first"));
        assert!(html.contains("Pending"));
        assert!(html.contains("Apply Plum Night"));
        assert!(html.contains("ArtCraft"));
    }

    #[test]
    fn lock_render_shows_clock_user_and_six_dots() {
        let html = lock_html();
        assert!(html.contains("1:52"));
        assert!(html.contains("Thursday, December 24"));
        assert!(html.contains("Brayan"));
        assert_eq!(html.matches("class=\"dot\"").count(), 6);
    }

    #[test]
    fn density_previews_render_identical_sample() {
        let html = settings_html(Mode::Dark);
        for (name, _) in DENSITY_SAMPLE.iter().take(4) {
            // Once in Airy, once in Dense.
            assert_eq!(html.matches(name).count(), 2, "{name}");
        }
        assert!(html.contains("Airy") && html.contains("Dense"));
    }
}
