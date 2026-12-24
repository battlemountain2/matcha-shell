//! Proof sheets: launcher marks + Edit Controls catalog.
use matcha_render::scene::owned_icon;
use matcha_render::{cpu, icons::IconCache, text::TextEngine, Color, IconItem, Quad, QuadKind, Rect, Surface, TextItem};
fn prim() -> Color { Color::hex(0xf2efe9, 1.0) }
fn sec() -> Color { Color::hex(0xb8b4ac, 1.0) }
fn bg(s: &mut Surface, w: f32, h: f32) {
    s.quads.push(Quad::new(Rect::new(0.0, 0.0, w, h), 0.0, Color::hex(0x181a18, 1.0), QuadKind::Solid));
}
fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("out dir"));
    std::fs::create_dir_all(&dir).unwrap();
    let mut text = TextEngine::new();
    let mut icons = IconCache::default();
    let mut write = |name: &str, s: &Surface, icons: &mut IconCache, text: &mut TextEngine| {
        for e in cpu::prewarm_surface(s, 1.0, icons) { eprintln!("icon: {e}"); }
        cpu::render_transparent(s, 1.0, icons, text).write_png(&dir.join(name)).unwrap();
        println!("sheet {name}");
    };
    // Launcher marks: 8 directions, grey-recognizable test below
    let mut s = Surface { logical_size: (1800.0, 1500.0), ..Default::default() };
    bg(&mut s, 1800.0, 1500.0);
    s.texts.push(TextItem::new(60.0, 44.0, 1400.0, "Launcher mark directions (original Matcha)", 34.0, prim()).weight(600));
    let opts = [("launcher-mark2-a.svg", "A  Chasen Fan"), ("launcher-mark2-b.svg", "B  Diamond Facet (picked)"),
                ("launcher-mark2-c.svg", "C  Whisk M"), ("launcher-mark2-d.svg", "D  Tine Bars"),
                ("launcher-mark2-e.svg", "E  Bowl + Whisk"), ("launcher-mark2-f.svg", "F  Bowl Arc"),
                ("launcher-mark2-g.svg", "G  Leaf Circle"), ("launcher-mark2-h.svg", "H  Tine M")];
    for (i, (f, title)) in opts.iter().enumerate() {
        let x = 60.0 + (i % 4) as f32 * 435.0;
        let y = 120.0 + (i / 4) as f32 * 660.0;
        s.quads.push(Quad::new(Rect::new(x, y, 395.0, 600.0), 36.0, Color::hex(0x232529, 1.0), QuadKind::Solid));
        s.icons.push(IconItem::new(Rect::new(x + 72.0, y + 40.0, 250.0, 250.0), owned_icon(f)).headroom(1.0));
        for (j, sz) in [96.0, 64.0, 32.0, 16.0].iter().enumerate() {
            s.icons.push(IconItem::new(Rect::new(x + 36.0 + j as f32 * 92.0, y + 330.0 + (96.0 - sz) / 2.0, *sz, *sz), owned_icon(f)).headroom(2.0));
        }
        s.texts.push(TextItem::new(x + 36.0, y + 470.0, 340.0, title, 28.0, prim()).weight(600));
    }
    write("proof-launcher-marks.png", &s, &mut icons, &mut text);
    // Diamond Facet final: color + grey 96/64/32/16, launcher + dock scale
    let mut s = Surface { logical_size: (1600.0, 1000.0), ..Default::default() };
    bg(&mut s, 1600.0, 1000.0);
    s.texts.push(TextItem::new(60.0, 44.0, 1400.0, "Diamond Facet — launcher mark", 34.0, prim()).weight(600));
    for (row, (f, label)) in [("launcher.svg", "Color"), ("launcher-grey.svg", "Grey")].iter().enumerate() {
        let y = 130.0 + row as f32 * 330.0;
        s.quads.push(Quad::new(Rect::new(60.0, y, 1480.0, 300.0), 36.0, Color::hex(0x232529, 1.0), QuadKind::Solid));
        s.texts.push(TextItem::new(96.0, y + 36.0, 200.0, label, 26.0, prim()).weight(600));
        let mut x = 320.0;
        for sz in [192.0, 96.0, 64.0, 32.0, 16.0] {
            s.icons.push(IconItem::new(Rect::new(x, y + 150.0 - sz / 2.0, sz, sz), owned_icon(f)).headroom(2.0));
            s.texts.push(TextItem::new(x - (48.0 - sz).max(0.0) / 2.0, y + 262.0, sz.max(48.0), &format!("{}", sz as i32), 18.0, sec()).center());
            x += sz + 72.0;
        }
    }
    // Dock strip at real scale
    let y = 820.0;
    s.quads.push(Quad::new(Rect::new(430.0, y, 740.0, 96.0), 28.0, Color::hex(0xffffff, 0.08), QuadKind::Solid));
    for (i, f) in ["launcher-files.svg", "launcher-terminal.svg", "launcher.svg", "launcher-browser.svg", "launcher-settings.svg"].iter().enumerate() {
        s.icons.push(IconItem::new(Rect::new(512.0 + i as f32 * 128.0, y + 16.0, 64.0, 64.0), owned_icon(f)).headroom(2.0));
    }
    write("proof-diamond-facet.png", &s, &mut icons, &mut text);
    // Edit Controls catalog
    let catalog = [("cc-airplane.svg","Airplane"),("cc-vpn.svg","VPN"),("cc-night-light.svg","Night Light"),
        ("cc-screenshot.svg","Screenshot"),("cc-screen-record.svg","Screen Record"),("cc-mic.svg","Microphone"),
        ("cc-camera.svg","Camera"),("cc-location.svg","Location"),("cc-accessibility.svg","Accessibility"),
        ("cc-overview.svg","Overview"),("cc-clipboard.svg","Clipboard"),("cc-color-picker.svg","Color Picker"),
        ("cc-timer.svg","Timer"),("cc-calculator.svg","Calculator"),("cc-translate.svg","Translate"),
        ("cc-localsend.svg","LocalSend"),("cc-game-mode.svg","Game Mode")];
    let mut s = Surface { logical_size: (1800.0, 1240.0), ..Default::default() };
    bg(&mut s, 1800.0, 1240.0);
    s.texts.push(TextItem::new(60.0, 44.0, 1400.0, "Edit Controls catalog (addable, not default)", 34.0, prim()).weight(600));
    for (i, (f, label)) in catalog.iter().enumerate() {
        let (col, row) = ((i % 4) as f32, (i / 4) as f32);
        let (x, y) = (60.0 + col * 430.0, 140.0 + row * 260.0);
        s.quads.push(Quad::new(Rect::new(x, y, 390.0, 220.0), 36.0, Color::hex(0x232529, 1.0), QuadKind::Solid));
        s.quads.push(Quad::new(Rect::new(x + 28.0, y + 56.0, 108.0, 108.0), 54.0, Color::hex(0xffffff, 0.14), QuadKind::Dot));
        s.icons.push(IconItem::new(Rect::new(x + 46.0, y + 74.0, 72.0, 72.0), owned_icon(f))
            .tinted(prim()).headroom(2.0));
        s.texts.push(TextItem::new(x + 164.0, y + 82.0, 220.0, label, 26.0, prim()).weight(500));
        s.texts.push(TextItem::new(x + 164.0, y + 122.0, 220.0, "Add", 24.0, Color::hex(0x9db89a, 1.0)));
    }
    write("proof-edit-controls.png", &s, &mut icons, &mut text);

    // Launcher root with widget cards (Raycast grammar)
    let mut s = Surface { logical_size: (1040.0, 720.0), ..Default::default() };
    bg(&mut s, 1040.0, 720.0);
    let mut l = matcha_render::scene::launcher(&matcha_render::scene::proof_launcher_rows(), 0,
        &matcha_render::scene::proof_favorites(), true, false);
    l.offset(80.0, 80.0);
    s.quads.extend(l.quads); s.texts.extend(l.texts); s.icons.extend(l.icons);
    write("proof-launcher-widgets.png", &s, &mut icons, &mut text);
}
