# Final fixes — Helium (AGY), from Astra (Codex) final review

Read the "Must fix before merge" section of
fleet-logs/astra-final-review.log first (findings 1-9 + additional
wiring findings + tests required). Implement all of it. Same rules:
worktree only, no commit/push, no live matcha, no ~/Personal or
~/Brain. cargo at ~/.cargo/bin/cargo, timeout 115 per shell call.

Coordinator decisions where Astra left options:
- #5 Quit: no app-quit operation exists, so the app-menu entry
  becomes "Close {app}" (single-window close, honest label),
  disabled without a captured wlr handle. Window menu keeps
  Minimize / Close Window. Capture stable handle identity
  (ObjectId + handle clone) in the menu action map at build time;
  validate still present at activation; duplicate titles and list
  reorder must not retarget. Fallback sources (ext/proc): window
  rows disabled (no activation capability), not fake-enabled.
- #6 geometry: menu_panel/menu_with_submenu take available height
  (shell passes output height minus bar/gaps); visible rows derive
  from it (cap 24, floor 4); flyout repositions independently to
  stay on output. Labels: measured ellipsis truncation in menu.rs
  using the existing width estimate, reserving shortcut/chevron
  space; long label + shortcut must never overlap (test with
  pixel/geometry assertions, CPU render check if cheap).
- #4 session invalidation: add TrayEvent::MenuInvalidated
  { request_id } emitted when ownership transfer / item removal /
  watcher reconciliation kills the open session's item generation;
  shell closes the menu on it WITHOUT ContextMenu fallback.
  full_resync re-resolves owners for every retained registration
  in both watcher and host modes and reconciles watcher ownership.
  Private-bus test: named item transfers between two live owners
  (old owner stays connected, key unchanged) -> snapshot follows
  new owner; open session invalidated.
- #1 tooltip input region: input_sent becomes Option<Vec<_>>=None;
  first commit always sends region incl. explicitly empty. Test
  the pure decision logic if Wayland surface is not unit-testable
  (extract fn), and state honestly what remains live-only.
- #2 lazy submenu: pending parent id + focus intent recorded on
  open_submenu; MenuUpdated materializes child; stale sibling
  cleared; navigation away/dismiss cancels intent. Unit test in
  menubar.rs simulating OpenSubmenu -> refresh with populated
  children (no pointer motion).
- #3 disabled/secondary: enabled check before open/activate;
  menu activation primary button only; keyboard activation passes
  event.time. Tests for disabled submenu + right/middle press
  dispatching nothing (pure routing/state level).
- #7 pending menu: pending request is interactive state: overlay
  catcher present while pending (or equivalent), Esc/outside-click
  cancels via CloseMenu, send() rejection clears highlight+state,
  compositor surface closure clears logical session. Cancelled
  request never triggers ContextMenu fallback. Tests at state
  level.
- #8 solid sticky: store configured base BarGlass; effective =
  solid override ? Solid : base. Tests Clear->Solid->Clear and
  Frosted->Solid->Frosted.
- #9 PNG bounds: decode_png_bytes enforces max dimensions
  (256x256), max decoded bytes (256KiB) BEFORE allocating output
  (check header info first); reject early, fallback icon. Cache
  decoded inline icons by content hash so submenu hover does not
  re-decode. Test oversized-dimension PNG rejected.
- Additional wiring: seed overflow pixmap icons at menu icon size
  too (zero synthetic-path cache misses at 1x/2x, test); re-seed
  inline menu icons on scale change; SHM damage = union of
  previous + current bounds; daemon verbs: settings show, lock
  (dedicated verb) instead of toggles for menu actions; blur:
  document in README that blur regions are scene-published and
  Umbriel namespace behavior needs live verification (do not
  invent a blur protocol).
- Polish item included: attention dot inside open pill boundary
  (hide dot when that item's menu is open, or move dot up —
  pick, justify, update proof).

Re-render proofs-phase3 (and phase2 bar-states if dot changes).
Full sweep: cargo test tray + shell-renderer + shell-ui, report
exact counts. Reply per finding: done/partial/rejected + tests
added. Do not start new features.
