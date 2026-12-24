//! Quick Look panel model: spacebar zoom-from-file.
//!
//! Locked shape (Brayan, 2026-12-23): one Open button naming the
//! default app, at most two quiet secondaries, everything else behind
//! Actions Mod+K. No footer of equal text buttons, no jargon labels
//! ("Show in folder", never "Reveal"), Convert is a generic label with
//! an options popover, never a baked-in "Convert to WAV".
//!
//! Secondary selection is deterministic:
//! - convertible file (audio/image/video): Convert + Show in folder.
//!   Share via LocalSend moves to Mod+K for these kinds.
//! - otherwise, LocalSend present: Share via LocalSend + Show in folder.
//! - LocalSend absent: Show in folder alone. Share is hidden entirely,
//!   never a dead button.
//!
//! Model only: opening, converting, and sharing produce plans with
//! `executed: false`.

use crate::launch::parent_of;
use crate::tokens::QUICKLOOK_ZOOM_MS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Image,
    Audio,
    Video,
    Pdf,
    Text,
    Folder,
    Archive,
    Other,
}

pub fn kind_of(path: &str, is_dir: bool) -> FileKind {
    if is_dir {
        return FileKind::Folder;
    }
    let ext = path
        .rsplit('.')
        .next()
        .filter(|e| *e != path)
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "heic" | "tif" | "tiff" | "svg" => FileKind::Image,
        "flac" | "mp3" | "wav" | "ogg" | "m4a" | "opus" | "aac" => FileKind::Audio,
        "mp4" | "mkv" | "webm" | "mov" => FileKind::Video,
        "pdf" => FileKind::Pdf,
        "txt" | "md" | "rs" | "py" | "json" | "geojson" | "toml" | "csv" => FileKind::Text,
        "zip" | "tar" | "gz" | "xz" | "7z" => FileKind::Archive,
        _ => FileKind::Other,
    }
}

impl FileKind {
    /// Convert only where it is a real workflow for that kind.
    pub fn convertible(self) -> bool {
        matches!(self, FileKind::Audio | FileKind::Image | FileKind::Video)
    }
    /// Audio previews in-panel (waveform, play/scrub); Open still goes
    /// to the default player. The Hermes music player UI stays parked.
    pub fn previews_in_panel(self) -> bool {
        matches!(self, FileKind::Audio | FileKind::Image | FileKind::Video | FileKind::Pdf)
    }
}

