# Matcha Shell
Monorepo, Unix systems inside. VM-built, nothing installed on matcha/mocha yet.
No GitHub remote yet: private repo creation waits on Brayan sign-in (passkey/1Password fill failed in cloud browser).

## Systems
- `shell-renderer/` wgpu 30 thin shell renderer, cosmic-text/glyphon, real Breeze + Matcha-owned icons
- `shell-ui/` layer-shell process: bar, dock, and every panel (launcher,
  clipboard, control center, notifications, settings, wallpaper, lock,
  app grid, overview), wgpu swapchain presentation, daemon subscribe,
  foreign-toplevel window truth with /proc fallback
- `daemon/` Unix socket IPC, `matcha-shell msg ...`, one command registry,
  exclusive panels, revision + `subscribe` event stream (no polling)
- `launcher/` providers, ranking, favorites, calculator/translate routing, Mod+K state
- `launcher-extras/` app grid, calculator/translate rows, Mod+K actions menu
- `surfaces-core/` control center, notifications, calendar, sound, overview models
- `settings-ui/` Settings window, wallpaper picker, lock screen models
- `files-integration/` Files launch, Quick Look, share, daemon verb spec
- `files-hermes/` Hermes-as-Files reskin layer (GTK CSS, tokens, pin/move model, patch plan)
- `settings/` config schema/TOML, control registry, search landing
- `docs/ROADMAP.md` phases P0-P6, wiring diagram, matcha test sequence
- `docs/CONTROLS.md` real brightness/volume/Wi-Fi/Bluetooth/Focus/dark/
  keyboard/LocalSend via brightnessctl/pactl/nmcli/rfkill/bluetoothctl/
  gsettings; dry-run unless `MATCHA_CONTROLS=live` (matcha autostart)

## Locked decisions
- Frosted glass fixed opacity 0.88 + Solid toggle, blur 52 owned by Umbriel, dock magnification cap 1.4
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
`^matcha-(bar|dock|launcher|clipboard|control-center|notifications|settings|wallpaper|lock|app-grid|overview)$`
Panels are Overlay, exclusive keyboard, created on show, destroyed on
hide, fullscreen catcher for outside-click/Esc; blur region is the
visible panel rect only.
