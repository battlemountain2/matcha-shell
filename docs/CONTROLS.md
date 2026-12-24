# Real controls (Slice B)

Control-center sliders/toggles drive the real system. The backend is
`surfaces-core/src/system_controls.rs`: argv-only commands, 3s timeout,
no shell, parsers fixture-tested, `MockRunner` records argv strings in
tests (permissive mock; see Remaining Risks). The daemon owns execution;
shell-ui sends verbs and mirrors the subscribe status (`brightness=`,
`volume=`, `muted=`, `keyboard=`, `localsend=`, `controls_live=`,
`airplane_wifi_before=`, `airplane_bluetooth_before=`).

## Safety gate

Nothing executes unless the process opted in with exact
`MATCHA_CONTROLS=live` (no aliases such as `1` or `true`).
`SystemRunner` and `Controls::live` are crate-private, and the real
runner re-checks `MATCHA_CONTROLS=live` at the execution boundary.
Default is dry-run: setters reply `executed=false` with the model
still updating, and no command runs. That keeps the VM, tests, and proof
renders from ever changing a live system. The matcha autostart must
export `MATCHA_CONTROLS=live` for both `matcha-daemon` and
`matcha-shell-ui` (the UI fallback path when the daemon is down reads
the same env).

## Mapping

| Control | Read | Write | Fallback |
|---|---|---|---|
| Display brightness | `brightnessctl -c backlight -m info`, sysfs `/sys/class/backlight` probe | `brightnessctl -c backlight --list -m` then `brightnessctl -c backlight set N%` (5% floor) | none: LED-only machines return unavailable |
| Volume / mute | `pactl get-sink-volume/mute @DEFAULT_SINK@` | `pactl set-sink-volume/mute @DEFAULT_SINK@` (raise unmutes; unmute failure propagates as `E_CONTROL` and reconciles actual state) | none |
| Wi-Fi | `nmcli radio wifi`, `rfkill list wlan`, sysfs `/sys/class/rfkill` | `nmcli radio wifi on/off` | `rfkill unblock/block wlan` |
| Bluetooth | `bluetoothctl show` (`Powered:`) | `bluetoothctl power on/off` | `rfkill unblock/block bluetooth` |
| Airplane (Edit Controls) | model + fresh Wi-Fi/Bluetooth capture on first off->on transition only (no cached fallback; unknown preserved as `None`) | idempotent: enter runs `nmcli radio wifi off` and `bluetoothctl power off` (same Wi-Fi + Bluetooth scope as exit; no `rfkill block all` or `nmcli radio all`); repeated `on` preserves initial capture; `off` with no prior entry is a no-op; exit restores only remembered Wi-Fi/Bluetooth and skips unknown radios with `E_CONTROL` | `rfkill block/unblock wlan` and `rfkill block/unblock bluetooth`; partial failures reconcile actual state via readback; `status` transfers `airplane_wifi_before=` / `airplane_bluetooth_before=` so UI fallback never exits with invented state |
| Focus | model | internal: notification DND is the same switch, no external tool | n/a |
| Dark | `gsettings get ... color-scheme`, else xdg-desktop-portal Settings D-Bus via `busctl --user` | `gsettings set color-scheme` (does not force `gtk-theme`, preserving user themes) and `plasma-apply-colorscheme BreezeDark/BreezeLight`; partial failure returns `E_CONTROL` naming failed toolkit(s) | unavailable if neither tool exists |
| Keyboard backlight | `brightnessctl --list -m` finds the `*kbd*` LED (confirmed absence re-probed on `snapshot`), then `-d DEV -m info` | pill tap cycles off/half/full via `brightnessctl -d DEV set N%` | confirmed no LED: `"No backlight"` (`keyboard_state=absent`); probe error/unprobed: `"Unknown"` (`keyboard_state=unknown`) |
| LocalSend | PATH (`localsend`, `localsend_app`), else `flatpak list --app` | spawn detached (reaped on background thread), panel hides | not installed: pill reads "Not installed", launch errors `E_CONTROL` |

Parsed commands run with `LC_ALL=C` and a 3s total timeout (including
pipe draining via `recv_timeout`). A failed live command returns
`E_CONTROL` with the tool's stderr and leaves unconfirmed state out of
the model; `status` reports per-control `*_known=0|1` and
`keyboard_state=unknown|absent|known`.

## IPC & Fallback Semantics

`matcha_daemon_ipc::client_checked` distinguishes:
- `ClientError::Connect` — confirmed pre-delivery failure (safe for UI local fallback).
- `ClientError::Protocol` — explicit `E_*` refusal (never retry locally).
- `ClientError::Indeterminate` — post-delivery timeout/drop/malformed reply (never retry locally; reconcile via `snapshot`).

## Remaining Risks (Out of Scope for Bounded Fix)

- **Worker-thread decoupling (M2):** daemon still holds its state mutex
  while executing subprocesses, and shell-ui performs synchronous IPC on
  the event loop; slow tools can still delay unrelated commands.
- **Orphaned pipe-reader threads:** if a descendant holds stdout/stderr
  open past the 3s drain deadline, the reader thread remains blocked
  until that descendant exits (though the caller returns promptly).
- **LocalSend post-spawn exit (m3):** spawned children are reaped to
  avoid zombies, but immediate non-zero exit after `spawn()` (e.g. a
  failing `flatpak run`) is not reported synchronously.
- **Permissive mock runner (m2):** `MockRunner` accepts unregistered
  commands with empty success, always succeeds detached spawns, and
  flattens argv boundaries into space-joined strings (not strict
  exact-argv verification).
- **Per-control error strings & UI badges (M8):** daemon tracks
  `*_known` flags and `keyboard_state`, and shell-ui distinguishes
  keyboard `Unknown` vs `No backlight`; sliders/tiles/LocalSend do not
  yet render separate unknown-state subtitles or last probe error text.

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
