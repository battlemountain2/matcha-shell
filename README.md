# Matcha Shell
Monorepo, Unix systems inside. VM-built, nothing installed on matcha/mocha yet.
No GitHub remote yet: private repo creation waits on Brayan sign-in (passkey/1Password fill failed in cloud browser).

## Systems
- `shell-renderer/` wgpu 30 thin shell renderer, cosmic-text/glyphon, real Breeze + Matcha-owned icons
- `shell-ui/` layer-shell process: bar, dock, and every panel (launcher,
  clipboard, control center, notifications, settings, wallpaper, lock,
  app grid, overview, menu overlay), wgpu swapchain presentation, daemon
  subscribe, foreign-toplevel window truth with /proc fallback, live
  `matcha-tray` SNI/DBusMenu integration (`src/menubar.rs` + `matcha-menu`
  overlay with App/Window/Overflow/Tray menus and click-through tooltips)
- `tray/` dedicated session-bus system tray crate (`StatusNotifierWatcher` /
  `StatusNotifierHost`, signal-driven refresh, DBusMenu layout + sessions)
- `daemon/` Unix socket IPC, `matcha-shell msg ...`, one command registry,
  exclusive panels, revision + `subscribe` event stream (no polling)
- `launcher/` providers, ranking, favorites, calculator/translate routing, Mod+K state
- `launcher-extras/` app grid, calculator/translate rows, Mod+K actions menu
- `surfaces-core/` control center, notifications, calendar, sound, overview, OSD capsule, session/power models
- `settings-ui/` Settings window, wallpaper picker, lock screen models
- `files-integration/` Files launch, Quick Look, share, daemon verb spec
- `files-hermes/` Hermes-as-Files reskin layer (GTK CSS, tokens, pin/move model, patch plan)
- `settings/` config schema/TOML, control registry, search landing
- `docs/ROADMAP.md` phases P0-P6, wiring diagram, matcha test sequence
- `docs/CALENDAR.md` launcher Calendar page: local ICS import, Google
  sign-in options (ICS export / private ICS URL / OAuth PKCE read-only);
  Google is an honest not-connected stub until Brayan picks a route
- Launcher live data (`shell-ui/src/live_data.rs`): usage frecency
  (ids, counts, last-used timestamps; created 0600,
  `$XDG_STATE_HOME/matcha/usage.txt`; counted after successful
  launches only; pause/clear in every root Mod+K), weather via
  Open-Meteo cache with stale label
  (`MATCHA_WEATHER=off` disables), media via `playerctl`/MPRIS or
  honest Not Playing, owned SF-style status cluster in the menu bar
  (real SNI tray icons stay real; covered applets deduped)
- Web search / quicklinks use real provider favicons (system theme
  first, then HTTPS favicon cache `~/.cache/matcha/favicons`, 30d TTL,
  24h negative cache, `MATCHA_FAVICONS=off` disables; no vendored or
  redrawn brand assets). Notifications: daemon serves freedesktop
  `org.freedesktop.Notifications` when the name is free (never steals
  it; `MATCHA_NOTIFICATIONS_DBUS=off` disables) with banner stack +
  rich history. Screenshot UI (`screenshot show`, launcher command):
  Full Screen / Region / Window, Copy / Save / Copy + Save, delay,
  via grim + wl-copy. Clipboard history holds text and images
  (PNG/JPEG/WebP, 25MB cap, `~/.cache/matcha/clipboard` 0700/0600);
  Ctrl+V pastes text into the query or an image into history.
- `docs/CONTROLS.md` real brightness/volume/Wi-Fi/Bluetooth/Focus/dark/
  keyboard/LocalSend via brightnessctl/pactl/nmcli/rfkill/bluetoothctl/
  gsettings; dry-run unless `MATCHA_CONTROLS=live` (matcha autostart)

## Locked decisions
- Frosted glass fixed opacity 0.68 (Raycast calibration 2026-12-24) + Solid toggle, blur 52 owned by Umbriel, dock magnification cap 1.4
- Mod+K (not Ctrl+K), subtle, first launcher screen only, then per-page actions
- Hermes columns kept optional, Details default, Gallery second
- Files pin and move both: pin = Finder-style Favorites shortcut, drag onto pinned folder moves into it
- Existing apps keep real/Breeze icons, custom high-quality icons only for Matcha-owned surfaces
- Dark first, light after dark stable; Geist UI, Maple Mono numbers

## Branches
- main: integrated (perf + wgpu presentation + desktop surfaces + roadmap,
  then daemon/shell-ui wiring: subscribe, panels, toplevel)
- feature/perf-dock-spacing, feature/wgpu-presentation,
  feature/desktop-surfaces, feature/roadmap (merged 2026-12-24)
- feature/hermes-files-ui, feature/hermes-identity,
  feature/hermes-custom-icons: PARKED, wait for icon redo, do not merge
- feature/swarm2-* (merged earlier); older feature/* are empty pointers

## Panel namespaces (Umbriel blur rule)
`^matcha-(bar|dock|launcher|clipboard|control-center|notifications|settings|wallpaper|lock|app-grid|overview|session|menu|osd|screenshot)$`
Panels (and `matcha-menu`) are Overlay, exclusive keyboard (except
click-through tray tooltip pills, which use `KeyboardInteractivity::None`
and an empty input region), created on show, destroyed on hide,
fullscreen catcher for outside-click/Esc. **Blur note:** `Surface.blur_regions`
are scene-published panel rectangles only; `shell-ui` does not yet submit
those rects through a compositor blur protocol, so Umbriel's namespace
rule behavior on fullscreen catcher surfaces must be verified live on
matcha before claiming panel-only blur.

## Menu bar / tray honest limits (Phase 3)
- Overlay icons (`overlay_icon_name` / `overlay_pixmaps`) render as a
  9px badge on the tray icon (2026-12-24). Tray pixmaps are untouched
  (no desaturate/recolor, rest opacity 1.0); owned glyphs are only the
  system status cluster.
- Tray events are drained nonblocking in the main loop tick (`<=100ms`
  idle poll latency; no busy-spin).
- No app-quit operation exists in the window protocol, so the App menu
  entry is honestly labeled `Close {app}` (single-window close) and is
  disabled without a captured `zwlr-foreign-toplevel-management-v1` handle.
- `ext-foreign-toplevel-list` and `/proc` window fallbacks cannot activate,
  close, or minimize windows, so Window menu rows, `Minimize`,
  `Close Window`, and `Close {app}` are honestly disabled on those sources.
- The first Wayland `set_input_region` submission for click-through tooltip
  surfaces is unit-tested at the decision-function level only; live
  compositor input pass-through, focus, surface closure, and damage
  behavior require a nested Wayland smoke test on matcha.
- Geist and Maple Mono are absent on the VM (fallback: Noto Sans /
  Noto Sans Mono); final baseline/width polish should be re-checked on
  matcha with real fonts.
