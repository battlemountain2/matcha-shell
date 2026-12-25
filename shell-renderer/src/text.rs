//! Real text: cosmic-text shaping + swash glyph rasterization.
//!
//! Geist (UI) and Maple Mono (numbers/clock) are requested by family name
//! from the theme tokens. On machines without them (this VM) cosmic-text
//! falls back through fontconfig to system sans/mono; `font_report`
//! states what actually matched so proofs never claim Geist they lack.
//!
//! Hi-DPI rule: shape and rasterize at physical size (logical * scale).
//! Glyphs are cached by cosmic-text's SwashCache (the CPU glyph atlas);
//! on GPU glyphon owns its atlas but consumes the same shaped buffers.

use crate::{Color, TextItem};
use cosmic_text::{
    Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap,
};

pub struct TextEngine {
    pub font_system: FontSystem,
    pub swash: SwashCache,
    geist_present: bool,
    maple_present: bool,
    emoji_family: Option<&'static str>,
    /// Shaped+rasterized text sprites: hover frames blit, never reshape.
    sprites: std::collections::HashMap<SpriteKey, std::sync::Arc<Sprite>>,
    pub sprite_hits: u64,
    pub sprite_misses: u64,
}

#[derive(PartialEq, Eq, Hash)]
struct SpriteKey {
    text: String,
    w_bits: u32,
    size_bits: u32,
    weight: u16,
    mono: bool,
    emoji: bool,
    color: [u32; 4],
    align: u8,
    scale_bits: u32,
    highlight: Option<String>,
}
struct Sprite {
    w: u32,
    h: u32,
    rgba: Vec<u8>,
    /// Padding around the item origin inside the sprite, physical px.
    pad: i32,
    pad_y: i32,
}

impl Default for TextEngine {
    fn default() -> Self { Self::new() }
}

impl TextEngine {
    pub fn new() -> Self {
        let font_system = FontSystem::new();
        let has = |name: &str| font_system.db().faces()
            .any(|f| f.families.iter().any(|(fam, _)| fam.eq_ignore_ascii_case(name)));
        let (geist_present, maple_present) =
            (has(matcha_theme::FONT_UI), has(matcha_theme::FONT_MONO));
        // Color emoji first (CBDT/COLR strikes are the high-res source:
        // Noto ships a 128px strike, swash downsamples to physical px,
        // so emoji stay crisp at any scale), monochrome Noto Emoji last
        // so a missing color font degrades to outline glyphs, not tofu.
        let emoji_family = ["Noto Color Emoji", "Apple Color Emoji", "Twemoji Mozilla",
                            "Segoe UI Emoji", "JoyPixels", "Noto Emoji"]
            .into_iter()
            .find(|n| has(n));
        Self { font_system, swash: SwashCache::new(), geist_present, maple_present, emoji_family,
               sprites: std::collections::HashMap::new(), sprite_hits: 0, sprite_misses: 0 }
    }

    /// Color-emoji family actually installed, if any (proofs/audit
    /// must never claim color emoji the machine cannot draw).
    pub fn emoji_family(&self) -> Option<&'static str> { self.emoji_family }

