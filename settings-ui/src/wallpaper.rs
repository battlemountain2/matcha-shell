//! Wallpaper picker model, Noctalia-shaped: a grid of wallpapers, a
//! palette extracted from the selected one, shell tint applied first,
//! then per-app templates behind their own toggles.
//!
//! Palette extraction is a pure function over pixels ([`extract_palette`])
//! so it is testable without image files. The catalog below carries
//! pre-extracted palettes for the built-in scenes the proof renders;
//! a real front end feeds decoded pixels through the same function.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
    pub fn luminance(&self) -> f32 {
        (0.299 * self.0 as f32 + 0.587 * self.1 as f32 + 0.114 * self.2 as f32) / 255.0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    /// Most common color, the wallpaper's ground.
    pub dominant: Rgb,
    /// One accent picked from the palette, saturation/lightness clamped
    /// so it can carry selection and focus without shouting.
    pub accent: Rgb,
    /// Five swatches, most common first.
    pub swatches: [Rgb; 5],
    /// Glass tint for dark surfaces: dominant pulled toward near-black.
    pub tint_dark: Rgb,
    /// Glass tint for light surfaces: dominant pulled toward warm white.
    pub tint_light: Rgb,
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Rgb(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

/// (hue 0..360, saturation 0..1, lightness 0..1)
fn to_hsl(c: Rgb) -> (f32, f32, f32) {
    let (r, g, b) = (c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < f32::EPSILON {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        60.0 * (((g - b) / d) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (if h < 0.0 { h + 360.0 } else { h }, s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> Rgb {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h {
        h if h < 60.0 => (c, x, 0.0),
        h if h < 120.0 => (x, c, 0.0),
        h if h < 180.0 => (0.0, c, x),
        h if h < 240.0 => (0.0, x, c),
        h if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Rgb(
        ((r + m) * 255.0).round() as u8,
        ((g + m) * 255.0).round() as u8,
        ((b + m) * 255.0).round() as u8,
    )
}

/// Clamp a candidate accent into the usable band: saturation 0.25..0.55,
/// lightness 0.45..0.68. Hue is the wallpaper's, untouched.
pub fn clamp_accent(c: Rgb) -> Rgb {
    let (h, s, l) = to_hsl(c);
    // Clamp inside the band so RGB rounding cannot push it back out.
    from_hsl(h, s.clamp(0.26, 0.54), l.clamp(0.46, 0.67))
}

fn palette_from_swatches(swatches: [Rgb; 5]) -> Palette {
    let dominant = swatches[0];
    // Accent: the most saturated swatch that is not near-grey, clamped.
    // Falls back to the dominant so a grey wallpaper still tints calmly.
    let accent_src = swatches
        .iter()
        .copied()
        .max_by(|a, b| {
            to_hsl(*a)
                .1
                .partial_cmp(&to_hsl(*b).1)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .unwrap_or(dominant);
    Palette {
        dominant,
        accent: clamp_accent(accent_src),
        swatches,
        tint_dark: mix(dominant, Rgb(0x14, 0x15, 0x17), 0.78),
        tint_light: mix(dominant, Rgb(0xF4, 0xF2, 0xEC), 0.82),
    }
}

/// Extract a palette from raw pixels: 4-bit-per-channel buckets, averaged,
/// ranked by coverage, near-duplicates merged. Empty input returns the
/// matcha default palette rather than failing.
pub fn extract_palette(pixels: &[Rgb]) -> Palette {
    if pixels.is_empty() {
        return palette_from_swatches([
            Rgb(0x2E, 0x3A, 0x30),
            Rgb(0x4E, 0x7A, 0x52),
            Rgb(0x9D, 0xB8, 0x9A),
            Rgb(0x1E, 0x1F, 0x23),
            Rgb(0xD8, 0xD2, 0xC4),
        ]);
    }
    // bucket index -> (count, sum r, sum g, sum b)
    let mut buckets = std::collections::HashMap::<u16, (u64, u64, u64, u64)>::new();
    for p in pixels {
        let key = ((p.0 as u16 >> 4) << 8) | ((p.1 as u16 >> 4) << 4) | (p.2 as u16 >> 4);
        let e = buckets.entry(key).or_default();
        e.0 += 1;
        e.1 += p.0 as u64;
        e.2 += p.1 as u64;
        e.3 += p.2 as u64;
    }
    let mut ranked: Vec<(u64, Rgb)> = buckets
        .into_values()
        .map(|(n, r, g, b)| (n, Rgb((r / n) as u8, (g / n) as u8, (b / n) as u8)))
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0));

    let mut swatches: Vec<Rgb> = Vec::new();
    for (_, color) in &ranked {
        let too_close = swatches.iter().any(|s: &Rgb| {
            let d = |x: u8, y: u8| (x as i32 - y as i32).abs();
            d(s.0, color.0) + d(s.1, color.1) + d(s.2, color.2) < 36
        });
        if !too_close {
            swatches.push(*color);
        }
        if swatches.len() == 5 {
            break;
        }
    }
    while swatches.len() < 5 {
        swatches.push(*swatches.last().unwrap());
    }
    palette_from_swatches([swatches[0], swatches[1], swatches[2], swatches[3], swatches[4]])
}

#[derive(Clone, Copy, Debug)]
pub struct Wallpaper {
    pub id: &'static str,
    pub name: &'static str,
    /// Scene gradient stops for the proof renderer (sky top, horizon).
    pub sky: (Rgb, Rgb),
    /// Ridge silhouettes, far to near.
    pub ridges: [Rgb; 3],
    /// Palette as extracted from the scene.
    pub swatches: [Rgb; 5],
}

impl Wallpaper {
    pub fn palette(&self) -> Palette {
        palette_from_swatches(self.swatches)
    }
    pub fn is_dark(&self) -> bool {
        self.sky.0.luminance() < 0.45
    }
}

/// Built-in calm scenes. If glass only reads on a loud wallpaper, the
/// recipe is wrong, so none of these shout.
pub const WALLPAPERS: &[Wallpaper] = &[
    Wallpaper {
        id: "matcha-dusk",
        name: "Matcha Dusk",
        sky: (Rgb(0x1C, 0x2B, 0x26), Rgb(0x7A, 0x9A, 0x7E)),
        ridges: [Rgb(0x3E, 0x5C, 0x4A), Rgb(0x2A, 0x42, 0x34), Rgb(0x16, 0x26, 0x1E)],
        swatches: [
            Rgb(0x2A, 0x42, 0x34), Rgb(0x7A, 0x9A, 0x7E), Rgb(0x16, 0x26, 0x1E),
            Rgb(0x9D, 0xB8, 0x9A), Rgb(0xD8, 0xD2, 0xC4),
        ],
    },
    Wallpaper {
        id: "plum-night",
        name: "Plum Night",
        sky: (Rgb(0x1E, 0x1A, 0x2E), Rgb(0x6E, 0x5A, 0x8E)),
        ridges: [Rgb(0x44, 0x3A, 0x5E), Rgb(0x2E, 0x26, 0x44), Rgb(0x18, 0x14, 0x28)],
        swatches: [
            Rgb(0x2E, 0x26, 0x44), Rgb(0x6E, 0x5A, 0x8E), Rgb(0x18, 0x14, 0x28),
            Rgb(0xB4, 0xA6, 0xE0), Rgb(0xE2, 0xDC, 0xEC),
        ],
    },
    Wallpaper {
        id: "sandstone",
        name: "Sandstone",
        sky: (Rgb(0xE8, 0xD8, 0xBE), Rgb(0xC9, 0x9A, 0x6E)),
        ridges: [Rgb(0xB8, 0x8A, 0x62), Rgb(0x96, 0x6E, 0x4E), Rgb(0x6E, 0x4E, 0x36)],
        swatches: [
            Rgb(0xC9, 0x9A, 0x6E), Rgb(0xE8, 0xD8, 0xBE), Rgb(0x96, 0x6E, 0x4E),
            Rgb(0x6E, 0x4E, 0x36), Rgb(0xF2, 0xE8, 0xD8),
        ],
    },
    Wallpaper {
        id: "slate-rain",
        name: "Slate Rain",
        sky: (Rgb(0x2A, 0x33, 0x3E), Rgb(0x7E, 0x90, 0xA4)),
        ridges: [Rgb(0x4A, 0x5A, 0x6E), Rgb(0x33, 0x42, 0x52), Rgb(0x1C, 0x26, 0x32)],
        swatches: [
            Rgb(0x33, 0x42, 0x52), Rgb(0x7E, 0x90, 0xA4), Rgb(0x1C, 0x26, 0x32),
            Rgb(0xA8, 0xBE, 0xD4), Rgb(0xDC, 0xE4, 0xEC),
        ],
    },
    Wallpaper {
        id: "ember-field",
        name: "Ember Field",
        sky: (Rgb(0x33, 0x20, 0x1C), Rgb(0xB8, 0x6E, 0x4A)),
        ridges: [Rgb(0x6E, 0x42, 0x30), Rgb(0x4A, 0x2E, 0x24), Rgb(0x28, 0x1A, 0x14)],
        swatches: [
            Rgb(0x4A, 0x2E, 0x24), Rgb(0xB8, 0x6E, 0x4A), Rgb(0x28, 0x1A, 0x14),
            Rgb(0xE0, 0xA8, 0x7E), Rgb(0xEC, 0xDC, 0xCC),
        ],
    },
    Wallpaper {
        id: "first-light",
        name: "First Light",
        sky: (Rgb(0xD8, 0xE4, 0xDC), Rgb(0x9D, 0xB8, 0x9A)),
        ridges: [Rgb(0x7A, 0x9A, 0x7E), Rgb(0x5C, 0x7D, 0x5C), Rgb(0x3E, 0x5C, 0x42)],
        swatches: [
            Rgb(0x9D, 0xB8, 0x9A), Rgb(0xD8, 0xE4, 0xDC), Rgb(0x5C, 0x7D, 0x5C),
            Rgb(0x3E, 0x5C, 0x42), Rgb(0xF2, 0xF0, 0xE8),
        ],
    },
];

pub fn wallpaper(id: &str) -> Option<&'static Wallpaper> {
    WALLPAPERS.iter().find(|w| w.id == id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateApp {
    Files,
    Settings,
    Launcher,
    ControlCenter,
    ArtCraft,
}

impl TemplateApp {
    pub const ALL: [TemplateApp; 5] = [
        TemplateApp::Files,
        TemplateApp::Settings,
        TemplateApp::Launcher,
        TemplateApp::ControlCenter,
        TemplateApp::ArtCraft,
    ];
    pub fn title(&self) -> &'static str {
        match self {
            TemplateApp::Files => "Files",
            TemplateApp::Settings => "Settings",
            TemplateApp::Launcher => "Launcher",
            TemplateApp::ControlCenter => "Control Center",
            TemplateApp::ArtCraft => "ArtCraft",
        }
    }
    pub fn tile(&self) -> &'static str {
        match self {
            TemplateApp::Files => "files",
            TemplateApp::Settings => "settings",
            TemplateApp::Launcher => "launcher",
            TemplateApp::ControlCenter => "control-center",
            TemplateApp::ArtCraft => "artcraft",
        }
    }
    /// Registry control that owns this toggle.
    pub fn control_id(&self) -> &'static str {
        match self {
            TemplateApp::Files => "wallpaper.template.files",
            TemplateApp::Settings => "wallpaper.template.settings",
            TemplateApp::Launcher => "wallpaper.template.launcher",
            TemplateApp::ControlCenter => "wallpaper.template.control_center",
            TemplateApp::ArtCraft => "wallpaper.template.artcraft",
        }
    }
    fn default_on(&self) -> bool {
        // ArtCraft themes stay opaque and opt-in.
        !matches!(self, TemplateApp::ArtCraft)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateStatus {
    Applied,
    Off,
    /// Enabled, but the selected wallpaper is not applied yet.
    Pending,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ApplyStep {
    /// Shell surfaces take the wallpaper tint. Always first by default.
    TintShell { accent: Rgb, tint_dark: Rgb, tint_light: Rgb },
    Template { app: TemplateApp, accent: Rgb },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ApplyPlan {
    pub wallpaper: &'static str,
    pub steps: Vec<ApplyStep>,
}

#[derive(Clone, Debug)]
pub struct Picker {
    pub selected: &'static str,
    pub applied: &'static str,
    /// Locked default: shell tint lands before any app template.
    pub tint_shell_first: bool,
    pub auto_apply_templates: bool,
    templates: [(TemplateApp, bool); 5],
}

impl Default for Picker {
    fn default() -> Self {
        Picker {
            selected: "matcha-dusk",
            applied: "matcha-dusk",
            tint_shell_first: true,
            auto_apply_templates: true,
            templates: TemplateApp::ALL.map(|app| (app, app.default_on())),
        }
    }
}

impl Picker {
    pub fn select(&mut self, id: &'static str) -> bool {
        if wallpaper(id).is_some() {
            self.selected = id;
            true
        } else {
            false
        }
    }

    pub fn selected_wallpaper(&self) -> &'static Wallpaper {
        wallpaper(self.selected).expect("selected id is from the catalog")
    }

    pub fn palette(&self) -> Palette {
        self.selected_wallpaper().palette()
    }

    pub fn template_on(&self, app: TemplateApp) -> bool {
        self.templates.iter().find(|(a, _)| *a == app).map(|(_, on)| *on).unwrap_or(false)
    }

    pub fn set_template(&mut self, app: TemplateApp, on: bool) {
        if let Some(slot) = self.templates.iter_mut().find(|(a, _)| *a == app) {
            slot.1 = on;
        }
    }

    pub fn status(&self, app: TemplateApp) -> TemplateStatus {
        if !self.template_on(app) {
            TemplateStatus::Off
        } else if self.selected == self.applied {
            TemplateStatus::Applied
        } else {
            TemplateStatus::Pending
        }
    }

    pub fn dirty(&self) -> bool {
        self.selected != self.applied
    }

    /// Build the apply plan and mark the selection applied. Order is the
    /// contract: shell tint first (when `tint_shell_first`, the locked
    /// default), then each enabled template in fixed app order. Disabled
    /// templates produce no step. When auto-apply is off, templates are
    /// skipped entirely and only the shell tint lands.
    pub fn apply(&mut self) -> ApplyPlan {
        let palette = self.palette();
        let shell = ApplyStep::TintShell {
            accent: palette.accent,
            tint_dark: palette.tint_dark,
            tint_light: palette.tint_light,
        };
        let template_steps: Vec<ApplyStep> = if self.auto_apply_templates {
            TemplateApp::ALL
                .iter()
                .filter(|app| self.template_on(**app))
                .map(|app| ApplyStep::Template { app: *app, accent: palette.accent })
                .collect()
        } else {
            Vec::new()
        };
        let steps = if self.tint_shell_first {
            let mut v = vec![shell];
            v.extend(template_steps);
            v
        } else {
            let mut v = template_steps;
            v.push(shell);
            v
        };
        self.applied = self.selected;
        ApplyPlan { wallpaper: self.selected, steps }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extraction_finds_dominant_and_clamps_accent() {
        let mut pixels = vec![Rgb(0x2A, 0x42, 0x34); 700];
        pixels.extend(vec![Rgb(0xFF, 0x00, 0x00); 200]); // loud red minority
        pixels.extend(vec![Rgb(0xD8, 0xD2, 0xC4); 100]);
        let p = extract_palette(&pixels);
        assert_eq!(p.dominant, Rgb(0x2A, 0x42, 0x34));
        let (_, s, l) = to_hsl(p.accent);
        assert!((0.25..=0.55).contains(&s), "accent saturation {s}");
        assert!((0.45..=0.68).contains(&l), "accent lightness {l}");
        // Tints pull toward the neutral glass grounds, never past them.
        assert!(p.tint_dark.luminance() < p.dominant.luminance());
        assert!(p.tint_light.luminance() > p.dominant.luminance());
    }

    #[test]
    fn extraction_empty_and_grey_inputs_stay_calm() {
        let p = extract_palette(&[]);
        assert_eq!(p.swatches.len(), 5);
        let grey = extract_palette(&vec![Rgb(0x80, 0x80, 0x80); 50]);
        let (_, s, _) = to_hsl(grey.accent);
        assert!(s <= 0.55);
        assert_eq!(grey.dominant, Rgb(0x80, 0x80, 0x80));
    }

    #[test]
    fn apply_tints_shell_first_then_enabled_templates() {
        let mut picker = Picker::default();
        assert!(picker.tint_shell_first);
        assert!(!picker.template_on(TemplateApp::ArtCraft)); // opt-in
        picker.select("plum-night");
        assert!(picker.dirty());
        assert_eq!(picker.status(TemplateApp::Files), TemplateStatus::Pending);
        assert_eq!(picker.status(TemplateApp::ArtCraft), TemplateStatus::Off);

        let plan = picker.apply();
        assert_eq!(plan.wallpaper, "plum-night");
        assert!(matches!(plan.steps[0], ApplyStep::TintShell { .. }));
        let apps: Vec<_> = plan
            .steps
            .iter()
            .filter_map(|s| match s {
                ApplyStep::Template { app, .. } => Some(*app),
                _ => None,
            })
            .collect();
        assert_eq!(
            apps,
            vec![
                TemplateApp::Files,
                TemplateApp::Settings,
                TemplateApp::Launcher,
                TemplateApp::ControlCenter
            ]
        );
        assert!(!picker.dirty());
        assert_eq!(picker.status(TemplateApp::Files), TemplateStatus::Applied);
    }

    #[test]
    fn template_toggles_and_auto_apply_gate_the_plan() {
        let mut picker = Picker::default();
        picker.set_template(TemplateApp::ArtCraft, true);
        picker.set_template(TemplateApp::Files, false);
        let plan = picker.apply();
        assert_eq!(plan.steps.len(), 1 + 4); // shell + settings/launcher/cc/artcraft

        picker.auto_apply_templates = false;
        let plan = picker.apply();
        assert_eq!(plan.steps.len(), 1);
        assert!(matches!(plan.steps[0], ApplyStep::TintShell { .. }));
    }

    #[test]
    fn catalog_palettes_have_clamped_accents_and_known_tiles() {
        for w in WALLPAPERS {
            let p = w.palette();
            let (_, s, l) = to_hsl(p.accent);
            assert!((0.25..=0.55).contains(&s), "{} sat {s}", w.id);
            assert!((0.45..=0.68).contains(&l), "{} light {l}", w.id);
        }
        for app in TemplateApp::ALL {
            assert!(crate::tiles::tile(app.tile()).is_some());
            assert!(crate::registry::control(app.control_id()).is_some());
        }
        let mut picker = Picker::default();
        assert!(!picker.select("nope"));
        assert_eq!(picker.selected, "matcha-dusk");
    }
}
