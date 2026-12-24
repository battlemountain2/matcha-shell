# Patch plan: Hermes → Matcha Files (reskin layer only)

Anchors verified against the read-only inspection clone at
`~/workspace/hermes-inspect/hermes` (HEAD 70c44b2). Nothing here was
applied to that clone; this is the integrator's diff description.
Hermes stays a separate GPL-3.0-or-later executable in the monorepo.

## 1. Theme + tokens (no Rust logic change)

- Copy `theme/matcha-dark.toml` to `data/themes/matcha-dark.toml`
  (Hermes' exact 9-key format) and make it the default theme id in
  `src/ui/theme.rs` (`preferences.theme` fallback, currently
  `"azure-glow"`). `tokens_css()` already turns it into `@theme_*`.
- Load order in `src/ui/window.rs` (~line 2506, where `style.css` is
  loaded): tokens_css output → `theme/matcha-tokens.css` (`@matcha_*`) →
  `src/style.css` → `theme/matcha-files.css` overlay. Overlay wins on
  equal specificity; Hermes' `@theme_*` rules stay for unthemed states.
- Fonts: `tokens_css()` font branch gains a Geist UI stack; Maple Mono
  stays for `.monospace`/numbers. Bundle Geist like Maple Mono is
  bundled in `data/fonts/` (check Geist OFL license file alongside).
- Traffic lights: `header.set_decoration_layout(Some("close,minimize,maximize:"))`
  on the `gtk::HeaderBar` (window.rs:137). CSS colors them muted;
  `:backdrop` greys them. Verify Umbriel CSD vs SSD: if Umbriel draws
  its own decorations, this is a no-op and lights come from the shell.

## 2. Glass class + blur handshake (new, small)

- Window starts with **no** glass class = solid (CSS default).
- New `src/ui/glass.rs`: bind `ext-background-effect-v1`, publish blur
  regions from `blur_regions()` (sidebar+header only, model-tested),
  and only on compositor ack add `.matcha-glass` to the window.
  On protocol absence/error, opacity toggle, game mode, or
  reduce-transparency: remove class, add `.matcha-solid`, withdraw
  regions. No restart. This is the main risk: Umbriel toplevel blur is
  unproven; if it only blurs layer-shell surfaces, fallback options are
  an Umbriel window rule keyed to the Files app_id or an Umbriel patch.
  Until proven on matcha, Files ships solid and the CSS is dormant.

## 3. View modes: rename + default (small)

- `src/ui/browser_modes.rs`: `BrowserMode` default `Columns` →
  `Explorer`; labels `List/Grid/Explorer` → `Columns/Gallery/Details`;
  segmented order Details, Gallery, Columns (`.matcha-view-seg`).
- `src/ui/theme.rs` `default_browser_mode()` `"columns"` → `"explorer"`;
  persisted values keep working (`columns` users keep Columns — do not
  yank an existing user's mode). Per-folder override map is new
  (model `ViewState`); Hermes persists one global mode today.
- Columns stays a first-class mode (DnD, Quick Look sync, keyboard) or
  it rots — AGY critique. Budget for that or hide the segment.

## 4. Pin vs move (the real work, `src/ui/window.rs`)

Hermes already has: PINNED section, pin insertion zones, pinned-row
reorder (private `hermes-pin:` string type), sidebar-row file drop =
transfer. Changes, per `PIN_MOVE.md` state table:

- `preferred_pin_drop_action` (~line 2043): return `LINK`, never `MOVE`
  for pin drops. **Data-loss-adjacent; do this first, alone, with a test.**
- `dropped_folder_bookmarks` (~line 2089): stop filtering to
  directories; files pin too. Rename heading PINNED → Favorites.
- Row geometry: top/bottom 25% of a Favorites row = pin insertion,
  center = move into folder. Needs `GtkDropTargetAsync` +
  `gdk_drop_status()` per row to switch LINK/MOVE/COPY by pointer zone
  and Ctrl; plain `DropTarget` can't. Drag ghost label updates live
  (`.drag-ghost-label`).
- Pinned-row drags: keep the private reorder type; refuse file-transfer
  drops from pin rows entirely (no nesting by accident).
- Tag rows are new sidebar targets (LINK, `.drop-tag`); tag storage per
  swarm-files SPEC (daemon index DB + sidecar export, excluded-root
  counts never leak). Chips in Details/Gallery: max 3 + `+N`, matched
  filter tags first (`.tag-chip`).
- Every verb → undo toast (`.undo-toast`) wired to Hermes' existing
  atomic-ops undo; pin/tag/reorder undo is new bookkeeping (model shows
  the inverse ops).

## 5. Keys + parked music

- `win.search` accel `<Control>k` (window.rs:523) → `<Control><Shift>f`;
  new `win.page-actions` on `<Super>k` **and** `<Control>k` (Super may
  be eaten by Umbriel; Ctrl+K is the in-app alias). Page actions menu:
  Open, Open With, Pin/Unpin, Tags…, Move to…, Share via LocalSend,
  Reveal, Trash.
- Music: hide the workspace toggle + player bar, unbind `<Control>m`
  and `<Control><Shift>k`, keep the code. Audio preview lives in Quick
  Look (waveform + play/scrub, instant teardown on close/arrow);
  double-click opens the default player. Do not delete `src/music*`.

## 6. Quick Look + share

- Preview pane becomes Quick Look panel (`.quicklook-panel`): zoom from
  file rect (FLIP, 220ms, fade fallback), one Open button naming the
  default app, two quiet secondaries (Share via LocalSend, Reveal in
  folder), rest behind Mod+K. Hide Share entirely when LocalSend is
  absent — no dead buttons.
- Folder icons: Breeze `folder` geometry with Matcha color variants as
  icon assets `folder-matcha/sage/clay/sand/slate/rose/stone`
  (full-color icons can't be CSS-tinted; `.folder-*` CSS is only the
  symbolic fallback). Existing app/file icons keep theirs.

## Integrator notes

- Port `model/matcha_files_model.py` rules into Rust unit tests first
  (Hermes convention: adjacent `tests.rs` modules, never inline), then
  implement against them. 46 Python tests are the spec.
- Hermes AGENTS.md rules still apply inside that repo: no direct main
  commits, `@theme_*` for every visual state (overlay uses `@matcha_*`
  generated from the same token source — reconcile naming with Brayan
  before merging upstream-style), Lucide-only new icons.
- Rename strata→matcha-files (package/binary/app_id) only after Brayan
  picks Hermes as main Files for good; app_id matters for the Umbriel
  blur window-rule fallback, so decide it before the glass proof.
