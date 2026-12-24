# matcha-tray

Session-bus system tray crate for Matcha Shell implementing the `org.kde` StatusNotifier compatibility dialect (`org.kde.StatusNotifierWatcher`, `org.kde.StatusNotifierHost`, `org.kde.StatusNotifierItem`) and `com.canonical.dbusmenu` client.

## Architecture

- **`src/lib.rs`**: Public re-exports (`spawn`, `TrayHandle`, `TrayCommand`, `TrayEvent`, `ClickKind`, `TrayItem`, `IconCandidate`, `MenuNode`, `Pixmap`, `Status`, `ToggleKind`, `best_pixmap`).
- **`src/model.rs`**: Pure data model and total parsers for StatusNotifierItem `Properties.GetAll` maps and DBusMenu layouts (`menu_from_parts` for concrete `(u(ia{sv}av))` `GetLayout` replies, `menu_from_layout` for variant-wrapped child nodes). No D-Bus I/O; malformed peer values degrade to defaults rather than panicking.
  - `Pixmap`: ARGB32 network-order validation with `Arc<[u8]>` backing storage, `to_rgba()` conversion, FNV-1a `revision()` cache key, and `best_pixmap(pixmaps, target_px)` selection (smallest `>= target`, else largest). Capped at `8` pixmaps per icon slot and max side `256px`.
  - `TrayItem::icon_candidates()`: ordered list of `IconCandidate` (`AttentionName`, `AttentionPixmaps`, `Name`, `Pixmaps` when `NeedsAttention`; `Name`, `Pixmaps` otherwise) so an attention-only pixmap is never shadowed by a regular themed icon name. Overlays stay separate.
  - `normalize_service` / `validate_service`: normalizes bare bus name, `bus.name/object/path`, and sender-relative `/object/path`, then validates D-Bus bus name and non-root object path syntax via `zbus::names::BusName` and `zbus::zvariant::ObjectPath`.
  - `strip_mnemonic`: strips GTK `_` and word-adjacent KDE `&` markers while preserving doubled escapes, `"Fish & Chips"`, and `"R&D"` (`&` after alphanumeric is literal).
  - `MenuNode`: recursion depth-capped at `8`, total node count capped at `512`, `icon-data` capped at `256 KiB`. Supports labels, separators, checkmarks/radios (`toggle-state`), all shortcut chords (`shortcuts: Vec<String>`, `shortcut_display()` joining with `" then "`), `children_display` (lazy submenus report `is_submenu() == true` even when `children` is empty), icons, disabled, and hidden (`visible_children()`).
- **`src/host.rs`**: Single dedicated background thread (`matcha-tray`) running `zbus::block_on` with a **2s per-call method timeout**. The shell UI never touches D-Bus and exchanges `TrayCommand` / `TrayEvent` over unbounded channels (state snapshots are suppressed when unchanged; lifecycle events and menu replies never drop on queue pressure).
  - Signal pump uses a bounded (`128`) channel; on overflow it sets a `resync_flag` that triggers full reconciliation (watcher snapshot in host mode + refetch all items + refresh open menu).
  - Signal match rules and the signal pump are established **before** claiming `org.kde.StatusNotifierWatcher` or registering as a host.
  - Item signals (`org.kde.StatusNotifierItem.*`) and `PropertiesChanged` (filtered to `org.kde.StatusNotifierItem`) match on `(unique_owner, object_path)`. `NameOwnerChanged` ownership transfers invalidate any open menu session for the item and refetch immediately against the new owner.
  - Watcher signals in host mode are accepted only from the watcher's current unique owner at `/StatusNotifierWatcher`.
  - Item refreshes coalesce behind an **absolute debounce deadline** (`120ms` fixed when dirty transitions empty -> nonempty, `500ms` max wait) via `async_io::Timer::at(deadline)`.
  - Peer calls run asynchronously on the connection executor: item fetches run concurrently per item (batch cost is ~one 2s timeout, not N), menu opens/refreshes return tagged with `request_id`, and `Click`/`Scroll`/`MenuEvent`/`CloseMenu` are fire-and-forget tasks with error logging.

## Watcher / Host Modes

All ownership changes (startup, election loss, external watcher death, external-to-external replacement) go through one reconciliation routine (`reconcile_watcher`):

