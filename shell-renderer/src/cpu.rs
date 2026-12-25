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
    // sqrt only in the corner quadrant; interior/edges are exact
    // without it (most slab pixels, was the per-pixel hot spot).
    if qx > 0.0 && qy > 0.0 {
        (qx * qx + qy * qy).sqrt() - r
    } else {
        qx.max(qy) - r
    }
}

fn sd_ring(lx: f32, ly: f32, hw: f32, hh: f32, thickness: f32, progress: f32, is_arc: bool) -> f32 {
    let half_t = thickness * 0.5;
    let r = hw.min(hh) - half_t;
    let dist_ring = ((lx * lx + ly * ly).sqrt() - r).abs() - half_t;
    if !is_arc || progress >= 0.999 {
        return dist_ring;
    }
    if progress <= 0.001 {
        return 1e5;
    }
    let tau = std::f32::consts::TAU;
    let sweep = progress.clamp(0.0, 1.0) * tau;
    let mut ang = lx.atan2(-ly);
    if ang < 0.0 { ang += tau; }
    if ang <= sweep {
        return dist_ring;
    }
    let d0 = (lx * lx + (ly + r) * (ly + r)).sqrt();
    let cx1 = sweep.sin() * r;
    let cy1 = -sweep.cos() * r;
    let d1 = ((lx - cx1) * (lx - cx1) + (ly - cy1) * (ly - cy1)).sqrt();
    d0.min(d1) - half_t
}

/// Deterministic wallpaper stand-in: diagonal gradient + soft bands.
/// Sharp on purpose: blur 52 is Umbriel's, never faked here, so the proof
/// shows exactly how much the calibrated 0.62 glass lets through unblurred.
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
) -> Image { render_inner(surface, scale, cache, text, true, None) }

/// Layer-shell presentation: transparent clear, straight alpha out.
/// Umbriel composites + blurs behind glass; headroom stays clear.
pub fn render_transparent(
    surface: &Surface,
    scale: f32,
    cache: &mut IconCache,
    text: &mut TextEngine,
) -> Image { render_inner(surface, scale, cache, text, false, None) }

/// Render into a reused buffer (shell frame loop: no per-frame alloc).
pub fn render_transparent_into(
    surface: &Surface,
    scale: f32,
    cache: &mut IconCache,
    text: &mut TextEngine,
    img: &mut Image,
) { render_inner(surface, scale, cache, text, false, Some(img)); }

fn render_inner(
    surface: &Surface,
    scale: f32,
    cache: &mut IconCache,
    text: &mut TextEngine,
    wallpaper_bg: bool,
    reuse: Option<&mut Image>,
) -> Image {
    let (w, h) = surface.buffer_size(scale);
    let reused = reuse.is_some();
    let mut owned;
    let img = match reuse {
        Some(img) => {
            img.w = w; img.h = h;
            img.rgba.clear();
            img.rgba.resize((w * h * 4) as usize, 0);
            img
        }
        None => { owned = Image { w, h, rgba: vec![0; (w * h * 4) as usize] }; &mut owned }
    };
    if wallpaper_bg {
        for y in 0..h { for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            img.rgba[i..i + 4].copy_from_slice(&wallpaper(x, y, w, h));
        }}
    }
    // 1..3 Base surface pass, then each layered overlay in its own
    // painter's-order pass so translucent glass reveals underlying layers.
    paint_surface_pass(img, surface, scale, w, h, cache, text);
    for ov in &surface.overlays {
        paint_surface_pass(img, ov, scale, w, h, cache, text);
    }
    // Reuse path returns a cheap empty image; caller uses its buffer.
    Image { w, h, rgba: if reused { Vec::new() } else { std::mem::take(&mut img.rgba) } }
}

