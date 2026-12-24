# Hermes line icons, tags default off (parked, P3)

Brayan rejected render4 rainbow filled folders. Compared original
Hermes (docs/assets/hermes-grid.png, strata-explorer.png) vs
render4 vs new in render5/comparison-2400x1500.png.

Critique of render4:
- Invented filled rainbow folder plates; Hermes has none.
- Sidebar places were colored folder tiles; Hermes is single
  accent Lucide line icons (house/trash/folder/file-text/
  download/music/image/video/hard-drive), stroke 2, round.
- Sans type + card rows; Hermes is mono, flat rows, hairlines,
  translucent wallpaper-dark surfaces, thin borders.
- Picker was a color palette; Hermes identity has one accent,
  theme-recolored (fallback #8bc9eb).

Fix (branch feature/hermes-line-icons from 3e09a8e):
- 32 line SVGs: places = Hermes strata paths (Lucide ISC,
  attribution kept), folder variants hand-authored same
  geometry, folder outline + quiet centered glyph, one accent.
- Catalog: Colors category deleted, default matcha-folder,
  legacy rainbow/Breeze names migrate to plain folder.
- Tags default OFF in core (explicit show_tags=true opts in,
  missing/garbage off), CSS comment + sidebar icon 20px no plate.
- Renders render5: comparison, new window, icon sheet 16-64.
- Tests: Rust core 9/9, Python 46/46.

Parked per Brayan P1/P2 focus. GTK wiring/compile waits matcha.
Accent in render is muted Matcha sage; SVG fallback Hermes blue,
theme recolors live. Brayan eye decides accent.
