//! Proof binary: composite clear bar + launcher + magnified dock over a
//! wallpaper stand-in, real text and real icons, glass at locked 0.88.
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

fn main() {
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
