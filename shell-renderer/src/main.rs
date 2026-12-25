//! Proof binary: composite clear bar + launcher + magnified dock over a
//! wallpaper stand-in, real text and real icons, glass at locked 0.76.
//! CPU always (proof-cpu.png + proof-cpu@2x.png); wgpu 30 when
//! `--features gpu` and an adapter exists (proof-gpu.png).
//! Blur is NOT faked: wallpaper bleed is sharp, Umbriel owns blur 52.

use matcha_render::icons::IconCache;
use matcha_render::scene::*;
use matcha_render::text::TextEngine;
use matcha_render::*;

fn composite() -> Surface {
    let mut s = Surface { logical_size: (1600.0, 1000.0), ..Default::default() };
    let bar = menu_bar(1600.0, false, false);
    s.quads.extend(bar.quads);
    s.texts.extend(bar.texts);
    s.icons.extend(bar.icons);

    let mut l = launcher(&proof_launcher_rows(), 0, &proof_favorites(), true, false);
    l.offset((1600.0 - LAUNCHER_W) / 2.0, 120.0);
    s.quads.extend(l.quads);
    s.texts.extend(l.texts);
    s.icons.extend(l.icons);
    s.blur_regions.extend(l.blur_regions);

    let apps = proof_dock_apps();
    // Pointer over Terminal (index 3): peak 1.4 magnification.
    let cx = DOCK_PAD + DOCK_ICON / 2.0 + 3.0 * (DOCK_ICON + DOCK_GAP);
    let mut d = dock(&apps, Some(cx), true, false, false);
    d.offset(
        (1600.0 - d.logical_size.0) / 2.0,
        1000.0 - DOCK_BOTTOM_MARGIN - d.logical_size.1,
    );
    s.quads.extend(d.quads);
    s.texts.extend(d.texts);
    s.icons.extend(d.icons);
    s.blur_regions.extend(d.blur_regions);
    s
}

