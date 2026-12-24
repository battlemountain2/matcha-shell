# Matcha launcher — live logic

VM only. Matcha/mocha untouched, nothing published. Std-only Rust crate
(no dependencies), because this is daemon logic: per-keystroke, inside
the wgpu shell process, with selection/generation invariants worth
holding in types. The Python calculator in `~/workspace/swarm-calculator`
stays the behaviour spec; `src/calc.rs` ports its claim-vs-fall-through
routing contract for the core shapes.

## Run

```sh
~/.cargo/bin/cargo test                     # 40 tests
~/.cargo/bin/cargo run -- "2 x 2"           # demo against real VM .desktop dirs
~/.cargo/bin/cargo run -- libre
~/.cargo/bin/cargo run -- "thank you in spanish"
```

Demo verified on this VM: scans `/usr/share/applications`, finds 4 apps
(ImageMagick, LibreOffice, picom, Vim; NoDisplay entries excluded).
`2 x 2` → `4` on top, `libre` → LibreOffice, `vim` → Vim,
`thank you in spanish` → `gracias`, `5 km in miles` → `3.1068559612 miles`,
`clip` → Clipboard History command.

`proof.html` is an interactive logic proof (favorites row of 6 with real
VM icons + Matcha-owned Clipboard/Settings tiles, Airy/Dense toggle,
Mod+K menu, hint retirement, async-batch selection stability demo).
Frosted 0.88, blur 52, Geist/Maple Mono stacks. Ctrl+K stands in for
Mod+K in the browser. It mirrors the Rust state machine; it is not the shell.

## What's here

- `src/lib.rs` — provider model (`Provider` trait, sync vs async),
  `Item`/`Hit` with stable ids, accent-folding fuzzy scoring
  (exact > prefix > word-prefix > substring > subsequence), frecency
  (capped boost, never buries an exact match), deterministic ranking
  (score, provider, title, id) with dedup. Ranking recomputes from
  `base_score`, so re-ranking cannot corrupt scores.
- `src/desktop.rs` — `.desktop` parsing (sections, localized keys,
  NoDisplay/Hidden, OnlyShowIn/NotShowIn vs `Matcha`, Exec field-code
  stripping, theme vs path icons) and XDG scanning with precedence +
  hidden-override masking. Providers: Apps, Commands registry
  (Clipboard, Settings, density toggle, Translate, Lock/Sleep/Restart/
  Shut Down), Files stub (in-memory index, async, root-capped),
  Clipboard (pinned-first page, root-capped, exact match can't be
  capped out by a weak pinned hit). Existing apps keep real/Breeze
  icons (`IconRef::Theme/Path`); `IconRef::Matcha` is Matcha-owned only.
- `src/calc.rs` — calculator + offline ES/EN translate routing.
  Claims: natural math (`2 x 2`, `two plus two`, `dos mas dos`,
  `15% of 80`, sqrt/powers/percent), units + affine temperature
  (`5 km in miles`, `5km in m`, `100 f to c`, Spanish unit names),
  dates (`days until christmas`, `dias hasta navidad`), translate
  triggers with honest offline-miss card (miss scores low so it never
  shadows a real app). Everything else falls through: `vim`, `42`,
  `route 66`, ISO dates, cross-dimension units.
- `src/state.rs` — the live launcher:
  - Density: Airy two-line default (56px, subtitle), Dense single-line (36px).
  - Favorites: max 6, pin/unpin/reorder/move, full row fails loudly
    instead of evicting. Mod+1..6 on empty root only.
  - Persistence v1: hand-editable line format (`density=`, `hint_*`,
    `fav=` percent-escaped), tolerant of unknown/corrupt lines,
    cap+dedup enforced on load. Daemon writes atomically (tmp+rename).
  - Hint state machine: Mod+K hint visible only on first root screen
    (root page, empty query, menu closed); retires on first Mod+K open
    or after 5 root shows; only Settings resets it. `Launcher::on_open`
    drives shows, once per open.
  - Pages (Root/Clipboard/Files/Translate, no tab strip) + Mod+K
    action sets per page and per provider: primary first, item actions,
    page actions after separator, truthful only (no dead pin when
    favorites full, no copy on translate miss, Clear History confirms,
    item delete uses undo).
  - Keyboard: arrows wrap, Ctrl+N/P, PageUp/Down clamp by 8, Home/End,
    Enter, layered Esc (menu > page > close), Backspace-on-empty leaves
    page, Ctrl+P pins on clipboard page / moves up elsewhere, Ctrl+C
    copy, Ctrl+Backspace delete clip.
  - Selection stability: typing resets to top sync result; async
    batches merge by generation and never steal selection (selected id
    survives re-rank wherever it lands; stale generations and
    pre-page-switch batches are dropped; query edits invalidate
    in-flight work immediately).

