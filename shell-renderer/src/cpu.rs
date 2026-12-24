//! CPU rasterizer mirroring the WGSL SDF math, plus real icon textures
//! (bilinear downsample from magnification-size rasters) and real shaped
//! text (swash glyph atlas). Pixel proof without a GPU, and the reference
//! the wgpu output is diffed against on matcha.
//!
//! Painter's order, same as GPU: wallpaper -> SDF quads (glass/selection)
//! -> icons (smallest first, magnified dock icon last) -> text.

use super::*;
use crate::icons::{IconCache, IconKey};
use crate::text::TextEngine;

pub struct Image { pub w: u32, pub h: u32, pub rgba: Vec<u8> }
impl Image {
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.w + x) * 4) as usize;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2], self.rgba[i + 3]]
    }
    pub fn write_png(&self, path: &std::path::Path) -> std::io::Result<()> {
        let file = std::fs::File::create(path)?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), self.w, self.h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().map_err(std::io::Error::other)?;
        w.write_image_data(&self.rgba).map_err(std::io::Error::other)?;
        w.finish().map_err(std::io::Error::other)
    }
    pub fn write_ppm(&self, path: &std::path::Path) -> std::io::Result<()> {
        let mut out = format!("P6\n{} {}\n255\n", self.w, self.h).into_bytes();
        for px in self.rgba.chunks_exact(4) { out.extend_from_slice(&px[..3]); }
        std::fs::write(path, out)
    }
}

fn sd_round_box(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - hw + r;
    let qy = (py - cy).abs() - hh + r;
    let ax = qx.max(0.0); let ay = qy.max(0.0);
    (ax * ax + ay * ay).sqrt() + qx.max(qy).min(0.0) - r
}

/// Deterministic wallpaper stand-in: diagonal gradient + soft bands.
/// Sharp on purpose: blur 52 is Umbriel's, never faked here, so the proof
/// shows exactly how much the 0.88 glass lets through unblurred.
fn wallpaper(x: u32, y: u32, w: u32, h: u32) -> [u8; 4] {
    let (u, v) = (x as f32 / w.max(1) as f32, y as f32 / h.max(1) as f32);
    let band = ((u * 3.0 + v * 2.0) * std::f32::consts::PI).sin() * 0.5 + 0.5;
    let r = 58.0 + 90.0 * u + 26.0 * band;
    let g = 74.0 + 62.0 * (1.0 - v) + 20.0 * band;
    let b = 104.0 + 70.0 * (1.0 - u) + 14.0 * band;
    [r as u8, g as u8, b as u8, 255]
}

/// Render a surface at fractional scale. Icons must be prewarmed in
/// `cache` (see `prewarm_surface`); a missing icon draws a neutral tile
/// so the failure is visible in proof, never a crash or a hole.
pub fn render(
    surface: &Surface,
    scale: f32,
    cache: &mut IconCache,
    text: &mut TextEngine,
) -> Image { render_inner(surface, scale, cache, text, true) }

/// Layer-shell presentation: transparent clear, straight alpha out.
/// Umbriel composites + blurs behind glass; headroom stays clear.
pub fn render_transparent(
    surface: &Surface,
    scale: f32,
    cache: &mut IconCache,
    text: &mut TextEngine,
) -> Image { render_inner(surface, scale, cache, text, false) }

