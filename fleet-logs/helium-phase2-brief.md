# Phase 2: menu bar scene + tray menu scene — Helium (AGY)

Fleet: Helium/AGY builds, Astra/Codex critiques, coordinator
integrates/verifies. Phase 1 tray crate is done and verified
(8/8 tests). This phase is renderer-only: shell-renderer scene
builders + tests. No shell-ui wiring yet (Phase 3), no commit/push,
no live matcha, no ~/Personal or ~/Brain. cargo at
~/.cargo/bin/cargo, timeout 115 per shell call, rerun incrementally.
Baseline: shell-renderer cargo test 30/30 before your changes; keep
every existing test green (update assertions only where this brief
intentionally changes geometry/typography, and say so).

Read first: fleet-logs/helium-brief.md (design locks),
~/workspace/design-brief-pack/TOKENS.md + COMPONENTS.md menu-bar
sections, shell-renderer/src/scene.rs menu_bar_live (current),
shell-renderer/src/lib.rs (Surface/Quad/TextItem/IconItem),
tray/src/model.rs (TrayItem, MenuNode, IconCandidate — the data
your scene consumes; shell-renderer must NOT depend on matcha-tray:
define renderer-side view structs, shell-ui adapts in Phase 3).

## Design target: iOS/macOS Tahoe menu bar + menus
References in spirit: macOS Tahoe menu bar (translucent scrim,
semibold app name, regular-weight menus, status icons airy on a
uniform pitch, clock right), iOS status bar rhythm, macOS menu
(radius ~12, translucent glass, 28px rows, checkmark column,
shortcut right-aligned muted, separator hairlines, hover pill).
Brayan's locks: Geist, one type size in bar, glass ladder
scrim 0.40 default / tinted 0.58 / solid 0.96 (polish, don't
re-ladder), blur regions published for Umbriel, no fake status
icons, no labels on tray glyphs, optically centered everything.

## Deliverable 1: menu bar layout (scene.rs)
New API (keep menu_bar/menu_bar_live working as thin wrappers for
existing callers/proofs, delegating to the new layout with proof
tray items):

- `pub enum BarGlass { Scrim, Tinted, Solid }`
- `pub struct BarTrayItem { pub key: String, pub icon: BarIcon,
  pub attention: bool, pub passive: bool }`
  `pub enum BarIcon { Themed { path: PathBuf, symbolic: bool },
  Pixmap { cache_key: PathBuf, revision: u64 } }`
  Pixmap icons: IconItem.path = synthetic cache_key; shell-ui
  pre-seeds IconCache with the raster (CPU/GPU paths already skip
  cached keys in prewarm and draw from cache). Document that
  contract in code + README. Symbolic themed icons get tinted
  primary; full-color/pixmap never tinted. Passive items render
  at reduced opacity — add `opacity: f32` to IconItem (default
  1.0) and honor it in cpu.rs draw_icon and gpu.rs icon instance
  (check how tint is encoded in the shader; extend cleanly,
  keep CPU/GPU parity, add tests).
- `pub struct BarContent { pub app: String, pub menus: Vec<String>,
  pub clock: String, pub tray: Vec<BarTrayItem>,
  pub label_widths: Option<Vec<f32>> }`
  label_widths = measured widths for [app, menus..., clock] from
  TextEngine::measure when caller has them; None = improved
  estimate. Menus are caller-provided (Phase 3 passes
  ["Window"] beside the app name; proof passes the same — no dead
  File/Edit/View/Go in proofs anymore; COMPONENTS.md fallback is
  app name + window actions + settings + quit).
- `pub enum BarHit { AppMenu, Menu(usize), Tray(String),
  TrayOverflow, ControlCenter, Clock }`
- `pub struct BarState { pub hover: Option<BarHit>,
  pub open: Option<BarHit> }` (open = menu currently shown,
  stronger pill than hover)
- `pub fn menu_bar_layout(width: f32, glass: BarGlass,
  content: &BarContent, state: &BarState) -> (Surface, Vec<(Rect, BarHit)>)`

Geometry/typography spec:
- Height 32, exclusive zone 32, input regions = hitboxes only.
- Type: 13px Geist, app 600, menus 500, clock 500, one baseline,
  optically centered (justify the y you pick in a comment).
  Left pad 16, right pad 16 (symmetric). App->first menu gap 22,
  menu gaps 18, measured from label widths (not fixed hitboxes).
  Hitbox = label width + 16, pill inset (x-8, y 4, w+16, h 24,
  radius 6): hover white 0.10, open white 0.16. No pill at rest.
- Right cluster, right-aligned to pad 16: clock, gap 14, tray
  glyphs 18px on 28px pitch optically centered, control-center
  owned icon 18px at left end of cluster with gap 6 before tray
  group (or uniform pitch — pick, justify, test). Attention:
  4px accent dot centered under glyph (y ~26) — subtle, iOS-like.
  Passive: opacity 0.55.
- Overflow: tray area is bounded so left menus and right cluster
  never collide: compute max tray slots from width; excess items
  collapse into one overflow chevron hit (owned icon if a suitable
  one exists in assets/icons-owned, else draw chevron with quads/
  text glyph — check assets first; do not add new SVG artwork in
  this phase without flagging it). Overflow hit present only when
  items are hidden. Layout must stay correct at 1280 and 2560 and
  with 0, 1, 8, 20 tray items (tests).
