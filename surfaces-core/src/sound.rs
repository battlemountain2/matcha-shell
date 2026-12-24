//! Sound switcher / audio devices panel: output + input lists, levels.
//! Device data comes from parsing `pactl` output (pure parser, fixture
//! tested); applying a selection is the daemon's job, not this crate's.

use crate::geometry::{clamp01, Rect};
use crate::tokens::metric;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Output,
    Input,
}

#[derive(Clone, Debug)]
pub struct AudioDevice {
    /// pactl sink/source name, e.g. "alsa_output.pci-0000_00_1f.3.analog-stereo"
    pub id: String,
    pub name: String,
    pub direction: Direction,
    pub volume: f32, // 0..=1 (pactl can exceed 1.0; clamped for display)
    pub muted: bool,
    /// Live input/output level meter, 0..=1. Fed by the daemon; 0 = silent.
    pub level: f32,
    pub is_default: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SoundPanel {
    pub outputs: Vec<AudioDevice>,
    pub inputs: Vec<AudioDevice>,
}

impl SoundPanel {
    pub fn selected_output(&self) -> Option<&AudioDevice> {
        self.outputs.iter().find(|d| d.is_default).or(self.outputs.first())
    }
    pub fn selected_input(&self) -> Option<&AudioDevice> {
        self.inputs.iter().find(|d| d.is_default).or(self.inputs.first())
    }

    /// Mark `id` the default in its direction; clears the previous default.
    /// Returns false for an unknown id (selection unchanged).
    pub fn select(&mut self, direction: Direction, id: &str) -> bool {
        let list = match direction {
            Direction::Output => &mut self.outputs,
            Direction::Input => &mut self.inputs,
        };
        if !list.iter().any(|d| d.id == id) {
            return false;
        }
        for d in list.iter_mut() {
            d.is_default = d.id == id;
        }
        true
    }

    pub fn set_volume(&mut self, direction: Direction, id: &str, v: f32) -> bool {
        let list = match direction {
            Direction::Output => &mut self.outputs,
            Direction::Input => &mut self.inputs,
        };
        match list.iter_mut().find(|d| d.id == id) {
            Some(d) => {
                d.volume = clamp01(v);
                if d.volume > 0.0 {
                    d.muted = false;
                }
                true
            }
            None => false,
        }
    }

    pub fn set_level(&mut self, direction: Direction, id: &str, level: f32) {
        let list = match direction {
            Direction::Output => &mut self.outputs,
            Direction::Input => &mut self.inputs,
        };
        if let Some(d) = list.iter_mut().find(|d| d.id == id) {
            d.level = clamp01(level);
        }
    }
}

/// Parse `pactl list sinks` / `pactl list sources` long output.
/// Only the fields the panel needs; unknown lines ignored, malformed
/// blocks skipped rather than failing the whole list.
pub fn parse_pactl_list(text: &str, direction: Direction, default_id: &str) -> Vec<AudioDevice> {
    let mut devices = Vec::new();
    let mut cur: Option<AudioDevice> = None;
    let flush = |cur: &mut Option<AudioDevice>, devices: &mut Vec<AudioDevice>| {
        if let Some(d) = cur.take() {
            if !d.id.is_empty() {
                devices.push(d);
            }
        }
    };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("Sink #") || line.starts_with("Source #") {
            flush(&mut cur, &mut devices);
            cur = Some(AudioDevice {
                id: String::new(),
                name: String::new(),
                direction,
                volume: 0.0,
                muted: false,
                level: 0.0,
                is_default: false,
            });
            continue;
        }
        let Some(d) = cur.as_mut() else { continue };
        if let Some(v) = line.strip_prefix("Name:") {
            d.id = v.trim().to_string();
            d.is_default = d.id == default_id;
        } else if let Some(v) = line.strip_prefix("Description:") {
            d.name = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("Mute:") {
            d.muted = v.trim() == "yes";
        } else if let Some(v) = line.strip_prefix("Volume:") {
            // "Volume: front-left: 32768 /  50% / -18.06 dB,   front-right: ..."
            if let Some(pct) = v.split('%').next().and_then(|s| s.rsplit('/').next()) {
                if let Ok(n) = pct.trim().parse::<f32>() {
                    d.volume = clamp01(n / 100.0);
                }
            }
        }
    }
    flush(&mut cur, &mut devices);
    for d in &mut devices {
        if d.name.is_empty() {
            d.name = d.id.clone();
        }
        // Monitor sources are loopbacks of outputs, not microphones.
        // (Filtered by caller via is_monitor; kept here for completeness.)
    }
    devices
}

pub fn is_monitor(d: &AudioDevice) -> bool {
    d.direction == Direction::Input && d.id.ends_with(".monitor")
}

pub const ROW_H: f32 = 52.0;
pub const SECTION_HEADER_H: f32 = 28.0;

/// Row rects for one section starting at `top_y` (header included in
/// the returned height via `section_height`).
pub fn section_rows(count: usize, top_y: f32) -> Vec<Rect> {
    (0..count)
        .map(|i| Rect::new(
            metric::PAD,
            top_y + SECTION_HEADER_H + i as f32 * ROW_H,
            metric::SOUND_WIDTH - 2.0 * metric::PAD,
            ROW_H,
        ))
        .collect()
}

pub fn panel_height(outputs: usize, inputs: usize) -> f32 {
    metric::PAD
        + SECTION_HEADER_H + outputs as f32 * ROW_H
        + metric::GAP
        + SECTION_HEADER_H + inputs as f32 * ROW_H
        + metric::PAD
}

#[cfg(test)]
mod tests {
    use super::*;