fn paint_surface_pass(
    img: &mut Image,
    surface: &Surface,
    scale: f32,
    w: u32,
    h: u32,
    cache: &mut IconCache,
    text: &mut TextEngine,
) {
    // 1. SDF quads
    for q in &surface.quads {
        if q.color.3 <= 0.0 { continue; }
        let (x0, y0) = ((q.rect.x * scale).floor().max(0.0) as u32,
                        (q.rect.y * scale).floor().max(0.0) as u32);
        let (x1, y1) = (((q.rect.right() * scale).ceil() as u32).min(w),
                        ((q.rect.bottom() * scale).ceil() as u32).min(h));
        let (cx, cy) = ((q.rect.x + q.rect.w / 2.0) * scale, (q.rect.y + q.rect.h / 2.0) * scale);
        let (hw, hh, r) = (q.rect.w / 2.0 * scale, q.rect.h / 2.0 * scale, q.radius * scale);
        // Interior fast path: pixels inside the corner-inset rect are
        // fully covered, no SDF (most of a big glass panel).
        let (ix0, iy0) = (cx - hw + r, cy - hh + r);
        let (ix1, iy1) = (cx + hw - r, cy + hh - r);
        let is_ring = matches!(q.kind, QuadKind::RingTrack | QuadKind::RingArc);
        let is_arc = q.kind == QuadKind::RingArc;
        let is_rim = q.kind == QuadKind::Rim;
        let thick = q.thickness * scale;
        let half_t = thick * 0.5;
        // Interior fast path: skip pixels strictly inside a hollow rim.
        let (rim_ix0, rim_iy0) = (cx - hw + r.max(half_t) + 1.0, cy - hh + r.max(half_t) + 1.0);
        let (rim_ix1, rim_iy1) = (cx + hw - r.max(half_t) - 1.0, cy + hh - r.max(half_t) - 1.0);
        for y in y0..y1 { for x in x0..x1 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let cover = if is_ring {
                (0.5 - sd_ring(px - cx, py - cy, hw, hh, thick, q.progress, is_arc)).clamp(0.0, 1.0)
            } else if is_rim {
                if px > rim_ix0 && px < rim_ix1 && py > rim_iy0 && py < rim_iy1
                    && px > cx - hw + thick + 1.0 && px < cx + hw - thick - 1.0
                    && py > cy - hh + thick + 1.0 && py < cy + hh - thick - 1.0
                {
                    continue;
                }
                let inner_d = sd_round_box(px, py, cx, cy, (hw - half_t).max(0.0), (hh - half_t).max(0.0), (r - half_t).max(0.0));
                (0.5 - (inner_d.abs() - half_t)).clamp(0.0, 1.0)
            } else if px >= ix0 && px <= ix1 && py >= iy0 && py <= iy1 {
                1.0
            } else {
                (0.5 - sd_round_box(px, py, cx, cy, hw, hh, r)).clamp(0.0, 1.0)
            };
            if cover <= 0.0 { continue; }
            blend(img, x, y, q.color.0, q.color.1, q.color.2, q.color.3 * cover);
        }}
    }
    // 2. Icons, smallest first so the magnified dock icon wins overlaps.
    let mut order: Vec<usize> = (0..surface.icons.len()).collect();
    order.sort_by(|&a, &b| surface.icons[a].z.cmp(&surface.icons[b].z)
        .then_with(|| surface.icons[a].rect.w
            .partial_cmp(&surface.icons[b].rect.w).unwrap_or(std::cmp::Ordering::Equal)));
    for idx in order {
        let item = &surface.icons[idx];
        let key = IconKey::new(item.path.clone(), item.raster_px(scale));
        match cache.get(&key) {
            Some(icon) => draw_icon(img, item, &icon, scale),
            None => {
                // Visible placeholder tile: prewarm was skipped or failed.
                let (x0, y0) = ((item.rect.x * scale) as u32, (item.rect.y * scale) as u32);
                let (x1, y1) = (((item.rect.right() * scale) as u32).min(w),
                                ((item.rect.bottom() * scale) as u32).min(h));
                for y in y0..y1 { for x in x0..x1 {
                    blend(img, x, y, 0.55, 0.35, 0.35, 0.9);
                }}
            }
        }
    }
    // 3. Text on top.
    for item in &surface.texts {
        text.draw_cpu(item, scale, w, h, &mut img.rgba);
    }
}

