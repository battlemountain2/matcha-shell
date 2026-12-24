# Matcha Settings, real code (VM only)

Matcha/mocha untouched, nothing published. Codex (Helium) and AGY (Astra)
actually run, logs in `fleet-logs/`. Builds on `~/workspace/settings-build/`
renders and the owned tiles in `~/workspace/icon-redo-owned/`.

## Why Rust core + HTML proof, not GTK4

Checked first: `pkg-config gtk4` and `gtk+-3.0` both not found on this VM, no
GTK headers, and no serde/toml crates in the local cargo cache. So this is a
std-only Rust crate (zero dependencies, builds offline) with a strict TOML
subset parser, plus an interactive HTML proof **generated from the same
registry and config** the tests cover. The GTK4 front end later replaces
`src/render.rs` + `src/proof.html` only; config, registry, and search are the
product code either way.

## Run it

```sh
~/.cargo/bin/cargo test --offline          # 25 tests
~/.cargo/bin/cargo run --offline -- print-default
~/.cargo/bin/cargo run --offline -- search solid background
~/.cargo/bin/cargo run --offline -- validate examples/settings.toml
~/.cargo/bin/cargo run --offline -- render index.html   # interactive proof
```

Open `index.html`: search (Ctrl/Cmd+K in the browser proof; the shell binds
Mod+K), arrow keys + Enter land on the exact control, sidebar collapses to an
icon rail, groups collapse, every toggle/segmented/swatch/stepper/checklist
updates the live `settings.toml` panel at the bottom of each page.
Screenshot params: `?q=solid%20background&collapse=personal`,
`?page=launcher|wallpaper|plugins`, `?rail=1`, `?wallpaper=bright|busy`.

## What is real

- **Config schema + persistence** (`src/config.rs`, `src/toml.rs`): versioned
  TOML, partial files fill defaults, unknown keys/sections, duplicates, wrong
  types, and invalid values are rejected with line numbers, never clamped.
  Save is atomic (temp file, fsync, rename, directory sync). A bad file
  changes nothing: parse+validate is all-or-nothing, caller keeps last good.
- **Locked defaults, enforced**: dark, frosted fixed **0.88** (a hand-edited
  opacity other than 0.88 is rejected with a pointer to the Solid toggle; no
  picker anywhere, test-asserted), Solid background off, menu bar clear,
  Airy density, favorites on (limit 6, range 1-12), shortcut `mod+k`,
  wallpaper tints shell first, templates auto-apply (artcraft off by
  default), plugins local-only (`local_only = false` rejected).
- **Stable control-ID registry** (`src/registry.rs`): 28 controls, 4 pages
  (Appearance, Wallpaper, Launcher, Plugins), sidebar groups
  personal/shell/extensions. IDs are permanent; titles can change. More-menu
  and locked controls are registered too, with `more`/`disabled_reason`.
- **Search + landing** (`src/search.rs`): token scoring with exact-title and
  keyword boosts, synonyms (opacity, transparent, compact, network, mod+k).
  A hit is a landing plan: expand this sidebar group, open this page, open
  the More menu if buried, highlight this row, focus this control. The JS
  proof mirrors the scoring; Rust is the tested source of truth.
- **Sidebar state persisted**: `ui.sidebar_collapsed`, `ui.collapsed_groups`,
  `ui.last_page` round-trip through TOML. Rail keeps aria-labels, tooltips,
  `aria-current`, group dividers.
- **Page logic**: Appearance surface preview over dark/bright/busy wallpaper
  fixtures (Astra P0), Airy two-line vs Dense single-line with the identical
  sample (4 vs 6 rows, same card height, truncation stress row, favorites
  chips), wallpaper template cards with Applied/Template off status, plugin
  permission checklist with plain-language labels next to stable permission
  IDs. Icons are the Matcha-owned tiles only; existing apps appear as text
  in the density sample, never redrawn.

## Tests: 25 passing

