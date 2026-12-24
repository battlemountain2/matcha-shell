# Hermes picker: plain glyphs, no icons-in-folder

Brayan 2026-12-24: picker repeated glyph-inside-folder container he
already disliked. Fixed, P3 parked.

- Picker = plain line glyph icons themselves (`matcha-icon-*`,
  full 24 grid, stroke 2). No folder outline container, no nested
  glyph, no opacity hierarchy.
- Folder row: plain `matcha-folder` line icon by default, or
  chosen glyph replaces it (GIS row/pinned = map glyph alone).
- `matcha-folder-lines` retired; legacy `matcha-folder-<glyph>`
  config picks migrate to `matcha-icon-<glyph>`.
- Tags default off unchanged. 31 SVGs total.
- Tests: Rust core 9/9 (incl. catalog has no `matcha-folder-*`),
  Python model 46/46.
- Render: render6/hermes-plain-glyphs-2400x1500.png
