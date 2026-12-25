//! Real icon textures: Breeze SVG (existing apps, untouched), Matcha-owned
//! SVG (shell surfaces only), PNG icons. Rasterized with resvg at
//! ceil(logical * scale * headroom) px; dock headroom is the locked 1.4
//! magnification peak, so the peak frame downsamples, never upscales.
//!
//! Cache is keyed by (path, raster_px) — scale changes re-rasterize once,
//! magnification animation never does. `IconLoader` rasterizes on a worker
//! thread; callers `prewarm` the visible set before first frame so icons
//! never pop in, and `poll` folds finished rasters into the cache.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct RgbaImage {
    pub w: u32,
    pub h: u32,
    /// Straight (non-premultiplied) RGBA8, sRGB.
    pub rgba: Vec<u8>,
}
impl RgbaImage {
    /// Fraction of pixels with meaningful alpha (proof an icon drew).
    pub fn coverage(&self) -> f32 {
        let n = self.rgba.chunks_exact(4).filter(|p| p[3] > 16).count();
        n as f32 / (self.w * self.h).max(1) as f32
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct IconKey {
    pub path: PathBuf,
    pub px: u32,
}
impl IconKey {
    pub fn new(path: impl Into<PathBuf>, px: u32) -> Self {
        Self { path: path.into(), px }
    }
}

/// Rasterize one icon file to a square `px` image. SVG via resvg
/// (aspect preserved, centered); PNG decoded then bilinear-resized.
pub fn rasterize(path: &Path, px: u32) -> Result<RgbaImage, String> {
    let px = px.max(1);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "svg" => rasterize_svg(path, px),
        "png" => {
            let img = decode_png(path)?;
            Ok(resize_contain(&img, px))
        }
        // Real provider favicons are usually .ico (PNG or DIB inside).
        "ico" => {
            let bytes = std::fs::read(path)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let img = decode_ico_bytes(&bytes)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(resize_contain(&img, px))
        }
        // Clipboard history images: JPEG/WebP thumb + detail preview
        // decode for real (copy-back keeps the original bytes/MIME).
        "jpg" | "jpeg" => {
            let bytes = std::fs::read(path)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let img = decode_jpeg_bytes(&bytes, MAX_CLIP_DIM, MAX_CLIP_DECODED_BYTES)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(resize_contain(&img, px))
        }
        "webp" => {
            let bytes = std::fs::read(path)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let img = decode_webp_bytes(&bytes, MAX_CLIP_DIM, MAX_CLIP_DECODED_BYTES)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(resize_contain(&img, px))
        }
        other => Err(format!("unsupported icon format .{other}: {}", path.display())),
    }
}

fn rasterize_svg(path: &Path, px: u32) -> Result<RgbaImage, String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(&data, &opt, &resvg::usvg::Resolvers::default())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let size = tree.size();
    let scale = (px as f32 / size.width()).min(px as f32 / size.height());
    let (dw, dh) = (size.width() * scale, size.height() * scale);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(px, px)
        .ok_or_else(|| format!("pixmap {px}x{px} failed"))?;
    let transform = resvg::tiny_skia::Transform::from_scale(scale, scale)
        .post_translate((px as f32 - dw) / 2.0, (px as f32 - dh) / 2.0);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    // tiny-skia is premultiplied; demultiply to straight alpha.
    let mut rgba = pixmap.take();
    for p in rgba.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Ok(RgbaImage { w: px, h: px, rgba })
}

fn decode_png(path: &Path) -> Result<RgbaImage, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    decode_png_bytes_limited(&bytes, MAX_FILE_PNG_DIM, MAX_FILE_PNG_DECODED_BYTES)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Maximum width or height accepted for inline DBusMenu `icon-data` PNGs before allocation.
pub const MAX_PNG_DIM: u32 = 256;
/// Maximum decoded buffer size (bytes) accepted for inline DBusMenu `icon-data` PNGs before allocation.
pub const MAX_PNG_DECODED_BYTES: usize = 256 * 1024;
/// Maximum width or height accepted for ordinary filesystem PNG icons before allocation.
pub const MAX_FILE_PNG_DIM: u32 = 2048;
/// Maximum decoded buffer size (bytes) accepted for ordinary filesystem PNG icons before allocation.
pub const MAX_FILE_PNG_DECODED_BYTES: usize = 16 * 1024 * 1024;
/// Clipboard JPEG/WebP previews: photos/screenshots are legitimately
/// larger than app icons, so the cap matches the daemon history cap
/// (16384) with a decoded-byte ceiling checked before allocation.
pub const MAX_CLIP_DIM: u32 = 16384;
pub const MAX_CLIP_DECODED_BYTES: usize = 128 * 1024 * 1024;

fn check_dims(w: u32, h: u32, max_dim: u32, max_bytes: usize, what: &str)
    -> Result<usize, String>
{
    if w == 0 || h == 0 || w > max_dim || h > max_dim {
        return Err(format!("{what} dimensions {w}x{h} exceed {max_dim}x{max_dim} limit"));
    }
    let rgba = (w as usize).checked_mul(h as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| format!("{what} decoded size overflow"))?;
    if rgba > max_bytes {
        return Err(format!(
            "{what} decoded RGBA size {rgba} exceeds {max_bytes} byte limit"));
    }
    Ok(rgba)
}