## Tests — 40/40

`tests/launcher.rs`: fuzzy tiers + accent folding, deterministic rank +
dedup, frecency tie-break vs exact, keyword below title, desktop parse
(hidden/localized/action sections/icon kinds), real VM app-dir scan,
calc claim shapes (math/units/temp/dates/translate/miss), fall-through
set, calc outranks apps, favorites cap/reorder, persistence roundtrip +
corruption tolerance, density, hint visibility + retirement, async
selection stability + stale generation + nearest-fallback + typing
reset, keyboard wrap/page/Esc layers/Mod+K retirement/favorite chords,
action truthfulness + clipboard confirm rules, provider contracts
(commands/files cap/clipboard pinned-first), plus critique regressions
(page-switch batch kill, re-rank score integrity, hidden masking,
unicode ops, clipboard exact-match cap, Ctrl+P context).

## Critique

AGY reviewed live (`fleet-logs/agy-critique.md`); Codex's workspace tool
failed to start (`fleet-logs/codex-critique.md`), so AGY is the reviewer
of record. Fixed from critique, with regression tests: page transitions
and query edits now invalidate async batches (P0), ranking recomputes
from base score, duplicate Copy action removed, translate miss can't
shadow apps or offer copy, clipboard pin state is typed not
subtitle-parsed, clipboard root cap sorts before truncating, hidden
user `.desktop` overrides mask system entries, XDG_DATA_HOME honored,
`2×3`/`6÷2` work, ISO dates fall through, invalid dates refused,
Ctrl+P/C/Backspace chords implemented, menu index clamped on batch,
PageUp/Down clamp, Mod+K case-insensitive, `5km in m`, percent-of
commas + `% de`.

Known limits / not yet done (deliberate):
- Calc port is routing-core, not the full Python shape list (tip/split,
  compound units, full Spanish grammar, timezone math, currency).
  Unported shapes fall through, never guess. Port test-for-test next.
- Translate dictionary is a ~60-entry stub; real bundle per
  `swarm-calculator/TRANSLATE_STUB_SPEC.md` (TSV, lazy load, ≤2 MB).
  Bare `<phrase> in spanish` claiming is per spec; miss scores low.
- Files provider is an index stub; real one is daemon-fed async.
  Clipboard storage/history rules live in `swarm-clipboard`.
- Favorites row keyboard focus (arrow into the row on empty) not built;
  Mod+1..6 + mouse cover v1. Full-favorites pin absence is silent in
  the menu; shell should toast why.
- `.desktop`: no TryExec check, no subdir recursion, Exec quoting for
  launch argv is the daemon's job, relative `Icon=foo.png` treated as
  theme name. Commands' `opens_page` resolves via registry lookup by id.
- Spanish decimal comma `3,1415` still parses as thousands (only
  `0,125`-style and 1–2 digit fractions are decimal); ambiguous by nature.
- Hint shows cap is 5 root opens, not strictly first-open-only; Brayan
  can tighten to 1. Mod+K chord is locked per 2026-12-23 pick; footer
  prints `Mod K`, never a Mac glyph.

## Integrator notes

- Wire sync providers (calc, apps, commands) per keystroke into
  `Launcher::set_query`; feed files/clipboard via `apply_batch` with the
  returned generation. Anchor scroll to `selected_id`, not index, so
  async rows landing above don't push the highlight off-screen.
- Empty root = favorites row (resolve ids to items) + suggestions;
  providers return nothing on empty query by design.
- Persist `PersistedState::serialize()` on density/favorite/hint change,
  atomically. Call `on_open()` once per launcher open.
- Icon resolution order (from raycast study): Matcha overrides (owned
  only) > user theme > Breeze > hicolor > generic. Never re-plate
  existing app icons.
- Preview pane only for Files/Clipboard/Calculator/Translate rows;
  plain apps get no empty preview.
