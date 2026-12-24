# Matcha Shell renderer — wgpu 30 + real text + real icons (VM proof)

Copy of `~/workspace/shell-renderer` (untouched) upgraded in place here.
VM only: nothing installed/published on matcha or mocha.

## What built

- **wgpu 30.0.2** (resolved from crates.io; latest is 31, task asked 30).
  API migration: `request_adapter` returns `Result`, `request_device`
  one arg, vertex buffers `&[Some(...)]`, `multiview_mask`,
  `depth_slice: None`, `PollType::wait_indefinitely()`,
  `get_mapped_range()` returns `Result`, `apply_limit_buckets` via
  `..Default::default()`. Adapter on VM: llvmpipe (GL), same as before.
- **Text** (`src/text.rs`): cosmic-text 0.19 shaping, Geist UI /
  Maple Mono by family name from theme tokens. **VM fallback, stated
  plainly: Geist and Maple Mono are NOT installed here** — matched
  Noto Sans / Noto Sans Mono (probe-shaped and read back from the glyph
  face, `font_report()`). Missing Maple falls back to generic Monospace
  class, missing Geist to SansSerif, so the clock stays tabular.
  GPU: glyphon 0.12 (pins wgpu 30 + cosmic-text 0.19, so all three move
  together), persistent Cache/Viewport/TextAtlas/TextRenderer, prepare
  all areas -> one pass -> submit -> `atlas.trim()`.
  CPU: swash glyph-atlas rasterization mirroring glyphon.
  Hi-DPI: shaped/rasterized at physical px (logical x scale), glyphon
  `TextArea.scale = 1.0`; never upscaled.
- **Icons** (`src/icons.rs`): resvg 0.51 SVG + PNG decode, demultiplied
  straight alpha, alpha-weighted bilinear resize. Cache keyed by
  `(path, raster_px)`, `raster_px = ceil(logical * scale * headroom)`,
  dock headroom = locked 1.4 (68/84/101/135 px at 1/1.25/1.5/2x), keyed
  on rest size so magnification animation never re-rasterizes.
  `prewarm` before first frame (proof: 25 rasters, 0 frame misses) +
  `IconLoader` worker thread with in-flight dedupe for async fills, so
  no pop-in. Shelf-packed atlas (2px pad) + textured-quad pipeline,
  linear sampler, smallest-first draw so the magnified dock icon wins
  overlaps. Symbolic tray icons tinted by alpha; full-color app icons
  never tinted.
- **Scene** (`src/scene.rs`): real labels everywhere, no placeholder
  bars/tiles. Clear menu bar (no glass, no blur region), menus + Breeze
  symbolic tray + owned control-center + mono clock. Dock: Breeze icons
  for existing apps (VM stand-ins; on matcha the real app icons, e.g.
  Ghostty/Ardia/Obsidian keep theirs), owned launcher/clipboard/settings.
  Launcher: search field, Favorites row (icons + names), airy two-line
  rows, selection wash, footer "Open" + subtle **Mod+K** (not Ctrl+K,
  test-enforced) on first screen only.
- **Locked decisions kept**: glass 0.88 + solid toggle, blur 52 owned by
  Umbriel (regions published, blur never faked — proof wallpaper bleed
  is sharp), dock peak 1.4, clear bar, favorites, airy default.

Painter's order, CPU and GPU identical: wallpaper -> SDF quads ->
icons -> text, one GPU pass.

## Verified on VM (2026-12-23)

- `cargo test` **29/29**, `cargo test --features gpu` **29/29**
  (was 14/14). Logs: `fleet-logs/cargo-test.log`,
  `fleet-logs/cargo-test-gpu.log`.
- `cargo run --features gpu` (`fleet-logs/proof-run.log`):
  - `proof-cpu.png` 1600x1000, `proof-cpu@2x.png` 3200x2000
  - `proof-gpu.png` 1600x1000 (llvmpipe), `proof-gpu@1.5x.png` 2400x1500
  - Real text + real icons in bar/dock/launcher at 0.88 in all four;
    CPU and GPU composites match visually.
- Codex used on VM (read-only): wgpu-30/glyphon audit before the GPU
  rewrite (`fleet-logs/codex-wgpu30-audit.log`, findings applied:
  persistent glyph state, prepare/render/trim order, focused dock icon
  last, row-overflow pre-check, Mod+K) + final review
  (`fleet-logs/codex-final-review.log`; its high-severity atlas-packing
  panic and medium findings — premultiplied icon blending, no-wrap
  labels, cache retain/invalidate, GPU placeholder tiles — are fixed
  and regression-tested).

