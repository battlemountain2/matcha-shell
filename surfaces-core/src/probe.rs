//! Read-only real data, guarded: every probe returns Option and treats
//! missing hardware/tools as "unknown", never as an error the UI shows.
//! Nothing here writes sysfs, runs a setter, or touches the network.

use std::path::Path;
use std::process::Command;

use crate::sound::{parse_pactl_list, Direction, SoundPanel};

fn read_trim(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

/// Backlight brightness 0..=1 from the first /sys/class/backlight device.
pub fn brightness() -> Option<f32> {
    brightness_in(Path::new("/sys/class/backlight"))
}

pub fn brightness_in(root: &Path) -> Option<f32> {
    let entries = std::fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        let cur: f32 = read_trim(&dir.join("brightness"))?.parse().ok()?;
        let max: f32 = read_trim(&dir.join("max_brightness"))?.parse().ok()?;
        if max > 0.0 {
            return Some((cur / max).clamp(0.0, 1.0));
        }
    }
    None
}

/// Battery charge 0..=1 from /sys/class/power_supply (first Battery type).
pub fn battery() -> Option<f32> {
    let entries = std::fs::read_dir("/sys/class/power_supply").ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        if read_trim(&dir.join("type")).as_deref() == Some("Battery") {
            let pct: f32 = read_trim(&dir.join("capacity"))?.parse().ok()?;
            return Some((pct / 100.0).clamp(0.0, 1.0));
        }
    }
    None
}

/// True if any wireless interface exists and is up; None if no wireless
/// hardware (desktop on ethernet: Wi-Fi tile shows off, not an error).
/// Note: `operstate` reflects connectivity, not radio power; prefer
/// `wifi_rfkill()` when checking whether the Wi-Fi radio is enabled.
pub fn wifi_up() -> Option<bool> {
    wifi_up_in(Path::new("/sys/class/net"))
}

/// Wi-Fi radio power from `/sys/class/rfkill`: `Some(true)` if at least
/// one `wlan` entry exists and none are soft- or hard-blocked;
/// `Some(false)` if any `wlan` entry is blocked; `None` if absent.
/// Enabled-but-disconnected adapters still read `Some(true)`.
pub fn wifi_rfkill() -> Option<bool> {
    wifi_rfkill_in(Path::new("/sys/class/rfkill"))
}

pub fn wifi_rfkill_in(root: &Path) -> Option<bool> {
    let mut found = false;
    let mut blocked = false;
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        let dir = entry.path();
        if read_trim(&dir.join("type")).as_deref() == Some("wlan") {
            let soft = read_trim(&dir.join("soft"))?;
            let hard = read_trim(&dir.join("hard"))?;
            match (soft.as_str(), hard.as_str()) {
                ("0", "0") => found = true,
                ("1", _) | (_, "1") => {
                    found = true;
                    blocked = true;
                }
                _ => return None,
            }
        }
    }
    found.then_some(!blocked)
}

pub fn wifi_up_in(root: &Path) -> Option<bool> {
    let mut found_wireless = false;
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        let dir = entry.path();
        if dir.join("wireless").exists() || dir.join("phy80211").exists() {
            found_wireless = true;
            if read_trim(&dir.join("operstate")).as_deref() == Some("up") {
                return Some(true);
            }
        }
    }
    if found_wireless { Some(false) } else { None }
}

/// True if any physical, non-wireless, non-virtual network interface is up
/// (e.g. wired ethernet); `None` if `/sys/class/net` cannot be read or has no
/// physical ethernet interface.
pub fn ethernet_up() -> Option<bool> {
    ethernet_up_in(Path::new("/sys/class/net"))
}

fn is_virtual_net_name(name: &str) -> bool {
    name == "lo"
        || name.starts_with("docker")
        || name.starts_with("veth")
        || name.starts_with("br-")
        || name.starts_with("virbr")
        || name.starts_with("tun")
        || name.starts_with("tap")
        || name.starts_with("wg")
        || name.starts_with("tailscale")
        || name.starts_with("zt")
        || name.starts_with("ppp")
        || name.starts_with("dummy")
}

pub fn ethernet_up_in(root: &Path) -> Option<bool> {
    let mut found = false;
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if is_virtual_net_name(&name) {
            continue;
        }
        let dir = entry.path();
        if dir.join("wireless").exists() || dir.join("phy80211").exists() {
            continue;
        }
        // Require a backing physical `device` entry so virtual bridges/tunnels
        // without an underlying NIC are never classified as wired ethernet.
        if !dir.join("device").exists() {
            continue;
        }
        if dir.join("operstate").exists() {
            found = true;
            if read_trim(&dir.join("operstate")).as_deref() == Some("up") {
                return Some(true);
            }
        }
    }
    found.then_some(false)
}

fn pactl(args: &[&str]) -> Option<String> {
    // Guarded: missing pactl (no Pulse/PipeWire-pulse) is just None.
    let out = Command::new("pactl").args(args).output().ok()?;
    if out.status.success() {
        String::from_utf8(out.stdout).ok()
    } else {
        None
    }
}

