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

## Honest limits / critique

- Fonts in proofs are Noto, not Geist/Maple. Metrics will shift slightly
  on matcha; hitbox widths in `menu_bar` are fixed, not shaped-measured
  (Codex flagged this too) — measure before wiring real menus.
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
  Breeze icons here are the vendored 6.33 tree via relative path
  (`MATCHA_BREEZE_ICONS` / `MATCHA_OWNED_ICONS` env overrides); real
  lookup is icon-theme/desktop-entry work for the daemon.
- No text editing/caret, no ellipsis truncation yet (labels are
  no-wrap single-line; overlong titles clip at surface bounds only).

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