## Menu bar + menu panel API (Phase 2)

- **`src/scene.rs`** (`menu_bar_layout`):
  - `BarGlass::{Scrim, Tinted, Solid}` — locked glass ladder (`0.40` scrim default / `0.58` tinted / `0.96` solid, no blur on `Solid`), smooth 6-band top-edge light falloff (`~0.03` peak fading to `0` by `y=24`), top specular hairline (`white 0.05`), bottom hairline (`white 0.09`).
  - `BarContent { app, menus, clock, tray, label_widths }` — caller-supplied menus (`["Window"]` in wrappers/proofs; no dead File/Edit/View/Go), optional `TextEngine::measure` widths with Geist 13px advance-estimate fallback.
  - `BarTrayItem { key, icon: BarIcon, attention, passive }` + `BarIcon::{Themed { path, symbolic }, Pixmap { cache_key, revision }}`. No `matcha-tray` dependency in `shell-renderer`; `shell-ui` adapts SNI/DBusMenu models in Phase 3.
  - **Pixmap cache contract**: `BarIcon::Pixmap` sets `IconItem.path = cache_key`. Callers (`shell-ui`) must pre-seed `IconCache` with the decoded RGBA raster under `cache_key` (embedding `revision` in `cache_key`, e.g. `tray-pixmap://<id>/<rev>.png`, prevents stale animated icons and triggers a GPU atlas rebuild). Both `IconCache::prewarm`, `cpu.rs`, and `gpu.rs` skip prewarming cached keys and draw directly from the cache. Symbolic themed icons are tinted primary; full-color themed icons and pixmaps are never tinted.
  - **`IconItem.opacity`** (default `1.0`, passive tray items `0.55`): honored in both `cpu.rs::draw_icon` and `gpu.rs` (`ICON_SHADER_WGSL` `@location(3) opacity: f32`, premultiplied output).
  - **Geometry**: height `32`, exclusive zone `32`, input regions = hitboxes only, symmetric `16px` left/right padding, `13px` Geist (app `600`, menus/clock `500`, one baseline `BAR_TEXT_Y = 7.5`), app->menu gap `22`, menu gap `18`, clock->tray gap `14`, tray `18px` icons on `28px` pitch with `26px` hitboxes (`2px` gap), owned Control Center `18px` with `6px` extra gap before tray group (`16px` total). Hover pill `white 0.10`, open pill `white 0.16`, radius `6`. Attention dot `4px` accent at `y = 26`.
  - **Overflow & empty fallback**: tray slot budget is `min(width_slots, BAR_MAX_TRAY_SLOTS (8))`; when exceeded, the leftmost slot becomes `BarHit::TrayOverflow` (chevron glyph `\u{2039}` since `assets/icons-owned` has no chevron SVG yet — no new SVG artwork added in Phase 2). Empty tray renders Control Center + clock only (zero fake status icons).
  - Legacy `menu_bar` / `menu_bar_live` remain as thin wrappers around `menu_bar_layout` using `proof_bar_tray_fixtures()` (explicitly named fixture items) so existing callers (`shell-ui`) keep compiling until Phase 3.
- **`src/menu.rs`** (`menu_panel`, `menu_with_submenu`):
  - `MenuView { title, subtitle, entries, hover, scroll }`, `MenuEntry { id, label, enabled, separator, icon, toggle: MenuToggle, shortcut, submenu }`, `MenuHit::{Parent(i32), Child(i32)}`, `SubmenuLayout`.
  - Panel width clamped `220..=360` (with `1.12x` estimate headroom for wider fallback fonts), radius `12`, locked panel glass `0.88` (`1.0` solid, no blur), 1px outer rim ring (`white 0.10`), full-height shadow (`black 0.28`, extending `6px` below bottom edge to avoid translucent top-band seam), padding `6`, rows `28`, separators `9` (inset `12`), hover pill `white 0.12` radius `6` concentric with panel, disabled `0.45` alpha, `20px` check/radio column (`✓` glyph / filled `6px` dot), optional `16px` icon column (reserved only when any visible entry has an icon), right-aligned `12px` shortcuts and submenu chevron (`›`). Keyboard selection reuses `hover` (no separate focus ring).
  - Scroll cap: `24` visible entries max, `scroll` offset honored, `\u{2303}` / `\u{2304}` indicator rows when more entries exist above/below.
  - Submenu anchor math: child panel opens to the **LEFT** of parent (`MENU_SUBMENU_GAP = 4`), aligned to `parent_row.y - MENU_PAD`; if that would rise above `MENU_RIM`, both panels shift down together preserving row alignment. Combined `Surface` includes rim and shadow margins with separate `MenuHit::Parent` / `MenuHit::Child` hit rects.
  - **`tooltip_pill(title, body, solid)`**: click-through macOS-style tray tooltip pill (radius `8`, glass `0.88`, `12px` text: title `600` + optional body `400`, max 2 lines, width clamped `<= 320px`, empty `input_regions`).