/// Decode a JPEG byte slice to straight-alpha RGBA8 (alpha = 255).
/// Header dims are checked against the limits before decoding.
pub fn decode_jpeg_bytes(
    bytes: &[u8],
    max_dim: u32,
    max_decoded_bytes: usize,
) -> Result<RgbaImage, String> {
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGBA)
        .set_max_width(max_dim as usize)
        .set_max_height(max_dim as usize);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(
        std::io::Cursor::new(bytes), options);
    decoder.decode_headers().map_err(|e| format!("jpeg: {e:?}"))?;
    let info = decoder.info().ok_or("jpeg: no header info")?;
    let (w, h) = (info.width as u32, info.height as u32);
    let rgba_len = check_dims(w, h, max_dim, max_decoded_bytes, "jpeg")?;
    let rgba = decoder.decode().map_err(|e| format!("jpeg: {e:?}"))?;
    if rgba.len() != rgba_len {
        return Err(format!(
            "jpeg decoded {} bytes, expected {rgba_len}", rgba.len()));
    }
    Ok(RgbaImage { w, h, rgba })
}

/// Decode a WebP byte slice (lossy VP8, lossless VP8L, extended
/// VP8X incl. alpha; animated = first frame) to straight RGBA8.
/// Dimensions are checked before allocating the output buffer.
pub fn decode_webp_bytes(
    bytes: &[u8],
    max_dim: u32,
    max_decoded_bytes: usize,
) -> Result<RgbaImage, String> {
    let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("webp: {e:?}"))?;
    let (w, h) = decoder.dimensions();
    let rgba_len = check_dims(w, h, max_dim, max_decoded_bytes, "webp")?;
    decoder.set_memory_limit(max_decoded_bytes);
    let out_len = decoder.output_buffer_size()
        .ok_or("webp: output size overflow")?;
    let mut buf = vec![0u8; out_len];
    decoder.read_image(&mut buf).map_err(|e| format!("webp: {e:?}"))?;
    let rgba = if decoder.has_alpha() {
        if buf.len() != rgba_len {
            return Err("webp: unexpected alpha output size".into());
        }
        buf
    } else {
        buf.chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255]).collect()
    };
    Ok(RgbaImage { w, h, rgba })
}

/// Decode an in-memory inline DBusMenu `icon-data` PNG byte slice into straight-alpha RGBA8.
/// Enforces strict dimension, bit-depth, color-type, and decoded byte limits
/// (`MAX_PNG_DIM`, `MAX_PNG_DECODED_BYTES`) from the PNG header BEFORE allocating.
pub fn decode_png_bytes(bytes: &[u8]) -> Result<RgbaImage, String> {
    decode_png_bytes_limited(bytes, MAX_PNG_DIM, MAX_PNG_DECODED_BYTES)
}


/// Sniff + decode a favicon/clipboard image byte slice (PNG, ICO,
/// JPEG, or WebP). Used to validate fetched favicons before they
/// enter the cache: HTML error pages and truncated bodies never
/// become icons.
pub fn decode_image_bytes(bytes: &[u8]) -> Result<RgbaImage, String> {
    if bytes.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]) {
        decode_png_bytes_limited(bytes, 1024, 4 * 1024 * 1024)
    } else if bytes.len() >= 4 && bytes[0] == 0 && bytes[1] == 0
        && (bytes[2] == 1 || bytes[2] == 2) && bytes[3] == 0 {
        decode_ico_bytes(bytes)
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        decode_jpeg_bytes(bytes, 1024, 4 * 1024 * 1024)
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF")
        && &bytes[8..12] == b"WEBP" {
        decode_webp_bytes(bytes, 1024, 4 * 1024 * 1024)
    } else {
        Err("unrecognized image format (want PNG, ICO, JPEG, or WebP)".into())
    }
}

/// Decode a Windows .ico: pick the largest entry (<=256px), PNG-in-ICO
/// or BMP/DIB (32/24bpp direct, 8/4bpp paletted, AND-mask alpha).
/// This is how real Google/GitHub/YouTube/Wikipedia favicons render
/// untouched: no redraw, no recolor, aspect-contain only.
pub fn decode_ico_bytes(bytes: &[u8]) -> Result<RgbaImage, String> {
    let u16le = |o: usize| -> Result<u16, String> {
        bytes.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
            .ok_or_else(|| "truncated ico".to_string())
    };
    let u32le = |o: usize| -> Result<u32, String> {
        bytes.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| "truncated ico".to_string())
    };
    if bytes.len() < 6 || u16le(0)? != 0 || !matches!(u16le(2)?, 1 | 2) {
        return Err("not an ico file".into());
    }
    let count = u16le(4)? as usize;
    if count == 0 || count > 64 { return Err("ico entry count out of range".into()); }
    let mut best: Option<(u32, usize, usize)> = None; // (area, offset, len)
    for i in 0..count {
        let e = 6 + i * 16;
        let w = if bytes.get(e).copied().unwrap_or(0) == 0 { 256 } else { bytes[e] as u32 };
        let h = if bytes.get(e + 1).copied().unwrap_or(0) == 0 { 256 } else { bytes[e + 1] as u32 };
        let len = u32le(e + 8)? as usize;
        let off = u32le(e + 12)? as usize;
        if len == 0 || off.checked_add(len).is_none_or(|end| end > bytes.len()) {
            continue;
        }
        let area = w * h;
        if best.is_none_or(|(a, _, _)| area > a) { best = Some((area, off, len)); }
    }
    let (_, off, len) = best.ok_or("ico has no usable entry")?;
    let entry = &bytes[off..off + len];
    if entry.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]) {
        return decode_png_bytes_limited(entry, 1024, 4 * 1024 * 1024);
    }
    decode_dib(entry)
}