fn render_menubar_proofs(out_dir: &std::path::Path) {
    use matcha_render::icons::IconKey;
    use matcha_render::menu::*;
    std::fs::create_dir_all(out_dir).expect("create proof dir");

    let mut text = TextEngine::new();
    let mut cache = IconCache::default();
    println!("fonts: {}", text.font_report().summary());

    // Helper: measure [app, menus..., clock] with TextEngine at 13px.
    let measure_bar = |app: &str, menus: &[String], clock: &str, text: &mut TextEngine| -> Vec<f32> {
        let mut ws = Vec::with_capacity(2 + menus.len());
        ws.push(text.measure(
            &TextItem::new(0.0, 0.0, 400.0, app, BAR_TEXT_SIZE, Color(1.0, 1.0, 1.0, 1.0)).weight(600),
            2.0,
        ));
        for m in menus {
            ws.push(text.measure(
                &TextItem::new(0.0, 0.0, 400.0, m, BAR_TEXT_SIZE, Color(1.0, 1.0, 1.0, 1.0)).weight(500),
                2.0,
            ));
        }
        ws.push(text.measure(
            &TextItem::new(0.0, 0.0, 400.0, clock, BAR_TEXT_SIZE, Color(1.0, 1.0, 1.0, 1.0)).weight(500),
            2.0,
        ));
        ws
    };

    // Pre-seed a crisp 36x36 synthetic pixmap icon to prove the BarIcon::Pixmap cache contract.
    let px_key = std::path::PathBuf::from("tray-pixmap://discord-demo/1.png");
    let px_side = 36u32;
    let mut px_rgba = vec![0u8; (px_side * px_side * 4) as usize];
    for y in 0..px_side {
        for x in 0..px_side {
            let dx = x as f32 - (px_side as f32 - 1.0) * 0.5;
            let dy = y as f32 - (px_side as f32 - 1.0) * 0.5;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= 13.5 {
                let i = ((y * px_side + x) * 4) as usize;
                let a = ((14.5 - dist).clamp(0.0, 1.0) * 255.0) as u8;
                // Natural muted slate-sage badge with warm white inner dot.
                if dist <= 5.0 {
                    px_rgba[i..i + 4].copy_from_slice(&[242, 239, 233, a]);
                } else {
                    px_rgba[i..i + 4].copy_from_slice(&[112, 132, 168, a]);
                }
            }
        }
    }
    let pix_raster_px = (BAR_ICON_SIZE * 2.0f32 * 1.4).ceil() as u32;
    let pix_scaled = icons::resize_bilinear(
        &icons::RgbaImage { w: px_side, h: px_side, rgba: px_rgba },
        pix_raster_px,
        pix_raster_px,
    );
    cache.insert(IconKey::new(px_key.clone(), pix_raster_px), pix_scaled);

    let write_proof = |name: &str, s: &Surface, scale: f32, cache: &mut IconCache, text: &mut TextEngine| {
        let errs = cpu::prewarm_surface(s, scale, cache);
        if !errs.is_empty() { eprintln!("{name} prewarm errors: {errs:?}"); }
        let img = cpu::render(s, scale, cache, text);
        let path = out_dir.join(name);
        img.write_png(&path).expect("write proof png");
        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        println!("wrote {name}: {}x{} ({:.1} KB)", img.w, img.h, bytes as f64 / 1024.0);
    };

    let merge_into = |dst: &mut Surface, mut src: Surface, dx: f32, dy: f32| {
        src.offset(dx, dy);
        dst.quads.extend(src.quads);
        dst.texts.extend(src.texts);
        dst.icons.extend(src.icons);
        dst.blur_regions.extend(src.blur_regions);
    };

    let menus = vec!["Window".to_string()];
    let clock = "Thu Dec 24  10:12 PM";
    let widths = measure_bar("Files", &menus, clock, &mut text);
    let content_basic = BarContent {
        app: "Files".into(),
        menus: menus.clone(),
        clock: clock.into(),
        tray: Vec::new(),
        status: proof_bar_status_fixtures(),
        label_widths: Some(widths.clone()),
    };

    // 1. Glass ladder closeup sheet: Scrim / Tinted / Solid at 1920 logical wide @ 2x.
    let mut modes = Surface { logical_size: (1920.0, 176.0), ..Default::default() };
    for (i, (glass, label)) in [
        (BarGlass::Scrim, "Scrim 0.32 (default)"),
        (BarGlass::Tinted, "Tinted 0.58"),
        (BarGlass::Solid, "Solid 0.96 (no blur)"),
    ].into_iter().enumerate() {
        let y = 12.0 + i as f32 * 56.0;
        let (bar, _) = menu_bar_layout(1920.0, glass, &content_basic, &BarState::default());
        merge_into(&mut modes, bar, 0.0, y);
        modes.texts.push(
            TextItem::new(16.0, y + 36.0, 400.0, label, 11.0, Color::hex(0xf2efe9, 0.85))
                .weight(500),
        );
    }
    write_proof("bar-modes-1920@2x.png", &modes, 2.0, &mut cache, &mut text);

    // Also emit individual 1920-wide bar closeups for side-by-side inspection.
    for (glass, name) in [
        (BarGlass::Scrim, "bar-scrim-1920@2x.png"),
        (BarGlass::Tinted, "bar-tinted-1920@2x.png"),
        (BarGlass::Solid, "bar-solid-1920@2x.png"),
    ] {
        let (bar, _) = menu_bar_layout(1920.0, glass, &content_basic, &BarState::default());
        write_proof(name, &bar, 2.0, &mut cache, &mut text);
    }

    // 2. Interactive states + attention + passive + pixmap + overflow at 1920 wide @ 2x.
    let mut rich_tray = vec![
        BarTrayItem {
            key: "battery".into(),
            icon: BarIcon::Themed { path: breeze_icon("status/22/battery-100-symbolic.svg"), symbolic: true },
            overlay: None,
            attention: false,
            passive: false,
        },
        BarTrayItem {
            key: "audio".into(),
            icon: BarIcon::Themed { path: breeze_icon("status/22/audio-volume-high-symbolic.svg"), symbolic: true },
            overlay: None,
            attention: true,
            passive: false,
        },
        BarTrayItem {
            key: "network".into(),
            icon: BarIcon::Themed { path: breeze_icon("status/22/network-wireless-connected-100-symbolic.svg"), symbolic: true },
            overlay: None,
            attention: false,
            passive: true,
        },
        BarTrayItem {
            key: "discord-pix".into(),
            icon: BarIcon::Pixmap { cache_key: px_key, revision: 1 },
            overlay: None,
            attention: false,
            passive: false,
        },
    ];
    for i in 0..8 {
        rich_tray.push(BarTrayItem {
            key: format!("extra-{i}"),
            icon: BarIcon::Themed {
                path: breeze_icon(if i % 2 == 0 {
                    "status/22/audio-volume-high-symbolic.svg"
                } else {
                    "status/22/battery-100-symbolic.svg"
                }),
                symbolic: true,
            },
            overlay: None,
            attention: false,
            passive: i % 3 == 0,
        });
    }
    let content_rich = BarContent {
        app: "Files".into(),
        menus: menus.clone(),
        clock: clock.into(),
        tray: rich_tray,
        status: proof_bar_status_fixtures(),
        label_widths: Some(widths.clone()),
    };
    let state_rich = BarState {
        hover: Some(BarHit::Menu(0)),
        open: Some(BarHit::Tray("audio".into())),
    };
    let (bar_states, _) = menu_bar_layout(1920.0, BarGlass::Scrim, &content_rich, &state_rich);
    write_proof("bar-states-1920@2x.png", &bar_states, 2.0, &mut cache, &mut text);

    // 3. Empty tray honest fallback (Control Center + clock only).
    let content_empty = BarContent {
        app: "Ghostty".into(),
        menus: menus.clone(),
        clock: clock.into(),
        tray: vec![],
        status: vec![],
        label_widths: Some(measure_bar("Ghostty", &menus, clock, &mut text)),
    };
    let (bar_empty, _) = menu_bar_layout(1280.0, BarGlass::Tinted, &content_empty, &BarState::default());
    write_proof("bar-empty-tray-1280@2x.png", &bar_empty, 2.0, &mut cache, &mut text);

    // 4. Tray menu with header + check + radio + separator + icon + disabled + shortcut + submenu flyout.
    let parent_menu = MenuView {
        title: Some("Sound".into()),
        subtitle: Some("Output: Studio Monitors (68%)".into()),
        entries: vec![
            MenuEntry { toggle: MenuToggle::Check(false), ..MenuEntry::item(1, "Mute Output") },
            MenuEntry::separator(2),
            MenuEntry { toggle: MenuToggle::Radio(true), ..MenuEntry::item(3, "Studio Monitors") },
            MenuEntry { toggle: MenuToggle::Radio(false), ..MenuEntry::item(4, "Headphones") },
            MenuEntry {
                enabled: false,
                ..MenuEntry::item(5, "HDMI Audio (Disconnected)")
            },
            MenuEntry::separator(6),
            MenuEntry {
                icon: Some(BarIcon::Themed {
                    path: breeze_icon("status/22/audio-volume-high-symbolic.svg"),
                    symbolic: true,
                }),
                submenu: true,
                ..MenuEntry::item(7, "Audio Profiles")
            },
            MenuEntry {
                shortcut: "Mod+,".into(),
                ..MenuEntry::item(8, "Sound Settings…")
            },
            MenuEntry::separator(9),
            MenuEntry { shortcut: "Ctrl+Q".into(), ..MenuEntry::item(10, "Quit") },
        ],
        hover: Some(7),
        scroll: 0,
    };
    let child_menu = MenuView {
        entries: vec![
            MenuEntry { toggle: MenuToggle::Check(true), ..MenuEntry::item(101, "High Fidelity (96 kHz)") },
            MenuEntry { toggle: MenuToggle::Check(false), ..MenuEntry::item(102, "Balanced (48 kHz)") },
            MenuEntry { toggle: MenuToggle::Check(false), ..MenuEntry::item(103, "Low Latency") },
        ],
        hover: Some(101),
        scroll: 0,
        ..Default::default()
    };
    let sub = menu_with_submenu(&parent_menu, &child_menu, 7, false);
    let tray_state = BarState { hover: None, open: Some(BarHit::Status("status:volume".into())) };
    let (tray_bar, tray_hits) = menu_bar_layout(760.0, BarGlass::Scrim, &content_basic, &tray_state);
    let audio_anchor = tray_hits
        .iter()
        .find(|(_, h)| *h == BarHit::Status("status:volume".into()))
        .map(|(r, _)| r.right())
        .unwrap_or(700.0);
    let mut tray_scene = Surface {
        logical_size: (760.0, BAR_H + 12.0 + sub.surface.logical_size.1 + 24.0),
        ..Default::default()
    };
    merge_into(&mut tray_scene, tray_bar, 0.0, 0.0);
    let sub_x = (audio_anchor - sub.parent_rect.right()).clamp(8.0, 760.0 - sub.surface.logical_size.0 - 8.0);
    merge_into(&mut tray_scene, sub.surface, sub_x, BAR_H + 6.0);
    write_proof("tray-menu-submenu@2x.png", &tray_scene, 2.0, &mut cache, &mut text);

    // 5. App menu anchored under app name ("Files").
    let app_menu = MenuView {
        title: None,
        subtitle: None,
        entries: vec![
            MenuEntry { shortcut: "Mod+,".into(), ..MenuEntry::item(1, "Settings…") },
            MenuEntry::item(2, "Lock Screen"),
            MenuEntry::separator(3),
            MenuEntry { shortcut: "Ctrl+Q".into(), ..MenuEntry::item(4, "Quit Files") },
        ],
        hover: Some(1),
        scroll: 0,
    };
    let (app_surf, _, _) = menu_panel(&app_menu, false);
    let app_state = BarState { hover: None, open: Some(BarHit::AppMenu) };
    let (app_bar, app_hits) = menu_bar_layout(640.0, BarGlass::Scrim, &content_basic, &app_state);
    let app_x = app_hits.iter().find(|(_, h)| *h == BarHit::AppMenu).map(|(r, _)| r.x).unwrap_or(8.0);
    let mut app_scene = Surface {
        logical_size: (640.0, BAR_H + 12.0 + app_surf.logical_size.1 + 24.0),
        ..Default::default()
    };
    merge_into(&mut app_scene, app_bar, 0.0, 0.0);
    merge_into(&mut app_scene, app_surf, app_x, BAR_H + 6.0);
    write_proof("app-menu@2x.png", &app_scene, 2.0, &mut cache, &mut text);

    // 6. Window menu anchored under "Window".
    let win_menu = MenuView {
        entries: vec![
            MenuEntry { toggle: MenuToggle::Check(true), ..MenuEntry::item(1, "Files — ~/Projects") },
            MenuEntry { toggle: MenuToggle::Check(false), ..MenuEntry::item(2, "Files — Downloads") },
            MenuEntry::separator(3),
            MenuEntry { shortcut: "Mod+M".into(), ..MenuEntry::item(4, "Minimize") },
            MenuEntry { shortcut: "Mod+W".into(), ..MenuEntry::item(5, "Close Window") },
        ],
        hover: Some(4),
        scroll: 0,
        ..Default::default()
    };
    let (win_surf, _, _) = menu_panel(&win_menu, false);
    let win_state = BarState { hover: None, open: Some(BarHit::Menu(0)) };
    let (win_bar, win_hits) = menu_bar_layout(640.0, BarGlass::Scrim, &content_basic, &win_state);
    let win_x = win_hits.iter().find(|(_, h)| *h == BarHit::Menu(0)).map(|(r, _)| r.x).unwrap_or(80.0);
    let mut win_scene = Surface {
        logical_size: (640.0, BAR_H + 12.0 + win_surf.logical_size.1 + 24.0),
        ..Default::default()
    };
    merge_into(&mut win_scene, win_bar, 0.0, 0.0);
    merge_into(&mut win_scene, win_surf, win_x, BAR_H + 6.0);
    write_proof("window-menu@2x.png", &win_scene, 2.0, &mut cache, &mut text);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--proof-menubar") {
        let dir = args.get(pos + 1).map(String::as_str).unwrap_or("../fleet-logs/proofs-phase2");
        render_menubar_proofs(std::path::Path::new(dir));
        return;
    }

    let s = composite();
    let mut text = TextEngine::new();
    println!("fonts: {}", text.font_report().summary());
    println!(
        "quads={} texts={} icons={} blur_regions={} glass_opacity={}",
        s.quads.len(), s.texts.len(), s.icons.len(), s.blur_regions.len(),
        matcha_theme::GLASS_OPACITY
    );

    let mut cache = IconCache::default();
    for scale in [1.0f32, 2.0] {
        let errors = cpu::prewarm_surface(&s, scale, &mut cache);
        for e in &errors { eprintln!("icon prewarm error: {e}"); }
        println!("prewarm @{scale}x: {} rasters cached, {} errors", cache.len(), errors.len());
    }

    let img = cpu::render(&s, 1.0, &mut cache, &mut text);
    img.write_png(std::path::Path::new("proof-cpu.png")).expect("write proof-cpu.png");
    println!("cpu proof: {}x{} -> proof-cpu.png (cache hits={} misses={})",
             img.w, img.h, cache.hits, cache.misses);

    let img2 = cpu::render(&s, 2.0, &mut cache, &mut text);
    img2.write_png(std::path::Path::new("proof-cpu@2x.png")).expect("write proof-cpu@2x.png");
    println!("cpu proof @2x: {}x{} -> proof-cpu@2x.png", img2.w, img2.h);

    #[cfg(feature = "gpu")]
    match gpu::GpuRenderer::new() {
        Ok(mut r) => {
            println!("wgpu adapter: {} ({})", r.adapter_name, r.adapter_backend);
            match r.render_offscreen(&s, 1.0, &mut cache, &mut text) {
                Ok(g) => {
                    g.write_png(std::path::Path::new("proof-gpu.png"))
                        .expect("write proof-gpu.png");
                    println!("gpu proof: {}x{} -> proof-gpu.png", g.w, g.h);
                }
                Err(e) => println!("gpu render failed: {e}"),
            }
            // Second frame at 1.5x: fractional scale + persistent glyph atlas.
            let errors = cpu::prewarm_surface(&s, 1.5, &mut cache);
            println!("prewarm @1.5x: {} errors", errors.len());
            match r.render_offscreen(&s, 1.5, &mut cache, &mut text) {
                Ok(g) => {
                    g.write_png(std::path::Path::new("proof-gpu@1.5x.png"))
                        .expect("write proof-gpu@1.5x.png");
                    println!("gpu proof @1.5x: {}x{} -> proof-gpu@1.5x.png", g.w, g.h);
                }
                Err(e) => println!("gpu @1.5x render failed: {e}"),
            }
        }
        Err(e) => println!("wgpu unavailable here: {e} (CPU proof stands)"),
    }
}
