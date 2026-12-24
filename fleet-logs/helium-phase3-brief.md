# Phase 3: shell-ui wiring — Helium (AGY)

Fleet: Helium/AGY builds, Astra/Codex critiques, coordinator
integrates/verifies. Phase 1 tray crate (8/8) and Phase 2 renderer
scene (39/39, gpu 40/40) are verified. This phase wires them into
shell-ui so the live bar shows real tray items and real menus.
No commit/push, no live matcha, no ~/Personal or ~/Brain.
cargo at ~/.cargo/bin/cargo, timeout 115 per shell call, rerun
incrementally (shell-ui builds are slow; check first, test after).

Read: fleet-logs/helium-brief.md, helium-phase2-brief.md,
helium-phase2.log, tray/src/lib.rs + model.rs + host.rs public API
(TrayHandle/TrayCommand/TrayEvent, menu sessions with request_id),
shell-renderer/src/scene.rs menu_bar_layout + menu.rs menu_panel/
menu_with_submenu, shell-ui/src/main.rs (App, Kind, pointer, tick,
proof) and lib.rs (Panel/ShellState).

## Wiring spec

1. Dependency + lifecycle
   - shell-ui/Cargo.toml: matcha-tray = { path = "../tray" }.
   - App owns TrayHandle (spawn at startup), tray_items:
     Vec<TrayItem>, tray_ready/tray_unavailable state, next
     request_id counter.
   - tick(): drain tray events nonblocking. Items -> store, seed
     pixmap icon cache, mark bar dirty. Ready/Unavailable -> log +
     bar dirty (fallback cluster is just CC+clock; no fake icons).
     MenuOpened/MenuUpdated/MenuFailed -> menu state machine (5).
     Log -> eprintln with matcha-shell-ui prefix.
   - Main loop poll timeout: tray events arrive on a channel the
     loop cannot poll with libc::poll easily; the existing loop
     already ticks at <=100ms when idle — drain there. State that
     bound in a comment (<=100ms tray latency) or add a self-pipe
     if trivial. Do not busy-spin.

2. Bar content adaptation (pure, testable — put in shell-ui
   src/menubar.rs as lib module, main.rs consumes it)
   - TrayItem -> BarTrayItem: attention = status NeedsAttention,
     passive = status Passive. Icon via icon_candidates() order:
     themed name resolved through (a) icon_theme_path if set,
     (b) theme dirs breeze-dark, breeze, hicolor under
     /usr/share/icons + ~/.local/share/icons, subdirs status/22,
     status/16, status/scalable, apps/22, apps/scalable,
     scalable/status, scalable/apps, 22x22/status, 48x48/apps,
     extensions svg then png; name ending -symbolic => symbolic
     tint. Pixmap candidate => best_pixmap(target 36) seeded into
     IconCache under synthetic key path
     "matcha-tray://{key}/{revision}" at raster px for scale 1
     and 2 (18 logical, headroom 2) resized via
     matcha_render::icons::resize_bilinear from RGBA conversion.
     No candidate resolves => owned fallback icon
     (launcher-fallback.svg exists) untinted. Cache seeding must
     happen before bar draw/prewarm; stale revisions pruned
     opportunistically (retain set of live keys) so animated icons
     do not leak cache entries.
   - Overlay icon: not rendered in bar this slice; document.
   - BarContent: app = focused_app, menus = ["Window"], clock,
     tray items, label_widths measured via TextEngine::measure
     cached keyed by (app, clock) — remeasure only on change,
     never per hover frame.
   - BarGlass from config: read matcha-settings config at startup
     (existing solid read): menu_bar Frosted -> Tinted, Solid ->
     Solid, Clear -> Scrim (Brayan 2026-12-24 scrim default;
     comment the override), solid_background -> Solid regardless.
   - scene_for(Bar) uses menu_bar_layout; store last hits +
     BarState in App for pointer routing. Prewarm bar icons on
     items change.

3. Pointer routing on bar (replace px-threshold hack)
   - Motion/enter: hit test stored hits -> BarState.hover; mark
     bar dirty only when hover changes. Leave: clear hover.
   - Tooltip: hovering a Tray hit >=600ms shows tooltip pill
     (item label + tooltip title/text, whichever present) in the
     menu overlay surface (4) with empty input region
     (click-through), anchored under the icon, clamped. Moving
     off or pressing dismisses. Add a small tooltip scene builder
     to shell-renderer menu.rs (+test) or panels.rs — renderer
     preferred, macOS pill: radius 8, glass 0.88, 12px text,
     title 600 + body 400 two lines max, width clamp 320.
   - Press left: AppMenu -> open app menu; Menu(0) -> window
     menu; Tray(key) -> item_is_menu ? open tray menu :
     Click Primary at (px, 32); TrayOverflow -> overflow menu;
     ControlCenter -> daemon control-center toggle; Clock ->
     daemon notifications toggle.
   - Press right: Tray(key) -> open tray menu (DBusMenu; on
     MenuFailed fall back to Click Context at anchor); AppMenu/
     Menu -> same as left; others ignore.
   - Press middle (0x112): Tray -> Click Secondary.
   - Axis/wheel over Tray hit: Scroll delta = sign * 120
     (DBusMenu/SNI convention), horizontal if axis horizontal.
     Check smithay PointerEventKind::Axis shape in this version.
   - BarState.open tracks the hit whose menu is open (pill).
   - Pure routing fn in menubar.rs: (hit, button, item_is_menu)
     -> BarAction enum; unit tests cover every branch.

