# Matcha launcher extras — app grid, calc/translate rows, Mod+K

Piece 3 of the desktop surfaces. Std-only Rust model crate, no rendering,
no I/O, no clock reads. Complements `../launcher` (core list logic); this
crate owns the surfaces around it. Nothing installed, published, or live.

## Run

```sh
~/.cargo/bin/cargo test    # 21 tests
python3 render/render.py ~/workspace/matcha-desktop-surfaces/assets
```

## What's here

- `src/grid.rs` — Mac-style app grid. Search on top, paged 7x4 grid,
  page dots from `page_count()`, favorites first (pinned order) on the
  empty query then alphabetical, ranked fuzzy search while typing
  (exact > prefix > word-prefix > substring > subsequence, accent-folded,
  small favorite boost that never buries an exact match). Arrow keys move
  by cell and flip pages at edges, PageUp/Down clamp, Home/End, Enter
  launches, Esc clears search then closes. Pin cap 14 fails loudly,
  never evicts. `IconRef::Theme` for existing apps (real/Breeze icons,
  never redrawn), `IconRef::Matcha` only for owned surfaces.
  `seed_catalog()` carries real app names for model/render; the daemon
  swaps in the scanned `.desktop` set.
- `src/rows.rs` — calculator + translate launcher rows, claim-vs-fall-
  through routing. Claims: natural math (`2 x 2` = 4, `two plus two`,
  `dos mas dos`, `15% of 80`, sqrt/powers/parentheses), units incl.
  affine temperature (`5 km in miles`, `5km in m`, `100 f to c`, Spanish
  unit names; cross-dimension falls through), date stub rows
  (`days until christmas`, `dias hasta navidad`, injected `Today`), and
  offline ES/EN translate (`thank you in spanish` -> `gracias`,
  `gracias en ingles`, `translate X`, `traduce X`). Falls through: app
  names, bare numbers, ISO dates, unparsed shapes. Scores: calc/unit
  1200, date 1150, translate 1100, app exact ~1000, translate miss 150
  (honest miss row, no copy action, never shadows an app).
  `merged_rank()` merges the extra row with app hits deterministically.
- `src/modk.rs` — Mod+K actions menu. Per-page action sets for Launcher,
  Clipboard, Files, Translate: primary first, item actions, page actions
  after a separator. Truthful only: no pin row when favorites are full,
  no copy/paste on a translate miss, Clear History confirms, clip delete
  is undo. Keyboard: Up/Down wrap, Home/End, Enter runs, Esc closes the
  menu only (layered), typeahead by first letter. Hint state: `Mod K`
  shows only on the first screen (root page, empty query, menu closed),
  retires on first Mod+K open or after 5 root shows, only Settings
  resets it. No tab strip anywhere.

## Renders

`~/workspace/matcha-desktop-surfaces/assets/` at 2400x1500:
`app-grid.png`, `launcher-calc-translate.png` (two states side by side),
`modk-actions.png`. Glass `#232529` at 0.88 over a calm gradient, accent
`#9DB89A` focus ring, centered panels, no labels beyond app names and
shortcuts. Regenerate with `render/render.py <outdir>`.

## Honest limits

- Model only. The wgpu shell owns drawing, blur, icon resolution
  (Matcha owned > user theme > Breeze > hicolor), launching, clipboard
  writes, and persistence of favorites/hint state.
- Render tiles are muted placeholders with generic glyphs, not real app
  icons and not redrawn logos. Real/Breeze icons land with the shell.
- Geist/Maple Mono are the tokens but are not installed on this VM;
  renders fall back to Liberation Sans/Mono. Metrics will shift slightly
  under Geist.
- Translate dictionary is a ~50-entry offline stub. The real bundle
  (TSV, lazy load) replaces the table; the row contract stays.
- Calculator is routing-core: no tip/split, compound units, currency,
  timezone math, or full Spanish grammar. Unported shapes fall through,
  never guess. Date rows are named-day countdowns only.
- Grid: no drag-to-reorder, no folders, no mouse model yet; selection is
  keyboard-first. Favorites cap (14) and hint shows cap (5) are picks
  Brayan can tighten.
- `cargo fmt`/`clippy` components are not installed on this VM and were
  not installed for this piece; code is hand-formatted, tests are green.
