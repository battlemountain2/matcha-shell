//! Matcha Shell thin renderer slice: menu bar, dock, launcher.
//!
//! One SDF rounded-rect quad pipeline draws all chrome. The scene builder
//! is pure (logical px, token-driven) so geometry is unit-testable without
//! a GPU; the `gpu` feature renders the same draw list offscreen via wgpu,
//! and the CPU rasterizer mirrors the WGSL SDF math for pixel proofs on
//! machines with no adapter (this VM has no /dev/dri).
//!
//! Locked decisions honored: frosted glass calibrated 0.68 (solid 1.0 toggle),
//! blur 52 is Umbriel's job (we publish blur regions, never blur in wgpu),
//! dock magnification peak 1.4, clear menu bar default, Raycast launcher
//! with subtle Mod+K on first screen only, existing apps keep real/Breeze
//! icons untouched, custom icons only for Matcha-owned surfaces.
//!
//! Text is real shaped text (cosmic-text; glyphon on GPU, swash glyph
//! atlas on CPU), icons are real rasterized SVG/PNG textures (resvg).
//! Geist / Maple Mono are requested by family name; where they are not
//! installed (this VM) cosmic-text falls back to system sans/mono and
//! `text::TextEngine::font_report` says exactly what matched.

use matcha_theme::{dock_scale, DARK, GLASS_OPACITY, MODK_GLASS_OPACITY};
#[cfg(test)]
use matcha_theme::GLASS_ALPHA;


/// Bounded-cache eviction that keeps half the entries instead of
/// clear-all: clearing at the cap caused a reshape/reraster storm on
/// the next frame (emoji grid + settings page easily pass 512 text
/// sprites). Alternating retain is O(n), allocation-free, and keeps
/// the working set warm; exact LRU order is not worth a linked list
/// for glyph sprites.
pub(crate) fn evict_half<K, V>(map: &mut std::collections::HashMap<K, V>) {
    let mut keep = false;
    map.retain(|_, _| { keep = !keep; keep });
}