fn draw_icon(img: &mut Image, item: &IconItem, icon: &crate::icons::RgbaImage, scale: f32) {
    let op = item.opacity.clamp(0.0, 1.0);
    if op <= 0.0 { return; }
    let (dx, dy) = (item.rect.x * scale, item.rect.y * scale);
    let (dw, dh) = (item.rect.w * scale, item.rect.h * scale);
    let (x0, y0) = (dx.floor().max(0.0) as u32, dy.floor().max(0.0) as u32);
    let (x1, y1) = (((dx + dw).ceil() as u32).min(img.w), ((dy + dh).ceil() as u32).min(img.h));
    if x1 <= x0 || y1 <= y0 { return; }
    // Column sample positions once per icon, not per pixel.
    let step_x = icon.w as f32 / dw;
    let cols: Vec<(i32, f32)> = (x0..x1).map(|x| {
        let sx = (x as f32 + 0.5 - dx) * step_x - 0.5;
        (sx.floor() as i32, sx - sx.floor())
    }).collect();
    let step_y = icon.h as f32 / dh;
    let iw = icon.w as i32;
    let ih = icon.h as i32;
    for y in y0..y1 {
        let sy = (y as f32 + 0.5 - dy) * step_y - 0.5;
        let iy = sy.floor() as i32;
        let fy = sy - iy as f32;
        let row0 = iy.clamp(0, ih - 1) as u32;
        let row1 = (iy + 1).clamp(0, ih - 1) as u32;
        for (ci, x) in (x0..x1).enumerate() {
            let (ix, fx) = cols[ci];
            let mut acc = [0f32; 4];
            for (row, wy) in [(row0, 1.0 - fy), (row1, fy)] {
                for (ox, wx) in [(0i32, 1.0 - fx), (1i32, fx)] {
                    let wgt = wx * wy;
                    if wgt <= 0.0 { continue; }
                    let cx = (ix + ox).clamp(0, iw - 1) as u32;
                    let i = ((row * icon.w + cx) * 4) as usize;
                    let a = icon.rgba[i + 3] as f32 * (1.0 / 255.0);
                    let aw = a * wgt;
                    acc[0] += icon.rgba[i] as f32 * (1.0 / 255.0) * aw;
                    acc[1] += icon.rgba[i + 1] as f32 * (1.0 / 255.0) * aw;
                    acc[2] += icon.rgba[i + 2] as f32 * (1.0 / 255.0) * aw;
                    acc[3] += aw;
                }
            }
            if acc[3] <= 0.001 { continue; }
            let (r, g, b) = match item.tint {
                Some(t) => (t.0, t.1, t.2),
                None => {
                    let inv = 1.0 / acc[3];
                    (acc[0] * inv, acc[1] * inv, acc[2] * inv)
                }
            };
            blend(img, x, y, r, g, b, acc[3] * op);
        }
    }
}

/// Straight-alpha source-over, integer math (was 3 float divisions
/// per pixel). src rgb/a are 0..1 floats from scene colors.
fn blend(img: &mut Image, x: u32, y: u32, r: f32, g: f32, b: f32, a: f32) {
    if a <= 0.0 || x >= img.w || y >= img.h { return; }
    let i = ((y * img.w + x) * 4) as usize;
    let sa = (a * 255.0 + 0.5) as u32;
    if sa == 0 { return; }
    let da = img.rgba[i + 3] as u32;
    if da == 0 {
        img.rgba[i] = (r * 255.0 + 0.5) as u8;
        img.rgba[i + 1] = (g * 255.0 + 0.5) as u8;
        img.rgba[i + 2] = (b * 255.0 + 0.5) as u8;
        img.rgba[i + 3] = sa as u8;
        return;
    }
    let out_a = sa + da * (255 - sa) / 255;
    if out_a == 0 { return; }
    let dst_w = da * (255 - sa) / 255;
    for (ch, src) in [r, g, b].iter().enumerate() {
        let s = (*src * 255.0 + 0.5) as u32;
        let d = img.rgba[i + ch] as u32;
        img.rgba[i + ch] = ((s * sa + d * dst_w) / out_a).min(255) as u8;
    }
    img.rgba[i + 3] = out_a.min(255) as u8;
}

/// Prewarm every icon a surface needs at `scale` (no pop-in first frame).
pub fn prewarm_surface(surface: &Surface, scale: f32, cache: &mut IconCache) -> Vec<String> {
    let mut keys: Vec<IconKey> = surface.icons.iter()
        .map(|i| IconKey::new(i.path.clone(), i.raster_px(scale))).collect();
    for ov in &surface.overlays {
        keys.extend(ov.icons.iter().map(|i| IconKey::new(i.path.clone(), i.raster_px(scale))));
    }
    cache.prewarm(&keys)
}

#[cfg(test)]
mod tests {
    use super::scene::*;
    use super::*;

    fn engines() -> (IconCache, TextEngine) { (IconCache::default(), TextEngine::new()) }

