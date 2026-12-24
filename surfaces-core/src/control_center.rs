//! Control center: 420px wide, Mac-like but smaller.
//! Tiles: Wi-Fi / Bluetooth / Focus, then Dark / Airplane wide tiles,
//! brightness + volume sliders, sound output row (opens the sound panel).

use crate::geometry::{centered_square, clamp01, columns, Rect};
use crate::tokens::metric;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tile {
    Wifi,
    Bluetooth,
    Focus,
    Dark,
    Airplane,
}

impl Tile {
    pub fn label(&self) -> &'static str {
        match self {
            Tile::Wifi => "Wi-Fi",
            Tile::Bluetooth => "Bluetooth",
            Tile::Focus => "Focus",
            Tile::Dark => "Dark",
            Tile::Airplane => "Airplane",
        }
    }
    pub const ALL: [Tile; 5] = [
        Tile::Wifi, Tile::Bluetooth, Tile::Focus, Tile::Dark, Tile::Airplane,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    ControlCenter,
    Sound,
    Calendar,
    Notifications,
    Overview,
    Closed,
}

#[derive(Clone, Debug)]
pub struct ControlCenter {
    pub wifi: bool,
    pub bluetooth: bool,
    /// Focus == Do Not Disturb. Notifications read this same flag.
    pub focus: bool,
    pub dark: bool,
    pub airplane: bool,
    // Radios remembered when airplane mode cuts them, restored on exit.
    wifi_before_airplane: bool,
    bluetooth_before_airplane: bool,
    pub brightness: f32, // 0..=1
    pub volume: f32,     // 0..=1
    pub muted: bool,
    pub sound_output_name: String,
    pub surface: Surface,
}

impl Default for ControlCenter {
    fn default() -> Self {
        Self {
            wifi: true,
            bluetooth: true,
            focus: false,
            dark: true,
            airplane: false,
            wifi_before_airplane: true,
            bluetooth_before_airplane: true,
            brightness: 0.72,
            volume: 0.55,
            muted: false,
            sound_output_name: "Built-in Output".to_string(),
            surface: Surface::Closed,
        }
    }
}

impl ControlCenter {
    pub fn is_on(&self, tile: Tile) -> bool {
        match tile {
            Tile::Wifi => self.wifi && !self.airplane,
            Tile::Bluetooth => self.bluetooth && !self.airplane,
            Tile::Focus => self.focus,
            Tile::Dark => self.dark,
            Tile::Airplane => self.airplane,
        }
    }

    /// Radio tiles are inert while airplane mode is on (macOS behavior):
    /// tapping them does nothing rather than silently queueing state.
    pub fn tile_enabled(&self, tile: Tile) -> bool {
        !(self.airplane && matches!(tile, Tile::Wifi | Tile::Bluetooth))
    }

    pub fn toggle(&mut self, tile: Tile) {
        if !self.tile_enabled(tile) {
            return;
        }
        match tile {
            Tile::Wifi => self.wifi = !self.wifi,
            Tile::Bluetooth => self.bluetooth = !self.bluetooth,
            Tile::Focus => self.focus = !self.focus,
            Tile::Dark => self.dark = !self.dark,
            Tile::Airplane => {
                if self.airplane {
                    self.airplane = false;
                    self.wifi = self.wifi_before_airplane;
                    self.bluetooth = self.bluetooth_before_airplane;
                } else {
                    self.wifi_before_airplane = self.wifi;
                    self.bluetooth_before_airplane = self.bluetooth;
                    self.airplane = true;
                }
            }
        }
    }

    pub fn set_brightness(&mut self, v: f32) {
        // Floor above zero: a slider drag must never black out the panel
        // the user is dragging in.
        self.brightness = clamp01(v).max(0.05);
    }