pub mod scene;
pub mod menu;
pub mod cpu;
pub mod text;
pub mod icons;
#[cfg(feature = "gpu")]
pub mod gpu;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self { Self { x, y, w, h } }
    pub fn right(&self) -> f32 { self.x + self.w }
    pub fn bottom(&self) -> f32 { self.y + self.h }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }
    pub fn inset(&self, d: f32) -> Self {
        Self::new(self.x + d, self.y + d, (self.w - 2.0 * d).max(0.0), (self.h - 2.0 * d).max(0.0))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color(pub f32, pub f32, pub f32, pub f32); // linear-ish sRGB, straight alpha
impl Color {
    pub fn from_rgba(c: matcha_theme::Rgba) -> Self {
        Self(c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0, c.3 as f32 / 255.0)
    }
    pub fn hex(rgb: u32, alpha: f32) -> Self {
        Self(((rgb >> 16) & 0xff) as f32 / 255.0, ((rgb >> 8) & 0xff) as f32 / 255.0,
             (rgb & 0xff) as f32 / 255.0, alpha)
    }
    pub fn with_alpha(self, a: f32) -> Self { Self(self.0, self.1, self.2, a) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuadKind { Glass, Solid, Icon, Dot, Selection, Hairline, TextBar, RingTrack, RingArc, Rim }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    pub rect: Rect,
    pub radius: f32,
    pub color: Color,
    pub kind: QuadKind,
    /// Stroke thickness in logical px for `RingTrack`/`RingArc` (0 for boxes).
    pub thickness: f32,
    /// Arc sweep progress in `0.0..=1.0` for `RingArc` (unused for boxes).
    pub progress: f32,
}
impl Quad {
    pub fn new(rect: Rect, radius: f32, color: Color, kind: QuadKind) -> Self {
        Self { rect, radius: radius.min(rect.w / 2.0).min(rect.h / 2.0), color, kind,
               thickness: 0.0, progress: 0.0 }
    }
    pub fn ring_track(rect: Rect, thickness: f32, color: Color) -> Self {
        Self { rect, radius: 0.0, color, kind: QuadKind::RingTrack,
               thickness: thickness.max(1.0), progress: 1.0 }
    }
    pub fn ring_arc(rect: Rect, thickness: f32, progress: f32, color: Color) -> Self {
        Self { rect, radius: 0.0, color, kind: QuadKind::RingArc,
               thickness: thickness.max(1.0), progress: progress.clamp(0.0, 1.0) }
    }
    /// Hollow rounded-rect hairline rim (zero interior fill, so it never
    /// stacks opacity over translucent glass).
    pub fn rim(rect: Rect, radius: f32, thickness: f32, color: Color) -> Self {
        Self { rect, radius: radius.min(rect.w / 2.0).min(rect.h / 2.0), color,
               kind: QuadKind::Rim, thickness: thickness.max(0.5), progress: 0.0 }
    }
}

/// A surface's full render contract for Umbriel: draw list + blur region +
/// input region. Blur region is the visible glass shape (inset rect approx
/// of the rounded shape), never the full surface, so headroom stays clear.
/// Input region is slab/panel only; transparent headroom is click-through.
/// One shaped-text run in logical px. `size` is logical pt/px; shaping
/// happens at size*scale physical px so hi-DPI text is never upscaled.
#[derive(Clone, Debug, PartialEq)]
pub struct TextItem {
    pub x: f32, pub y: f32, pub w: f32,
    pub text: String,
    pub size: f32,
    pub weight: u16, // 400 regular, 500 medium, 600 semibold
    pub mono: bool,  // Maple Mono (numbers/clock) vs Geist UI
    pub emoji: bool, // Prefer color emoji font family when installed
    pub color: Color,
    pub align_right: bool,
    pub align_center: bool,
    /// Optional logical-px clip rect honored on both CPU and GPU backends.
    pub clip: Option<Rect>,
    /// Optional search query whose fuzzy-matched characters render highlighted.
    pub highlight: Option<String>,
}
impl TextItem {
    pub fn new(x: f32, y: f32, w: f32, text: &str, size: f32, color: Color) -> Self {
        Self { x, y, w, text: text.to_string(), size, weight: 400, mono: false,
               emoji: false, color, align_right: false, align_center: false,
               clip: None, highlight: None }
    }
    pub fn weight(mut self, w: u16) -> Self { self.weight = w; self }
    pub fn mono(mut self) -> Self { self.mono = true; self }
    pub fn emoji(mut self) -> Self { self.emoji = true; self }
    pub fn right(mut self) -> Self { self.align_right = true; self }
    pub fn center(mut self) -> Self { self.align_center = true; self }
    pub fn clip(mut self, r: Rect) -> Self { self.clip = Some(r); self }
    pub fn highlight(mut self, q: &str) -> Self {
        let q = q.trim();
        if !q.is_empty() { self.highlight = Some(q.to_string()); }
        self
    }
}

/// One icon texture quad. `path` is the real icon file (Breeze SVG for
/// existing apps, Matcha-owned SVG for shell surfaces, or PNG), or a
/// synthetic cache key pre-seeded into `IconCache` by the caller (e.g.
/// SNI tray pixmaps — see `scene::BarIcon::Pixmap`).
/// `tint` recolors monochrome symbolic icons (tray) by alpha; full-color
/// app icons and pixmaps are never tinted. `opacity` multiplies the drawn
/// alpha (0.0..=1.0; passive tray items use 0.55). Raster size is
/// derived, never stored: ceil(logical * scale * headroom), headroom 1.4
/// for the dock so the magnified peak is a downsample, never an upscale.
#[derive(Clone, Debug, PartialEq)]
pub struct IconItem {
    pub rect: Rect,
    pub path: std::path::PathBuf,
    pub tint: Option<Color>,
    pub headroom: f32,
    pub opacity: f32,
    /// Logical size the raster is keyed on (dock: rest 48, not the
    /// animated magnified size, so magnification never re-rasterizes).
    pub raster_logical: f32,
    /// Painter layer within icons: higher draws later (tray overlay
    /// badges sit on top of their app icon despite being smaller).
    pub z: i32,
}
impl IconItem {
    pub fn new(rect: Rect, path: impl Into<std::path::PathBuf>) -> Self {
        Self { rect, path: path.into(), tint: None, headroom: 1.0, opacity: 1.0,
               raster_logical: rect.w.max(rect.h), z: 0 }
    }
    pub fn tinted(mut self, c: Color) -> Self { self.tint = Some(c); self }
    pub fn headroom(mut self, h: f32) -> Self { self.headroom = h; self }
    pub fn opacity(mut self, o: f32) -> Self { self.opacity = o.clamp(0.0, 1.0); self }
    pub fn z(mut self, z: i32) -> Self { self.z = z; self }
    /// Physical raster px for this icon at fractional `scale`.
    pub fn raster_px(&self, scale: f32) -> u32 {
        (self.raster_logical * scale * self.headroom).ceil().max(1.0) as u32
    }
}

/// Painter order for icons, shared by CPU and GPU paths (they must
/// never disagree): `z` ascending first (tray overlay badge z=1
/// draws over its app icon despite being smaller), then width
/// ascending so the magnified dock icon wins overlaps. Stable, so
/// equal z+width keeps scene order.
pub fn icon_draw_order(icons: &[IconItem]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..icons.len()).collect();
    order.sort_by(|&a, &b| {
        icons[a].z.cmp(&icons[b].z).then_with(|| {
            icons[a].rect.w.partial_cmp(&icons[b].rect.w)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    order
}

#[derive(Clone, Debug, Default)]
pub struct Surface {
    pub logical_size: (f32, f32),
    pub quads: Vec<Quad>,
    pub texts: Vec<TextItem>,
    pub icons: Vec<IconItem>,
    pub blur_regions: Vec<Rect>,
    pub input_regions: Vec<Rect>,
    pub exclusive_zone: i32,
    /// Layered overlay surfaces (e.g. Mod+K floating glass panel) rendered
    /// in their own painter's-order pass (quads -> icons -> texts) ON TOP of
    /// the base surface so translucent glass reveals underlying rows/icons.
    pub overlays: Vec<Surface>,
}

impl Surface {
    /// Physical buffer size at fractional scale. Round once, snap edges:
    /// buffer = round(logical * scale). Pointer/sigma stay logical.
    /// Translate every draw item (compositing bar/launcher/dock proofs).
    pub fn offset(&mut self, dx: f32, dy: f32) {
        for q in &mut self.quads { q.rect.x += dx; q.rect.y += dy; }
        for t in &mut self.texts {
            t.x += dx;
            t.y += dy;
            if let Some(c) = &mut t.clip {
                c.x += dx;
                c.y += dy;
            }
        }
        for i in &mut self.icons { i.rect.x += dx; i.rect.y += dy; }
        for r in self.blur_regions.iter_mut().chain(self.input_regions.iter_mut()) {
            r.x += dx; r.y += dy;
        }
        for ov in &mut self.overlays {
            ov.offset(dx, dy);
        }
    }
    /// Multiplies opacity across every quad, icon, text, and overlay on this
    /// surface (used for smooth open/close/transition fades).
    pub fn scale_alpha(&mut self, factor: f32) {
        let f = factor.clamp(0.0, 1.0);
        if (f - 1.0).abs() < 1e-4 { return; }
        for q in &mut self.quads { q.color.3 *= f; }
        for t in &mut self.texts { t.color.3 *= f; }
        for i in &mut self.icons { i.opacity *= f; }
        for ov in &mut self.overlays { ov.scale_alpha(f); }
    }
    /// Uniformly scales geometry around `(cx, cy)` (used for spring open/close).
    pub fn scale_about(&mut self, cx: f32, cy: f32, s: f32) {
        if (s - 1.0).abs() < 1e-4 { return; }
        let sr = |r: &mut Rect| {
            r.x = cx + (r.x - cx) * s;
            r.y = cy + (r.y - cy) * s;
            r.w *= s;
            r.h *= s;
        };
        for q in &mut self.quads {
            sr(&mut q.rect);
            q.radius *= s;
            q.thickness *= s;
        }
        for i in &mut self.icons {
            sr(&mut i.rect);
        }
        for t in &mut self.texts {
            t.x = cx + (t.x - cx) * s;
            t.y = cy + (t.y - cy) * s;
            t.w *= s;
            t.size *= s;
            if let Some(c) = &mut t.clip { sr(c); }
        }
        for r in self.blur_regions.iter_mut().chain(self.input_regions.iter_mut()) {
            sr(r);
        }
        for ov in &mut self.overlays {
            ov.scale_about(cx, cy, s);
        }
    }
    pub fn buffer_size(&self, scale: f32) -> (u32, u32) {
        ((self.logical_size.0 * scale).round().max(1.0) as u32,
         (self.logical_size.1 * scale).round().max(1.0) as u32)
    }
}

/// Intersect an optional logical-px clip rect with physical surface bounds
/// `(0, 0, img_w, img_h)`, returning `(left, top, right, bottom)`.
/// Uses `ceil` on left/top and `floor` on right/bottom so zero pixels leak
/// outside `clip`.
pub(crate) fn text_clip_bounds(
    clip: Option<Rect>,
    scale: f32,
    img_w: u32,
    img_h: u32,
) -> (i32, i32, i32, i32) {
    let (mut x0, mut y0, mut x1, mut y1) = (0i32, 0i32, img_w as i32, img_h as i32);
    if let Some(c) = clip {
        x0 = x0.max((c.x * scale).ceil() as i32);
        y0 = y0.max((c.y * scale).ceil() as i32);
        x1 = x1.min((c.right() * scale).floor() as i32);
        y1 = y1.min((c.bottom() * scale).floor() as i32);
    }
    if x1 < x0 { x1 = x0; }
    if y1 < y0 { y1 = y0; }
    (x0, y0, x1, y1)
}

/// Zero idle redraws: surfaces only re-render when marked dirty.
#[derive(Default)]
pub struct FrameScheduler { dirty: bool, pub frames_rendered: u64 }
impl FrameScheduler {
    pub fn mark_dirty(&mut self) { self.dirty = true; }
    pub fn should_render(&self) -> bool { self.dirty }
    pub fn rendered(&mut self) { self.dirty = false; self.frames_rendered += 1; }
}

pub fn glass_color(solid: bool) -> Color {
    let c = Color::from_rgba(DARK.glass_panel);
    if solid { c.with_alpha(1.0) } else { c.with_alpha(GLASS_OPACITY) }
}
pub fn modk_glass_color(solid: bool) -> Color {
    let m = matcha_theme::dark::GLASS_MODK;
    let c = Color(m.0 as f32 / 255.0, m.1 as f32 / 255.0, m.2 as f32 / 255.0, 1.0);
    if solid { c.with_alpha(1.0) } else { c.with_alpha(MODK_GLASS_OPACITY) }
}
pub fn edge_color() -> Color { Color::from_rgba(DARK.glass_edge).with_alpha(0.55) }

/// WGSL for the one pipeline: instanced SDF rounded rects, analytic AA,
/// ordered dither against glass banding. Icons draw next (ICON_SHADER_WGSL,
/// one atlas), then glyphon text, all in one pass, painter's order.
pub const SHADER_WGSL: &str = r#"
struct Uniforms { viewport: vec2<f32>, _pad: vec2<f32> }
@group(0) @binding(0) var<uniform> u: Uniforms;
struct VsIn {
  @location(0) rect: vec4<f32>,   // x, y, w, h logical px
  @location(1) color: vec4<f32>,
  @location(2) radius: f32,
  @location(3) params: vec3<f32>, // mode (0 box, 1 ring track, 2 ring arc), thickness, progress
}
struct VsOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) local: vec2<f32>,
  @location(1) half: vec2<f32>,
  @location(2) color: vec4<f32>,
  @location(3) radius: f32,
  @location(4) params: vec3<f32>,
}
@vertex fn vs_main(in: VsIn, @builtin(vertex_index) vi: u32) -> VsOut {
  var corners = array<vec2<f32>, 6>(
    vec2(0.0,0.0), vec2(1.0,0.0), vec2(0.0,1.0),
    vec2(0.0,1.0), vec2(1.0,0.0), vec2(1.0,1.0));
  let c = corners[vi];
  let px = in.rect.xy + c * in.rect.zw;
  var out: VsOut;
  out.pos = vec4(px / u.viewport * 2.0 - 1.0, 0.0, 1.0);
  out.pos.y = -out.pos.y;
  out.local = (c - 0.5) * in.rect.zw;
  out.half = in.rect.zw * 0.5;
  out.color = in.color;
  out.radius = in.radius;
  out.params = in.params;
  return out;
}
fn sd_round_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
  let q = abs(p) - b + r;
  return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
}
fn sd_ring(p: vec2<f32>, half: vec2<f32>, thickness: f32, progress: f32, is_arc: bool) -> f32 {
  let half_t = thickness * 0.5;
  let r = min(half.x, half.y) - half_t;
  let dist_ring = abs(length(p) - r) - half_t;
  if (!is_arc || progress >= 0.999) {
    return dist_ring;
  }
  if (progress <= 0.001) {
    return 1e5;
  }
  let tau = 6.2831853;
  let sweep = clamp(progress, 0.0, 1.0) * tau;
  var ang = atan2(p.x, -p.y);
  if (ang < 0.0) { ang = ang + tau; }
  if (ang <= sweep) {
    return dist_ring;
  }
  let cap0 = vec2(0.0, -r);
  let cap1 = vec2(sin(sweep) * r, -cos(sweep) * r);
  return min(length(p - cap0), length(p - cap1)) - half_t;
}
fn sd_box_rim(p: vec2<f32>, half: vec2<f32>, radius: f32, thickness: f32) -> f32 {
  let half_t = thickness * 0.5;
  let d = sd_round_box(p, half - vec2(half_t), max(radius - half_t, 0.0));
  return abs(d) - half_t;
}
@fragment fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
  var d: f32;
  if (in.params.x < 0.5) {
    d = sd_round_box(in.local, in.half, in.radius);
  } else if (in.params.x > 2.5) {
    d = sd_box_rim(in.local, in.half, in.radius, in.params.y);
  } else {
    d = sd_ring(in.local, in.half, in.params.y, in.params.z, in.params.x > 1.5);
  }
  let aa = fwidth(d);
  let cover = 1.0 - smoothstep(-aa, aa, d);
  if (cover <= 0.0) { discard; }
  // 4x4 Bayer dither, +-0.5/255: kills banding on frosted glass.
  let bayer = array<f32,16>(0.,8.,2.,10.,12.,4.,14.,6.,3.,11.,1.,9.,15.,7.,13.,5.);
  let idx = u32(in.pos.x) % 4u + (u32(in.pos.y) % 4u) * 4u;
  let dith = (bayer[idx] / 16.0 - 0.5) / 255.0;
  let rgb = in.color.rgb + vec3(dith);
  let a = in.color.a * cover;
  return vec4(rgb * a, a); // premultiplied: Wayland surface contract
}
"#;

/// Textured-quad WGSL for the icon atlas: instanced rect + uv rect + tint.
/// Linear sampler; icons are rasterized at magnification size so sampling
/// is always a downsample (no blurry upscale at the 1.4 dock peak).
pub const ICON_SHADER_WGSL: &str = r#"
struct Uniforms { viewport: vec2<f32>, _pad: vec2<f32> }
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
struct VsIn {
  @location(0) rect: vec4<f32>,
  @location(1) uv: vec4<f32>,
  @location(2) tint: vec4<f32>, // rgb tint, a = 1 tinted / 0 untouched
  @location(3) opacity: f32,    // 0..1 straight alpha multiplier
}
struct VsOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
  @location(1) tint: vec4<f32>,
  @location(2) opacity: f32,
}
@vertex fn vs_main(in: VsIn, @builtin(vertex_index) vi: u32) -> VsOut {
  var corners = array<vec2<f32>, 6>(
    vec2(0.0,0.0), vec2(1.0,0.0), vec2(0.0,1.0),
    vec2(0.0,1.0), vec2(1.0,0.0), vec2(1.0,1.0));
  let c = corners[vi];
  let px = in.rect.xy + c * in.rect.zw;
  var out: VsOut;
  out.pos = vec4(px / u.viewport * 2.0 - 1.0, 0.0, 1.0);
  out.pos.y = -out.pos.y;
  out.uv = in.uv.xy + c * in.uv.zw;
  out.tint = in.tint;
  out.opacity = in.opacity;
  return out;
}
@fragment fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
  let tex = textureSample(atlas, samp, in.uv);
  let op = clamp(in.opacity, 0.0, 1.0);
  if (in.tint.a > 0.5) {
    let a = tex.a * op;
    return vec4(in.tint.rgb * a, a);
  }
  return tex * op; // atlas stores premultiplied RGBA
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn icon_draw_order_z_beats_width() {
        // Tray shape: 18px app icon z=0, 9px overlay badge z=1.
        // Width-only sorting painted the badge first and the app
        // icon covered it on the GPU path.
        let icons = vec![
            IconItem::new(Rect::new(0.0, 0.0, 18.0, 18.0), "app.svg"),
            IconItem::new(Rect::new(10.0, 10.0, 9.0, 9.0), "badge.svg").z(1),
            IconItem::new(Rect::new(30.0, 0.0, 48.0, 48.0), "dock.svg"),
            IconItem::new(Rect::new(90.0, 0.0, 24.0, 24.0), "small.svg"),
        ];
        assert_eq!(icon_draw_order(&icons), vec![0, 3, 2, 1],
                   "z=0 by width ascending, badge last");
    }
    #[test]
    fn locked_tokens_flow_into_glass() {
        // Raycast calibration (polish round): #131417 at 0.62 panel glass, 0.82 Mod+K.
        assert_eq!(GLASS_OPACITY, 0.68);
        assert_eq!(GLASS_ALPHA, 173);
        assert!((glass_color(false).3 - GLASS_OPACITY).abs() < 1e-6);
        assert_eq!(glass_color(true).3, 1.0, "solid toggle");
        assert!((modk_glass_color(false).3 - MODK_GLASS_OPACITY).abs() < 1e-6);
        assert_eq!(modk_glass_color(true).3, 1.0, "solid toggle");
        assert!((dock_scale(0.0) - 1.4).abs() < 1e-6);
    }
    #[test]
    fn fractional_buffer_sizes() {
        let s = Surface { logical_size: (880.0, 72.0), ..Default::default() };
        assert_eq!(s.buffer_size(1.0), (880, 72));
        assert_eq!(s.buffer_size(1.25), (1100, 90));
        assert_eq!(s.buffer_size(1.5), (1320, 108));
        assert_eq!(s.buffer_size(2.0), (1760, 144));
    }
    #[test]
    fn zero_idle_redraws() {
        let mut f = FrameScheduler::default();
        assert!(!f.should_render());
        f.mark_dirty(); assert!(f.should_render());
        f.rendered(); assert!(!f.should_render());
        assert_eq!(f.frames_rendered, 1);
    }
    #[test]
    fn shader_has_sdf_aa_and_dither() {
        assert!(SHADER_WGSL.contains("sd_round_box"));
        assert!(SHADER_WGSL.contains("fwidth"));
        assert!(SHADER_WGSL.contains("bayer"));
    }
}