Defaults match locked decisions, solid wins over frost, TOML round-trip
lossless + deterministic + preserves edits, partial file fills defaults,
disk save/load, missing file is defaults, and rejection tests: opacity !=
0.88, unknown key/section, bad enums/types, out-of-range limit, non-Mod
shortcut, plugin escalation (`local_only = false`, `network`, `shell.exec`,
duplicate permission), duplicate keys, malformed TOML, line numbers in
errors. Registry: unique IDs, pages exist, every config key has a control.
Search: exact landing, synonyms, More-menu flagging, collapsed-group
expansion, empty/gibberish, ranking. Proof: embeds every control ID, locked
defaults, Mod+K label, no range input.

## Renders (2400x1500, visually inspected)

- `assets/01-search-landing.png`: search "solid background" with Personal
  collapsed; group expanded, row washed with left bar, focus ring on the
  switch only, frosted 88% + clear menu bar preview, fixture switcher.
- `assets/02-launcher-density.png`: Airy/Dense identical sample, favorites,
  Mod+K row.
- `assets/03-plugins-rail.png`: collapsed icon rail, Local only locked on,
  permission checklist.
- `assets/04-wallpaper.png`: tint shell first, per-app template toggles with
  Applied status.

## Integrator notes (daemon/shell contract)

- **Config path**: `$XDG_CONFIG_HOME/matcha/settings.toml`, else
  `~/.config/matcha/settings.toml` (`config::default_path()`, CLI `path`).
  Example: `examples/settings.toml`.
- **Keys the shell must read**: `appearance.mode`, `appearance.solid_background`
  (effective opacity = solid ? 1.0 : 0.88, see `Config::effective_opacity`),
  `appearance.menu_bar`, `appearance.accent`, `launcher.density`,
  `launcher.favorites`, `launcher.favorites_limit`, `launcher.shortcut`,
  `launcher.shortcut_hint` (first screen only), `wallpaper.tint_shell_first`
  (apply shell tint before per-app templates), `wallpaper.auto_apply_templates`,
  `wallpaper.templates.{files,settings,launcher,control-center,artcraft}`.
- **Keys the daemon must enforce, not just display**: `plugins.local_only`
  (locked true) and `plugins.<name>.permissions` against the allowlist
  `launcher.results, clipboard.read, clipboard.write, notifications.send,
  menu-bar.extra, control-center.tile`. Saved grants must not exceed the
  plugin manifest; a manifest that grows permissions needs re-approval
  (Helium). Enforcement lives at the daemon boundary, not the UI.
- **Ownership settled here**: Launcher owns density/favorites (preview and
  control together); Appearance owns surface/menu bar/accent. This closes
  the open question from the settings-build review.
- **Versioning**: `version = 1`; any other version, including newer, is
  rejected rather than silently dropping unknown settings. Migration is a
  deliberate future step.
- **Saved vs applied**: this crate guarantees saved-and-valid. Applied,
  restart-required, and per-app template failure states are daemon reports
  the UI should surface (proof simulates Applied/Template off only).

## Critique / limits

- Helium (Codex): main risk is config/registry/daemon drifting into three
  interpretations; wants a versioned daemon request/response contract with
  revisions and change notifications before integration. Not built here.
  Also: concurrent writers need a lock or revision check; atomic save alone
  does not stop two writers racing.
- Astra (AGY): 0.88 frost + clear menu bar contrast over bright/busy
  wallpaper is still the open risk. Fixture switcher is in the proof so it
  can be judged, but no adaptive ink/scrim rule is decided. Muted text was
  lightened; worst-case legibility is unproven, not solved.
- Light mode: schema accepts it and proof tokens swap, but values are
  untuned (dark first, light after stable, per lock).
- TOML subset is deliberately narrow: no dotted keys, inline tables, dates,
  or multiline strings. Valid full-TOML files using those are rejected.
- Plugin registry in the UI is static (Clipboard History seed, off by
  default). Real discovery/manifests are daemon work.
- More-menu actions (Reset…, Export…, Clear recents…) are registered,
  searchable, and landable, but their effects are stubs in the proof.
- Geist/Maple Mono fall back to Noto on this VM; blur is CSS approximation
  of Umbriel. Icon tiles are the owned masters copied into `assets/icons/`
  (wallpaper=displays tile, launcher=dock-and-panels tile,
  plugins=default-apps tile; remap if dedicated tiles are drawn).
