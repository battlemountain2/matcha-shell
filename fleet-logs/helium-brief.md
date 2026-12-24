# Slice A: menu bar + tray — Helium (AGY) build brief

Fleet roles (Brayan, 2026-12-24): Helium/AGY builds implementation,
Astra/Codex critiques design/code, coordinator integrates + verifies.
Logs must use those names: Astra = Codex, Helium = AGY.

## Where
- Worktree: ~/workspace/matcha-eng-menubar-tray
- Branch: feature/eng-menubar-tray, base feature/design-overhaul 1c3e4f8
- VM only. Live matcha untouched: no SSH, no installs, no deploys.
- Do NOT commit or push. Leave the working tree; coordinator verifies,
  commits, pushes.
- Do not touch ~/Personal or ~/Brain. No agent logs/drafts in Personal.
- cargo is at ~/.cargo/bin/cargo (export PATH=$HOME/.cargo/bin:$PATH).
  VM is slow (1.5 CPU): builds take minutes, use timeout 115 per call
  and incremental reruns. Baseline: shell-renderer cargo test 30/30.

## Design source of truth
- ~/workspace/design-brief-pack/TOKENS.md + COMPONENTS.md (read the
  menu-bar sections). Universal design workflow: real references
  (macOS Tahoe / iOS status bar + menus), optically centered, macOS
  depth, no vibecoded labels, no fake status icons.
- Locked: Geist UI, Maple Mono numbers, glass 0.88 panels, blur owned
  by Umbriel (publish blur regions, never fake blur), dock peak 1.4,
  existing apps keep real/Breeze icons, custom icons only for
  Matcha-owned surfaces, Mod+K language (no Cmd).
- Menu bar background setting exists (settings crate: clear default /
  frosted / solid). Brayan 2026-12-24: clear bar over wallpaper felt
  unpolished, so the current default is a tinted scrim (alpha 0.40) +
  blur; tinted 0.58; solid 0.96. Keep that ladder, polish it.

## Current state (coordinator draft, uncommitted)
New crate `tray/` (matcha-tray, zbus 5 async-io, futures-lite,
async-channel; Cargo.lock generated, zbus 5.19 fetched):
- src/model.rs: TrayItem/MenuNode/Pixmap model + pure parsers for
  SNI properties and DBusMenu layout (mnemonics, toggles, shortcuts,
  pixmap ARGB->RGBA, best-size pick, service normalization) + unit
  tests. Parsers are total (bad peer data -> defaults, no panics).
- src/host.rs: tray thread. Claims org.kde.StatusNotifierWatcher when
  free and serves the watcher interface; otherwise registers as
  StatusNotifierHost with the existing watcher and mirrors its items.
  Signal-driven (item New* signals debounced 120ms, NameOwnerChanged
  cleanup, watcher death -> claim, replacement -> host mode),
  DBusMenu AboutToShow/GetLayout/Event, Activate/SecondaryActivate/
  ContextMenu/Scroll, reconnect with backoff, Unavailable event when
  no session bus.
- src/lib.rs: spawn() -> TrayHandle { commands, events }.
Known compile errors (cargo check --tests, 8 errors):
1. async_io crate not a direct dependency (Timer used in host.rs):
   add async-io = "2" to tray/Cargo.toml.
2. futures_lite::future::Either does not exist: futures-lite race
   returns Either from futures_lite::future? Check actual API
   (futures_lite::future::race returns Either in futures-lite 2.x?
   compiler says no: use match on race of tagged futures instead).
3. model.rs as_str/unwrap lifetime specifiers.
4. host.rs add_match_rule error type mismatch (zbus::fdo::Error vs
   zbus::Error): map_err into zbus::Error or handle separately.
5. conn.executor().spawn(fut) needs a name arg: spawn(fut, "name").
6. model.rs test Dict::new takes &Signature.

## Phase 1 (this dispatch): tray crate green + integration proof
1. Fix the compile errors above with minimal changes. Keep the
   architecture; flag in your reply if any part is unsound.
