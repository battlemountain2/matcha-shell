# Matcha Settings UI, wallpaper picker, lock screen (piece 2)

VM-built models plus proof renders. Nothing installed on matcha/mocha,
nothing published, no commit from this piece. Dark first.

## What is real

- **Settings window model** (`src/model.rs`, `src/registry.rs`): 28
  controls on 4 pages (Appearance, Wallpaper, Launcher, Plugins) in
  Personal/Shell/Extensions sidebar groups. Control IDs match
  `settings/src/registry.rs` in the config core. Search scores the
  registry and lands on the exact control: collapsed sidebar group
  expands, page opens, More menu opens for buried controls, highlight
  and focus land on the row. "opacity" lands on the Solid toggle, not
  the locked 88% fact.
- **Locked appearance facts**: frosted glass fixed at 0.88 with a Solid
  toggle and no opacity picker anywhere (test-asserted in the model,
  the registry, and the rendered HTML). Sidebar frosted over the
  wallpaper at 0.62 dark / 0.55 light from `matcha-theme`; content
  solid; Solid wins over frost everywhere.
- **Tiles** (`src/tiles.rs`): 19 Matcha-owned glyphs, hand-drawn on a
  32 grid, each declaring ink bbox, optical bias, and ink weight.
  Variant A (light): color plate, white glyph. Variant B (dark):
  black plate, brighter color glyph pushed to the front. Placement
  puts every glyph's optical center on the plate center at 28/32/48/64
  px; tests hold centering, optical box, and the weight band.
  Settings is a regular cogwheel. Existing apps are never redrawn;
  the density sample shows them as text with letter chips.
- **Airy/Dense previews**: identical sample, identical card height
  (4 rows x 48 = 6 rows x 32), Airy two-line selected by default.
- **Wallpaper picker** (`src/wallpaper.rs`): Noctalia-shaped grid of 6
  calm built-in scenes, palette extraction as a pure function over
  pixels (bucket quantize, ranked swatches, accent clamped to a usable
  saturation/lightness band, dark/light glass tints). Apply plan order
  is the contract: tint shell first, then enabled per-app templates
  (Files, Settings, Launcher, Control Center on; ArtCraft opt-in off).
  Template status is Applied/Pending/Off; auto-apply off means only
  the shell tint lands.
- **Lock screen** (`src/lock.rs`): blurred wallpaper, tinted glass
  field, clock/date, user, password dots. The model stores a dot
  count, never typed characters; submit returns `RequestAuth` for an
  authenticator that does not exist yet. No real auth, by design.
- **Layout** (`src/layout.rs`, `tests/layout.rs`): logical-pixel
  geometry for window, sidebar (full and rail), control rows, density
  cards, wallpaper grid, and the lock stack. Tests assert no overlaps,
  containment, centering, and collapsed-group behavior.
- **Proof renderer** (`src/render.rs`): the four HTML surfaces are
  generated from the same model data the tests cover, so renders
  cannot drift from the model.

## Run it

```sh
~/.cargo/bin/cargo test --offline                 # 41 tests
~/.cargo/bin/cargo run --offline -- render /tmp/proof
~/.cargo/bin/cargo run --offline -- search opacity
~/.cargo/bin/cargo run --offline -- apply plum-night
```

Renders (2400x1500, screenshot at 2x from 1200x750 logical, visually
inspected and iterated) live in `~/workspace/matcha-desktop-surfaces/assets/`:
`settings-dark.png`, `settings-light.png`, `wallpaper-picker.png`,
`lock-screen.png`. The wallpaper render shows Plum Night selected with
Matcha Dusk still applied, so Pending states and Apply are visible.

## Honest stubs

- No window server, GTK, or Wayland code. This is the model, layout,
  and proof renderer a front end consumes; blur is CSS
  `backdrop-filter` standing in for Umbriel, and Geist falls back to
  Noto Sans on this VM (no Geist installed), Maple Mono likewise.
- Registry is mirrored from `settings/` instead of depending on it,
  because the pieces were built in parallel and this piece was told
  not to touch `settings/`. IDs/titles/keywords match; the integrator
  should dedupe to one registry before the front end wires config
  persistence. Search scoring is likewise mirrored, with one deliberate
  change: a stronger locked-control penalty so "opacity" lands on the
  Solid toggle.
- Wallpaper catalog palettes are pre-extracted constants for the
  built-in scenes; `extract_palette` is real and tested but no image
  decoding feeds it yet. Scenes are procedural ridge SVGs, not photos.
- Lock screen has no PAM, no credential buffer, no fingerprint, no
  rate limiting. `reject()` only counts attempts and flags the shake
  state. Power row buttons are inert glyphs.
- Sidebar has only the 4 registry pages, so it has honest empty space
  above the user chip. More pages (Wi-Fi, Bluetooth, Focus, Sound,
  Displays, Keyboard, Notifications, Privacy, Power, Pointer,
  Workspaces) already have tiles waiting in the catalog.
- Accent swatches and the surface preview banner are illustrative;
  accent selection state is not modeled yet.
- Light mode uses the same layout and the light token set; values are
  tuned only as far as the render shows (dark first, per lock).