fn decode_dib(dib: &[u8]) -> Result<RgbaImage, String> {
    let u32le = |o: usize| -> Result<u32, String> {
        dib.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| "truncated dib".to_string())
    };
    let u16le = |o: usize| -> Result<u16, String> {
        dib.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
            .ok_or_else(|| "truncated dib".to_string())
    };
    let header = u32le(0)? as usize;
    if header < 40 { return Err("dib header too small".into()); }
    let w = u32le(4)? as i32;
    let h2 = u32le(8)? as i32; // XOR + AND mask heights stacked
    let bpp = u16le(14)?;
    let colors_used = u32le(32)? as usize;
    if w <= 0 || w > 256 || h2 <= 0 || h2 % 2 != 0 || h2 / 2 > 256 {
        return Err(format!("dib dimensions {w}x{h2} out of range"));
    }
    let (w, h) = (w as u32, (h2 / 2) as u32);
    let palette_len = match bpp {
        32 | 24 => 0,
        8 => if colors_used == 0 { 256 } else { colors_used.min(256) },
        4 => if colors_used == 0 { 16 } else { colors_used.min(16) },
        1 => 2,
        _ => return Err(format!("unsupported dib bpp {bpp}")),
    };
    let palette_off = header;
    let xor_off = palette_off + palette_len * 4;
    let row_bits = w as usize * bpp as usize;
    let xor_stride = ((row_bits + 31) / 32) * 4;
    let and_stride = (((w as usize) + 31) / 32) * 4;
    let and_off = xor_off + xor_stride * h as usize;
    if and_off + and_stride * h as usize > dib.len() && bpp == 32 {
        // Some 32bpp icons omit a full AND mask; alpha channel rules.
        if xor_off + xor_stride * h as usize > dib.len() {
            return Err("truncated dib pixels".into());
        }
    } else if and_off + and_stride * h as usize > dib.len() {
        return Err("truncated dib pixels".into());
    }
    let palette = |idx: usize| -> [u8; 4] {
        let o = palette_off + idx * 4;
        match dib.get(o..o + 4) {
            Some(b) => [b[2], b[1], b[0], 255],
            None => [0, 0, 0, 255],
        }
    };
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let mut any_alpha = false;
    for y in 0..h as usize {
        let src_y = h as usize - 1 - y; // DIB rows are bottom-up
        let row = xor_off + src_y * xor_stride;
        for x in 0..w as usize {
            let px: [u8; 4] = match bpp {
                32 => {
                    let o = row + x * 4;
                    let b = dib.get(o..o + 4).ok_or("truncated dib")?;
                    if b[3] != 0 { any_alpha = true; }
                    [b[2], b[1], b[0], b[3]]
                }
                24 => {
                    let o = row + x * 3;
                    let b = dib.get(o..o + 3).ok_or("truncated dib")?;
                    [b[2], b[1], b[0], 255]
                }
                8 => palette(dib.get(row + x).copied().unwrap_or(0) as usize),
                4 => {
                    let byte = dib.get(row + x / 2).copied().unwrap_or(0);
                    palette(if x % 2 == 0 { byte >> 4 } else { byte & 0x0f } as usize)
                }
                _ => {
                    let byte = dib.get(row + x / 8).copied().unwrap_or(0);
                    palette(((byte >> (7 - x % 8)) & 1) as usize)
                }
            };
            let o = (y * w as usize + x) * 4;
            rgba[o..o + 4].copy_from_slice(&px);
        }
    }
    // AND mask: 1 = transparent. Applies when the XOR alpha channel is
    // absent (bpp < 32) or entirely zero (legacy icons).
    if bpp < 32 || !any_alpha {
        for y in 0..h as usize {
            let src_y = h as usize - 1 - y;
            let row = and_off + src_y * and_stride;
            for x in 0..w as usize {
                let byte = dib.get(row + x / 8).copied().unwrap_or(0);
                if (byte >> (7 - x % 8)) & 1 == 1 {
                    rgba[(y * w as usize + x) * 4 + 3] = 0;
                } else if rgba[(y * w as usize + x) * 4 + 3] == 0 {
                    rgba[(y * w as usize + x) * 4 + 3] = 255;
                }
            }
        }
    }
    Ok(RgbaImage { w, h, rgba })
}

/// Decode a PNG byte slice with caller-specified pre-allocation dimension and byte limits.
fn decode_png_bytes_limited(
    bytes: &[u8],
    max_dim: u32,
    max_decoded_bytes: usize,
) -> Result<RgbaImage, String> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .map_err(|e| e.to_string())?;
    let hdr = reader.info();
    let (hw, hh) = (hdr.width, hdr.height);
    if hw == 0 || hh == 0 || hw > max_dim || hh > max_dim {
        return Err(format!("png dimensions {hw}x{hh} exceed {max_dim}x{max_dim} limit"));
    }
    if hdr.bit_depth != png::BitDepth::Eight {
        return Err(format!("unsupported png bit depth {:?}", hdr.bit_depth));
    }
    match hdr.color_type {
        png::ColorType::Rgba
        | png::ColorType::Rgb
        | png::ColorType::GrayscaleAlpha
        | png::ColorType::Grayscale => {}
        other => return Err(format!("unsupported png color type {other:?}")),
    }
    let rgba_bytes = (hw as usize)
        .checked_mul(hh as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or("png decoded size overflow")?;
    if rgba_bytes > max_decoded_bytes {
        return Err(format!(
            "png decoded RGBA size {rgba_bytes} exceeds {max_decoded_bytes} byte limit"
        ));
    }
    let out_size = reader.output_buffer_size().ok_or("png too large")?;
    if out_size > max_decoded_bytes {
        return Err(format!(
            "png output buffer size {out_size} exceeds {max_decoded_bytes} byte limit"
        ));
    }
    let mut buf = vec![0u8; out_size];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    buf.truncate(info.buffer_size());
    let (w, h) = (info.width, info.height);
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf.chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf.chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Grayscale => buf.iter()
            .flat_map(|&v| [v, v, v, 255]).collect(),
        other => return Err(format!("unsupported png color type {other:?}")),
    };
    Ok(RgbaImage { w, h, rgba })
}

