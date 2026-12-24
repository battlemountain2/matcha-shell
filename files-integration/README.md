# Files integration: launch, Quick Look, share, daemon verbs

Matcha Shell desktop surfaces, piece 4. Std-only Rust crate, VM only.
Nothing installed on matcha/mocha, nothing published, no real launch:
every plan this crate produces carries `executed: false`, matching the
daemon's current delegation reply. Hermes is not cloned, built, or
spawned here. This is the contract layer the integrator wires up.

## What's here

| Path | What |
|---|---|
| `src/launch.rs` | Hermes Files launch model: Mod+E / dock / launcher / daemon verb / CLI triggers, targets (home, path, `trash:///`, pinned Favorite, reveal), single-instance focus vs new window, pinned Favorites pin vs move-into drop contract, view modes (Details default, Gallery second, Columns kept optional). |
| `src/quicklook.rs` | Spacebar Quick Look panel: zoom-from-file geometry (200ms, reduce-motion fade), one Open naming the default app + at most two quiet secondaries, Mod+K overflow, generic Convert label with options popover, Show in folder. |
| `src/share.rs` | LocalSend share sheet: discovery, device selection, send plan, monotonic progress, retry/cancel. Local network only, no cloud fallback. |
| `src/verbs.rs` | Daemon verb registry additions spec for control-center, notifications, settings, wallpaper, lock, app-grid, overview, as data with validation and invocation parsing. |
| `src/tokens.rs` | Pinned visual values: glass sidebar 0.62 / header 0.88 / list opaque / panel 0.88, blur 52, Geist + Maple Mono, radii, motion. |
| `tests/integration.rs` | Cross-module scenarios (Mod+E to Quick Look to Convert to share). |
| `render/` | HTML sources for the two full-size renders. PNGs live in `~/workspace/matcha-desktop-surfaces/assets/` (`files-quicklook.png`, `share-sheet.png`, both 2400x1500). |

Run tests: `~/.cargo/bin/cargo test --offline` (39 tests: 36 unit + 3
integration, all passing at delivery).

## Decisions baked in

- **Mod+E** opens Files; pressed again it focuses the existing window
  and never navigates it away from the folder it was left in. Explicit
  targets (a path, `trash:///`, a Favorite) focus a window already
  showing them or open a new one. `trash://` and `trash:///` both
  normalize to canonical `trash:///`; a Trash URI with a host is
  rejected.
- **Pin vs move-into** (both verbs kept): pinning is a Finder-style
  Favorites shortcut, the file stays put, unpin removes only the
  shortcut. Dragging onto the center of a pinned/sidebar folder row
  moves into it; the top/bottom 25% edge or an insertion gap pins.
  Ctrl or cross-volume copies with an honest ghost label. Pinned rows
  only reorder, never nest. The ghost always names the armed verb.
- **Views:** Details default, Gallery second, Columns optional and
  last in the segmented control. A persisted `columns` is honored;
  unknown/corrupt values fall back to Details. Per-folder overrides
  beat the global mode.
- **Quick Look:** one Open button naming the default app, two quiet
  secondaries chosen deterministically (Convert + Show in folder for
  audio/image/video; Share via LocalSend + Show in folder otherwise;
  Show in folder alone when LocalSend is absent, so Share is never a
  dead button). Everything else is behind Actions Mod+K and never
  duplicates a visible action. Convert is a generic label; targets
  live in the popover, exclude the source format, keep the original,
  and write beside it. Space toggles, arrows swap content without
  re-zooming, Enter opens, Esc closes back to the file rect.
- **Share:** LocalSend only. Absent LocalSend or zero items means the
  sheet never opens (the action is hidden upstream). A selected
  device that vanishes is deselected, not sent to blindly.
- **Daemon verbs:** one registry row per verb; additions extend
  subcommands instead of minting near-duplicates. Existing behavior is
  marked `Existing`, proposals `Addition` (settings, app-grid, and
  overview are new verbs; control-center tile/status, notifications
  list/dismiss/dnd, wallpaper set/list/tint, and lock status extend
  shipped verbs). Panel surfaces (launcher, clipboard, control-center,
  notifications, wallpaper, app-grid, overview) form one mutually
  exclusive group. Lock deliberately has no unlock verb. No keybinds
  are invented for app-grid/overview/settings; hints stay empty until
  Brayan picks, and Mod language only.

## Honest limits

- **Hermes GTK LINK pin fix still owed.** Hermes today returns MOVE
  for local pin drops (`preferred_pin_drop_action`, window.rs). In
  GTK4 a negotiated MOVE tells the source `drag-end(delete=true)`, so
  a pin drop can delete the original file. Pin/tag/reorder must
  negotiate LINK, never MOVE. This crate encodes and exhaustively
  tests that contract (`HERMES_GTK_LINK_PIN_FIX_OWED = true` in
  `launch.rs`); it does not fix Hermes. Do that fix first, alone, with
  a test, per `files-hermes/PATCH_PLAN.md`.
- **No real launch.** No process is spawned, no window focused, no
  file converted, no byte sent. Argv shapes (`matcha-files --view=...
  --reveal ... trash:///`) are proposed integration surface, not a
  verified Hermes CLI. The daemon still delegates Files and lock with
  `executed=false`; the verb additions are a spec, and `daemon/` was
  not touched by this piece.
- **Panel exclusivity is specified, not enforced.** The daemon today
  tracks panel visibility independently; opening one panel does not
  yet close the others.
- **Glass is unproven on Umbriel.** Alpha values are locked, but blur
  is compositor work (`ext-background-effect-v1`) and whether Umbriel
  grants it to GTK toplevels needs matcha proof. The model fails safe:
  no blur ack, solid toggle, reduce transparency, or game mode means
  every region renders solid, never alpha alone.
- **Renders are HTML approximations.** Backdrop blur stands in for
  Umbriel, the preview image is a drawn landscape, device/file names
  are sample data, and Geist loads from a local woff2 on this VM with
  a Noto Sans fallback (Maple Mono falls back to a system mono).
  Sidebar 0.62 / header 0.88 / list opaque and the button layout are
  the real spec; pixel-level glass quality is not proven by them.
- Cross-volume sidebar drop defaults to Copy (Explorer rule) against a
  strict reading of "dragging onto a pinned folder moves"; still an
  open question for Brayan, same as in `files-hermes/PIN_MOVE.md`.