1. **Unique host name**: claims `org.kde.StatusNotifierHost-<pid>` with `DoNotQueue`, retrying with a unique suffix until owned.
2. **Watcher mode (`Ready { watcher: true }`)**: when we own `org.kde.StatusNotifierWatcher`, the watcher interface is active at `/StatusNotifierWatcher`. Registrations validate bus name, object path, and live ownership (`GetNameOwner` or authenticated direct sender). Unreadable items and exhausted transient failures use the single centralized removal path (updating watcher state, dirty set, open menu session, `StatusNotifierItemUnregistered`, and `Items`). `StatusNotifierHostRegistered` fires on the first host only; `StatusNotifierHostUnregistered` (compatibility extension) fires when the last host leaves.
3. **Host-only mode (`Ready { watcher: false }`)**: when another watcher owns the name, the host registers with that watcher's unique owner, fetches `RegisteredStatusNotifierItems`, removes items missing from the snapshot, and adds new items. Registration/snapshot failures are logged and retried (bounded) before `Ready` is emitted.

## Session API & Lazy Submenus

- `OpenMenu { request_id, key }` closes any previous session (sending DBusMenu `"closed"` to the old peer) and runs `AboutToShow(0)` + `GetLayout(0, -1, [])` in a background task.
- `OpenSubmenu { request_id, id }` calls `AboutToShow(id)` and refetches the layout, emitting `MenuUpdated`.
- `LayoutUpdated` / `ItemsPropertiesUpdated` refresh the layout **without** calling `AboutToShow` (avoiding update loops) and track revisions to ignore stale replies.
- `MenuEvent { request_id, key, id, timestamp }` forwards the caller's input timestamp.
- `CloseMenu { request_id }` cancels a pending open or closes the active session; late replies for dead sessions are discarded silently.
- `TrayHandle::send(&self, cmd) -> bool` returns `false` only if the tray thread has exited.

## Fallback Contract & Timeout Bounds

- **No session bus / lost connection / init failure**: emits `TrayEvent::Unavailable(reason)` and `TrayEvent::Items(vec![])`, then retries with exponential backoff (2s..30s) while remaining responsive to `Shutdown`.
- **Transient `GetAll` failure**: previously-good items keep their last state and retry up to 3 times with the debounce before removal. Never-readable items are removed immediately.
- **No DBusMenu / failed open**: emits `TrayEvent::MenuFailed { request_id, key, reason }` so the UI can fall back to `ClickKind::Context`.
- **Timeout bound**: `2s` applies per D-Bus method call. A menu open runs up to 2 sequential calls (`AboutToShow` + `GetLayout`, worst case ~4s) on a background task without stalling the host loop. Concurrent item fetches take ~2s per batch. Fire-and-forget actions time out independently in 2s.
- **Dialect note**: implements the `org.kde.StatusNotifier*` compatibility dialect alongside `com.canonical.dbusmenu` (`StatusNotifierHostUnregistered` is an extension beyond the freedesktop signal set).
- **Honest empty state**: zero items or `Unavailable` surface explicitly so the menu bar renders its fallback (control center + clock only) with no fake icons.

## Tests

```sh
cargo test
```

- **Unit tests (`src/model.rs`, `src/host.rs`)**: service normalization/validation, ARGB-to-RGBA/best-pick/pixmaps caps, `TrayItem::icon_candidates()` attention ordering, mnemonic stripping (`"R&D"`, `"_File"`, `"Save &Close"`, `"a__b"`), DBusMenu shortcuts (`" then "`), lazy submenu `children_display`, `icon-data` & node-count caps, and absolute-deadline debounce logic.
- **Integration test (`tests/bus.rs`)**: spawns a private `dbus-daemon --session --print-address --nofork` (skipped cleanly if missing) covering watcher mode, lazy submenu `OpenSubmenu`, `LayoutUpdated` refresh without `AboutToShow`, `MenuEvent` timestamp, cancelled session silence, `busctl` wire check + bogus rejection, debounce burst refresh, well-known-name `NewIcon` update, two items on one connection + unrelated `PropertiesChanged` filtering, disconnect cleanup, `Shutdown` name release with live handle, host-only mirroring, and stub-watcher kill -> watcher claim -> item re-registration.
