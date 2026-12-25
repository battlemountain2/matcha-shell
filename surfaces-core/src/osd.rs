//! On-screen display model: macOS/Noctalia-style level capsule for
//! volume, brightness, keyboard backlight, and mute.
//!
//! The OSD is not a panel: it never takes keyboard focus, never
//! closes the launcher/control center, and auto-hides. Repeated
//! media-key presses coalesce into one capsule whose timer resets
//! (debounce), exactly like macOS. Pure state + geometry constants;
//! the daemon owns the state, shell-ui renders and expires it.

/// Capsule size (logical px), bottom-center above the dock.
/// Geometry contract (panels::osd): 16px outer insets both sides,
/// glyph circle 40px at left inset, text/bar column starts after
/// the circle + 12px gap and ends at the right inset, so left and
/// right air match instead of the old 16-vs-24 mismatch.
pub const OSD_W: f32 = 308.0;
pub const OSD_H: f32 = 68.0;
pub const OSD_PAD_X: f32 = 16.0;
pub const OSD_GLYPH_D: f32 = 40.0;
pub const OSD_TEXT_X: f32 = OSD_PAD_X + OSD_GLYPH_D + 12.0; // 68
pub const OSD_BAR_W: f32 = OSD_W - OSD_TEXT_X - OSD_PAD_X; // 224
/// Bottom margin: clears dock slab (74) + dock margin (10) + air.
pub const OSD_BOTTOM_MARGIN: f32 = 108.0;
/// Visible lifetime after the last update (macOS ~1.5s).
pub const OSD_TTL_MS: u64 = 1500;
/// Level segments in the capsule bar (macOS uses 16 blocks).
pub const OSD_SEGMENTS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OsdKind {
    Volume,
    Muted,
    Brightness,
    Keyboard,
}

impl OsdKind {
    pub fn name(self) -> &'static str {
        match self {
            OsdKind::Volume => "volume",
            OsdKind::Muted => "muted",
            OsdKind::Brightness => "brightness",
            OsdKind::Keyboard => "keyboard",
        }
    }
    pub fn from_name(name: &str) -> Option<OsdKind> {
        match name {
            "volume" => Some(OsdKind::Volume),
            "muted" | "mute" => Some(OsdKind::Muted),
            "brightness" => Some(OsdKind::Brightness),
            "keyboard" => Some(OsdKind::Keyboard),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            OsdKind::Volume => "Volume",
            OsdKind::Muted => "Muted",
            OsdKind::Brightness => "Brightness",
            OsdKind::Keyboard => "Keyboard",
        }
    }
    /// Owned SF-style glyph (shell surface, owned artwork is correct).
    pub fn icon(self, level: f32) -> &'static str {
        match self {
            OsdKind::Volume if level <= 0.0 => "status-volume-mute.svg",
            OsdKind::Volume if level < 0.45 => "status-volume-low.svg",
            OsdKind::Volume => "status-volume.svg",
            OsdKind::Muted => "status-volume-mute.svg",
            OsdKind::Brightness => "cc-display.svg",
            OsdKind::Keyboard => "cc-keyboard.svg",
        }
    }
}

/// One OSD showing. `seq` increments on every update so subscribers
/// can tell a coalesced repeat (reset the hide timer) from a stale
/// snapshot replay (do not resurrect an expired capsule).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OsdState {
    pub kind: OsdKind,
    pub level: f32, // 0.0..=1.0
    pub seq: u64,
}