/// Live sound panel from pactl, or None when pactl/PipeWire is absent.
/// Monitor sources are filtered out of inputs.
pub fn sound_panel() -> Option<SoundPanel> {
    let default_sink = pactl(&["get-default-sink"]).unwrap_or_default();
    let default_source = pactl(&["get-default-source"]).unwrap_or_default();
    let sinks = pactl(&["list", "sinks"])?;
    let sources = pactl(&["list", "sources"]).unwrap_or_default();
    let outputs = parse_pactl_list(&sinks, Direction::Output, default_sink.trim());
    let inputs = parse_pactl_list(&sources, Direction::Input, default_source.trim())
        .into_iter()
        .filter(|d| !crate::sound::is_monitor(d))
        .collect();
    Some(SoundPanel { outputs, inputs })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tempdir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("surfaces-core-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn brightness_from_sysfs_fixture() {
        let root = tempdir("backlight");
        let dev = root.join("intel_backlight");
        fs::create_dir_all(&dev).unwrap();
        fs::write(dev.join("brightness"), "720\n").unwrap();
        fs::write(dev.join("max_brightness"), "1000\n").unwrap();
        assert_eq!(brightness_in(&root), Some(0.72));
        assert_eq!(brightness_in(&root.join("missing")), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn wifi_detection_fixture() {
        let root = tempdir("net");
        fs::create_dir_all(root.join("eth0")).unwrap();
        assert_eq!(wifi_up_in(&root), None, "ethernet-only: unknown, not off");
        let wlan = root.join("wlan0");
        fs::create_dir_all(wlan.join("wireless")).unwrap();
        fs::write(wlan.join("operstate"), "down\n").unwrap();
        assert_eq!(wifi_up_in(&root), Some(false));
        fs::write(wlan.join("operstate"), "up\n").unwrap();
        assert_eq!(wifi_up_in(&root), Some(true));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ethernet_detection_fixture() {
        let root = tempdir("eth");
        fs::create_dir_all(root.join("lo")).unwrap();
        fs::write(root.join("lo/operstate"), "unknown\n").unwrap();
        let wlan = root.join("wlan0");
        fs::create_dir_all(wlan.join("wireless")).unwrap();
        fs::create_dir_all(wlan.join("device")).unwrap();
        fs::write(wlan.join("operstate"), "up\n").unwrap();
        // Virtual interfaces (missing `device`, or known virtual prefixes) must be ignored.
        let tun = root.join("tun0");
        fs::create_dir_all(&tun).unwrap();
        fs::write(tun.join("operstate"), "up\n").unwrap();
        let bridge = root.join("custombr0");
        fs::create_dir_all(&bridge).unwrap();
        fs::write(bridge.join("operstate"), "up\n").unwrap();
        let wg = root.join("wg0");
        fs::create_dir_all(wg.join("device")).unwrap();
        fs::write(wg.join("operstate"), "up\n").unwrap();
        assert_eq!(ethernet_up_in(&root), None, "loopback, wireless, and virtual ignored");
        let eth = root.join("enp4s0");
        fs::create_dir_all(eth.join("device")).unwrap();
        fs::write(eth.join("operstate"), "down\n").unwrap();
        assert_eq!(ethernet_up_in(&root), Some(false));
        fs::write(eth.join("operstate"), "up\n").unwrap();
        assert_eq!(ethernet_up_in(&root), Some(true));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn wifi_rfkill_fixture() {
        let root = tempdir("rfkill");
        // Empty / ethernet-only -> None (unknown).
        assert_eq!(wifi_rfkill_in(&root), None);
        let bt = root.join("rfkill0");
        fs::create_dir_all(&bt).unwrap();
        fs::write(bt.join("type"), "bluetooth\n").unwrap();
        fs::write(bt.join("soft"), "0\n").unwrap();
        fs::write(bt.join("hard"), "0\n").unwrap();
        assert_eq!(wifi_rfkill_in(&root), None, "bluetooth-only is unknown for wifi");

        let wlan = root.join("rfkill1");
        fs::create_dir_all(&wlan).unwrap();
        fs::write(wlan.join("type"), "wlan\n").unwrap();
        fs::write(wlan.join("soft"), "0\n").unwrap();
        fs::write(wlan.join("hard"), "0\n").unwrap();
        // Enabled-but-disconnected reads Some(true) because rfkill is unblocked.
        assert_eq!(wifi_rfkill_in(&root), Some(true));

        fs::write(wlan.join("soft"), "1\n").unwrap();
        assert_eq!(wifi_rfkill_in(&root), Some(false));
        fs::write(wlan.join("soft"), "0\n").unwrap();
        fs::write(wlan.join("hard"), "1\n").unwrap();
        assert_eq!(wifi_rfkill_in(&root), Some(false));
        fs::write(wlan.join("hard"), "bogus\n").unwrap();
        assert_eq!(wifi_rfkill_in(&root), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn probes_never_panic_on_this_machine() {
        // Whatever the VM has, these return Option without panicking.
        let _ = brightness();
        let _ = battery();
        let _ = wifi_up();
        let _ = sound_panel();
    }
}