- **`src/icons.rs`**: exposed `pub fn decode_png_bytes(&[u8]) -> Result<RgbaImage, String>` (reused by `rasterize` for files and by `shell-ui` for DBusMenu `icon-data` cache seeding).

## Honest limits / critique

- Fonts in proofs are Noto, not Geist/Maple. Metrics will shift slightly
  on matcha; `menu_bar_layout` accepts shaped `label_widths` from
  `TextEngine::measure` when callers have them, and falls back to the
  tuned Geist estimate otherwise.
- No chevron or checkmark SVG exists in `assets/icons-owned/`, so overflow,
  submenu chevrons, and menu checkmarks use Unicode text glyphs (`‹`, `›`,
  `✓`, `⌃`, `⌄`) rendered by the text engine.
- Proof wallpaper is a gradient stand-in and GPU clear is opaque;
  production clear must be transparent for compositor glass. No blur in
  proof by design, so glass looks flatter/darker than frosted will.
- Dock magnification overlaps neighbors (centers fixed, locked geometry);
  peak icon drawn last. Launcher panel has empty space below 5 rows +
  favorites at 560px height — row count/density decision, not renderer.
- Icon atlas is rebuilt per proof frame from the cache; production
  should keep a persistent atlas and only upload new rasters. Glyphon
  atlas is persistent already. Per-frame instance/uniform buffers are
  proof-grade, not a frame allocator.
- Tray control-center owned icon is dark-on-wallpaper in clear bar;
  owned icons may need a light variant for the clear bar.
- llvmpipe GL is not NVIDIA Vulkan: presentation, VRR, scanout,
  fractional-scale viewporter, layer-shell anchoring still unproven.
- Breeze icons here are the vendored 6.33 tree via relative path
  (`MATCHA_BREEZE_ICONS` / `MATCHA_OWNED_ICONS` env overrides); real
  lookup is icon-theme/desktop-entry work for the daemon.
- **Blur regions**: `Surface.blur_regions` are scene-published panel
  rectangles only; `shell-ui` does not yet submit them via a compositor
  blur protocol, so Umbriel namespace rule behavior on fullscreen catcher
  surfaces needs live verification on matcha.
- **Inline PNG bounds**: `decode_png_bytes` rejects dimensions `> 256x256`,
  non-8-bit depths, unsupported color types, and decoded sizes `> 256 KiB`
  from header info before allocating any output buffer.
- **Responsive menu height & ellipsis**: `menu_panel_fit` /
  `menu_with_submenu_fit` derive visible rows from available output height
  (floor `4`, cap `24`), reposition submenu flyouts independently within
  the output, and truncate overlong labels/headers with `…` reserving
  shortcut and chevron space.
- **Attention dot**: hidden when that item's own menu is open so the 4px
  dot (`y = 26..30`) never straddles the open pill bottom edge (`y = 28`).

## Files for the integrator

- `Cargo.toml`, `Cargo.lock` — wgpu 30 / glyphon 0.12 / cosmic-text
  0.19 / resvg 0.51 / png 0.18; `gpu` feature gates wgpu+glyphon.
- `src/lib.rs` — `TextItem`, `IconItem` (raster keying), `Surface`
  texts/icons/offset, SDF + icon WGSL.
- `src/text.rs` — TextEngine, shaping, CPU glyph draw, font report.
- `src/icons.rs` — rasterize/cache/prewarm/async loader/atlas pack.
- `src/scene.rs` — bar/dock/launcher with real content + icon roots.
- `src/cpu.rs` — CPU composite (quads -> icons -> text), PNG writer.
- `src/gpu.rs` — wgpu 30 backend, 3 pipelines, glyphon integration.
- `src/main.rs` — proof composite + prewarm + proof outputs.
- Proofs: `proof-cpu.png`, `proof-cpu@2x.png`, `proof-gpu.png`,
  `proof-gpu@1.5x.png`. Logs: `fleet-logs/`.

Merge note: scene builder signatures changed (`menu_bar(width, tinted,
solid)`, `launcher(rows, selected, favorites, first_screen, solid)`,
`DockApp { name, icon, .. }`, `cpu::render(surface, scale, cache, text)`,
`GpuRenderer::render_offscreen(&mut self, surface, scale, cache, text)`).