    pub fn set_volume(&mut self, v: f32) {
        self.volume = clamp01(v);
        if self.volume > 0.0 {
            self.muted = false;
        }
    }

    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
    }

    pub fn effective_volume(&self) -> f32 {
        if self.muted { 0.0 } else { self.volume }
    }

    pub fn open_sound(&mut self) {
        self.surface = Surface::Sound;
    }
    pub fn back(&mut self) {
        self.surface = Surface::ControlCenter;
    }
    pub fn close(&mut self) {
        self.surface = Surface::Closed;
    }
}

/// Layout: every rect a renderer needs, derived from the locked width.
/// Origin is the panel's top-left; the panel rect itself is included.
#[derive(Clone, Debug)]
pub struct ControlCenterLayout {
    pub panel: Rect,
    pub tiles: Vec<(Tile, Rect)>,
    /// Icon optical box per tile, same order as `tiles`.
    pub tile_icons: Vec<Rect>,
    pub brightness_card: Rect,
    pub brightness_track: Rect,
    pub volume_card: Rect,
    pub volume_track: Rect,
    pub sound_row: Rect,
}

pub const TILE_H: f32 = 82.0;
pub const SLIDER_CARD_H: f32 = 64.0;
pub const SOUND_ROW_H: f32 = 56.0;
pub const ICON_BOX: f32 = 38.0;
const SLIDER_ICON_W: f32 = 44.0;
const SLIDER_VALUE_W: f32 = 48.0;

pub fn layout() -> ControlCenterLayout {
    let (pad, gap) = (metric::PAD, metric::GAP);
    let width = metric::CONTROL_CENTER_WIDTH;
    let inner_w = width - 2.0 * pad;

    let row1 = columns(Rect::new(pad, pad, inner_w, TILE_H), 3, gap);
    let row2_y = pad + TILE_H + gap;
    let row2 = columns(Rect::new(pad, row2_y, inner_w, TILE_H), 2, gap);

    let tiles = vec![
        (Tile::Wifi, row1[0]),
        (Tile::Bluetooth, row1[1]),
        (Tile::Focus, row1[2]),
        (Tile::Dark, row2[0]),
        (Tile::Airplane, row2[1]),
    ];
    let tile_icons = tiles
        .iter()
        .map(|(_, r)| centered_square(*r, ICON_BOX, r.y + 12.0))
        .collect();

    let mut y = row2_y + TILE_H + gap;
    let brightness_card = Rect::new(pad, y, inner_w, SLIDER_CARD_H);
    y += SLIDER_CARD_H + gap;
    let volume_card = Rect::new(pad, y, inner_w, SLIDER_CARD_H);
    y += SLIDER_CARD_H + gap;
    let sound_row = Rect::new(pad, y, inner_w, SOUND_ROW_H);
    let height = y + SOUND_ROW_H + pad;

    let track = |card: Rect| {
        Rect::new(
            card.x + SLIDER_ICON_W,
            card.center_y() - 3.0,
            card.w - SLIDER_ICON_W - SLIDER_VALUE_W,
            6.0,
        )
    };

    ControlCenterLayout {
        panel: Rect::new(0.0, 0.0, width, height),
        tiles,
        tile_icons,
        brightness_track: track(brightness_card),
        brightness_card,
        volume_track: track(volume_card),
        volume_card,
        sound_row,
    }
}