// ---------------------------------------------------------------- geometry

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn lerp(&self, other: &Rect, t: f32) -> Rect {
        let t = t.clamp(0.0, 1.0);
        Rect {
            x: self.x + (other.x - self.x) * t,
            y: self.y + (other.y - self.y) * t,
            w: self.w + (other.w - self.w) * t,
            h: self.h + (other.h - self.h) * t,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoomKind {
    /// FLIP zoom growing out of the file's rect. Motion explains origin.
    Zoom,
    /// Reduce-motion: fade in place, no travel, no spring.
    Fade,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomPlan {
    pub from: Rect,
    pub to: Rect,
    pub duration_ms: u32,
    pub kind: ZoomKind,
}

/// Panel size: at most 72% x 80% of the work area, at least a usable
/// card, centered. Media keeps its aspect inside the preview area;
/// the panel chrome (title, footer) is fixed height.
pub fn panel_rect(work_area: Rect, media_aspect: Option<f32>) -> Rect {
    let max_w = work_area.w * 0.72;
    let max_h = work_area.h * 0.80;
    let chrome_h = 132.0;
    let (mut w, mut h) = (max_w.min(1180.0), max_h.min(920.0));
    if let Some(aspect) = media_aspect.filter(|a| *a > 0.0) {
        // Fit preview (w x h-chrome) to aspect, then re-add chrome.
        let preview_h = (w / aspect).min(max_h - chrome_h);
        w = (preview_h * aspect).clamp(520.0, max_w);
        h = (preview_h + chrome_h).clamp(420.0, max_h);
    }
    let (cx, cy) = work_area.center();
    Rect { x: cx - w / 2.0, y: cy - h / 2.0, w, h }
}

pub fn zoom_plan(source: Rect, work_area: Rect, media_aspect: Option<f32>, reduce_motion: bool) -> ZoomPlan {
    let to = panel_rect(work_area, media_aspect);
    if reduce_motion {
        ZoomPlan { from: to, to, duration_ms: 0, kind: ZoomKind::Fade }
    } else {
        ZoomPlan { from: source, to, duration_ms: QUICKLOOK_ZOOM_MS, kind: ZoomKind::Zoom }
    }
}

// ------------------------------------------------------------------ actions

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Secondary {
    Convert,
    ShowInFolder,
    ShareViaLocalSend,
}

impl Secondary {
    pub fn label(self) -> &'static str {
        match self {
            Secondary::Convert => "Convert",
            Secondary::ShowInFolder => "Show in folder",
            Secondary::ShareViaLocalSend => "Share via LocalSend",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelActions {
    /// Exactly one primary, naming the default app. Double-click and
    /// Enter do the same thing; no chooser dialog for the default.
    pub primary: String,
    /// At most two quiet secondaries.
    pub secondaries: Vec<Secondary>,
    /// Everything else, behind Actions Mod+K. Never duplicates a
    /// visible action.
    pub overflow: Vec<&'static str>,
    pub overflow_hint: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuickLookItem {
    pub path: String,
    pub is_dir: bool,
    /// The owning default app, if one is registered.
    pub default_app: Option<String>,
    pub media_aspect: Option<f32>,
}

impl QuickLookItem {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
    pub fn kind(&self) -> FileKind {
        kind_of(&self.path, self.is_dir)
    }
    pub fn parent(&self) -> String {
        parent_of(&self.path)
    }
}

pub fn panel_actions(item: &QuickLookItem, localsend_available: bool) -> PanelActions {
    let kind = item.kind();
    let primary = match (&item.default_app, kind) {
        (Some(app), _) => format!("Open in {app}"),
        (None, FileKind::Folder) => "Open in Files".to_string(),
        (None, _) => "Open".to_string(),
    };
    let secondaries = if kind.convertible() {
        vec![Secondary::Convert, Secondary::ShowInFolder]
    } else if localsend_available && kind != FileKind::Folder {
        vec![Secondary::ShareViaLocalSend, Secondary::ShowInFolder]
    } else {
        vec![Secondary::ShowInFolder]
    };
    let mut overflow = vec!["Open with\u{2026}"];
    if localsend_available && !secondaries.contains(&Secondary::ShareViaLocalSend) {
        overflow.push("Share via LocalSend");
    }
    overflow.extend(["Copy path", "Pin to Favorites", "Tags\u{2026}", "Rename\u{2026}"]);
    if kind != FileKind::Folder {
        overflow.push("Move to Trash");
    }
    PanelActions { primary, secondaries, overflow, overflow_hint: "Mod+K" }
}

// ------------------------------------------------------------------ convert

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertOption {
    pub format: &'static str,
    pub label: &'static str,
    pub note: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertPopover {
    /// Always the generic label. The target lives in the options.
    pub label: &'static str,
    pub options: Vec<ConvertOption>,
}

/// Options for the Convert popover, excluding the source format.
/// Empty for non-convertible kinds (the button is not shown either).
pub fn convert_popover(item: &QuickLookItem) -> ConvertPopover {
    let ext = item
        .path
        .rsplit('.')
        .next()
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let all: &[ConvertOption] = match item.kind() {
        FileKind::Audio => &[
            ConvertOption { format: "wav", label: "WAV", note: "Uncompressed" },
            ConvertOption { format: "flac", label: "FLAC", note: "Lossless, smaller" },
            ConvertOption { format: "mp3", label: "MP3", note: "Plays everywhere" },
            ConvertOption { format: "opus", label: "Opus", note: "Small, modern" },
        ],
        FileKind::Image => &[
            ConvertOption { format: "png", label: "PNG", note: "Lossless" },
            ConvertOption { format: "jpg", label: "JPEG", note: "Smaller photo" },
            ConvertOption { format: "webp", label: "WebP", note: "Small, web-ready" },
        ],
        FileKind::Video => &[
            ConvertOption { format: "mp4", label: "MP4", note: "Plays everywhere" },
            ConvertOption { format: "webm", label: "WebM", note: "Small, web-ready" },
        ],
        _ => &[],
    };
    let options = all
        .iter()
        .filter(|o| o.format != ext && !(o.format == "jpg" && ext == "jpeg"))
        .cloned()
        .collect();
    ConvertPopover { label: "Convert", options }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertPlan {
    pub source: String,
    /// Same folder, same stem, new extension. Original is kept.
    pub output: String,
    pub format: &'static str,
    pub keep_original: bool,
    pub executed: bool,
}

pub fn plan_convert(item: &QuickLookItem, option: &ConvertOption) -> ConvertPlan {
    let parent = item.parent();
    let stem = item.name().rsplit_once('.').map(|(s, _)| s).unwrap_or(item.name());
    ConvertPlan {
        source: item.path.clone(),
        output: format!("{parent}/{stem}.{}", option.format),
        format: option.format,
        keep_original: true,
        executed: false,
    }
}

// ------------------------------------------------------------- state machine

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelState {
    Closed,
    Opening,
    Open,
    Closing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Space,
    Escape,
    ArrowRight,
    ArrowLeft,
    Enter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyEffect {
    OpenPanel,
    ClosePanel,
    NextItem,
    PreviousItem,
    OpenPrimary,
    Ignored,
}

/// Space toggles, Esc closes, arrows move through the folder without
/// re-zooming (content swaps in the open panel), Enter is the primary
/// Open. Closing zooms back to the file rect, which the caller updates
/// if arrow navigation moved the selection.
pub fn key_effect(state: PanelState, key: Key) -> (PanelState, KeyEffect) {
    match (state, key) {
        (PanelState::Closed, Key::Space) => (PanelState::Opening, KeyEffect::OpenPanel),
        (PanelState::Open, Key::Space) | (PanelState::Open, Key::Escape) => {
            (PanelState::Closing, KeyEffect::ClosePanel)
        }
        (PanelState::Open, Key::ArrowRight) => (PanelState::Open, KeyEffect::NextItem),
        (PanelState::Open, Key::ArrowLeft) => (PanelState::Open, KeyEffect::PreviousItem),
        (PanelState::Open, Key::Enter) => (PanelState::Closing, KeyEffect::OpenPrimary),
        (state, _) => (state, KeyEffect::Ignored),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str, app: Option<&str>) -> QuickLookItem {
        QuickLookItem {
            path: path.into(),
            is_dir: false,
            default_app: app.map(str::to_string),
            media_aspect: None,
        }
    }

    #[test]
    fn one_open_plus_two_quiet_secondaries_convertible() {
        let audio = item("/home/bry/Music/demo.flac", Some("Music"));
        let actions = panel_actions(&audio, true);
        assert_eq!(actions.primary, "Open in Music");
        assert_eq!(actions.secondaries, [Secondary::Convert, Secondary::ShowInFolder]);
        assert_eq!(actions.overflow_hint, "Mod+K");
        // Share is still reachable, in the overflow, exactly once.
        assert_eq!(actions.overflow.iter().filter(|a| **a == "Share via LocalSend").count(), 1);
    }

    #[test]
    fn share_is_secondary_when_no_convert_and_hidden_when_absent() {
        let pdf = item("/home/bry/School/syllabus.pdf", Some("PdfCraft"));
        let actions = panel_actions(&pdf, true);
        assert_eq!(actions.primary, "Open in PdfCraft");
        assert_eq!(
            actions.secondaries,
            [Secondary::ShareViaLocalSend, Secondary::ShowInFolder]
        );
        let actions = panel_actions(&pdf, false);
        assert_eq!(actions.secondaries, [Secondary::ShowInFolder]);
        assert!(!actions.overflow.contains(&"Share via LocalSend"));
    }

    #[test]
    fn secondaries_never_exceed_two_and_never_duplicate_overflow() {
        for path in ["a.flac", "a.png", "a.mp4", "a.pdf", "a.txt", "a.zip", "a.bin"] {
            for localsend in [true, false] {
                let actions = panel_actions(&item(&format!("/x/{path}"), None), localsend);
                assert!(actions.secondaries.len() <= 2, "{path}");
                for secondary in &actions.secondaries {
                    assert!(!actions.overflow.contains(&secondary.label()), "{path}");
                }
                assert!(!actions.overflow.iter().any(|a| a.contains("Reveal")), "{path}");
            }
        }
    }

    #[test]
    fn convert_label_is_generic_and_options_exclude_source_format() {
        let flac = item("/home/bry/Music/demo.flac", Some("Music"));
        let popover = convert_popover(&flac);
        assert_eq!(popover.label, "Convert");
        let formats: Vec<_> = popover.options.iter().map(|o| o.format).collect();
        assert_eq!(formats, ["wav", "mp3", "opus"]);
        let plan = plan_convert(&flac, &popover.options[0]);
        assert_eq!(plan.output, "/home/bry/Music/demo.wav");
        assert!(plan.keep_original);
        assert!(!plan.executed);
        // Non-convertible kinds get no popover options at all.
        assert!(convert_popover(&item("/x/a.pdf", None)).options.is_empty());
    }

    #[test]
    fn zoom_grows_from_file_rect_and_reduce_motion_fades() {
        let source = Rect { x: 400.0, y: 600.0, w: 220.0, h: 32.0 };
        let work = Rect { x: 0.0, y: 0.0, w: 2400.0, h: 1500.0 };
        let plan = zoom_plan(source, work, Some(1.5), false);
        assert_eq!(plan.from, source);
        assert_eq!(plan.kind, ZoomKind::Zoom);
        assert_eq!(plan.duration_ms, 200);
        assert!(plan.to.w <= work.w * 0.72 + 0.5);
        assert!(plan.to.h <= work.h * 0.80 + 0.5);
        assert_eq!(plan.from.lerp(&plan.to, 0.0), source);
        assert_eq!(plan.from.lerp(&plan.to, 1.0), plan.to);

        let reduced = zoom_plan(source, work, Some(1.5), true);
        assert_eq!(reduced.kind, ZoomKind::Fade);
        assert_eq!(reduced.from, reduced.to);
        assert_eq!(reduced.duration_ms, 0);
    }

    #[test]
    fn spacebar_toggles_arrows_swap_without_rezoom() {
        assert_eq!(
            key_effect(PanelState::Closed, Key::Space),
            (PanelState::Opening, KeyEffect::OpenPanel)
        );
        assert_eq!(
            key_effect(PanelState::Open, Key::ArrowRight),
            (PanelState::Open, KeyEffect::NextItem)
        );
        assert_eq!(
            key_effect(PanelState::Open, Key::Space),
            (PanelState::Closing, KeyEffect::ClosePanel)
        );
        assert_eq!(
            key_effect(PanelState::Open, Key::Enter),
            (PanelState::Closing, KeyEffect::OpenPrimary)
        );
        assert_eq!(
            key_effect(PanelState::Closed, Key::ArrowRight),
            (PanelState::Closed, KeyEffect::Ignored)
        );
    }

    #[test]
    fn folder_quicklook_opens_in_files_without_trash_or_share() {
        let folder = QuickLookItem {
            path: "/home/bry/GIS".into(),
            is_dir: true,
            default_app: None,
            media_aspect: None,
        };
        let actions = panel_actions(&folder, true);
        assert_eq!(actions.primary, "Open in Files");
        assert_eq!(actions.secondaries, [Secondary::ShowInFolder]);
        assert!(!actions.overflow.contains(&"Move to Trash"));
    }
}