    #[test]
    fn glass_pixel_is_calibrated_blend() {
        let s = launcher(&proof_launcher_rows(), 0, &proof_favorites(), false, false);
        let (mut cache, mut text) = engines();
        assert!(prewarm_surface(&s, 1.0, &mut cache).is_empty());
        let img = render(&s, 1.0, &mut cache, &mut text);
        let (x, y) = (440, 520);
        let p = img.pixel(x, y);
        let bg = wallpaper(x, y, img.w, img.h);
        let g = matcha_theme::dark::GLASS_PANEL;
        let glass = [g.0, g.1, g.2];
        let blend_ch = |g: u8, b: u8, a: f32| -> i32 {
            (g as f32 * a + b as f32 * (1.0 - a)).round() as i32
        };
        let mut max_old_diff = 0i32;
        for ch in 0..3 {
            let expected = blend_ch(glass[ch], bg[ch], matcha_theme::GLASS_OPACITY);
            let old_76 = blend_ch(0x23, bg[ch], 0.76);
            assert!((p[ch] as i32 - expected).abs() <= 1,
                    "ch {ch}: got {}, expected {expected} (bg={}, pixel={p:?})",
                    p[ch], bg[ch]);
            max_old_diff = max_old_diff.max((p[ch] as i32 - old_76).abs());
        }
        assert!(max_old_diff >= 4, "pixel {p:?} must be distinct from old 0.76/#232529 (max diff {max_old_diff})");
        let c = img.pixel(2, 2);
        assert!(c[2] > 90, "corner should show wallpaper {c:?}");
    }
    #[test]
    fn solid_toggle_is_opaque() {
        let s = launcher(&proof_launcher_rows(), 0, &[], false, true);
        let (mut cache, mut text) = engines();
        prewarm_surface(&s, 1.0, &mut cache);
        let img = render(&s, 1.0, &mut cache, &mut text);
        let g = matcha_theme::dark::GLASS_PANEL;
        assert_eq!(img.pixel(440, img.h - 20), [g.0, g.1, g.2, 255]);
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
        // Grey monochrome icon system: plate+glyph contrast, low saturation.
        let plate = (190..260).flat_map(|y| (24..58).map(move |x| (x, y)))
            .filter(|&(x, y)| { let p = img.pixel(x, y);
                p[0] > 45 && p[0].abs_diff(p[2]) < 18 }).count();
        assert!(plate > 200, "grey icon plate px={plate}");
        assert_eq!(cache.misses, 0, "prewarmed: zero misses in frame");
    }
    #[test]
    fn dock_peak_icon_present_headroom_clear() {
        let apps = proof_dock_apps();
        let cx = DOCK_GROWTH_RESERVE / 2.0 + DOCK_PAD + DOCK_ICON / 2.0 + 3.0 * (DOCK_ICON + DOCK_GAP);
        let s = dock(&apps, Some(cx), true, false, false);
        let (mut cache, mut text) = engines();
        assert!(prewarm_surface(&s, 1.0, &mut cache).is_empty());
        let img = render(&s, 1.0, &mut cache, &mut text);
        // Peak icon (Terminal) center: dark terminal body, not wallpaper.
        let cy = (DOCK_HEADROOM + DOCK_PAD_TOP + DOCK_ICON - 33.0) as u32;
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
    #[test]
    fn icon_opacity_scales_alpha_in_cpu_render() {
        let (mut cache, mut text) = engines();
        let key_path = std::path::PathBuf::from("tray-pixmap://opacity-test/1.png");
        let solid_white = crate::icons::RgbaImage {
            w: 4,
            h: 4,
            rgba: [255u8, 255, 255, 255].repeat(16),
        };
        cache.insert(IconKey::new(key_path.clone(), 16), solid_white);

        let mut s_full = Surface { logical_size: (20.0, 20.0), ..Default::default() };
        s_full.icons.push(IconItem::new(Rect::new(2.0, 2.0, 16.0, 16.0), key_path.clone()));
        let img_full = render_transparent(&s_full, 1.0, &mut cache, &mut text);
        assert_eq!(img_full.pixel(10, 10), [255, 255, 255, 255]);

        let mut s_half = Surface { logical_size: (20.0, 20.0), ..Default::default() };
        s_half.icons.push(IconItem::new(Rect::new(2.0, 2.0, 16.0, 16.0), key_path.clone()).opacity(0.55));
        let img_half = render_transparent(&s_half, 1.0, &mut cache, &mut text);
        let p = img_half.pixel(10, 10);
        assert!((p[3] as i32 - 140).abs() <= 2, "expected ~0.55*255=140 alpha, got {p:?}");

        let mut s_zero = Surface { logical_size: (20.0, 20.0), ..Default::default() };
        s_zero.icons.push(IconItem::new(Rect::new(2.0, 2.0, 16.0, 16.0), key_path).opacity(0.0));
        let img_zero = render_transparent(&s_zero, 1.0, &mut cache, &mut text);
        assert_eq!(img_zero.pixel(10, 10)[3], 0);
    }
}