/// Aspect-preserving contain fit inside a `px x px` transparent square,
/// optically centered. Prevents non-square third-party tray pixmaps and
/// app PNGs from stretching or crowding neighboring bar slots.
pub fn resize_contain(src: &RgbaImage, px: u32) -> RgbaImage {
    let px = px.max(1);
    if src.w == 0 || src.h == 0 {
        return RgbaImage { w: px, h: px, rgba: vec![0u8; (px * px * 4) as usize] };
    }
    if src.w == px && src.h == px {
        return src.clone();
    }
    let scale = (px as f32 / src.w as f32).min(px as f32 / src.h as f32);
    let dw = (src.w as f32 * scale).round().max(1.0) as u32;
    let dh = (src.h as f32 * scale).round().max(1.0) as u32;
    let fit = resize_bilinear(src, dw.min(px), dh.min(px));
    if fit.w == px && fit.h == px {
        return fit;
    }
    let mut out = vec![0u8; (px * px * 4) as usize];
    let ox = (px - fit.w) / 2;
    let oy = (px - fit.h) / 2;
    for y in 0..fit.h {
        let src_start = (y * fit.w * 4) as usize;
        let src_end = src_start + (fit.w * 4) as usize;
        let dst_start = (((oy + y) * px + ox) * 4) as usize;
        out[dst_start..dst_start + (fit.w * 4) as usize]
            .copy_from_slice(&fit.rgba[src_start..src_end]);
    }
    RgbaImage { w: px, h: px, rgba: out }
}

/// Bilinear resize with alpha-weighted color (no dark fringes).
pub fn resize_bilinear(src: &RgbaImage, dw: u32, dh: u32) -> RgbaImage {
    let mut rgba = vec![0u8; (dw * dh * 4) as usize];
    for y in 0..dh {
        let sy = (y as f32 + 0.5) * src.h as f32 / dh as f32 - 0.5;
        for x in 0..dw {
            let sx = (x as f32 + 0.5) * src.w as f32 / dw as f32 - 0.5;
            let (x0, y0) = (sx.floor() as i32, sy.floor() as i32);
            let (fx, fy) = (sx - x0 as f32, sy - y0 as f32);
            let mut acc = [0f32; 4];
            for (dx, dy, wgt) in [
                (0, 0, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)),
                (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy),
            ] {
                let cx = (x0 + dx).clamp(0, src.w as i32 - 1) as u32;
                let cy = (y0 + dy).clamp(0, src.h as i32 - 1) as u32;
                let i = ((cy * src.w + cx) * 4) as usize;
                let a = src.rgba[i + 3] as f32 / 255.0;
                for c in 0..3 { acc[c] += src.rgba[i + c] as f32 * a * wgt; }
                acc[3] += src.rgba[i + 3] as f32 * wgt;
            }
            let o = ((y * dw + x) * 4) as usize;
            let a = acc[3] / 255.0;
            for c in 0..3 {
                rgba[o + c] = if a > 0.001 { (acc[c] / a).round().min(255.0) as u8 } else { 0 };
            }
            rgba[o + 3] = acc[3].round().min(255.0) as u8;
        }
    }
    RgbaImage { w: dw, h: dh, rgba }
}

/// Synchronous cache + stats. The render loop only reads; fills happen in
/// `prewarm` (before first frame) or `IconLoader::poll` (between frames).
#[derive(Default)]
pub struct IconCache {
    map: HashMap<IconKey, Arc<RgbaImage>>,
    pub hits: u64,
    pub misses: u64,
}
impl IconCache {
    pub fn get(&mut self, key: &IconKey) -> Option<Arc<RgbaImage>> {
        match self.map.get(key) {
            Some(img) => { self.hits += 1; Some(img.clone()) }
            None => { self.misses += 1; None }
        }
    }
    pub fn contains(&self, key: &IconKey) -> bool { self.map.contains_key(key) }
    pub fn len(&self) -> usize { self.map.len() }
    pub fn is_empty(&self) -> bool { self.map.is_empty() }
    pub fn insert(&mut self, key: IconKey, img: RgbaImage) {
        self.map.insert(key, Arc::new(img));
    }
    /// Drop rasters not in `keep` (scale change / app set change), so the
    /// cache cannot grow without bound across a long session.
    pub fn retain(&mut self, keep: &HashSet<IconKey>) {
        self.map.retain(|k, _| keep.contains(k));
    }
    /// Drop every raster of one path (icon file replaced on disk).
    pub fn invalidate(&mut self, path: &Path) {
        self.map.retain(|k, _| k.path != path);
    }
    /// Rasterize every missing key now. Returns per-key errors; a missing
    /// icon must degrade to a placeholder tile, never crash the shell.
    pub fn prewarm(&mut self, keys: &[IconKey]) -> Vec<String> {
        let mut errors = Vec::new();
        for key in keys {
            if self.map.contains_key(key) { continue; }
            match rasterize(&key.path, key.px) {
                Ok(img) => { self.map.insert(key.clone(), Arc::new(img)); }
                Err(e) => errors.push(e),
            }
        }
        errors
    }
}