    fn family(&self, mono: bool, emoji: bool) -> Family<'_> {
        if emoji {
            if let Some(fam) = self.emoji_family {
                return Family::Name(fam);
            }
        }
        // Locked families by name when installed; generic fallback class
        // otherwise (a missing Maple Mono must fall back to *a* mono, not
        // to sans — cosmic-text does not infer that from the name).
        match (mono, self.maple_present, self.geist_present) {
            (true, true, _) => Family::Name(matcha_theme::FONT_MONO),
            (true, false, _) => Family::Monospace,
            (false, _, true) => Family::Name(matcha_theme::FONT_UI),
            (false, _, false) => Family::SansSerif,
        }
    }

    pub fn attrs(&self, item: &TextItem) -> Attrs<'_> {
        Attrs::new()
            .family(self.family(item.mono, item.emoji))
            .weight(Weight(item.weight))
    }

    /// Shape one run at physical px. Returns the cosmic buffer (glyphon
    /// consumes this directly on GPU) laid out for `item.w * scale` width.
    pub fn shape(&mut self, item: &TextItem, scale: f32) -> Buffer {
        let size = item.size * scale;
        let mut buf = Buffer::new(&mut self.font_system, Metrics::new(size, size * 1.35));
        buf.set_size(Some(item.w * scale), Some(size * 1.6));
        buf.set_wrap(Wrap::None); // single-line labels never wrap onto the next line
        let attrs = self.attrs(item);
        if let Some(q) = item.highlight.as_deref().filter(|s| !s.is_empty()) {
            let mask = fuzzy_match_mask(q, &item.text);
            if mask.iter().any(|&m| m) {
                let hi_color = cosmic_text::Color::rgba(0xB4, 0xD2, 0xB0, (item.color.3 * 255.0) as u8);
                let base_color = cosmic_text::Color::rgba(
                    (item.color.0 * 255.0) as u8,
                    (item.color.1 * 255.0) as u8,
                    (item.color.2 * 255.0) as u8,
                    (item.color.3 * 0.72 * 255.0) as u8,
                );
                let hi_attrs = attrs.clone().color(hi_color).weight(Weight::BOLD);
                let lo_attrs = attrs.clone().color(base_color);
                let mut spans: Vec<(&str, Attrs<'_>)> = Vec::new();
                let mut chars = item.text.char_indices().peekable();
                let mut ci = 0usize;
                let mut run_start = 0usize;
                let mut run_hi = mask.first().copied().unwrap_or(false);
                while let Some((bi, _)) = chars.next() {
                    let is_hi = mask.get(ci).copied().unwrap_or(false);
                    if is_hi != run_hi {
                        spans.push((&item.text[run_start..bi], if run_hi { hi_attrs.clone() } else { lo_attrs.clone() }));
                        run_start = bi;
                        run_hi = is_hi;
                    }
                    ci += 1;
                }
                if run_start < item.text.len() {
                    spans.push((&item.text[run_start..], if run_hi { hi_attrs } else { lo_attrs.clone() }));
                }
                buf.set_rich_text(spans, &lo_attrs, Shaping::Advanced, None);
                buf.shape_until_scroll(&mut self.font_system, false);
                return buf;
            }
        }
        buf.set_text(&item.text, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.font_system, false);
        buf
    }

    /// Shaped width in logical px (for right-alignment and hitboxes).
    pub fn measure(&mut self, item: &TextItem, scale: f32) -> f32 {
        let buf = self.shape(item, scale);
        let w = buf.layout_runs().map(|r| r.line_w).fold(0.0f32, f32::max);
        w / scale
    }

    /// What fontdb actually has: locked families present or fallback.
    pub fn font_report(&mut self) -> FontReport {
        let (geist_present, maple_present) = {
            let db = self.font_system.db();
            let has = |name: &str| db.faces()
                .any(|f| f.families.iter().any(|(fam, _)| fam.eq_ignore_ascii_case(name)));
            (has(matcha_theme::FONT_UI), has(matcha_theme::FONT_MONO))
        };
        // Actual matched family: shape a probe and read the glyph's face.
        let probe = |engine: &mut Self, mono: bool| -> String {
            let item = TextItem::new(0.0, 0.0, 100.0, "Ag09", 14.0, primary());
            let item = if mono { item.mono() } else { item };
            let buf = engine.shape(&item, 1.0);
            let font_id = buf.layout_runs()
                .flat_map(|r| r.glyphs.iter().map(|g| g.font_id)).next();
            match font_id.and_then(|id| engine.font_system.db().face(id)) {
                Some(face) => face.families.first().map(|f| f.0.clone())
                    .unwrap_or_else(|| "(unknown)".into()),
                None => "(none)".into(),
            }
        };
        let ui_matched = probe(self, false);
        let mono_matched = probe(self, true);
        FontReport {
            geist_present,
            maple_present,
            ui_matched,
            mono_matched,
            emoji_family: self.emoji_family.map(str::to_string),
        }
    }

    /// CPU glyph-atlas draw, sprite-cached: first draw shapes and
    /// rasterizes into a sprite, later frames blit it (integer blend,
    /// transparent pixels skipped). Menu bar / tooltip / launcher rows
    /// are static per state, so hover magnification never reshapes.
    pub fn draw_cpu(
        &mut self,
        item: &TextItem,
        scale: f32,
        img_w: u32,
        img_h: u32,
        rgba: &mut [u8],
    ) {
        if item.text.is_empty() { return; }
        let (x_min, y_min, x_max, y_max) =
            crate::text_clip_bounds(item.clip, scale, img_w, img_h);
        if x_min >= x_max || y_min >= y_max { return; }
        let key = SpriteKey {
            text: item.text.clone(),
            w_bits: item.w.to_bits(),
            size_bits: item.size.to_bits(),
            weight: item.weight,
            mono: item.mono,
            emoji: item.emoji,
            color: [item.color.0.to_bits(), item.color.1.to_bits(),
                    item.color.2.to_bits(), item.color.3.to_bits()],
            align: if item.align_right { 2 } else if item.align_center { 1 } else { 0 },
            scale_bits: scale.to_bits(),
            highlight: item.highlight.clone(),
        };
        let sprite = match self.sprites.get(&key) {
            Some(s) => { self.sprite_hits += 1; s.clone() }
            None => {
                self.sprite_misses += 1;
                // Render at a padded origin so glyph overhang is kept,
                // then record the blit offset back to item origin.
                let pad = (item.size * scale).ceil() as i32 + 4;
                let sw = ((item.w * scale).ceil() as i32 + 2 * pad).max(1) as u32;
                let sh = ((item.size * 1.9 * scale).ceil() as i32 + 2 * pad).max(1) as u32;
                let mut buf = vec![0u8; (sw * sh * 4) as usize];
                let shifted = TextItem {
                    x: pad as f32 / scale, y: pad as f32 / scale, clip: None, ..item.clone()
                };
                self.draw_cpu_uncached(&shifted, scale, sw, sh, &mut buf);
                // Crop to alpha bbox: blit scans glyph pixels, not the
                // whole 600px-wide text box of transparency.
                let (mut bx0, mut by0, mut bx1, mut by1) =
                    (sw as i32, sh as i32, 0i32, 0i32);
                for row in 0..sh as i32 {
                    for col in 0..sw as i32 {
                        if buf[((row as u32 * sw + col as u32) * 4 + 3) as usize] > 0 {
                            bx0 = bx0.min(col); by0 = by0.min(row);
                            bx1 = bx1.max(col + 1); by1 = by1.max(row + 1);
                        }
                    }
                }
                let sprite = if bx1 > bx0 && by1 > by0 {
                    let (cw, ch) = ((bx1 - bx0) as u32, (by1 - by0) as u32);
                    let mut cropped = vec![0u8; (cw * ch * 4) as usize];
                    for row in 0..ch {
                        let src = (((by0 as u32 + row) * sw + bx0 as u32) * 4) as usize;
                        let dst = (row * cw * 4) as usize;
                        cropped[dst..dst + (cw * 4) as usize]
                            .copy_from_slice(&buf[src..src + (cw * 4) as usize]);
                    }
                    std::sync::Arc::new(Sprite {
                        w: cw, h: ch, rgba: cropped,
                        pad: pad - bx0, pad_y: pad - by0,
                    })
                } else {
                    std::sync::Arc::new(Sprite { w: 1, h: 1, rgba: vec![0; 4], pad, pad_y: pad })
                };
                if self.sprites.len() >= 1024 { crate::evict_half(&mut self.sprites); }
                self.sprites.insert(key, sprite.clone());
                sprite
            }
        };
        // Blit: straight-alpha sprite over destination, integer math.
        let dx = (item.x * scale).round() as i32 - sprite.pad;
        let dy = (item.y * scale).round() as i32 - sprite.pad_y;
        for row in 0..sprite.h as i32 {
            let y = dy + row;
            if y < y_min || y >= y_max { continue; }
            for col in 0..sprite.w as i32 {
                let x = dx + col;
                if x < x_min || x >= x_max { continue; }
                let si = ((row as u32 * sprite.w + col as u32) * 4) as usize;
                let sa = sprite.rgba[si + 3] as u32;
                if sa == 0 { continue; }
                let di = ((y as u32 * img_w + x as u32) * 4) as usize;
                let da = rgba[di + 3] as u32;
                if da == 0 {
                    rgba[di..di + 4].copy_from_slice(&sprite.rgba[si..si + 4]);
                    continue;
                }
                let out_a = sa + da * (255 - sa) / 255;
                if out_a == 0 { continue; }
                let dst_w = da * (255 - sa) / 255;
                for ch in 0..3 {
                    let s = sprite.rgba[si + ch] as u32;
                    let d = rgba[di + ch] as u32;
                    rgba[di + ch] = ((s * sa + d * dst_w) / out_a).min(255) as u8;
                }
                rgba[di + 3] = out_a.min(255) as u8;
            }
        }
    }

    fn draw_cpu_uncached(
        &mut self,
        item: &TextItem,
        scale: f32,
        img_w: u32,
        img_h: u32,
        rgba: &mut [u8],
    ) {
        let buf = self.shape(item, scale);
        let line_w = buf.layout_runs().map(|r| r.line_w).fold(0.0f32, f32::max);
        let origin_x = if item.align_right {
            (item.x + item.w) * scale - line_w
        } else if item.align_center {
            item.x * scale + (item.w * scale - line_w) / 2.0
        } else {
            item.x * scale
        };
        let origin_y = item.y * scale;
        for run in buf.layout_runs() {
            for glyph in run.glyphs {
                let phys = glyph.physical((origin_x, origin_y + run.line_y), 1.0);
                let Some(image) = self.swash.get_image(&mut self.font_system, phys.cache_key)
                else { continue };
                let (iw, ih) = (image.placement.width as i32, image.placement.height as i32);
                if iw <= 0 || ih <= 0 { continue; }
                let gx = phys.x + image.placement.left;
                let gy = phys.y - image.placement.top;
                let color = glyph.color_opt
                    .map(|c| Color(c.r() as f32 / 255.0, c.g() as f32 / 255.0,
                                   c.b() as f32 / 255.0, c.a() as f32 / 255.0))
                    .unwrap_or(item.color);
                match image.content {
                    cosmic_text::SwashContent::Mask => {
                        for row in 0..ih {
                            for col in 0..iw {
                                let a = image.data[(row * iw + col) as usize] as f32 / 255.0
                                    * color.3;
                                blend(rgba, img_w, img_h, gx + col, gy + row,
                                      color.0, color.1, color.2, a);
                            }
                        }
                    }
                    cosmic_text::SwashContent::Color => {
                        for row in 0..ih {
                            for col in 0..iw {
                                let i = ((row * iw + col) * 4) as usize;
                                let a = image.data[i + 3] as f32 / 255.0 * color.3;
                                blend(rgba, img_w, img_h, gx + col, gy + row,
                                      image.data[i] as f32 / 255.0,
                                      image.data[i + 1] as f32 / 255.0,
                                      image.data[i + 2] as f32 / 255.0, a);
                            }
                        }
                    }
                    cosmic_text::SwashContent::SubpixelMask => {
                        let iw3 = iw / 3;
                        for row in 0..ih {
                            for col in 0..iw3 {
                                let i = ((row * iw + col * 3) as usize).min(image.data.len().saturating_sub(3));
                                if i + 2 >= image.data.len() { break; }
                                let m = image.data[i].max(image.data[i + 1]).max(image.data[i + 2]);
                                let a = m as f32 / 255.0 * color.3;
                                blend(rgba, img_w, img_h, gx + col, gy + row,
                                      color.0, color.1, color.2, a);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct FontReport {
    pub geist_present: bool,
    pub maple_present: bool,
    pub ui_matched: String,
    pub mono_matched: String,
    pub emoji_family: Option<String>,
}
impl FontReport {
    pub fn summary(&self) -> String {
        format!(
            "Geist present={} (matched: {}), Maple Mono present={} (matched: {}), emoji={}",
            self.geist_present, self.ui_matched, self.maple_present, self.mono_matched,
            self.emoji_family.as_deref().unwrap_or("none (tofu risk)")
        )
    }
}

/// Compute a per-character match mask preferring contiguous substring matches,
/// falling back to case-insensitive ordered subsequence matching.
pub fn fuzzy_match_mask(query: &str, text: &str) -> Vec<bool> {
    let tchars: Vec<char> = text.chars().collect();
    let mut mask = vec![false; tchars.len()];
    let q: Vec<char> = query.trim().chars().flat_map(|c| c.to_lowercase()).collect();
    if q.is_empty() || tchars.is_empty() {
        return mask;
    }
    let tl: Vec<char> = tchars.iter().flat_map(|c| c.to_lowercase()).collect();
    // Prefer exact contiguous substring match (matches Raycast visual highlight).
    if tl.len() == tchars.len() && q.len() <= tl.len() {
        for start in 0..=tl.len() - q.len() {
            if tl[start..start + q.len()] == q[..] {
                for m in &mut mask[start..start + q.len()] {
                    *m = true;
                }
                return mask;
            }
        }
    }
    // Ordered subsequence fallback.
    let mut qi = 0usize;
    for (ti, ch) in tchars.iter().enumerate() {
        if qi >= q.len() { break; }
        let lc: Vec<char> = ch.to_lowercase().collect();
        if lc.len() == 1 && lc[0] == q[qi] {
            mask[ti] = true;
            qi += 1;
        }
    }
    if qi == q.len() {
        mask
    } else {
        vec![false; tchars.len()]
    }
}

fn blend(rgba: &mut [u8], w: u32, h: u32, x: i32, y: i32, r: f32, g: f32, b: f32, a: f32) {
    if a <= 0.0 || x < 0 || y < 0 || x >= w as i32 || y >= h as i32 { return; }
    let i = ((y as u32 * w + x as u32) * 4) as usize;
    let da = rgba[i + 3] as f32 / 255.0;
    let out_a = a + da * (1.0 - a);
    if out_a <= 0.0 { return; }
    for (ch, src) in [r, g, b].iter().enumerate() {
        let dst = rgba[i + ch] as f32 / 255.0;
        rgba[i + ch] = (((src * a + dst * da * (1.0 - a)) / out_a) * 255.0).round() as u8;
    }
    rgba[i + 3] = (out_a * 255.0).round() as u8;
}

pub fn primary() -> Color { Color::from_rgba(matcha_theme::DARK.text_primary) }
pub fn secondary() -> Color { Color::from_rgba(matcha_theme::DARK.text_secondary) }

#[cfg(test)]
mod tests {
    use super::*;

    fn item(text: &str, size: f32) -> TextItem {
        TextItem::new(0.0, 0.0, 400.0, text, size, primary())
    }

    #[test]
    fn shaping_measures_real_text() {
        let mut e = TextEngine::new();
        let short = e.measure(&item("Files", 13.0), 1.0);
        let long = e.measure(&item("Files and Folders", 13.0), 1.0);
        assert!(short > 15.0 && long > short * 2.0, "short {short} long {long}");
        // Wider at bigger size, same logical width at 2x shaping.
        assert!(e.measure(&item("Files", 26.0), 1.0) > short * 1.7);
        let at2 = e.measure(&item("Files", 13.0), 2.0);
        assert!((at2 - short).abs() < 2.0, "logical width stable across scale: {short} vs {at2}");
    }

    #[test]
    fn mono_digits_are_tabular_width() {
        let mut e = TextEngine::new();
        let a = e.measure(&item("10:12 PM", 13.0).mono(), 1.0);
        let b = e.measure(&item("11:11 PM", 13.0).mono(), 1.0);
        assert!((a - b).abs() < 1.5, "clock must not jitter: {a} vs {b}");
    }

    #[test]
    fn glyphs_rasterize_to_pixels() {
        let mut e = TextEngine::new();
        let (w, h) = (200u32, 40u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for px in rgba.chunks_exact_mut(4) { px.copy_from_slice(&[30, 30, 30, 255]); }
        e.draw_cpu(&item("Matcha", 16.0), 1.0, w, h, &mut rgba);
        let lit = rgba.chunks_exact(4).filter(|p| p[0] > 120).count();
        assert!(lit > 80, "expected real glyph coverage, got {lit} lit px");
        // Blank string draws nothing.
        let mut blank = vec![30u8; (w * h * 4) as usize];
        e.draw_cpu(&item("", 16.0), 1.0, w, h, &mut blank);
        assert!(blank.chunks_exact(4).all(|p| p[0] == 30));
    }

    #[test]
    fn sprite_cache_hits_and_position_independent() {
        let mut e = TextEngine::new();
        let (w, h) = (300u32, 80u32);
        let mut a = vec![0u8; (w * h * 4) as usize];
        e.draw_cpu(&item("Matcha", 16.0), 1.0, w, h, &mut a);
        assert_eq!(e.sprite_misses, 1);
        let mut b = vec![0u8; (w * h * 4) as usize];
        let mut moved = item("Matcha", 16.0);
        moved.x = 100.0; moved.y = 30.0;
        e.draw_cpu(&moved, 1.0, w, h, &mut b);
        assert_eq!(e.sprite_hits, 1, "same text, new position: cache hit");
        let lit_a = a.chunks_exact(4).filter(|p| p[3] > 0).count();
        let lit_b = b.chunks_exact(4).filter(|p| p[3] > 0).count();
        assert_eq!(lit_a, lit_b, "same glyphs at new position");
        assert!(lit_a > 50);
    }

    #[test]
    fn emoji_rasterizes_in_color_at_2x() {
        let mut e = TextEngine::new();
        if e.emoji_family().is_none() {
            eprintln!("no emoji font here; color emoji test skipped");
            return;
        }
        // High-res path: shape+raster at physical 2x, color strike
        // downsampled. Saturated pixels prove color, not mono/tofu.
        let (w, h) = (160u32, 120u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for px in rgba.chunks_exact_mut(4) { px.copy_from_slice(&[24, 24, 28, 255]); }
        let item = TextItem::new(8.0, 8.0, 60.0, "\u{1F600}", 36.0, primary()).emoji();
        e.draw_cpu(&item, 2.0, w, h, &mut rgba);
        let saturated = rgba.chunks_exact(4).filter(|p| {
            let (mx, mn) = (*p[..3].iter().max().unwrap(), *p[..3].iter().min().unwrap());
            mx - mn > 60
        }).count();
        assert!(saturated > 200, "expected color emoji pixels, got {saturated}");
        // Sprite cache: second draw hits, never reshapes.
        let misses = e.sprite_misses;
        e.draw_cpu(&item, 2.0, w, h, &mut rgba);
        assert_eq!(e.sprite_misses, misses);
    }

    #[test]
    fn font_report_is_honest() {
        let mut e = TextEngine::new();
        let r = e.font_report();
        // Whatever the machine has, a matched family must be named.
        assert!(!r.ui_matched.is_empty() && !r.mono_matched.is_empty(), "{r:?}");
        if !r.geist_present {
            assert!(!r.ui_matched.eq_ignore_ascii_case("Geist"),
                    "must not claim Geist when absent: {r:?}");
        }
    }
}