2. `cargo test` in tray/ green (unit tests in model.rs).
3. Add integration test tray/tests/bus.rs:
   - Spawn a private dbus-daemon (--session --print-address --fork?
     manage PID, kill at end). Skip gracefully if dbus-daemon missing.
   - Point DBUS_SESSION_BUS_ADDRESS at it (single test fn, sequential
     phases, env mutation contained).
   - Fake SNI item on a second zbus connection: serve
     org.kde.StatusNotifierItem properties (Id, Title, Status,
     IconName, IconPixmap with a real 22x22 ARGB pixmap, Menu path,
     ItemIsMenu=false) + Activate/SecondaryActivate/ContextMenu/Scroll
     recording calls, and com.canonical.dbusmenu (GetLayout with
     label/checkmark/separator/submenu/disabled/hidden entries,
     Event recording, AboutToShow). Register with the watcher.
   - Assert via matcha_tray::spawn(): Ready{watcher:true}, Items
     contains the fake item with parsed fields + pixmap; Click
     Primary reaches the item; OpenMenu returns parsed MenuNode tree;
     MenuEvent reaches the menu; item disconnect removes it.
   - Phase 2 (host-only): pre-claim the watcher name with a dummy
     connection serving a minimal watcher (or reuse: start fake item
     + a stub watcher that lists it), then spawn tray and assert
     Ready{watcher:false} and the item is mirrored.
   - Independent-peer check: use busctl/gdbus (subprocess) against
     our watcher: introspect org.kde.StatusNotifierWatcher, read
     RegisteredStatusNotifierItems, call RegisterStatusNotifierItem
     with a bogus service and confirm no crash + item dropped after
     failed fetch. This validates wire compat beyond zbus<->zbus.
4. tray/README.md: architecture, watcher/host modes, fallback
   contract, known limits.
5. Reply with: files changed, test results (exact counts), anything
   you changed from the draft design and why, open risks.

## Phase 2 (next dispatch, for context): renderer scene
- shell-renderer/src/scene.rs menu bar: iOS/macOS polish. One type
  size 13, app semibold 600, menus 500, one baseline, measured widths
  accepted from caller (estimate fallback), left pad 16, uniform
  label gaps, hover/open pill (white 0.12, radius 6), tray glyphs
  18px on 28px pitch, attention dot, overflow cap + chevron,
  control-center + clock right cluster, glass ladder scrim/tinted/
  solid with specular hairlines. Layout returns hitboxes
  (AppMenu/Tray(key)/Overflow/ControlCenter/Clock).
- Tray icon source: themed icon path (symbolic tinted) or pixmap via
  synthetic cache key (IconCache pre-seeded; CPU/GPU paths unchanged).
- Menu scene builder: macOS menu (radius 12, glass, rim, shadow,
  28px rows, check/radio column, 16px icons, shortcut right,
  separator hairlines, submenu chevron + flyout column, hover pill,
  disabled dimmed, scroll cap) + hit rows.
- App/Window fallback menus per COMPONENTS.md (no dead File/Edit):
  app menu = Settings, Lock, Quit <app>; Window = real window list
  with focused checkmark + Minimize/Close. Flag this design call.
- No fake battery/wifi/volume icons when tray is empty/unavailable:
  honest fallback = control center + clock only.

## Phase 3 (later dispatch): shell-ui wiring + proofs
- Wire TrayHandle into shell-ui App: drain events in tick, bar scene
  from live items, pointer routing (left Activate / ItemIsMenu or
  right-click opens DBusMenu, middle SecondaryActivate, wheel
  Scroll), menu overlay surface (matcha-menu namespace, fullscreen
  catcher, exclusive keyboard, Esc/outside dismiss, arrows/enter),
  tooltip on hover, icon-theme lookup (icon_theme_path first, then
  breeze-dark/breeze/hicolor status+apps), pixmap cache seeding,
  config menu_bar mapping, proof renders (bar closeups scrim/tinted/
  solid + hover + attention + overflow, tray menu + submenu, app
  menu, desktop composite) at 2x for critique.
