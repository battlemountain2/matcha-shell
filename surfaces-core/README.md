# surfaces-core

Matcha Shell desktop surfaces, piece 1: pure models. Std-only Rust, no
rendering, no IPC. State machines + layout geometry that shell-renderer
draws and the daemon feeds. Locked tokens: glass opacity 0.88 (blur 52
compositor-side), Geist UI, Maple Mono numbers, control center 420px
(Mac-like, a little smaller), dark first.

## Modules

- `control_center` — 420x428 panel. Tiles Wi-Fi / Bluetooth / Focus,
  wide Dark / Airplane, brightness + volume slider cards, sound output
  row that opens the sound panel. Airplane cuts radios and restores
  their prior state; radio tiles are inert while it is on. Brightness
  floors at 5% so a drag cannot black out the panel. Focus is the same
  switch as notification Do Not Disturb.
- `notifications` — macOS-style stacks grouped by app, newest first.
  Collapsed group = front card + up to 2 centered peek layers; expanded
  = every card at 10px spacing. Actions (named / dismiss / snooze),
  banner expiry, DND stores silently and never drops.
- `calendar` — 360px month panel, 6x7 grid (stable height), Sunday
  start, today/selected/event dots, month navigation. Events are a
  read-only model: replaced wholesale by the data source, no per-event
  editing API exists on purpose.
- `sound` — output/input device lists, selection, volume, level meters.
  Parses `pactl list sinks/sources` long output (fixture-tested);
  monitor sources are identifiable and filtered from inputs.
- `overview` — placeholder model mirroring Umbriel workspaces/windows:
  cursor navigation, confirm/cancel, Mod+G gaming workspace (9),
  16:9 thumbnail grid geometry. Umbriel owns the real overview.
- `tray` — status ownership rule (Brayan, 2026-12-24): **menu bar owns
  status; dock is pinned + window apps only.** Tray/status/background
  helpers (GPU Screen Recorder, audio, network, mic, sync, tray
  applets) are excluded from the dock by `belongs_in_dock`, even if
  misclassified as window apps or somehow pinned, and shown in the
  menu bar / control center instead. This crate defines the predicate;
  the dock rendering fix lives in shell-ui (perf agent), not here.
- `probe` — read-only real data, guarded: backlight brightness and
  battery from `/sys`, Wi-Fi up/down from `/sys/class/net`, live sound
  panel via `pactl`. Missing hardware/tools return `None` (unknown),
  never an error state. Nothing writes sysfs or runs a setter.
- `tokens` / `geometry` — mirrored locked tokens (single source is
  `crates/matcha-theme`; tests pin the values so drift fails loudly)
  and rect/column/centering helpers. Layout tests enforce the 420
  width, exact 16 pad / 12 gap rhythm, icon optical centering, slider
  track centering, and no overlapping sections.

## Renders

`tools/render.py` (PIL, 2x) writes full-size proofs to
`~/workspace/matcha-desktop-surfaces/assets/`:
`control-center.png`, `notifications.png`, `calendar.png`, `sound.png`.
Geometry in the script mirrors the Rust layout modules. Dark frosted
glass composited at 0.88 over a soft wallpaper, contact shadow, drawn
glyphs, no placeholder labels; sample content (device names, events)
is illustrative.

## Honest limits

- No rendering, input handling, animation, or IPC here; shell-renderer
  and the daemon own those. Nothing is wired to live matcha.
- Toggles/sliders/selection change model state only. Applying them
  (rfkill/NetworkManager, BlueZ, backlight writes, `pactl set-default-*`)
  is daemon work, deliberately not in this crate.
- `probe` reads real data where safe, but on a VM most of it returns
  `None` (no backlight, no wireless, no pactl here); the sysfs and
  pactl paths are fixture-tested, not yet proven on matcha hardware.
- Calendar events have no data source yet (ICS/CalDAV feed is future
  daemon work); the panel renders whatever `set_events` is given.
- Overview is a model, not a compositor integration; window thumbnails
  need Umbriel screencopy, which does not exist yet.
- Tray helper detection combines item kind with a known-helpers list;
  a novel helper misclassified as a plain window app can still slip
  through until it is added to `KNOWN_HELPERS` or classified by kind
  at the source (SNI registration should set the kind).
- Render proofs use Liberation Sans/Mono standing in for Geist/Maple
  Mono (not installed on this VM) and PIL-drawn glyphs, not final
  Matcha-owned icons. Procedural rendering has a ceiling; final icons
  are hand-authored per the design workflow.

## Tests

`cargo test` — 42 tests: layout geometry (centering, spacing, 420
width, no overlap), state machines (airplane restore, mute interlock,
DND, stack peek/expand, calendar date math incl. leap years, sound
selection, overview cursor + Mod+G), tray exclusion predicate
(GPU Screen Recorder / audio / network / mic / sync never in dock),
pactl parser fixtures, sysfs probe fixtures.
