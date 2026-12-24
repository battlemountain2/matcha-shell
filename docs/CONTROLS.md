# Real controls (Slice B)

Control-center sliders/toggles drive the real system. The backend is
`surfaces-core/src/system_controls.rs`: argv-only commands, 3s timeout,
no shell, parsers fixture-tested, `MockRunner` asserts exact argv in
tests. The daemon owns execution; shell-ui sends verbs and mirrors the
subscribe status (`brightness=`, `volume=`, `muted=`, `keyboard=`,
`localsend=`, `controls_live=`).

## Safety gate

Nothing executes unless the process opted in with
`MATCHA_CONTROLS=live`. Default is dry-run: setters reply
`executed=false` with the model still updating, and no command runs.
That keeps the VM, tests, and proof renders from ever changing a live
system. The matcha autostart must export `MATCHA_CONTROLS=live` for
both `matcha-daemon` and `matcha-shell-ui` (the UI fallback path when
the daemon is down reads the same env).

## Mapping

| Control | Read | Write | Fallback |
|---|---|---|---|
| Display brightness | `brightnessctl -m info`, sysfs probe | `brightnessctl set N%` (5% floor) | none: unavailable without brightnessctl |
| Volume / mute | `pactl get-sink-volume/mute @DEFAULT_SINK@` | `pactl set-sink-volume/mute @DEFAULT_SINK@` (raise unmutes) | none |
| Wi-Fi | `nmcli radio wifi`, sysfs probe | `nmcli radio wifi on/off` | `rfkill unblock/block wlan` |
| Bluetooth | `bluetoothctl show` (`Powered:`) | `bluetoothctl power on/off` | `rfkill unblock/block bluetooth` |
| Airplane (Edit Controls) | model | `rfkill block/unblock all` | `nmcli radio all off/on`; daemon restores remembered Wi-Fi/Bluetooth on exit |
| Focus | model | internal: notification DND is the same switch, no external tool | n/a |
| Dark | `gsettings get ... color-scheme`, else xdg-desktop-portal Settings D-Bus via `busctl --user` | `gsettings set color-scheme + gtk-theme` and `plasma-apply-colorscheme BreezeDark/BreezeLight`, every toolkit present | unavailable if neither tool exists |
| Keyboard backlight | `brightnessctl --list -m` finds the `*kbd*` LED, then `-d DEV -m info` | pill tap cycles off/half/full via `brightnessctl -d DEV set N%` | no such LED: pill reads "No backlight", verb errors `E_CONTROL` |
| LocalSend | PATH (`localsend`, `localsend_app`), else `flatpak list --app` | spawn detached, panel hides | not installed: pill reads "Not installed", launch errors `E_CONTROL` |

A failed live command returns `E_CONTROL` with the tool's stderr and
leaves the model/tile unchanged; the UI never shows a state the system
did not accept. Snapshot probes fail independently to "unknown", never
to a fake off.

## Verbs

```
matcha-shell msg control-center snapshot
matcha-shell msg control-center tile wifi|bluetooth|focus|dark|airplane on|off|toggle
matcha-shell msg control-center brightness 0-100
matcha-shell msg control-center volume 0-100
matcha-shell msg control-center mute on|off|toggle
matcha-shell msg control-center keyboard cycle|0-100
matcha-shell msg control-center localsend launch|status
```

Replies carry `executed=true|false` so dry-run is visible, not silent.
In the panel: slider click applies, `+`/`-` step volume, `m` mutes.

## Verify on matcha (first live run)

1. Export `MATCHA_CONTROLS=live`, start daemon + shell-ui.
2. `matcha-shell msg control-center snapshot`: `controls_live=1` and
   readings match `brightnessctl -m info`, `pactl get-sink-volume
   @DEFAULT_SINK@`, `nmcli radio wifi`, `bluetoothctl show`.
3. Toggle each tile/slider and confirm with the same tools; keyboard
   pill depends on a `*kbd*` LED existing (`brightnessctl --list -m`).
4. If a tool is missing the reply is `E_CONTROL` naming it; install
   `brightnessctl` / ensure `pactl` (pipewire-pulse) before blaming UI.