fn render_inner(
    surface: &Surface,
    scale: f32,
    cache: &mut IconCache,
    text: &mut TextEngine,
    wallpaper_bg: bool,
) -> Image {
    let (w, h) = surface.buffer_size(scale);
    let mut img = Image { w, h, rgba: vec![0; (w * h * 4) as usize] };
    if wallpaper_bg {
        for y in 0..h { for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            img.rgba[i..i + 4].copy_from_slice(&wallpaper(x, y, w, h));
        }}
    }
    // 1. SDF quads
    for q in &surface.quads {
        if q.color.3 <= 0.0 { continue; }
        let (x0, y0) = ((q.rect.x * scale).floor().max(0.0) as u32,
                        (q.rect.y * scale).floor().max(0.0) as u32);
        let (x1, y1) = (((q.rect.right() * scale).ceil() as u32).min(w),
                        ((q.rect.bottom() * scale).ceil() as u32).min(h));
        let (cx, cy) = ((q.rect.x + q.rect.w / 2.0) * scale, (q.rect.y + q.rect.h / 2.0) * scale);
        let (hw, hh, r) = (q.rect.w / 2.0 * scale, q.rect.h / 2.0 * scale, q.radius * scale);
        for y in y0..y1 { for x in x0..x1 {
            let d = sd_round_box(x as f32 + 0.5, y as f32 + 0.5, cx, cy, hw, hh, r);
            let cover = (0.5 - d).clamp(0.0, 1.0);
            if cover <= 0.0 { continue; }
            blend(&mut img, x, y, q.color.0, q.color.1, q.color.2, q.color.3 * cover);
        }}
    }
    // 2. Icons, smallest first so the magnified dock icon wins overlaps.
    let mut order: Vec<usize> = (0..surface.icons.len()).collect();
    order.sort_by(|&a, &b| surface.icons[a].rect.w
        .partial_cmp(&surface.icons[b].rect.w).unwrap_or(std::cmp::Ordering::Equal));
    for idx in order {
        let item = &surface.icons[idx];
        let key = IconKey::new(item.path.clone(), item.raster_px(scale));
        match cache.get(&key) {
            Some(icon) => draw_icon(&mut img, item, &icon, scale),
            None => {
                // Visible placeholder tile: prewarm was skipped or failed.
                let (x0, y0) = ((item.rect.x * scale) as u32, (item.rect.y * scale) as u32);
                let (x1, y1) = (((item.rect.right() * scale) as u32).min(w),
                                ((item.rect.bottom() * scale) as u32).min(h));
                for y in y0..y1 { for x in x0..x1 {
                    blend(&mut img, x, y, 0.55, 0.35, 0.35, 0.9);
                }}
            }
        }
    }
    // 3. Text on top.
    for item in &surface.texts {
        text.draw_cpu(item, scale, w, h, &mut img.rgba);
    }
    img
}

fn draw_icon(img: &mut Image, item: &IconItem, icon: &crate::icons::RgbaImage, scale: f32) {
    let (dx, dy) = (item.rect.x * scale, item.rect.y * scale);
    let (dw, dh) = (item.rect.w * scale, item.rect.h * scale);
    let (x0, y0) = (dx.floor().max(0.0) as u32, dy.floor().max(0.0) as u32);
    let (x1, y1) = (((dx + dw).ceil() as u32).min(img.w), ((dy + dh).ceil() as u32).min(img.h));
    for y in y0..y1 { for x in x0..x1 {
        // Bilinear sample, alpha-weighted (raster is >= display size).
        let sx = (x as f32 + 0.5 - dx) / dw * icon.w as f32 - 0.5;
        let sy = (y as f32 + 0.5 - dy) / dh * icon.h as f32 - 0.5;
        let (ix, iy) = (sx.floor() as i32, sy.floor() as i32);
        let (fx, fy) = (sx - ix as f32, sy - iy as f32);
        let mut acc = [0f32; 4];
        for (ox, oy, wgt) in [
            (0, 0, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)),
            (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy),
        ] {
            let cx = (ix + ox).clamp(0, icon.w as i32 - 1) as u32;
            let cy = (iy + oy).clamp(0, icon.h as i32 - 1) as u32;
            let i = ((cy * icon.w + cx) * 4) as usize;
            let a = icon.rgba[i + 3] as f32 / 255.0;
            for c in 0..3 { acc[c] += icon.rgba[i + c] as f32 / 255.0 * a * wgt; }
            acc[3] += a * wgt;
        }
        if acc[3] <= 0.001 { continue; }
        let (r, g, b) = match item.tint {
            Some(t) => (t.0, t.1, t.2),
            None => (acc[0] / acc[3], acc[1] / acc[3], acc[2] / acc[3]),
        };
        blend(img, x, y, r, g, b, acc[3]);
    }}
}

fn blend(img: &mut Image, x: u32, y: u32, r: f32, g: f32, b: f32, a: f32) {
    if a <= 0.0 || x >= img.w || y >= img.h { return; }
    let i = ((y * img.w + x) * 4) as usize;
    let da = img.rgba[i + 3] as f32 / 255.0;
    let out_a = a + da * (1.0 - a);
    if out_a <= 0.0 { return; }
    for (ch, src) in [r, g, b].iter().enumerate() {
        let dst = img.rgba[i + ch] as f32 / 255.0;
        img.rgba[i + ch] = (((src * a + dst * da * (1.0 - a)) / out_a) * 255.0).round() as u8;
    }
    img.rgba[i + 3] = (out_a * 255.0).round() as u8;
}