4. Menu overlay surface
   - New Kind::Menu, namespace "matcha-menu", Layer::Overlay,
     fullscreen catcher, exclusive keyboard, created on show /
     destroyed on hide like panels. Blur = menu panel rect(s)
     only. Update root README namespace regex + panel list.
   - MenuState in menubar.rs (pure-ish): source enum
     App | Window | Tray { key, request_id } | Overflow,
     root MenuView, child Option<(parent_id, MenuView)>,
     hover id, scroll, anchor Rect (bar hit), keyboard index.
     Scene composition: menu_panel/menu_with_submenu offset so
     panel top = 36 (bar 32 + 4 gap), right edge aligned to
     anchor right + 8 clamped inside output; app/window menus
     left-aligned to anchor left - 8. Submenu flyout left.
   - Tray menu entries: adapt MenuNode tree (visible only):
     label, enabled, separator, toggle Check/Radio from
     toggle kind+state, shortcut_display(), submenu =
     is_submenu(), icon: icon_name themed lookup (16px, symbolic
     tint if -symbolic) else icon_data PNG decoded + seeded
     cache (synthetic key by hash) else none. Header title =
     item label, subtitle = tooltip text/title if non-empty and
     different from label.
   - Hover submenu row (150ms dwell or immediate — pick, document)
     -> send OpenSubmenu{request_id,id} once per row per session,
     show child from current tree immediately if children already
     populated; MenuUpdated refreshes tree + child, preserving
     hover by id where possible.
   - Click entry: separator/disabled/submenu-parent = no-op
     (submenu parent opens flyout); else MenuEvent{request_id,
     key, id, timestamp} + close. App/Window/Overflow entries
     dispatch local actions (6).
   - Keyboard: Up/Down move hover skipping separators/disabled
     (wrap), Right opens submenu / moves into child, Left closes
     child, Enter activates, Esc closes (child first), Home/End.
     Pure nav logic in menubar.rs + tests.
   - Outside click / Esc at root: close + CloseMenu{request_id}
     for tray source. Opening any menu closes the previous
     (tray session CloseMenu sent). Item removal while its menu
     open: close menu. MenuFailed for current session: close
     overlay, send Click Context fallback at anchor, log.
     Stale request_id events ignored.
   - Scroll: wheel over menu adjusts scroll (rows), hover follows
     pointer; long menus use menu_panel scroll cap.

5. App / Window / Overflow menus (local entries, real actions)
   - App menu: "Settings..." shortcut "Mod+," -> daemon
     settings toggle; "Lock Screen" -> daemon lock toggle;
     separator; "Quit {app}" shortcut "Ctrl+Q" -> close focused
     wlr toplevel handle; disabled when no wlr handle/focused
     window (ext-list/proc fallback cannot close — honest
     disabled, tooltip not available in menu, comment it).
   - Window menu: one entry per window (title, fallback app_id),
     check on activated, click -> activate_window(index);
     separator; "Minimize" / "Close Window" acting on focused
     wlr handle (set_minimized/close), disabled without handle.
     Empty window list: single disabled "No Windows" entry.
   - Overflow menu: hidden tray items (beyond bar slots — compute
     from last layout: items not in hits), icon + label, click =
     same as left-click on that tray item. Header none.
   - Entry ids: local negative ids or separate action map in
     MenuState; keep DBusMenu ids untouched for tray source.

6. Proofs + tests + docs
   - shell-ui --proof: add proof-menubar-live.png (desktop-width
     composite: bar with fixture tray items incl. pixmap-seeded
     icon, attention, passive, overflow + tray menu open with
     submenu) and proof-app-menu-live.png, into the proof dir;
     also render into fleet-logs/proofs-phase3/ by running it.
     Existing proofs keep working.
   - Tests: menubar.rs unit tests (routing, adaptation order with
     temp icon dirs, MenuNode->entries, keyboard nav, overflow
     hidden set, glass mapping). shell-ui cargo test green.
   - Sweep: cargo test in tray, shell-renderer, shell-ui;
     cargo check shell-ui. Report exact counts per crate.
   - Docs: root README (tray system + matcha-menu namespace),
     shell-renderer README if tooltip builder added there.
   - Honest limits list: overlay icon, <=100ms drain latency,
     ext-toplevel close/minimize, Geist absent on VM.

Reply: files changed, exact test counts per crate, proof list,
decisions/justifications, visual critique of proofs, open risks.
