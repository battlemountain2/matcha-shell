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
        Self { font_system, swash: SwashCache::new(), geist_present, maple_present }
    }

    fn family(&self, mono: bool) -> Family<'_> {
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
            .family(self.family(item.mono))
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
        }
    }

    /// CPU glyph-atlas draw: rasterize each shaped glyph via swash and
    /// alpha-composite into `img` (RGBA8) at physical coordinates.
    /// This is the reference path glyphon mirrors on GPU.
    pub fn draw_cpu(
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
                let color = item.color;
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
                        // Treat as mask at 1/3 width resolution fallback:
                        // data is RGB triplets; use max channel as alpha.
                        for row in 0..ih {
                            for col in 0..iw {
                                let i = ((row * iw + col) * 3) as usize;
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
}
impl FontReport {
    pub fn summary(&self) -> String {
        format!(
            "Geist present={} (matched: {}), Maple Mono present={} (matched: {})",
            self.geist_present, self.ui_matched, self.maple_present, self.mono_matched
        )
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