/// Async rasterizer: worker thread, no pop-in when combined with prewarm
/// of the initially visible set. Requests dedupe while in flight.
pub struct IconLoader {
    tx: Sender<IconKey>,
    rx: Receiver<(IconKey, Result<RgbaImage, String>)>,
    in_flight: HashSet<IconKey>,
}
impl IconLoader {
    pub fn spawn() -> Self {
        let (tx, req_rx) = channel::<IconKey>();
        let (res_tx, rx) = channel();
        std::thread::Builder::new()
            .name("matcha-icon-raster".into())
            .spawn(move || {
                while let Ok(key) = req_rx.recv() {
                    let res = rasterize(&key.path, key.px);
                    if res_tx.send((key, res)).is_err() { break; }
                }
            })
            .expect("spawn icon worker");
        Self { tx, rx, in_flight: HashSet::new() }
    }
    pub fn request(&mut self, cache: &IconCache, key: IconKey) {
        if cache.contains(&key) || self.in_flight.contains(&key) { return; }
        if self.tx.send(key.clone()).is_ok() { self.in_flight.insert(key); }
    }
    /// Fold finished rasters into the cache. Returns (loaded, errors).
    pub fn poll(&mut self, cache: &mut IconCache) -> (usize, Vec<String>) {
        let mut loaded = 0;
        let mut errors = Vec::new();
        while let Ok((key, res)) = self.rx.try_recv() {
            self.in_flight.remove(&key);
            match res {
                Ok(img) => { cache.insert(key, img); loaded += 1; }
                Err(e) => errors.push(e),
            }
        }
        (loaded, errors)
    }
    pub fn in_flight(&self) -> usize { self.in_flight.len() }
}

/// Shelf-pack icon images into one atlas (GPU path). Returns atlas image
/// and per-key uv rects (u, v, w, h in 0..1). 2px padding, linear-safe.
pub fn pack_atlas(
    images: &[(IconKey, Arc<RgbaImage>)],
) -> (RgbaImage, HashMap<IconKey, [f32; 4]>) {
    // Area alone does not guarantee shelf packing fits; retry larger.
    let mut side = 256u32;
    loop {
        if let Some(packed) = try_pack(images, side) { return packed; }
        side *= 2;
        assert!(side <= 8192, "icon atlas exceeds 8192px for {} icons", images.len());
    }
}