- Empty tray: cluster is control-center + clock only. No fake
  battery/wifi/volume glyphs anywhere in the new path. The legacy
  menu_bar() proof wrapper uses proof tray items (breeze symbolic
  battery/audio/network as BarTrayItems) so old proofs still show
  a populated bar — that is fixture data, clearly named.
- Glass: scrim/tinted/solid alphas as locked; add top specular
  hairline (white ~0.05) + bottom hairline (white ~0.09) + a
  subtle vertical light falloff (second quad, top half lighter by
  ~0.03 alpha) for depth. Blur region = full bar rect except
  Solid (none). Justify any alpha deviation in reply.

## Deliverable 2: tray/app menu scene (scene.rs or new menu.rs)
Renderer-side view model (no matcha-tray dependency):
- `pub struct MenuEntry { pub id: i32, pub label: String,
  pub enabled: bool, pub separator: bool, pub icon: Option<BarIcon>,
  pub toggle: MenuToggle, pub shortcut: String,
  pub submenu: bool }` with `MenuToggle::{None, Check(bool),
  Radio(bool)}`. Caller passes visible entries only.
- `pub struct MenuView { pub title: Option<String>,
  pub subtitle: Option<String>, pub entries: Vec<MenuEntry>,
  pub hover: Option<i32>, pub scroll: usize }`
  Title/subtitle = tray item label + tooltip text header (macOS
  status-menu style), omitted for app/window menus if caller
  passes None.
- `pub fn menu_panel(view: &MenuView, solid: bool)
  -> (Surface, Vec<(Rect, i32)>, f32)` returning surface, row
  hitboxes (entry ids), and panel width. Height from content,
  capped: max 24 rows visible, scroll offset honored, scroll
  indicators (chevron rows or fade quads) when more above/below.
- Submenu flyout: `pub fn menu_with_submenu(parent: &MenuView,
  child: &MenuView, parent_row: i32, solid: bool) -> ...` or an
  equivalent composition the shell can offset: child panel placed
  to the LEFT of parent (menus anchor at right edge), aligned to
  the parent row, clamped. Design the API so Phase 3 can place
  the combined surface in a fullscreen catcher; document anchor
  math. Hitboxes must distinguish parent vs child rows
  (enum MenuHit { Parent(i32), Child(i32) } or similar).
- Menu styling: width = clamp(longest label + chrome, 220, 360);
  radius 12; glass alpha 0.88 (locked panel glass) or justify
  0.82 menu translucency vs TOKENS; rim hairline white 0.10;
  shadow quad offset y+6 black 0.28 radius 12 (behind panel);
  padding 6; row height 28; label 13px 400 (500 hover? no —
  macOS keeps weight, pill carries state); disabled label
  secondary at 0.45 alpha; check/radio column 20px (checkmark
  glyph: owned icon if exists else text "✓" — check assets;
  radio = filled dot quad); icon 16px after check column;
  shortcut right-aligned 12px secondary; submenu chevron right
  ("›" text or owned icon); separator hairline inset 12px,
  9px total height; hover pill white 0.12 radius 6 inset x 6
  (concentric with panel radius/padding); header title 13px 600,
  subtitle 12px secondary, separator under header.
- Keyboard selection = hover id (same pill). No separate focus
  ring in menu (macOS).

## Deliverable 3: tests + proofs + docs
- Unit tests: bar layout (hitboxes non-overlapping + ordered,
  symmetric pads, one size/baseline, weights, glass alphas +
  blur regions per mode, hover/open pill presence, attention dot,
  passive opacity, overflow at narrow width + many items, empty
  tray cluster), menu panel (width clamp, row geometry, separator,
  disabled, toggle column, shortcut/chevron placement, scroll cap
  + indicators, submenu flyout position + hit separation),
  IconItem opacity in CPU render (pixel check).
- Proof renders: extend shell-renderer proof binary or add a
  --proof-menubar mode writing PNGs into a dir arg: bar closeup
  1920 wide at 2x (scrim, tinted, solid), bar with hover + open
  pill + attention + passive + overflow, tray menu with header/
  check/radio/separator/disabled/shortcut/submenu flyout open,
  app menu, window menu. Composite over a calm gradient/wallpaper
  stand-in (existing cpu wallpaper). Render, LOOK at the images
  yourself if your tooling allows, iterate on spacing/centering
  before replying; list what you critiqued and changed.
  Save proofs under fleet-logs/proofs-phase2/ (coordinator will
  review visually; do not commit binaries larger than ~2MB total
  without flagging).
- Update shell-renderer/README.md menu-bar section: new API,
  pixmap cache contract, overflow/fallback behavior, honest limits.
- cargo test in shell-renderer green; also cargo test --features
  gpu if it builds in reasonable time (llvmpipe may be absent;
  report honestly). Do not break shell-ui compile: it calls
  menu_bar_live — keep signature or update the call site minimally
  (Phase 3 does full wiring; a compile-preserving touch is fine,
  flag it).

Reply: files changed, exact test counts, geometry decisions +
justifications, proof list, what you visually critiqued/changed,
open risks, anything needing Brayan/coordinator decision.