    const SINKS: &str = "\
Sink #55
\tState: RUNNING
\tName: alsa_output.pci-0000_00_1f.3.analog-stereo
\tDescription: Built-in Audio Analog Stereo
\tMute: no
\tVolume: front-left: 39321 /  60% / -13.29 dB,   front-right: 39321 /  60% / -13.29 dB
Sink #56
\tState: SUSPENDED
\tName: bluez_output.AA_BB_CC_DD_EE_FF.1
\tDescription: AirPods Pro
\tMute: yes
\tVolume: front-left: 65536 / 100% / 0.00 dB
";

    #[test]
    fn parses_pactl_sinks() {
        let devs = parse_pactl_list(
            SINKS,
            Direction::Output,
            "alsa_output.pci-0000_00_1f.3.analog-stereo",
        );
        assert_eq!(devs.len(), 2);
        assert_eq!(devs[0].name, "Built-in Audio Analog Stereo");
        assert!(devs[0].is_default && !devs[0].muted);
        assert!((devs[0].volume - 0.60).abs() < 0.001);
        assert_eq!(devs[1].name, "AirPods Pro");
        assert!(devs[1].muted && !devs[1].is_default);
        assert_eq!(devs[1].volume, 1.0);
    }

    #[test]
    fn parse_tolerates_garbage() {
        assert!(parse_pactl_list("", Direction::Output, "").is_empty());
        assert!(parse_pactl_list("hello\nworld", Direction::Input, "").is_empty());
        // Block without a Name is dropped, not rendered blank.
        assert!(parse_pactl_list("Sink #1\n\tMute: no\n", Direction::Output, "").is_empty());
    }

    #[test]
    fn selection_moves_default() {
        let mut panel = SoundPanel {
            outputs: parse_pactl_list(SINKS, Direction::Output, "alsa_output.pci-0000_00_1f.3.analog-stereo"),
            inputs: vec![],
        };
        assert_eq!(panel.selected_output().unwrap().name, "Built-in Audio Analog Stereo");
        assert!(panel.select(Direction::Output, "bluez_output.AA_BB_CC_DD_EE_FF.1"));
        assert_eq!(panel.selected_output().unwrap().name, "AirPods Pro");
        assert_eq!(panel.outputs.iter().filter(|d| d.is_default).count(), 1);
        assert!(!panel.select(Direction::Output, "nope"));
        assert_eq!(panel.selected_output().unwrap().name, "AirPods Pro");
    }

    #[test]
    fn volume_and_level_clamp() {
        let mut panel = SoundPanel {
            outputs: parse_pactl_list(SINKS, Direction::Output, ""),
            inputs: vec![],
        };
        let id = panel.outputs[1].id.clone();
        assert!(panel.set_volume(Direction::Output, &id, 0.4));
        assert!(!panel.outputs[1].muted, "raising volume unmutes");
        panel.set_level(Direction::Output, &id, 7.0);
        assert_eq!(panel.outputs[1].level, 1.0);
    }

    #[test]
    fn monitor_sources_identified() {
        let src = "Source #60\n\tName: alsa_output.x.monitor\n\tDescription: Monitor of Built-in\n";
        let devs = parse_pactl_list(src, Direction::Input, "");
        assert_eq!(devs.len(), 1);
        assert!(is_monitor(&devs[0]));
    }

    #[test]
    fn rows_inside_panel_no_overlap() {
        let rows = section_rows(3, metric::PAD);
        for r in &rows {
            assert_eq!(r.x, metric::PAD);
            assert!((r.right() - (metric::SOUND_WIDTH - metric::PAD)).abs() < 0.001);
        }
        for pair in rows.windows(2) {
            assert_eq!(pair[1].y, pair[0].bottom());
            assert!(!pair[0].overlaps(&pair[1]));
        }
        assert_eq!(panel_height(2, 1), 16.0 + 28.0 + 104.0 + 12.0 + 28.0 + 52.0 + 16.0);
    }
}
