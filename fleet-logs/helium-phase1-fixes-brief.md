# Phase 1 fixes — Helium (AGY), from Astra (Codex) review

Read fleet-logs/astra-phase1-review.log (final findings section) and
fleet-logs/helium-phase1.log first. Astra verdict: Phase 2 renderer
may proceed once submenu metadata + attention-icon ordering are in
the model; Phase 3 shell-ui is fix-first. This dispatch is that fix
list. Same rules: worktree only, no commit/push, no live matcha, no
~/Personal or ~/Brain, cargo at ~/.cargo/bin/cargo, timeout 115 per
shell call, rerun incrementally.

Implement, with regression tests in tray/tests/bus.rs (extend the
existing private-bus test; keep it one sequential test fn or split
into clearly isolated fns with own daemons):

1. Owner-aware signal identity (Astra #1)
   - Track per item: advertised bus name, resolved unique owner
     (GetNameOwner at registration; sender when registered directly),
     object path. Match item/menu/PropertiesChanged signals on
     (unique owner, path); PropertiesChanged must name the item
     interface in its payload.
   - Watcher signals in host mode only from the watcher's current
     unique owner at WATCHER_PATH.
   - NameOwnerChanged ownership transfer (old and new nonempty) for
     an item name: invalidate + refetch against the new owner.
   - Test: item registered by well-known name emits NewIcon after
     changing IconName; snapshot updates. Two items on one connection
     at different paths: updating the second does not refresh the
     first into wrong state.

2. Watcher reconciliation (Astra #2)
   - Establish match rules + signal pump before claiming/registering.
   - One reconcile routine for every watcher owner change: we own it
     -> watcher mode; someone else owns it -> register host with that
     owner + replace item list with its snapshot (add new, remove
     missing); nobody owns it -> try claim, on losing the election
     register with the winner. External->external replacement in
     host mode reconciles too.
   - Ready only after successful init; registration/snapshot errors
     logged + retried (bounded), not swallowed into Ready.
   - Host-name exhaustion: never continue with an unowned name;
     generate a unique suffix (pid + counter/random) until owned.
   - Test: kill stub watcher in host mode -> tray claims watcher
     (Ready watcher:true); item re-registers and appears.

3. Reliable lifecycle delivery (Astra #3)
   - Commands/events/watcher-notify: unbounded channels (state
     snapshots are coalesced by the shell draining; lifecycle must
     not drop). TrayHandle::send returns bool.
   - Signal pump stays bounded; on overflow set a resync flag: full
     reconciliation (watcher snapshot in host mode + refetch all
     items) instead of silently losing lifecycle signals.
   - Suppress unchanged Items snapshots (compare before emit).

4. Peer-call stalls (Astra #4), bounded version
   - Menu fetch (AboutToShow+GetLayout) runs as an executor task;
     result returns to the loop tagged with session id (see 6).
   - Click/Scroll/MenuEvent/CloseMenu calls are fire-and-forget
     tasks with error logging; loop never waits on them.
   - Dirty-item refresh fetches concurrently (join per-item futures),
     so a batch costs ~one timeout, not N timeouts.
   - Method timeout 2s. Document remaining bound in README.

5. Registration/removal consistency (Astra #5)
   - Validate bus name + object path shape before accepting;
     verify the name has a live owner (GetNameOwner) at registration.
   - Centralize removal: watcher state, dirty set, open menu,
     StatusNotifierItemUnregistered signal, Items emit — one path.
   - Transient GetAll failure on a previously-good item: keep last
     state, retry up to 3 times with the debounce, then remove.
     Never-registered-readable item: remove immediately (current).
   - Host registration: emit StatusNotifierHostRegistered on first
     host only, StatusNotifierHostUnregistered when last host's
     name vanishes. Local host counts (signal when we become
     watcher with ourselves as host is fine to emit once).

6. Menu sessions + lazy submenus (Astra #6, #7)
   - API: OpenMenu { request_id: u64, key }, CloseMenu { request_id },
     MenuEvent { request_id, key, id, timestamp: u32 },
     OpenSubmenu { request_id, id }.
     Events MenuOpened/MenuUpdated/MenuFailed carry request_id.
   - Opening a new session closes the previous (DBusMenu "closed"
     event to old peer). CloseMenu cancels a pending open: late
     results for dead sessions are discarded, never emitted.
   - MenuNode gains children_display: bool (submenu declared even
     when children empty); is_submenu() uses it. OpenSubmenu calls
     AboutToShow(id) then refetches layout, emits MenuUpdated.
   - LayoutUpdated/ItemsPropertiesUpdated refresh fetches WITHOUT
     AboutToShow (no update loop); track revision, ignore stale.
   - Test: lazy submenu populated only after AboutToShow(child id);
     LayoutUpdated refresh; cancelled session emits nothing.

7. Debounce deadline (Astra #8)
   - Absolute deadline set when dirty goes empty->nonempty (120ms),
     max wait 500ms under continuous bursts. Timer::at(deadline).
   - Test: updates every 30ms; a refresh lands before burst end
     (assert via snapshot change while still emitting, or unit-test
     the deadline logic if timing is flaky — prefer deterministic).

8. Model fixes (Astra #9, #10, #11)
   - Attention icon ordering: TrayItem::icon_candidates() -> ordered
     enum list (AttentionName, AttentionPixmaps, Name, Pixmaps) or
     equivalent grouped API the renderer resolves in order. Keep
     current_icon_name/current_pixmaps only if consistent, else
     remove and update README.
   - Pixmap bytes Arc<[u8]>; aggregate caps: max 8 pixmaps per icon
     slot, max side 256 (tray glyphs; 1024 was absurd), menu nodes
     capped (e.g. 512 total), icon-data capped 256KiB.
   - Mnemonic: "R&D" stays "R&D" (& after alphanumeric is literal);
     "_File", "Save &Close", "a__b" behavior unchanged + tests.
   - Shortcuts: preserve all chords (Vec<String>), display joins
     with " then " or first chord + count — pick one, document.

9. README: update architecture/limits to match (timeout bound,
   delivery guarantees, session API, org.kde dialect note).

Reply format: files changed, exact test counts (unit + integration),
each Astra item: done / partial / rejected with reason, open risks.
Do not start Phase 2/3 in this dispatch.