impl OsdState {
    pub fn new(kind: OsdKind, level: f32, seq: u64) -> Self {
        Self { kind, level: level.clamp(0.0, 1.0), seq }
    }
    /// Status field value: `volume:68:12` (kind:percent:seq).
    pub fn field(self) -> String {
        format!("{}:{}:{}", self.kind.name(),
                (self.level * 100.0).round() as i32, self.seq)
    }
    pub fn parse_field(field: &str) -> Option<OsdState> {
        let mut parts = field.split(':');
        let kind = OsdKind::from_name(parts.next()?)?;
        let pct: f32 = parts.next()?.parse().ok()?;
        let seq: u64 = parts.next()?.parse().ok()?;
        Some(OsdState::new(kind, pct / 100.0, seq))
    }
    /// Filled segments of OSD_SEGMENTS; any nonzero level lights at
    /// least one block so 1% never reads as muted/off.
    pub fn filled_segments(self) -> usize {
        if self.level <= 0.0 || self.kind == OsdKind::Muted {
            return 0;
        }
        ((self.level * OSD_SEGMENTS as f32).round() as usize)
            .clamp(1, OSD_SEGMENTS)
    }
    pub fn percent_label(self) -> String {
        if self.kind == OsdKind::Muted {
            "Muted".into()
        } else {
            format!("{}%", (self.level * 100.0).round() as i32)
        }
    }
}

/// Expiry decision shared by shell-ui tick + tests: visible while
/// `now_ms - shown_ms < OSD_TTL_MS`; a newer seq resets `shown_ms`
/// at the call site (coalesce), never here.
pub fn osd_visible(shown_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(shown_ms) < OSD_TTL_MS
}

/// Resurrect guard: the shell keeps a high-water `seen_seq` for the
/// whole session. A status snapshot carrying an already-seen (or
/// older) seq must never re-show an expired capsule — the daemon
/// keeps reporting the last OSD until it is hidden, so comparing
/// only against the currently-shown capsule resurrects it on the
/// next status event after expiry. Only a strictly newer seq
/// (a fresh media-key press) shows and resets the timer.
pub fn osd_should_show(seen_seq: u64, incoming_seq: u64) -> bool {
    incoming_seq > seen_seq
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_roundtrip_and_segments() {
        let osd = OsdState::new(OsdKind::Volume, 0.68, 12);
        assert_eq!(osd.field(), "volume:68:12");
        assert_eq!(OsdState::parse_field("volume:68:12"), Some(osd));
        assert_eq!(OsdState::parse_field("none"), None);
        assert_eq!(OsdState::parse_field("bogus:1:1"), None);
        assert_eq!(OsdState::new(OsdKind::Brightness, 1.0, 1).filled_segments(), 16);
        assert_eq!(OsdState::new(OsdKind::Brightness, 0.01, 1).filled_segments(), 1);
        assert_eq!(OsdState::new(OsdKind::Volume, 0.0, 1).filled_segments(), 0);
        assert_eq!(OsdState::new(OsdKind::Muted, 0.8, 1).filled_segments(), 0);
        assert_eq!(OsdState::new(OsdKind::Muted, 0.8, 1).percent_label(), "Muted");
        // Level clamps; icon follows level like the menu bar cluster.
        assert_eq!(OsdState::new(OsdKind::Volume, 2.0, 1).level, 1.0);
        assert_eq!(OsdKind::Volume.icon(0.0), "status-volume-mute.svg");
        assert_eq!(OsdKind::Volume.icon(0.3), "status-volume-low.svg");
        assert_eq!(OsdKind::Volume.icon(0.9), "status-volume.svg");
    }

    #[test]
    fn stale_seq_never_resurrects() {
        assert!(osd_should_show(0, 1), "first show");
        assert!(!osd_should_show(5, 5), "same seq replay after expiry");
        assert!(!osd_should_show(5, 3), "older snapshot replay");
        assert!(osd_should_show(5, 6), "fresh press coalesces");
        // Geometry: symmetric outer insets, bar ends at right inset.
        assert_eq!(OSD_TEXT_X + OSD_BAR_W, OSD_W - OSD_PAD_X);
        assert_eq!(OSD_PAD_X + OSD_GLYPH_D + 12.0, OSD_TEXT_X);
    }

    #[test]
    fn expiry_window() {
        assert!(osd_visible(1000, 1000));
        assert!(osd_visible(1000, 1000 + OSD_TTL_MS - 1));
        assert!(!osd_visible(1000, 1000 + OSD_TTL_MS));
        assert!(osd_visible(5000, 1000), "clock skew never hides instantly");
    }
}