/// Slider fill width for a 0..=1 value; thumb center rides the same math.
pub fn slider_fill(track: Rect, value: f32) -> Rect {
    Rect::new(track.x, track.y, track.w * clamp01(value), track.h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_is_locked_420_wide() {
        let l = layout();
        assert_eq!(l.panel.w, 420.0);
        assert_eq!(l.panel.w, metric::CONTROL_CENTER_WIDTH);
        // 16 + 82 + 12 + 82 + 12 + 64 + 12 + 64 + 12 + 56 + 16
        assert_eq!(l.panel.h, 428.0);
    }

    #[test]
    fn tiles_centered_spaced_and_inside_panel() {
        let l = layout();
        for ((_, r), icon) in l.tiles.iter().zip(&l.tile_icons) {
            assert!((icon.center_x() - r.center_x()).abs() < 0.001, "icon off-center");
            assert!(r.x >= metric::PAD && r.right() <= 420.0 - metric::PAD + 0.001);
            assert_eq!(r.h, TILE_H);
        }
        // Row 1: equal thirds, exact 12px gaps, flush with inner edges.
        let r: Vec<Rect> = l.tiles.iter().map(|t| t.1).collect();
        assert_eq!(r[0].x, 16.0);
        assert!((r[2].right() - 404.0).abs() < 0.001);
        assert!((r[1].x - r[0].right() - 12.0).abs() < 0.001);
        assert!((r[2].x - r[1].right() - 12.0).abs() < 0.001);
        assert!((r[0].w - r[1].w).abs() < 0.001 && (r[1].w - r[2].w).abs() < 0.001);
        // Row 2 wide tiles share the same outer edges.
        assert_eq!(r[3].x, 16.0);
        assert!((r[4].right() - 404.0).abs() < 0.001);
        // Vertical rhythm: exactly one GAP between stacked sections.
        assert!((r[3].y - r[0].bottom() - 12.0).abs() < 0.001);
        assert!((l.brightness_card.y - r[3].bottom() - 12.0).abs() < 0.001);
        assert!((l.volume_card.y - l.brightness_card.bottom() - 12.0).abs() < 0.001);
        assert!((l.sound_row.y - l.volume_card.bottom() - 12.0).abs() < 0.001);
        assert!((l.panel.h - l.sound_row.bottom() - 16.0).abs() < 0.001);
        // Nothing overlaps.
        let mut rects: Vec<Rect> = r.clone();
        rects.extend([l.brightness_card, l.volume_card, l.sound_row]);
        for i in 0..rects.len() {
            for j in i + 1..rects.len() {
                assert!(!rects[i].overlaps(&rects[j]), "{i} overlaps {j}");
            }
        }
    }

    #[test]
    fn slider_tracks_centered_in_cards() {
        let l = layout();
        assert!((l.brightness_track.center_y() - l.brightness_card.center_y()).abs() < 0.001);
        assert!((l.volume_track.center_y() - l.volume_card.center_y()).abs() < 0.001);
        assert_eq!(slider_fill(l.volume_track, 0.5).w, l.volume_track.w / 2.0);
        assert_eq!(slider_fill(l.volume_track, 2.0).w, l.volume_track.w);
    }

    #[test]
    fn airplane_cuts_and_restores_radios() {
        let mut cc = ControlCenter { wifi: true, bluetooth: false, ..Default::default() };
        cc.toggle(Tile::Airplane);
        assert!(cc.airplane && !cc.is_on(Tile::Wifi) && !cc.is_on(Tile::Bluetooth));
        // Inert while airplane is on.
        cc.toggle(Tile::Wifi);
        cc.toggle(Tile::Bluetooth);
        assert!(cc.wifi && !cc.bluetooth, "underlying radio state must not change");
        cc.toggle(Tile::Airplane);
        assert!(!cc.airplane && cc.is_on(Tile::Wifi) && !cc.is_on(Tile::Bluetooth));
    }

    #[test]
    fn sliders_clamp_and_mute_interlocks() {
        let mut cc = ControlCenter::default();
        cc.set_brightness(0.0);
        assert_eq!(cc.brightness, 0.05);
        cc.set_brightness(9.0);
        assert_eq!(cc.brightness, 1.0);
        cc.toggle_mute();
        assert_eq!(cc.effective_volume(), 0.0);
        cc.set_volume(0.3); // raising volume unmutes
        assert!(!cc.muted && cc.effective_volume() == 0.3);
        cc.set_volume(0.0);
        assert_eq!(cc.effective_volume(), 0.0);
    }

    #[test]
    fn sound_row_opens_and_returns() {
        let mut cc = ControlCenter::default();
        cc.surface = Surface::ControlCenter;
        cc.open_sound();
        assert_eq!(cc.surface, Surface::Sound);
        cc.back();
        assert_eq!(cc.surface, Surface::ControlCenter);
        cc.close();
        assert_eq!(cc.surface, Surface::Closed);
    }
}
