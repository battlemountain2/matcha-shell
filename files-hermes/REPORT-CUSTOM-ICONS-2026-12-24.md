# Hermes Files custom icons, no Breeze, tags optional — 2026-12-24

VM only, matcha off. Branch `feature/hermes-custom-icons` from
`feature/hermes-identity` bbd2eef.

Brayan: no Breeze here, custom high-res SVGs, keep Hermes
featureset and expand it, tags optional.

## Delivered
- 39 original SVG masters in `files-hermes/icons/` (256 geometry,
  tight 216 viewBox so icons fill optical box), generator
  `icons/generate.py`: folder back tab + front panel, one 12:00
  light, gradient, specular top rim, inner shade, bottom bevel,
  soft contact shadow, glyph optically centered. References for
  quality only (macOS depth, Raycast clarity); no artwork copied.
- Places: Home Desktop Documents Downloads Pictures Music Videos
  Trash Favorites Recent Cloud (`matcha-place-*`).
- Folder colors: Matcha Sage Blue Cyan Magenta Orange Red Grey
  Graphite Sand Clay. Work/media: Development Git Database Design
  Notes Books Charts Important GIS School Archive Images Audio
  Games Podcasts Slides Text.
- Core catalog custom-only (`matcha-*` enforced by test), picker
  search/categories unchanged, per-folder override > place >
  default, persist/reset. Legacy Breeze names in saved config
  migrate to custom equivalents, never render Breeze.
- Tags optional: `FilesSettings.show_tags`, default ON (preserves
  Hermes behavior), persisted `show_tags = true|false`. Off hides
  sidebar Tags section, row chips, tag drop targets
  (`sidebar_sections()`, `chips()`, `tag_drops_enabled()`, CSS
  `window.tags-off`). Render shows tags-off state + toggle.
- Hermes featureset kept: tabs, Favorites/Locations sidebar,
  status bar, Details default/Gallery/Columns optional, pin LINK
  vs move-into, Quick Look spacebar, Mod+K, glass solid-until-blur.
  Expanding: folder icon picker, GIS/School custom folders,
  tags toggle, legacy migration.
- Renders: `render4/hermes-custom-icons-2400x1500.png`,
  `render4/icon-sheet-1800x1500.png` (16/24/32/48/64).

## Tests
- Rust core 9/9 (custom catalog, migration, tags toggle persist).
- Python model/theme 46/46.

## Critique (Codex/Astra, fleet-logs/codex-astra-custom-icons.md;
agy headless permission-denied, logged)
- Procedural ceiling ~75%: one template + math glyphs. Next jump
  is hand-authored masters, esp. Matcha folder, Home, Downloads,
  Pictures, GIS, Trash, plus dedicated 16/24 optical cuts (current
  sheet is scaled masters, glyphs thin at 16).
- Soften tab shoulder, restrain white rim, remove black band,
  softer shadow, glyph weight normalization, pale-folder glyph
  contrast.
- Astra suggests tags default off + remove persistent "Tags off"
  footer; kept default on for Hermes continuity, Brayan decides.
- Hermes GTK wiring/compile still matcha tomorrow.