fn try_pack(
    images: &[(IconKey, Arc<RgbaImage>)],
    side: u32,
) -> Option<(RgbaImage, HashMap<IconKey, [f32; 4]>)> {
    let pad = 2u32;
    let mut atlas = RgbaImage { w: side, h: side, rgba: vec![0; (side * side * 4) as usize] };
    let mut uvs = HashMap::new();
    let (mut x, mut y, mut row_h) = (pad, pad, 0u32);
    let mut sorted: Vec<_> = images.iter().collect();
    sorted.sort_by_key(|(_, i)| std::cmp::Reverse(i.h));
    for (key, img) in sorted {
        if x + img.w + pad > side { x = pad; y += row_h + pad; row_h = 0; }
        if y + img.h + pad > side || img.w + 2 * pad > side { return None; }
        for row in 0..img.h {
            for col in 0..img.w {
                let src = ((row * img.w + col) * 4) as usize;
                let dst = (((y + row) * side + x + col) * 4) as usize;
                // Premultiply: linear filtering then blends without the
                // dark fringe straight-alpha filtering produces at edges.
                let a = img.rgba[src + 3] as u32;
                for c in 0..3 {
                    atlas.rgba[dst + c] = (img.rgba[src + c] as u32 * a / 255) as u8;
                }
                atlas.rgba[dst + 3] = img.rgba[src + 3];
            }
        }
        uvs.insert(key.clone(), [
            x as f32 / side as f32, y as f32 / side as f32,
            img.w as f32 / side as f32, img.h as f32 / side as f32,
        ]);
        x += img.w + pad;
        row_h = row_h.max(img.h);
    }
    Some((atlas, uvs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn breeze(rel: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets/breeze-fixtures").join(rel)
    }
    fn owned(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets/icons-owned").join(name)
    }

    #[test]
    fn breeze_svg_rasterizes_at_magnification_size() {
        // Dock: ceil(48 * scale * 1.4) = 68/84/101/135.
        for (scale, px) in [(1.0, 68), (1.25, 84), (1.5, 101), (2.0, 135)] {
            assert_eq!((48.0f32 * scale * 1.4).ceil() as u32, px);
            let img = rasterize(&breeze("apps/48/system-file-manager.svg"), px).unwrap();
            assert_eq!((img.w, img.h), (px, px));
            assert!(img.coverage() > 0.25, "file manager coverage {} at {px}px", img.coverage());
        }
    }

    #[test]
    fn charging_bolt_is_transparent_knockout() {
        // Through the real rasterizer: at 100% the fill is opaque,
        // the bolt is opaque, and the gap ring around the bolt is
        // transparent -- the tint pipeline (alpha-only) keeps the
        // bolt readable. At 0% the bolt still draws over empty.
        let alpha_at = |name: &str, ux: f32, uy: f32| -> u8 {
            let img = rasterize(&owned(name), 240).unwrap();
            let x = (ux / 24.0 * 240.0) as u32;
            let y = (uy / 24.0 * 240.0) as u32;
            img.rgba[((y * img.w + x) * 4 + 3) as usize]
        };
        // Fill away from bolt.
        assert!(alpha_at("status-battery-charging-100.svg", 6.0, 12.0) > 200);
        // Bolt body.
        assert!(alpha_at("status-battery-charging-100.svg", 11.4, 12.0) > 200);
        // Knockout gap just left of the bolt's waist.
        assert!(alpha_at("status-battery-charging-100.svg", 9.6, 11.0) < 60,
                "gap alpha {}", alpha_at("status-battery-charging-100.svg", 9.6, 11.0));
        // Empty interior at 0%, bolt still visible.
        assert!(alpha_at("status-battery-charging-0.svg", 6.0, 12.0) < 60);
        assert!(alpha_at("status-battery-charging-0.svg", 11.4, 12.0) > 200);
        // 25% fill ends before mid-body; 75% reaches it.
        assert!(alpha_at("status-battery-charging-25.svg", 8.5, 9.6) < 60);
        assert!(alpha_at("status-battery-charging-75.svg", 12.0, 9.6) > 200);
    }
    #[test]
    fn owned_svg_rasterizes() {
        for name in ["launcher.svg", "settings.svg", "clipboard.svg"] {
            let img = rasterize(&owned(name), 96).unwrap();
            assert!(img.coverage() > 0.15, "{name} coverage {}", img.coverage());
        }
    }

    #[test]
    fn symbolic_tray_icon_has_alpha_shape() {
        let img = rasterize(&breeze("status/22/audio-volume-high-symbolic.svg"), 32).unwrap();
        assert!(img.coverage() > 0.05 && img.coverage() < 0.9);
    }

    #[test]
    fn png_icon_decodes_and_resizes() {
        // Encode a real PNG fixture, then load it through the icon path.
        let dir = std::env::temp_dir().join("matcha-icon-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fixture.png");
        {
            let f = std::fs::File::create(&path).unwrap();
            let mut enc = png::Encoder::new(std::io::BufWriter::new(f), 64, 64);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            let mut data = vec![0u8; 64 * 64 * 4];
            for p in data.chunks_exact_mut(4) { p.copy_from_slice(&[200, 80, 40, 255]); }
            w.write_image_data(&data).unwrap();
        }
        let img = rasterize(&path, 135).unwrap();
        assert_eq!((img.w, img.h), (135, 135));
        let c = ((67 * 135 + 67) * 4) as usize;
        assert!(img.rgba[c] > 180 && img.rgba[c + 3] == 255, "center {:?}", &img.rgba[c..c + 4]);
    }


    #[test]
    fn ico_dib_and_png_entries_decode_real_favicon_shape() {
        // 2x2 32bpp DIB icon: red/green top, blue/transparent bottom.
        let mut dib = Vec::new();
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&2i32.to_le_bytes());
        dib.extend_from_slice(&4i32.to_le_bytes()); // 2 XOR + 2 AND
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&[0u8; 24]);
        // bottom row first (BGRA): blue opaque, black transparent
        dib.extend_from_slice(&[255, 0, 0, 255, 0, 0, 0, 0]);
        // top row: red, green
        dib.extend_from_slice(&[0, 0, 255, 255, 0, 255, 0, 255]);
        dib.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]); // AND mask
        let mut ico = Vec::new();
        ico.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
        ico.extend_from_slice(&[2, 2, 0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&32u16.to_le_bytes());
        ico.extend_from_slice(&(dib.len() as u32).to_le_bytes());
        ico.extend_from_slice(&22u32.to_le_bytes());
        ico.extend_from_slice(&dib);
        let img = decode_ico_bytes(&ico).unwrap();
        assert_eq!((img.w, img.h), (2, 2));
        assert_eq!(&img.rgba[0..4], &[255, 0, 0, 255], "top-left red");
        assert_eq!(&img.rgba[8..12], &[0, 0, 255, 255], "bottom-left blue");
        assert_eq!(img.rgba[15], 0, "bottom-right transparent");
        assert!(decode_image_bytes(b"<html>404</html>").is_err());
        assert!(decode_ico_bytes(&ico[..10]).is_err());
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }
    const JPEG_8X4: &str = concat!(
        "ffd8ffe000104a46494600010100000100010000ffdb0043000201010101010201010102020202020403020202020504",
        "040304060506060605060606070908060709070606080b08090a0a0a0a0a06080b0c0b0a0c090a0a0affdb0043010202",
        "02020202050303050a0706070a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a",
        "0a0a0a0a0a0a0a0a0a0a0a0a0a0affc00011080004000803012200021101031101ffc4001f0000010501010101010100",
        "000000000000000102030405060708090a0bffc400b5100002010303020403050504040000017d010203000411051221",
        "31410613516107227114328191a1082342b1c11552d1f02433627282090a161718191a25262728292a3435363738393a",
        "434445464748494a535455565758595a636465666768696a737475767778797a838485868788898a9293949596979899",
        "9aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7e8e9eaf1",
        "f2f3f4f5f6f7f8f9faffc4001f0100030101010101010101010000000000000102030405060708090a0bffc400b51100",
        "020102040403040705040400010277000102031104052131061241510761711322328108144291a1b1c109233352f015",
        "6272d10a162434e125f11718191a262728292a35363738393a434445464748494a535455565758595a63646566676869",
        "6a737475767778797a82838485868788898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4",
        "c5c6c7c8c9cad2d3d4d5d6d7d8d9dae2e3e4e5e6e7e8e9eaf2f3f4f5f6f7f8f9faffda000c03010002110311003f00f9",
        "8fc49ff2c7fe05fd28a28afec9fa3b7fc99ccb3fee37fea45523e937ff0027c336ff00b81ffa8d44ffd9");
    const WEBP_LOSSY_8X4: &str = concat!(
        "524946465c0000005745425056503820500000007003009d012a0800040000800825a80274ba01f801f8814a03f002bb",
        "ff700013761c8fc000fefd9ebd16277ff6daf5ac85dff5d1247735da6bfff5d13ffdfc8183aabcfe2b7f503075579ffc",
        "4e200000");
    const WEBP_LOSSLESS_8X4: &str =
        "5249464620000000574542505650384c140000002f07c000000f509433711f8576fea342e123fa1f";

    #[test]
    fn jpeg_and_webp_clipboard_images_decode_and_rasterize() {
        // 8x4 fixture: left half red, right half blue.
        let dir = std::env::temp_dir()
            .join(format!("matcha-clip-decode-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, hex) in [
            ("clip.jpg", JPEG_8X4),
            ("clip.webp", WEBP_LOSSY_8X4),
            ("clip-lossless.webp", WEBP_LOSSLESS_8X4),
        ] {
            let bytes = unhex(hex);
            let img = decode_image_bytes(&bytes).unwrap();
            assert_eq!((img.w, img.h), (8, 4), "{name}");
            let left = &img.rgba[0..4];
            let right = &img.rgba[(7 * 4)..(8 * 4)];
            assert!(left[0] > 180 && left[2] < 90 && left[3] == 255,
                    "{name} left {left:?}");
            assert!(right[2] > 180 && right[0] < 90 && right[3] == 255,
                    "{name} right {right:?}");
            // Row thumb / detail preview path: rasterize by extension.
            let path = dir.join(name);
            std::fs::write(&path, &bytes).unwrap();
            let thumb = rasterize(&path, 32).unwrap();
            assert_eq!((thumb.w, thumb.h), (32, 32), "{name}");
            assert!(thumb.coverage() > 0.3, "{name} coverage {}", thumb.coverage());
        }
        // Lossless alpha WebP keeps straight alpha.
        let alpha = decode_webp_bytes(
            &unhex("524946461e000000574542505650384c110000002f03c000100750e45214aa808188e87f0000"),
            MAX_CLIP_DIM, MAX_CLIP_DECODED_BYTES).unwrap();
        assert_eq!((alpha.w, alpha.h), (4, 4));
        assert!((alpha.rgba[3] as i32 - 128).abs() <= 2, "{:?}", &alpha.rgba[0..4]);
        // Limits bite before allocation; junk is an honest error.
        assert!(decode_jpeg_bytes(&unhex(JPEG_8X4), 4, 1024).is_err());
        assert!(decode_webp_bytes(&unhex(WEBP_LOSSY_8X4), 4, 1024).is_err());
        assert!(decode_jpeg_bytes(b"junk", 1024, 1024).is_err());
        assert!(decode_webp_bytes(b"junk", 1024, 1024).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_keyed_by_scale_and_prewarm_no_pop_in() {
        let path = breeze("apps/48/utilities-terminal.svg");
        let keys = vec![IconKey::new(&path, 68), IconKey::new(&path, 135)];
        let mut cache = IconCache::default();
        assert!(cache.get(&keys[0]).is_none());
        let errors = cache.prewarm(&keys);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(cache.len(), 2, "same icon, two scales, two rasters");
        assert!(cache.get(&keys[0]).is_some() && cache.get(&keys[1]).is_some());
        // Missing file: error reported, cache untouched, no panic.
        let bad = IconKey::new("/nonexistent/nope.svg", 48);
        assert_eq!(cache.prewarm(&[bad]).len(), 1);
    }

    #[test]
    fn async_loader_fills_cache() {
        let mut cache = IconCache::default();
        let mut loader = IconLoader::spawn();
        let key = IconKey::new(breeze("apps/48/internet-web-browser.svg"), 84);
        loader.request(&cache, key.clone());
        loader.request(&cache, key.clone()); // deduped in flight
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !cache.contains(&key) {
            loader.poll(&mut cache);
            assert!(std::time::Instant::now() < deadline, "icon worker timed out");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(loader.in_flight(), 0);
    }

    #[test]
    fn atlas_packs_without_overlap() {
        let mut cache = IconCache::default();
        let keys: Vec<_> = ["system-file-manager", "utilities-terminal", "internet-web-browser"]
            .iter().map(|n| IconKey::new(breeze(&format!("apps/48/{n}.svg")), 101)).collect();
        assert!(cache.prewarm(&keys).is_empty());
        let images: Vec<_> = keys.iter()
            .map(|k| (k.clone(), cache.get(k).unwrap())).collect();
        let (atlas, uvs) = pack_atlas(&images);
        assert_eq!(uvs.len(), 3);
        for uv in uvs.values() {
            assert!(uv[0] >= 0.0 && uv[1] >= 0.0 && uv[0] + uv[2] <= 1.0 && uv[1] + uv[3] <= 1.0);
        }
        assert!(atlas.coverage() > 0.05);
    }

    #[test]
    fn atlas_grows_until_shelf_packing_fits() {
        // Regression (Codex review): ten 76px dock rasters at 1.125x
        // overflow a 256px shelf atlas despite fitting by area.
        let img = Arc::new(RgbaImage { w: 76, h: 76, rgba: vec![200; 76 * 76 * 4] });
        let images: Vec<_> = (0..10)
            .map(|i| (IconKey::new(format!("icon{i}.svg"), 76), img.clone())).collect();
        let (atlas, uvs) = pack_atlas(&images);
        assert_eq!(uvs.len(), 10);
        assert!(atlas.w >= 512, "atlas grew to {}", atlas.w);
    }

    #[test]
    fn cache_retain_and_invalidate() {
        let mut cache = IconCache::default();
        let a = IconKey::new(breeze("apps/48/kate.svg"), 68);
        let b = IconKey::new(breeze("apps/48/kate.svg"), 135);
        let c = IconKey::new(breeze("apps/48/ark.svg"), 68);
        assert!(cache.prewarm(&[a.clone(), b.clone(), c.clone()]).is_empty());
        cache.retain(&[a.clone(), c.clone()].into_iter().collect());
        assert_eq!(cache.len(), 2);
        cache.invalidate(&a.path);
        assert_eq!(cache.len(), 1);
        assert!(cache.contains(&c));
    }

    #[test]
    fn decode_png_bytes_rejects_oversized_dimensions_before_alloc() {
        // Construct a valid PNG signature + IHDR claiming 1000x1000 RGBA8
        // with no pixel data (would allocate ~4 MiB if unchecked).
        fn crc32(data: &[u8]) -> u32 {
            let mut c: u32 = 0xffff_ffff;
            for &b in data {
                c ^= b as u32;
                for _ in 0..8 {
                    c = if c & 1 != 0 { (c >> 1) ^ 0xedb8_8320 } else { c >> 1 };
                }
            }
            !c
        }
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]); // PNG signature
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(b"IHDR");
        ihdr.extend_from_slice(&1000u32.to_be_bytes());
        ihdr.extend_from_slice(&1000u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(&ihdr);
        bytes.extend_from_slice(&crc32(&ihdr).to_be_bytes());
        // Minimal 0-byte IDAT so read_info() returns the header cleanly.
        bytes.extend_from_slice(&0u32.to_be_bytes());
        bytes.extend_from_slice(b"IDAT");
        bytes.extend_from_slice(&crc32(b"IDAT").to_be_bytes());

        let err = decode_png_bytes(&bytes).unwrap_err();
        assert!(err.contains("exceed"), "unexpected error: {err}");
    }

    #[test]
    fn filesystem_png_512_decodes_while_inline_rejects_and_oversized_file_rejected() {
        let dir = std::env::temp_dir().join(format!("matcha-icon-512-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("app-512.png");
        let side = 512u32;
        let mut data = vec![0u8; (side * side * 4) as usize];
        for p in data.chunks_exact_mut(4) { p.copy_from_slice(&[40, 160, 120, 255]); }
        {
            let f = std::fs::File::create(&path).unwrap();
            let mut enc = png::Encoder::new(std::io::BufWriter::new(f), side, side);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&data).unwrap();
        }

        // Filesystem icon path accepts legitimate 512x512 installed app icons.
        let img = rasterize(&path, 68).unwrap();
        assert_eq!((img.w, img.h), (68, 68));
        let c = ((34 * 68 + 34) * 4) as usize;
        assert!(img.rgba[c + 1] > 140 && img.rgba[c + 3] == 255, "center {:?}", &img.rgba[c..c + 4]);

        // Inline DBusMenu decoder still rejects the exact same 512x512 PNG bytes.
        let raw = std::fs::read(&path).unwrap();
        let inline_err = decode_png_bytes(&raw).unwrap_err();
        assert!(inline_err.contains("exceed"), "expected inline limit error: {inline_err}");

        // Crafted oversized filesystem PNG header (4096x4096) rejected before allocation.
        fn crc32(data: &[u8]) -> u32 {
            let mut c: u32 = 0xffff_ffff;
            for &b in data {
                c ^= b as u32;
                for _ in 0..8 {
                    c = if c & 1 != 0 { (c >> 1) ^ 0xedb8_8320 } else { c >> 1 };
                }
            }
            !c
        }
        let mut bad = Vec::new();
        bad.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(b"IHDR");
        ihdr.extend_from_slice(&4096u32.to_be_bytes());
        ihdr.extend_from_slice(&4096u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        bad.extend_from_slice(&13u32.to_be_bytes());
        bad.extend_from_slice(&ihdr);
        bad.extend_from_slice(&crc32(&ihdr).to_be_bytes());
        bad.extend_from_slice(&0u32.to_be_bytes());
        bad.extend_from_slice(b"IDAT");
        bad.extend_from_slice(&crc32(b"IDAT").to_be_bytes());
        let bad_path = dir.join("bomb-4096.png");
        std::fs::write(&bad_path, &bad).unwrap();
        let file_err = rasterize(&bad_path, 48).unwrap_err();
        assert!(file_err.contains("exceed"), "expected filesystem limit error: {file_err}");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