/// Prewarm every icon a surface needs at `scale` (no pop-in first frame).
pub fn prewarm_surface(surface: &Surface, scale: f32, cache: &mut IconCache) -> Vec<String> {
    let keys: Vec<IconKey> = surface.icons.iter()
        .map(|i| IconKey::new(i.path.clone(), i.raster_px(scale))).collect();
    cache.prewarm(&keys)
}

#[cfg(test)]
mod tests {
    use super::scene::*;
    use super::*;

    fn engines() -> (IconCache, TextEngine) { (IconCache::default(), TextEngine::new()) }

    #[test]
    fn glass_pixel_is_088_blend() {
        let s = launcher(&proof_launcher_rows(), 0, &proof_favorites(), false, false);
        let (mut cache, mut text) = engines();
        assert!(prewarm_surface(&s, 1.0, &mut cache).is_empty());
        let img = render(&s, 1.0, &mut cache, &mut text);
        let p = img.pixel(440, 520);
        assert!(p[0] < 80 && p[1] < 85 && p[2] < 95, "glass pixel {p:?}");
        let c = img.pixel(2, 2);
        assert!(c[2] > 90, "corner should show wallpaper {c:?}");
    }
    #[test]
    fn solid_toggle_is_opaque() {
        let s = launcher(&proof_launcher_rows(), 0, &[], false, true);
        let (mut cache, mut text) = engines();
        prewarm_surface(&s, 1.0, &mut cache);
        let img = render(&s, 1.0, &mut cache, &mut text);
        assert_eq!(img.pixel(440, 520), [0x23, 0x25, 0x29, 255]);
    }
    #[test]
    fn real_text_and_icons_draw_pixels() {
        let s = launcher(&proof_launcher_rows(), 0, &proof_favorites(), true, false);
        let (mut cache, mut text) = engines();
        assert!(prewarm_surface(&s, 1.0, &mut cache).is_empty());
        let img = render(&s, 1.0, &mut cache, &mut text);
        // Search placeholder text region: light glyph pixels on glass.
        let lit = (30..60).flat_map(|y| (44..320).map(move |x| (x, y)))
            .filter(|&(x, y)| img.pixel(x, y)[0] > 130).count();
        assert!(lit > 150, "search text glyphs lit={lit}");
        // First favorite icon (Files) region: saturated/colored, not glass.
        let colored = (112..156).flat_map(|y| (32..76).map(move |x| (x, y)))
            .filter(|&(x, y)| { let p = img.pixel(x, y); p[0].abs_diff(p[2]) > 25 }).count();
        assert!(colored > 100, "favorite icon colored px={colored}");
        assert_eq!(cache.misses, 0, "prewarmed: zero misses in frame");
    }
    #[test]
    fn dock_peak_icon_present_headroom_clear() {
        let apps = proof_dock_apps();
        let cx = DOCK_PAD + DOCK_ICON / 2.0 + 3.0 * (DOCK_ICON + DOCK_GAP);
        let s = dock(&apps, Some(cx), true, false, false);
        let (mut cache, mut text) = engines();
        assert!(prewarm_surface(&s, 1.0, &mut cache).is_empty());
        let img = render(&s, 1.0, &mut cache, &mut text);
        // Peak icon (Terminal) center: dark terminal body, not wallpaper.
        let cy = (DOCK_HEADROOM + DOCK_PAD + DOCK_ICON - 33.0) as u32;
        let p = img.pixel(cx as u32, cy);
        assert!(p[0] < 110 && p[1] < 120, "peak icon pixel {p:?}");
        let c = img.pixel(4, 4);
        assert!(c[2] > 90, "headroom clear {c:?}");
    }
    #[test]
    fn fractional_scale_renders() {
        let s = launcher(&proof_launcher_rows(), 1, &proof_favorites(), true, false);
        let (mut cache, mut text) = engines();
        for scale in [1.25, 1.5, 2.0] {
            assert!(prewarm_surface(&s, scale, &mut cache).is_empty());
            let img = render(&s, scale, &mut cache, &mut text);
            assert_eq!((img.w, img.h), s.buffer_size(scale));
        }
    }
}
