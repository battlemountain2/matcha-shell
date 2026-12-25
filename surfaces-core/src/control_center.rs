//! Control center: 420px wide, Mac-like but smaller.
//! Default tiles (Brayan 2026-12-24): Wi-Fi / Bluetooth / Focus / Dark,
//! media card, Display + Sound sliders, Keyboard + LocalSend pills.
//! Airplane is NOT a main control; it lives in the Edit Controls
//! catalog (`ExtraControl`) with the other addable controls.

use crate::geometry::{clamp01, Rect};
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
    /// Tiles shown by default. Airplane is catalog-only (Edit Controls).
    pub const DEFAULT: [Tile; 4] = [
        Tile::Wifi, Tile::Bluetooth, Tile::Focus, Tile::Dark,
    ];
}

/// Edit Controls catalog: addable controls, none in the default grid.
/// Order is the picker order Brayan asked for 2026-12-24.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExtraControl {
    Airplane, Vpn, NightLight, Screenshot, ScreenRecord, Mic, Camera,
    Location, Accessibility, Overview, Clipboard, ColorPicker, Timer,
    Calculator, Translate, LocalSend, GameMode,
}
impl ExtraControl {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Airplane => "Airplane", Self::Vpn => "VPN",
            Self::NightLight => "Night Light", Self::Screenshot => "Screenshot",
            Self::ScreenRecord => "Screen Record", Self::Mic => "Microphone",
            Self::Camera => "Camera", Self::Location => "Location",
            Self::Accessibility => "Accessibility", Self::Overview => "Overview",
            Self::Clipboard => "Clipboard", Self::ColorPicker => "Color Picker",
            Self::Timer => "Timer", Self::Calculator => "Calculator",
            Self::Translate => "Translate", Self::LocalSend => "LocalSend",
            Self::GameMode => "Game Mode",
        }
    }
    pub fn icon(&self) -> &'static str {
        match self {
            Self::Airplane => "cc-airplane.svg", Self::Vpn => "cc-vpn.svg",
            Self::NightLight => "cc-night-light.svg",
            Self::Screenshot => "cc-screenshot.svg",
            Self::ScreenRecord => "cc-screen-record.svg",
            Self::Mic => "cc-mic.svg", Self::Camera => "cc-camera.svg",
            Self::Location => "cc-location.svg",
            Self::Accessibility => "cc-accessibility.svg",
            Self::Overview => "cc-overview.svg",
            Self::Clipboard => "cc-clipboard.svg",
            Self::ColorPicker => "cc-color-picker.svg",
            Self::Timer => "cc-timer.svg",
            Self::Calculator => "cc-calculator.svg",
            Self::Translate => "cc-translate.svg",
            Self::LocalSend => "cc-localsend.svg",
            Self::GameMode => "cc-game-mode.svg",
        }
    }
    pub const ALL: [ExtraControl; 17] = [
        Self::Airplane, Self::Vpn, Self::NightLight, Self::Screenshot,
        Self::ScreenRecord, Self::Mic, Self::Camera, Self::Location,
        Self::Accessibility, Self::Overview, Self::Clipboard,
        Self::ColorPicker, Self::Timer, Self::Calculator, Self::Translate,
        Self::LocalSend, Self::GameMode,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum NetworkState {
    #[default]
    Unknown,
    WifiConnected,
    /// Wi-Fi radio is on, but not connected to any wireless network.
    WifiDisconnected,
    /// Wired ethernet is connected while Wi-Fi is off/unavailable/disconnected.
    Ethernet,
    /// Wi-Fi radio is off and ethernet is not connected.
    Off,
    /// No Wi-Fi device is available and ethernet is not connected.
    Unavailable,
}

#[derive(Clone, Debug)]
pub struct ControlCenter {
    pub wifi: bool,
    pub network_state: NetworkState,
    pub bluetooth: bool,
    /// Focus == Do Not Disturb. Notifications read this same flag.
    pub focus: bool,
    pub dark: bool,
    pub airplane: bool,
    // Radios remembered when airplane mode cuts them, restored on exit.
    // `None` means no valid captured state (never entered, or capture failed).
    wifi_before_airplane: Option<bool>,
    bluetooth_before_airplane: Option<bool>,
    pub brightness: f32, // 0..=1
    pub brightness_known: bool,
    pub volume: f32,     // 0..=1
    pub volume_known: bool,
    pub muted: bool,
    pub muted_known: bool,
    pub wifi_known: bool,
    pub bluetooth_known: bool,
    pub dark_known: bool,
    pub sound_output_name: String,
    /// Keyboard backlight 0..=1; None = unknown or absent (check `keyboard_state`).
    pub keyboard_backlight: Option<f32>,
    pub keyboard_state: KeyboardState,
    pub localsend_available: bool,
    pub localsend_known: bool,
    /// Whether hardware setters execute live (`Some(true)`), run in dry-run
    /// (`Some(false)`), or have not been reported yet (`None`).
    pub controls_live: Option<bool>,
    pub surface: Surface,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum KeyboardState {
    #[default]
    Unknown,
    /// Probe succeeded and confirmed no `*kbd*` LED exists.
    Absent,
    /// Probe or setter confirmed a keyboard backlight level.
    Known,
}

impl Default for ControlCenter {
    fn default() -> Self {
        Self {
            wifi: true,
            network_state: NetworkState::Unknown,
            bluetooth: true,
            focus: false,
            dark: true,
            airplane: false,
            wifi_before_airplane: None,
            bluetooth_before_airplane: None,
            brightness: 0.72,
            brightness_known: false,
            volume: 0.55,
            volume_known: false,
            muted: false,
            muted_known: false,
            wifi_known: false,
            bluetooth_known: false,
            dark_known: false,
            sound_output_name: "Built-in Output".to_string(),
            keyboard_backlight: None,
            keyboard_state: KeyboardState::Unknown,
            localsend_available: false,
            localsend_known: false,
            controls_live: None,
            surface: Surface::Closed,
        }
    }
}

impl ControlCenter {
    /// Honest subtitle for the Wi-Fi tile so wired ethernet or an
    /// unavailable/unknown/disconnected radio never masquerades as "Connected"
    /// or "On". Wired ethernet persists even when the Wi-Fi radio is off.
    pub fn wifi_subtitle(&self) -> &'static str {
        if self.network_state == NetworkState::Ethernet {
            return "Ethernet";
        }
        if self.airplane {
            return "Off";
        }
        match self.network_state {
            NetworkState::WifiConnected => "Connected",
            NetworkState::WifiDisconnected => "Not connected",
            NetworkState::Ethernet => "Ethernet",
            NetworkState::Off => "Off",
            NetworkState::Unavailable => "Unavailable",
            NetworkState::Unknown => "Unknown",
        }
    }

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
                    if let Some(w) = self.wifi_before_airplane { self.wifi = w; }
                    if let Some(b) = self.bluetooth_before_airplane { self.bluetooth = b; }
                    self.wifi_before_airplane = None;
                    self.bluetooth_before_airplane = None;
                } else {
                    self.wifi_before_airplane = Some(self.wifi);
                    self.bluetooth_before_airplane = Some(self.bluetooth);
                    self.airplane = true;
                }
            }
        }
    }

    pub fn remembered_radios(&self) -> (Option<bool>, Option<bool>) {
        (self.wifi_before_airplane, self.bluetooth_before_airplane)
    }

    pub fn set_remembered_radios(&mut self, wifi_before: Option<bool>, bt_before: Option<bool>) {
        self.wifi_before_airplane = wifi_before;
        self.bluetooth_before_airplane = bt_before;
    }

    pub fn set_airplane_state(
        &mut self,
        on: bool,
        wifi_before: Option<bool>,
        bt_before: Option<bool>,
    ) {
        if on {
            self.wifi_before_airplane = wifi_before;
            self.bluetooth_before_airplane = bt_before;
            self.airplane = true;
        } else {
            self.airplane = false;
            if let Some(w) = wifi_before { self.wifi = w; }
            if let Some(b) = bt_before { self.bluetooth = b; }
            self.wifi_before_airplane = None;
            self.bluetooth_before_airplane = None;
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
    pub media_card: Rect,
    pub keyboard_card: Rect,
    pub localsend_card: Rect,
    pub edit_pill: Rect,
    pub circles: Vec<Rect>,
}

pub const TILE_H: f32 = 82.0;
pub const SLIDER_CARD_H: f32 = 64.0;
pub const SOUND_ROW_H: f32 = 56.0;
pub const ICON_BOX: f32 = 38.0;

pub fn layout() -> ControlCenterLayout {
    // macOS/iOS pill-module grid (Brayan reference 2026-12-24):
    // left radio pills, tall media card right, slider pills, circles.
    let width = metric::CONTROL_CENTER_WIDTH;
    let (pad, gap, col_w, pill_h) = (16.0, 12.0, 188.0, 64.0); // 16+188+12+188+16=420
    let x2 = pad + col_w + gap;
    let tiles = vec![
        (Tile::Wifi, Rect::new(pad, 16.0, col_w, pill_h)),
        (Tile::Bluetooth, Rect::new(pad, 90.0, col_w, pill_h)),
        (Tile::Focus, Rect::new(pad, 164.0, col_w, pill_h)),
        (Tile::Dark, Rect::new(x2, 164.0, col_w, pill_h)),
    ];
    // Icon circle optical box: 48 circle at pill left, glyph inside.
    let tile_icons = tiles.iter().map(|(_, r)| Rect::new(r.x + 11.0, r.y + 11.0, 42.0, 42.0)).collect();
    let media_card = Rect::new(x2, 16.0, col_w, 138.0); // bottom aligns Bluetooth
    let brightness_card = Rect::new(pad, 238.0, width - 32.0, pill_h);
    let volume_card = Rect::new(pad, 312.0, width - 32.0, pill_h);
    let keyboard_card = Rect::new(pad, 386.0, col_w, pill_h);
    let localsend_card = Rect::new(x2, 386.0, col_w, pill_h);
    let sound_row = volume_card;
    // No duplicate circles row (edit/personal/dark/localsend repeated
    // pills above); extras live behind Edit Controls.
    let circles: Vec<Rect> = Vec::new();
    let edit_pill = Rect::new(width / 2.0 - 68.0, 462.0, 136.0, 32.0);
    let track = |card: Rect| Rect::new(card.x + 16.0, card.y + 34.0, card.w - 32.0, 18.0); // slim macOS capsule
    ControlCenterLayout {
        panel: Rect::new(0.0, 0.0, width, 510.0),
        tiles, tile_icons,
        brightness_track: track(brightness_card), brightness_card,
        volume_track: track(volume_card), volume_card,
        sound_row, media_card, keyboard_card, localsend_card, edit_pill, circles,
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
        assert_eq!(l.panel.h, 510.0);
    }

    #[test]
    fn tiles_centered_spaced_and_inside_panel() {
        let l = layout();
        for ((_, r), icon) in l.tiles.iter().zip(&l.tile_icons) {
            assert!((icon.center_y() - r.center_y()).abs() < 0.001);
            assert_eq!(icon.x - r.x, 11.0);
            assert!(r.x >= 16.0 && r.right() <= 404.0);
        }
        assert_eq!(l.media_card.h, 138.0);
        assert!(l.edit_pill.bottom() <= l.panel.h - 16.0);
        for c in &l.circles { assert_eq!(c.w, c.h); }
        // Airplane is Edit-Controls catalog only, never a default tile.
        assert!(!l.tiles.iter().any(|(t, _)| *t == Tile::Airplane));
        assert_eq!(l.tiles.len(), Tile::DEFAULT.len());
        assert!(ExtraControl::ALL.contains(&ExtraControl::Airplane));
        assert_eq!(ExtraControl::ALL.len(), 17);
        assert_eq!(l.localsend_card.y, l.keyboard_card.y);
    }
    #[test]
    fn slider_tracks_centered_in_cards() {
        let l = layout();
        // Capsule track sits in lower half, inset symmetric 16/16.
        assert!(l.brightness_track.center_y() > l.brightness_card.center_y());
        assert!(l.volume_track.center_y() > l.volume_card.center_y());
        assert_eq!(l.brightness_track.x - l.brightness_card.x, 16.0);
        assert_eq!(l.brightness_card.right() - l.brightness_track.right(), 16.0);
        assert_eq!(l.brightness_track.h, 18.0);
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
        assert_eq!(cc.remembered_radios(), (None, None));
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
