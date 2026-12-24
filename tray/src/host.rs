//! Session-bus tray host: StatusNotifierWatcher + StatusNotifierHost +
//! DBusMenu client, on one dedicated thread.
//!
//! Mode selection is the real-world one: if nobody owns
//! `org.kde.StatusNotifierWatcher` we claim it and serve the watcher
//! interface (apps register with us); if a watcher already exists
//! (Noctalia/Plasma still running) we register as a host with it and
//! mirror its item list. Either way the shell sees the same events.
//! All watcher ownership transitions (startup, election loss, external
//! watcher death, external-to-external replacement) go through one
//! reconciliation path. No session bus at all: `TrayEvent::Unavailable`,
//! retried with backoff, bar stays honest (control center + clock only,
//! no fake status icons).
//!
//! Everything is signal-driven: item signals matched on resolved unique
//! owner + object path, `PropertiesChanged` filtered to the item
//! interface, `NameOwnerChanged` for cleanup and ownership transfers,
//! and DBusMenu `LayoutUpdated`/`ItemsPropertiesUpdated` while a menu
//! session is open. Item refreshes coalesce behind an absolute debounce
//! deadline (120ms, capped at 500ms). Outbound peer calls run as
//! executor tasks with a 2s method timeout so slow peers cannot stall
//! the host loop.

use crate::model::{
    item_from_properties, item_key, menu_from_parts, normalize_service, validate_service,
    MenuNode, TrayItem,
};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zbus::message::Type as MessageType;
use zbus::names::BusName;
use zbus::zvariant::{OwnedValue, Value};
use zbus::{interface, Connection, MatchRule, MessageStream};

pub const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
pub const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
const WATCHER_IFACE: &str = "org.kde.StatusNotifierWatcher";
const MENU_IFACE: &str = "com.canonical.dbusmenu";
const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";
const DBUS_NAME: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";

const METHOD_TIMEOUT: Duration = Duration::from_secs(2);
const DEBOUNCE_DELAY: Duration = Duration::from_millis(120);
const DEBOUNCE_MAX_WAIT: Duration = Duration::from_millis(500);
const MAX_ITEM_RETRIES: u8 = 3;
const MAX_INIT_RETRIES: u8 = 5;
const SIGNAL_QUEUE_CAP: usize = 128;

static HOST_NAME_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickKind {
    Primary,
    Secondary,
    Context,
}

#[derive(Clone, Debug)]
pub enum TrayCommand {
    /// Activate / SecondaryActivate / ContextMenu at screen coords.
    Click {
        key: String,
        kind: ClickKind,
        x: i32,
        y: i32,
    },
    Scroll {
        key: String,
        delta: i32,
        horizontal: bool,
    },
    /// Open a DBusMenu session for `key` (reply: `MenuOpened` / `MenuFailed`
    /// with the same `request_id`). Replaces and closes any previous session.
    OpenMenu {
        request_id: u64,
        key: String,
    },
    /// Expand a lazy submenu node `id` in the active session by calling
    /// `AboutToShow(id)` and refetching the layout (`MenuUpdated`).
    OpenSubmenu {
        request_id: u64,
        id: i32,
    },
    /// Send a DBusMenu `"clicked"` event for the active session using the
    /// caller's input `timestamp`.
    MenuEvent {
        request_id: u64,
        key: String,
        id: i32,
        timestamp: u32,
    },
    /// Close the active session (or cancel a pending open) for `request_id`.
    /// Late replies for cancelled sessions are discarded.
    CloseMenu {
        request_id: u64,
    },
    Shutdown,
}

#[derive(Clone, Debug)]
pub enum TrayEvent {
    /// Full item list, registration order. Unchanged snapshots are suppressed.
    Items(Vec<TrayItem>),
    MenuOpened {
        request_id: u64,
        key: String,
        root: MenuNode,
    },
    /// Layout changed under an open menu (peer signal or `OpenSubmenu`).
    MenuUpdated {
        request_id: u64,
        key: String,
        root: MenuNode,
    },
    /// Item has no DBusMenu (or initial open failed): UI falls back to
    /// `ContextMenu(x, y)` so the app can show its own menu.
    MenuFailed {
        request_id: u64,
        key: String,
        reason: String,
    },
    /// Open or pending menu session was invalidated by ownership transfer,
    /// item removal, or watcher reconciliation. UI must close without
    /// falling back to `ContextMenu`.
    MenuInvalidated {
        request_id: u64,
    },
    /// No session bus / connection lost / init failed. Bar shows fallback cluster.
    Unavailable(String),
    /// Connected and initialized; `watcher` = we own the watcher name.
    Ready {
        watcher: bool,
    },
    Log(String),
}

pub struct TrayHandle {
    pub commands: async_channel::Sender<TrayCommand>,
    pub events: async_channel::Receiver<TrayEvent>,
}

impl TrayHandle {
    /// Enqueue a command on the unbounded command channel. Returns `false`
    /// only if the tray thread has exited.
    pub fn send(&self, cmd: TrayCommand) -> bool {
        self.commands.try_send(cmd).is_ok()
    }
    pub fn try_recv(&self) -> Option<TrayEvent> {
        self.events.try_recv().ok()
    }
}

/// Spawn the tray thread. Never blocks the caller; bus absence is an
/// event, not an error.
pub fn spawn() -> TrayHandle {
    let (cmd_tx, cmd_rx) = async_channel::unbounded();
    let (ev_tx, ev_rx) = async_channel::unbounded();
    std::thread::Builder::new()
        .name("matcha-tray".into())
        .spawn(move || {
            zbus::block_on(run(cmd_rx, ev_tx));
        })
        .expect("spawn tray thread");
    TrayHandle {
        commands: cmd_tx,
        events: ev_rx,
    }
}

async fn run(
    cmd_rx: async_channel::Receiver<TrayCommand>,
    ev_tx: async_channel::Sender<TrayEvent>,
) {
    let mut backoff = Duration::from_secs(2);
    loop {
        match connect().await {
            Ok(conn) => {
                backoff = Duration::from_secs(2);
                match serve(conn, &cmd_rx, &ev_tx).await {
                    ServeEnd::Shutdown => return,
                    ServeEnd::Disconnected(reason) => {
                        let _ = ev_tx.try_send(TrayEvent::Unavailable(reason));
                        let _ = ev_tx.try_send(TrayEvent::Items(Vec::new()));
                    }
                }
            }
            Err(e) => {
                let _ = ev_tx.try_send(TrayEvent::Unavailable(format!("session bus: {e}")));
                let _ = ev_tx.try_send(TrayEvent::Items(Vec::new()));
            }
        }
        // Wait out the backoff, but stay responsive to Shutdown.
        let delay = backoff;
        let timer = async {
            async_io::Timer::after(delay).await;
            false
        };
        let shutdown = async {
            loop {
                match cmd_rx.recv().await {
                    Ok(TrayCommand::Shutdown) | Err(_) => return true,
                    Ok(_) => continue,
                }
            }
        };
        futures_lite::pin!(timer, shutdown);
        if futures_lite::future::race(timer, shutdown).await {
            return;
        }
        backoff = (backoff * 2).min(Duration::from_secs(30));
    }
}

async fn connect() -> zbus::Result<Connection> {
    zbus::connection::Builder::session()?
        .method_timeout(METHOD_TIMEOUT)
        .build()
        .await
}

enum ServeEnd {
    Shutdown,
    Disconnected(String),
}

// --- Absolute-deadline debounce ---

#[derive(Debug, Default)]
struct Debounce {
    deadline: Option<Instant>,
    burst_start: Option<Instant>,
}

impl Debounce {
    /// Record a dirty item at `now`. The deadline is fixed when dirty
    /// transitions empty -> nonempty and capped at `burst_start + 500ms`.
    fn mark_dirty(&mut self, now: Instant) {
        let start = *self.burst_start.get_or_insert(now);
        let max_deadline = start + DEBOUNCE_MAX_WAIT;
        let dl = self
            .deadline
            .unwrap_or_else(|| (now + DEBOUNCE_DELAY).min(max_deadline));
        self.deadline = Some(dl.min(max_deadline));
    }

    fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    fn take_if_due(&mut self, now: Instant) -> bool {
        if self.deadline.is_some_and(|dl| now >= dl) {
            self.deadline = None;
            self.burst_start = None;
            true
        } else {
            false
        }
    }

    fn clear(&mut self) {
        self.deadline = None;
        self.burst_start = None;
    }
}

// --- Watcher interface (served whether or not we own the name, so a
// later claim needs no re-registration of the object) ---

#[derive(Default)]
struct WatcherState {
    active: bool,
    items: Vec<String>,          // keys, registration order
    hosts: Vec<(String, String)>, // (host_name, unique_owner)
}

enum WatcherMsg {
    ItemRegistered {
        key: String,
        bus: String,
        owner: String,
        path: String,
    },
    HostRegistered,
}

struct Watcher {
    state: Arc<Mutex<WatcherState>>,
    notify: async_channel::Sender<WatcherMsg>,
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(
        &self,
        service: &str,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) {
        if !self.state.lock().unwrap().active {
            return;
        }
        let sender = header.sender().map(|s| s.as_str()).unwrap_or_default();
        let Some((bus, path)) = normalize_service(service, sender) else {
            return;
        };
        if !validate_service(&bus, &path) {
            return;
        }
        let Some(owner) = resolve_owner(conn, &bus, sender).await else {
            return;
        };
        let key = item_key(&bus, &path);
        let fresh = {
            let mut st = self.state.lock().unwrap();
            if !st.active || st.items.contains(&key) {
                false
            } else {
                st.items.push(key.clone());
                true
            }
        };
        if fresh {
            let _ = Self::status_notifier_item_registered(&emitter, &key).await;
            let _ = self.notify.try_send(WatcherMsg::ItemRegistered {
                key,
                bus,
                owner,
                path,
            });
        }
    }

    async fn register_status_notifier_host(
        &self,
        service: &str,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) {
        if !self.state.lock().unwrap().active {
            return;
        }
        let service = service.trim();
        if BusName::try_from(service).is_err() {
            return;
        }
        let sender = header.sender().map(|s| s.as_str()).unwrap_or_default();
        let Some(owner) = resolve_owner(conn, service, sender).await else {
            return;
        };
        let emit_first = {
            let mut st = self.state.lock().unwrap();
            if !st.active {
                return;
            }
            if let Some((_, existing_owner)) = st.hosts.iter_mut().find(|(h, _)| h == service) {
                *existing_owner = owner;
                false
            } else {
                let was_empty = st.hosts.is_empty();
                st.hosts.push((service.to_string(), owner));
                was_empty
            }
        };
        if emit_first {
            let _ = Self::status_notifier_host_registered(&emitter).await;
        }
        let _ = self.notify.try_send(WatcherMsg::HostRegistered);
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.state.lock().unwrap().items.clone()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        !self.state.lock().unwrap().hosts.is_empty()
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_registered(
        emitter: &zbus::object_server::SignalEmitter<'_>,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_unregistered(
        emitter: &zbus::object_server::SignalEmitter<'_>,
    ) -> zbus::Result<()>;
}

// --- Background task results ---

enum WorkResult {
    ItemFetched {
        key: String,
        generation: u64,
        result: Result<HashMap<String, OwnedValue>, String>,
    },
    MenuOpened {
        request_id: u64,
        key: String,
        owner: String,
        result: Result<(u32, MenuNode), String>,
    },
    MenuRefreshed {
        request_id: u64,
        key: String,
        owner: String,
        result: Result<(u32, MenuNode), String>,
    },
}

// --- Host state ---

struct ItemEntry {
    key: String,
    /// Advertised bus name (well-known or unique `:1.x`).
    bus_name: String,
    /// Resolved unique connection name (`:1.x`).
    owner: String,
    path: String,
    item: Option<TrayItem>,
    generation: u64,
    retries: u8,
    in_flight: bool,
    refetch_pending: bool,
}

struct MenuSession {
    request_id: u64,
    key: String,
    owner: String,
    menu_path: String,
    revision: Option<u32>,
    opened: bool,
    refresh_in_flight: bool,
    refresh_pending: bool,
}

struct Host {
    conn: Connection,
    ev: async_channel::Sender<TrayEvent>,
    work_tx: async_channel::Sender<WorkResult>,
    watcher_state: Arc<Mutex<WatcherState>>,
    is_watcher: bool,
    watcher_owner: Option<String>,
    /// Last Ready state emitted on this connection.
    ready_watcher: Option<bool>,
    reconcile_attempts: u8,
    reconcile_retry_at: Option<Instant>,
    host_name: String,
    items: Vec<ItemEntry>,
    dirty: HashSet<String>,
    debounce: Debounce,
    menu_session: Option<MenuSession>,
    last_emitted_items: Option<Vec<TrayItem>>,
    next_gen: u64,
}

impl Host {
    fn log(&self, msg: String) {
        let _ = self.ev.try_send(TrayEvent::Log(msg));
    }

    fn alloc_gen(&mut self) -> u64 {
        self.next_gen = self.next_gen.wrapping_add(1);
        self.next_gen
    }

    fn emit_items(&mut self) {
        let items: Vec<TrayItem> = self.items.iter().filter_map(|e| e.item.clone()).collect();
        if self.last_emitted_items.as_ref() == Some(&items) {
            return;
        }
        self.last_emitted_items = Some(items.clone());
        let _ = self.ev.try_send(TrayEvent::Items(items));
    }

    fn entry(&self, key: &str) -> Option<&ItemEntry> {
        self.items.iter().find(|e| e.key == key)
    }

    fn entry_mut(&mut self, key: &str) -> Option<&mut ItemEntry> {
        self.items.iter_mut().find(|e| e.key == key)
    }

    fn mark_dirty(&mut self, key: String) {
        if self.entry(&key).is_some() {
            let now = Instant::now();
            self.dirty.insert(key);
            self.debounce.mark_dirty(now);
        }
    }

    fn send_menu_closed(&self, owner: String, menu_path: String, key: String) {
        let conn = self.conn.clone();
        let ev = self.ev.clone();
        self.conn
            .executor()
            .spawn(
                async move {
                    if let Err(e) = conn
                        .call_method(
                            Some(owner.as_str()),
                            menu_path.as_str(),
                            Some(MENU_IFACE),
                            "Event",
                            &(0i32, "closed", Value::I32(0), 0u32),
                        )
                        .await
                    {
                        let _ = ev.try_send(TrayEvent::Log(format!(
                            "tray menu closed event on {key} failed: {e}"
                        )));
                    }
                },
                "matcha-tray-menu-closed",
            )
            .detach();
    }

    fn spawn_item_fetch(&mut self, key: &str) {
        let Some((owner, path, generation)) = self.entry_mut(key).map(|e| {
            e.in_flight = true;
            e.refetch_pending = false;
            (e.owner.clone(), e.path.clone(), e.generation)
        }) else {
            return;
        };
        let key = key.to_string();
        let conn = self.conn.clone();
        let work_tx = self.work_tx.clone();
        self.conn
            .executor()
            .spawn(
                async move {
                    let result = get_all(&conn, &owner, &path, ITEM_IFACE)
                        .await
                        .map_err(|e| e.to_string());
                    let _ = work_tx.try_send(WorkResult::ItemFetched {
                        key,
                        generation,
                        result,
                    });
                },
                "matcha-tray-fetch-item",
            )
            .detach();
    }

    fn add_item_resolved(&mut self, key: String, bus: String, owner: String, path: String) {
        if self.entry(&key).is_some() {
            return;
        }
        let generation = self.alloc_gen();
        self.items.push(ItemEntry {
            key: key.clone(),
            bus_name: bus,
            owner,
            path,
            item: None,
            generation,
            retries: 0,
            in_flight: false,
            refetch_pending: false,
        });
        self.spawn_item_fetch(&key);
    }

    async fn add_item_from_service(&mut self, service: &str, sender: &str) {
        let Some((bus, path)) = normalize_service(service, sender) else {
            return;
        };
        if !validate_service(&bus, &path) {
            return;
        }
        let key = item_key(&bus, &path);
        if self.entry(&key).is_some() {
            return;
        }
        let Some(owner) = resolve_owner(&self.conn, &bus, sender).await else {
            return;
        };
        self.add_item_resolved(key, bus, owner, path);
    }

    /// Invalidate the active menu session if it matches `key` (or any
    /// session when `key` is `None`), optionally sending `Event("closed")`
    /// to the old owner, and notify the shell without ContextMenu fallback.
    fn invalidate_menu_session(&mut self, key: Option<&str>, send_closed: bool, reason: &str) {
        let matches = self
            .menu_session
            .as_ref()
            .is_some_and(|s| key.is_none_or(|k| s.key == k));
        if !matches {
            return;
        }
        if let Some(old) = self.menu_session.take() {
            self.log(format!(
                "tray menu session {} on {} invalidated: {reason}",
                old.request_id, old.key
            ));
            if send_closed {
                self.send_menu_closed(old.owner, old.menu_path, old.key);
            }
            let _ = self.ev.try_send(TrayEvent::MenuInvalidated {
                request_id: old.request_id,
            });
        }
    }

    /// Apply an ownership transfer for an existing item: invalidate any
    /// open menu session, update unique owner, bump generation, clear
    /// stale state, and refetch from the new owner.
    fn transfer_item_owner(&mut self, key: &str, new_owner: String, reason: &str) {
        self.invalidate_menu_session(Some(key), true, reason);
        let new_gen = self.alloc_gen();
        if let Some(entry) = self.entry_mut(key) {
            entry.owner = new_owner;
            entry.generation = new_gen;
            entry.retries = 0;
            entry.in_flight = false;
            entry.refetch_pending = false;
            entry.item = None;
        }
        self.dirty.remove(key);
        if self.dirty.is_empty() {
            self.debounce.clear();
        }
        self.spawn_item_fetch(key);
    }

    /// Single centralized removal path for both watcher and host modes.
    async fn remove_item(&mut self, key: &str) {
        let before = self.items.len();
        self.items.retain(|e| e.key != key);
        self.dirty.remove(key);
        if self.dirty.is_empty() {
            self.debounce.clear();
        }
        self.invalidate_menu_session(Some(key), false, "item removed");
        if self.is_watcher {
            let removed = {
                let mut st = self.watcher_state.lock().unwrap();
                let n = st.items.len();
                st.items.retain(|k| k != key);
                st.items.len() != n
            };
            if removed {
                if let Ok(emitter) =
                    zbus::object_server::SignalEmitter::new(&self.conn, WATCHER_PATH)
                {
                    let _ = Watcher::status_notifier_item_unregistered(&emitter, key).await;
                }
            }
        }
        if self.items.len() != before {
            self.emit_items();
        }
    }

    fn refresh_dirty(&mut self) {
        if self.dirty.is_empty() {
            self.debounce.clear();
            return;
        }
        let keys: Vec<String> = self.dirty.drain().collect();
        self.debounce.clear();
        for key in keys {
            if let Some(entry) = self.entry_mut(&key) {
                if entry.in_flight {
                    entry.refetch_pending = true;
                    continue;
                }
            } else {
                continue;
            }
            self.spawn_item_fetch(&key);
        }
    }

    async fn handle_work_result(&mut self, work: WorkResult) {
        match work {
            WorkResult::ItemFetched {
                key,
                generation,
                result,
            } => {
                let matches = self
                    .entry(&key)
                    .is_some_and(|e| e.generation == generation);
                if !matches {
                    return;
                }
                match result {
                    Ok(props) => {
                        let (bus, path, refetch) = {
                            let Some(e) = self.entry_mut(&key) else {
                                return;
                            };
                            e.in_flight = false;
                            e.retries = 0;
                            let refetch = e.refetch_pending;
                            e.refetch_pending = false;
                            (e.bus_name.clone(), e.path.clone(), refetch)
                        };
                        let item = item_from_properties(&bus, &path, &props);
                        if let Some(e) = self.entry_mut(&key) {
                            e.item = Some(item);
                        }
                        self.emit_items();
                        if refetch {
                            self.mark_dirty(key);
                        }
                    }
                    Err(err) => {
                        let (had_good, retries) = {
                            let Some(e) = self.entry_mut(&key) else {
                                return;
                            };
                            e.in_flight = false;
                            e.refetch_pending = false;
                            let had_good = e.item.is_some();
                            if had_good {
                                e.retries = e.retries.saturating_add(1);
                            }
                            (had_good, e.retries)
                        };
                        if !had_good {
                            // Never readable: drop immediately through central path.
                            self.log(format!("tray item {key} unreadable, dropping: {err}"));
                            self.remove_item(&key).await;
                        } else if retries <= MAX_ITEM_RETRIES {
                            // Transient failure on a previously good item: keep
                            // last usable state and retry with the debounce.
                            self.log(format!(
                                "tray item {key} refresh failed ({retries}/{MAX_ITEM_RETRIES}), retrying: {err}"
                            ));
                            self.mark_dirty(key);
                        } else {
                            self.log(format!(
                                "tray item {key} refresh failed {MAX_ITEM_RETRIES} times, dropping: {err}"
                            ));
                            self.remove_item(&key).await;
                        }
                    }
                }
            }
            WorkResult::MenuOpened {
                request_id,
                key,
                owner,
                result,
            } => {
                let matches = self.menu_session.as_ref().is_some_and(|s| {
                    s.request_id == request_id && s.key == key && s.owner == owner
                });
                if !matches {
                    return;
                }
                match result {
                    Ok((rev, root)) => {
                        if let Some(s) = self.menu_session.as_mut() {
                            s.opened = true;
                            s.revision = Some(rev);
                        }
                        let _ = self.ev.try_send(TrayEvent::MenuOpened {
                            request_id,
                            key,
                            root,
                        });
                    }
                    Err(reason) => {
                        self.menu_session = None;
                        let _ = self.ev.try_send(TrayEvent::MenuFailed {
                            request_id,
                            key,
                            reason,
                        });
                    }
                }
            }
            WorkResult::MenuRefreshed {
                request_id,
                key,
                owner,
                result,
            } => {
                let pending = {
                    let Some(s) = self.menu_session.as_mut() else {
                        return;
                    };
                    if s.request_id != request_id || s.key != key || s.owner != owner {
                        return;
                    }
                    s.refresh_in_flight = false;
                    let pending = s.refresh_pending;
                    s.refresh_pending = false;
                    match &result {
                        Ok((rev, _)) => {
                            let stale = *rev != 0 && s.revision.is_some_and(|cur| *rev < cur);
                            if !stale {
                                s.revision = Some(*rev);
                            }
                            (pending, !stale)
                        }
                        Err(_) => (pending, false),
                    }
                };
                match result {
                    Ok((_rev, root)) => {
                        if pending.1 {
                            let _ = self.ev.try_send(TrayEvent::MenuUpdated {
                                request_id,
                                key,
                                root,
                            });
                        }
                    }
                    Err(err) => {
                        self.log(format!("tray menu refresh on {key} failed: {err}"));
                    }
                }
                if pending.0 {
                    self.schedule_menu_refresh();
                }
            }
        }
    }

    fn spawn_menu_open(&self, request_id: u64, key: String, owner: String, menu_path: String) {
        let conn = self.conn.clone();
        let work_tx = self.work_tx.clone();
        self.conn
            .executor()
            .spawn(
                async move {
                    let result = fetch_menu_layout(&conn, &owner, &menu_path, Some(0)).await;
                    let _ = work_tx.try_send(WorkResult::MenuOpened {
                        request_id,
                        key,
                        owner,
                        result,
                    });
                },
                "matcha-tray-menu-open",
            )
            .detach();
    }

    fn spawn_menu_submenu(
        &self,
        request_id: u64,
        key: String,
        owner: String,
        menu_path: String,
        submenu_id: i32,
    ) {
        let conn = self.conn.clone();
        let work_tx = self.work_tx.clone();
        self.conn
            .executor()
            .spawn(
                async move {
                    let result =
                        fetch_menu_layout(&conn, &owner, &menu_path, Some(submenu_id)).await;
                    let _ = work_tx.try_send(WorkResult::MenuRefreshed {
                        request_id,
                        key,
                        owner,
                        result,
                    });
                },
                "matcha-tray-menu-submenu",
            )
            .detach();
    }

    fn schedule_menu_refresh(&mut self) {
        let Some((request_id, key, owner, menu_path)) = self.menu_session.as_mut().and_then(|s| {
            if !s.opened {
                return None;
            }
            if s.refresh_in_flight {
                s.refresh_pending = true;
                return None;
            }
            s.refresh_in_flight = true;
            Some((
                s.request_id,
                s.key.clone(),
                s.owner.clone(),
                s.menu_path.clone(),
            ))
        }) else {
            return;
        };
        let conn = self.conn.clone();
        let work_tx = self.work_tx.clone();
        self.conn
            .executor()
            .spawn(
                async move {
                    // Refresh fetches WITHOUT AboutToShow to prevent update loops.
                    let result = fetch_menu_layout(&conn, &owner, &menu_path, None).await;
                    let _ = work_tx.try_send(WorkResult::MenuRefreshed {
                        request_id,
                        key,
                        owner,
                        result,
                    });
                },
                "matcha-tray-menu-refresh",
            )
            .detach();
    }

    fn spawn_item_call(&self, key: &str, method: &'static str, body: (i32, i32)) {
        let Some(entry) = self.entry(key) else {
            return;
        };
        let (owner, path, key) = (entry.owner.clone(), entry.path.clone(), entry.key.clone());
        let conn = self.conn.clone();
        let ev = self.ev.clone();
        self.conn
            .executor()
            .spawn(
                async move {
                    if let Err(e) = conn
                        .call_method(
                            Some(owner.as_str()),
                            path.as_str(),
                            Some(ITEM_IFACE),
                            method,
                            &body,
                        )
                        .await
                    {
                        let _ = ev.try_send(TrayEvent::Log(format!(
                            "tray {method} on {key} failed: {e}"
                        )));
                    }
                },
                "matcha-tray-item-call",
            )
            .detach();
    }

    async fn handle_command(&mut self, cmd: TrayCommand) -> Option<ServeEnd> {
        match cmd {
            TrayCommand::Shutdown => return Some(ServeEnd::Shutdown),
            TrayCommand::Click { key, kind, x, y } => {
                let method = match kind {
                    ClickKind::Primary => "Activate",
                    ClickKind::Secondary => "SecondaryActivate",
                    ClickKind::Context => "ContextMenu",
                };
                self.spawn_item_call(&key, method, (x, y));
            }
            TrayCommand::Scroll {
                key,
                delta,
                horizontal,
            } => {
                let Some(entry) = self.entry(&key) else {
                    return None;
                };
                let (owner, path) = (entry.owner.clone(), entry.path.clone());
                let orientation = if horizontal { "horizontal" } else { "vertical" };
                let conn = self.conn.clone();
                let ev = self.ev.clone();
                self.conn
                    .executor()
                    .spawn(
                        async move {
                            if let Err(e) = conn
                                .call_method(
                                    Some(owner.as_str()),
                                    path.as_str(),
                                    Some(ITEM_IFACE),
                                    "Scroll",
                                    &(delta, orientation),
                                )
                                .await
                            {
                                let _ = ev.try_send(TrayEvent::Log(format!(
                                    "tray Scroll on {key} failed: {e}"
                                )));
                            }
                        },
                        "matcha-tray-scroll",
                    )
                    .detach();
            }
            TrayCommand::OpenMenu { request_id, key } => {
                if let Some(old) = self.menu_session.take() {
                    self.send_menu_closed(old.owner, old.menu_path, old.key);
                }
                let target = self.entry(&key).and_then(|e| {
                    let menu_path = e.item.as_ref()?.menu_path.clone()?;
                    Some((e.owner.clone(), menu_path))
                });
                let Some((owner, menu_path)) = target else {
                    let reason = if self.entry(&key).and_then(|e| e.item.as_ref()).is_none() {
                        "unknown tray item"
                    } else {
                        "item exports no DBusMenu"
                    };
                    let _ = self.ev.try_send(TrayEvent::MenuFailed {
                        request_id,
                        key,
                        reason: reason.to_string(),
                    });
                    return None;
                };
                self.menu_session = Some(MenuSession {
                    request_id,
                    key: key.clone(),
                    owner: owner.clone(),
                    menu_path: menu_path.clone(),
                    revision: None,
                    opened: false,
                    refresh_in_flight: false,
                    refresh_pending: false,
                });
                self.spawn_menu_open(request_id, key, owner, menu_path);
            }
            TrayCommand::OpenSubmenu { request_id, id } => {
                let target = self.menu_session.as_mut().and_then(|s| {
                    if s.request_id != request_id || !s.opened {
                        return None;
                    }
                    s.refresh_in_flight = true;
                    Some((s.key.clone(), s.owner.clone(), s.menu_path.clone()))
                });
                if let Some((key, owner, menu_path)) = target {
                    self.spawn_menu_submenu(request_id, key, owner, menu_path, id);
                }
            }
            TrayCommand::MenuEvent {
                request_id,
                key,
                id,
                timestamp,
            } => {
                let Some((owner, menu_path)) = self.menu_session.as_ref().and_then(|s| {
                    if s.request_id == request_id && s.key == key {
                        Some((s.owner.clone(), s.menu_path.clone()))
                    } else {
                        None
                    }
                }) else {
                    return None;
                };
                let conn = self.conn.clone();
                let ev = self.ev.clone();
                self.conn
                    .executor()
                    .spawn(
                        async move {
                            if let Err(e) = conn
                                .call_method(
                                    Some(owner.as_str()),
                                    menu_path.as_str(),
                                    Some(MENU_IFACE),
                                    "Event",
                                    &(id, "clicked", Value::I32(0), timestamp),
                                )
                                .await
                            {
                                let _ = ev.try_send(TrayEvent::Log(format!(
                                    "tray menu Event {id} on {key} failed: {e}"
                                )));
                            }
                        },
                        "matcha-tray-menu-event",
                    )
                    .detach();
            }
            TrayCommand::CloseMenu { request_id } => {
                if self
                    .menu_session
                    .as_ref()
                    .is_some_and(|s| s.request_id == request_id)
                {
                    if let Some(old) = self.menu_session.take() {
                        self.send_menu_closed(old.owner, old.menu_path, old.key);
                    }
                }
            }
        }
        None
    }

    async fn handle_signal(&mut self, msg: &zbus::Message) {
        let header = msg.header();
        let iface = header.interface().map(|i| i.as_str()).unwrap_or_default();
        let member = header.member().map(|m| m.as_str()).unwrap_or_default();
        let sender = header
            .sender()
            .map(|s| s.as_str())
            .unwrap_or_default()
            .to_string();
        let path = header
            .path()
            .map(|p| p.as_str())
            .unwrap_or_default()
            .to_string();

        match (iface, member) {
            (DBUS_NAME, "NameOwnerChanged") => {
                let Ok((name, old_owner, new_owner)) =
                    msg.body().deserialize::<(String, String, String)>()
                else {
                    return;
                };
                if name == WATCHER_NAME {
                    self.reconcile_watcher(false).await;
                    return;
                }
                if !old_owner.is_empty() && !new_owner.is_empty() {
                    // Ownership transfer for a well-known name: invalidate
                    // open menu session, switch owner, and refetch now.
                    let transferred: Vec<String> = self
                        .items
                        .iter()
                        .filter(|e| e.bus_name == name)
                        .map(|e| e.key.clone())
                        .collect();
                    for key in transferred {
                        self.transfer_item_owner(&key, new_owner.clone(), "owner transferred");
                    }
                    if self.is_watcher {
                        let mut st = self.watcher_state.lock().unwrap();
                        for (h, o) in &mut st.hosts {
                            if h == &name {
                                *o = new_owner.clone();
                            }
                        }
                    }
                    return;
                }
                if new_owner.is_empty() {
                    let dead: Vec<String> = self
                        .items
                        .iter()
                        .filter(|e| e.bus_name == name || e.owner == name)
                        .map(|e| e.key.clone())
                        .collect();
                    for key in dead {
                        self.remove_item(&key).await;
                    }
                    if self.is_watcher {
                        let emit_unreg = {
                            let mut st = self.watcher_state.lock().unwrap();
                            let was_nonempty = !st.hosts.is_empty();
                            st.hosts.retain(|(h, o)| h != &name && o != &name);
                            was_nonempty && st.hosts.is_empty()
                        };
                        if emit_unreg {
                            if let Ok(emitter) =
                                zbus::object_server::SignalEmitter::new(&self.conn, WATCHER_PATH)
                            {
                                let _ = Watcher::status_notifier_host_unregistered(&emitter).await;
                            }
                        }
                    }
                }
            }
            (WATCHER_IFACE, "StatusNotifierItemRegistered")
                if !self.is_watcher
                    && self.watcher_owner.as_deref() == Some(sender.as_str())
                    && path == WATCHER_PATH =>
            {
                if let Ok(service) = msg.body().deserialize::<String>() {
                    self.add_item_from_service(&service, "").await;
                }
            }
            (WATCHER_IFACE, "StatusNotifierItemUnregistered")
                if !self.is_watcher
                    && self.watcher_owner.as_deref() == Some(sender.as_str())
                    && path == WATCHER_PATH =>
            {
                if let Ok(service) = msg.body().deserialize::<String>() {
                    if let Some((bus, p)) = normalize_service(&service, "") {
                        self.remove_item(&item_key(&bus, &p)).await;
                    }
                }
            }
            (ITEM_IFACE, _) => {
                if let Some(key) = self
                    .items
                    .iter()
                    .find(|e| e.owner == sender && e.path == path)
                    .map(|e| e.key.clone())
                {
                    self.mark_dirty(key);
                }
            }
            (PROPS_IFACE, "PropertiesChanged") => {
                let Ok((changed_iface, _changed, _invalidated)) = msg
                    .body()
                    .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
                else {
                    return;
                };
                if changed_iface != ITEM_IFACE {
                    return;
                }
                if let Some(key) = self
                    .items
                    .iter()
                    .find(|e| e.owner == sender && e.path == path)
                    .map(|e| e.key.clone())
                {
                    self.mark_dirty(key);
                }
            }
            (MENU_IFACE, "LayoutUpdated") => {
                let rev = msg
                    .body()
                    .deserialize::<(u32, i32)>()
                    .map(|(r, _)| r)
                    .ok();
                let should_refresh = self.menu_session.as_ref().is_some_and(|s| {
                    s.opened
                        && s.owner == sender
                        && s.menu_path == path
                        && !rev.is_some_and(|r| r != 0 && s.revision.is_some_and(|cur| r < cur))
                });
                if should_refresh {
                    self.schedule_menu_refresh();
                }
            }
            (MENU_IFACE, "ItemsPropertiesUpdated") => {
                let should_refresh = self
                    .menu_session
                    .as_ref()
                    .is_some_and(|s| s.opened && s.owner == sender && s.menu_path == path);
                if should_refresh {
                    self.schedule_menu_refresh();
                }
            }
            _ => {}
        }
    }

    async fn reconcile_retained_owners(&mut self, refetch_unchanged: bool) {
        let retained: Vec<(String, String, String)> = self
            .items
            .iter()
            .map(|e| (e.key.clone(), e.bus_name.clone(), e.owner.clone()))
            .collect();
        for (key, bus, old_owner) in retained {
            let res = get_name_owner_opt(&self.conn, &bus).await;
            match &res {
                Ok(None) => {
                    self.remove_item(&key).await;
                }
                Ok(Some(new_owner)) if *new_owner != old_owner => {
                    self.transfer_item_owner(&key, new_owner.clone(), "owner changed on resync");
                }
                Ok(Some(_)) | Err(_) => {
                    if let Err(e) = &res {
                        self.log(format!("tray: GetNameOwner({bus}) failed during resync: {e}"));
                    }
                    if refetch_unchanged {
                        let spawn = self.entry_mut(&key).is_some_and(|entry| {
                            if entry.in_flight {
                                entry.refetch_pending = true;
                                false
                            } else {
                                true
                            }
                        });
                        if spawn {
                            self.spawn_item_fetch(&key);
                        }
                    }
                }
            }
        }
    }

    async fn full_resync(&mut self) {
        self.log("tray: signal queue overflowed, running full resync".into());
        self.reconcile_watcher(true).await;
        self.reconcile_retained_owners(true).await;
        self.schedule_menu_refresh();
    }

    /// Single ownership reconciliation routine for every watcher owner
    /// change (startup, death, election loss, external replacement).
    /// Returns `true` when reconciled cleanly, `false` when retry is needed.
    async fn reconcile_watcher(&mut self, force: bool) -> bool {
        let my_unique = self.conn.unique_name().map(|n| n.as_str().to_string());
        for _attempt in 0..4 {
            let current_owner = match get_name_owner_opt(&self.conn, WATCHER_NAME).await {
                Ok(o) => o,
                Err(e) => {
                    self.log(format!("tray: GetNameOwner({WATCHER_NAME}) failed: {e}"));
                    self.schedule_reconcile_retry();
                    return false;
                }
            };
            match current_owner {
                Some(owner) if my_unique.as_deref() == Some(owner.as_str()) => {
                    self.enter_watcher_mode(owner).await;
                    self.reconcile_attempts = 0;
                    self.reconcile_retry_at = None;
                    return true;
                }
                Some(other) => {
                    if !force
                        && !self.is_watcher
                        && self.ready_watcher == Some(false)
                        && self.watcher_owner.as_deref() == Some(other.as_str())
                    {
                        self.reconcile_attempts = 0;
                        self.reconcile_retry_at = None;
                        return true;
                    }
                    if self.enter_host_mode(other).await {
                        self.reconcile_attempts = 0;
                        self.reconcile_retry_at = None;
                        return true;
                    }
                    self.schedule_reconcile_retry();
                    return false;
                }
                None => match try_claim_watcher(&self.conn).await {
                    Ok(true) => continue,
                    Ok(false) => continue, // Lost election: re-check owner and register with winner.
                    Err(e) => {
                        self.log(format!("tray: watcher claim failed: {e}"));
                        self.schedule_reconcile_retry();
                        return false;
                    }
                },
            }
        }
        self.log("tray: watcher ownership reconciliation did not converge".into());
        self.schedule_reconcile_retry();
        false
    }

    fn schedule_reconcile_retry(&mut self) {
        self.reconcile_attempts = self.reconcile_attempts.saturating_add(1);
        let ms = (150u64 << self.reconcile_attempts.saturating_sub(1).min(4)).min(2000);
        self.reconcile_retry_at = Some(Instant::now() + Duration::from_millis(ms));
    }

    async fn enter_watcher_mode(&mut self, my_unique: String) {
        let was_watcher = self.is_watcher;
        self.is_watcher = true;
        self.watcher_owner = Some(my_unique.clone());

        // Verify retained items are still live and reconcile owner changes.
        if !was_watcher && !self.items.is_empty() {
            self.reconcile_retained_owners(false).await;
        }

        let emit_host = {
            let mut st = self.watcher_state.lock().unwrap();
            st.active = true;
            st.items = self.items.iter().map(|e| e.key.clone()).collect();
            if st.hosts.iter().any(|(h, _)| h == &self.host_name) {
                false
            } else {
                let was_empty = st.hosts.is_empty();
                st.hosts.push((self.host_name.clone(), my_unique));
                was_empty
            }
        };
        if emit_host {
            if let Ok(emitter) = zbus::object_server::SignalEmitter::new(&self.conn, WATCHER_PATH) {
                let _ = Watcher::status_notifier_host_registered(&emitter).await;
            }
        }
        if self.ready_watcher != Some(true) {
            self.ready_watcher = Some(true);
            self.log("tray: serving as StatusNotifierWatcher + host".into());
            let _ = self.ev.try_send(TrayEvent::Ready { watcher: true });
        }
    }

    async fn enter_host_mode(&mut self, owner: String) -> bool {
        if let Err(e) = self
            .conn
            .call_method(
                Some(owner.as_str()),
                WATCHER_PATH,
                Some(WATCHER_IFACE),
                "RegisterStatusNotifierHost",
                &(self.host_name.as_str(),),
            )
            .await
        {
            self.log(format!(
                "tray: RegisterStatusNotifierHost on {owner} failed: {e}"
            ));
            return false;
        }
        let props = match get_all(&self.conn, &owner, WATCHER_PATH, WATCHER_IFACE).await {
            Ok(p) => p,
            Err(e) => {
                self.log(format!("tray: watcher GetAll on {owner} failed: {e}"));
                return false;
            }
        };
        let services: Vec<String> = match props
            .get("RegisteredStatusNotifierItems")
            .map(|v| &**v)
        {
            Some(Value::Array(arr)) => arr
                .inner()
                .iter()
                .filter_map(|v| match v {
                    Value::Str(s) => Some(s.to_string()),
                    _ => None,
                })
                .collect(),
            Some(_) => Vec::new(),
            None => {
                self.log(format!(
                    "tray: watcher {owner} omitted RegisteredStatusNotifierItems"
                ));
                return false;
            }
        };

        self.is_watcher = false;
        self.watcher_state.lock().unwrap().active = false;
        self.watcher_owner = Some(owner);

        let mut desired_keys = HashSet::new();
        let mut to_add = Vec::new();
        for service in services {
            if let Some((bus, path)) = normalize_service(&service, "") {
                if validate_service(&bus, &path) {
                    let key = item_key(&bus, &path);
                    if desired_keys.insert(key) {
                        to_add.push(service);
                    }
                }
            }
        }
        let stale: Vec<String> = self
            .items
            .iter()
            .filter(|e| !desired_keys.contains(&e.key))
            .map(|e| e.key.clone())
            .collect();
        for key in stale {
            self.remove_item(&key).await;
        }
        for service in to_add {
            self.add_item_from_service(&service, "").await;
        }
        // Re-resolve owners for retained keys that were skipped above.
        self.reconcile_retained_owners(false).await;

        if self.ready_watcher != Some(false) {
            self.ready_watcher = Some(false);
            self.log("tray: registered as StatusNotifierHost".into());
            let _ = self.ev.try_send(TrayEvent::Ready { watcher: false });
        } else {
            self.log("tray: reconciled with replacement StatusNotifierWatcher".into());
        }
        self.emit_items();
        true
    }
}

async fn resolve_owner(conn: &Connection, bus: &str, sender: &str) -> Option<String> {
    if bus == sender && bus.starts_with(':') {
        return Some(sender.to_string());
    }
    get_name_owner_opt(conn, bus).await.ok().flatten()
}

async fn get_name_owner_opt(conn: &Connection, name: &str) -> zbus::Result<Option<String>> {
    match conn
        .call_method(
            Some(DBUS_NAME),
            DBUS_PATH,
            Some(DBUS_NAME),
            "GetNameOwner",
            &(name,),
        )
        .await
    {
        Ok(reply) => {
            let owner: String = reply.body().deserialize()?;
            Ok(if owner.is_empty() { None } else { Some(owner) })
        }
        Err(zbus::Error::MethodError(err_name, _, _))
            if err_name.as_str() == "org.freedesktop.DBus.Error.NameHasNoOwner" =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

async fn claim_host_name(conn: &Connection) -> zbus::Result<String> {
    let pid = std::process::id();
    let mut candidate = format!("org.kde.StatusNotifierHost-{pid}");
    loop {
        let reply = conn
            .request_name_with_flags(
                candidate.as_str(),
                zbus::fdo::RequestNameFlags::DoNotQueue.into(),
            )
            .await?;
        if matches!(
            reply,
            zbus::fdo::RequestNameReply::PrimaryOwner | zbus::fdo::RequestNameReply::AlreadyOwner
        ) {
            return Ok(candidate);
        }
        let n = HOST_NAME_COUNTER.fetch_add(1, Ordering::Relaxed);
        candidate = format!("org.kde.StatusNotifierHost-{pid}-{n}");
    }
}

async fn try_claim_watcher(conn: &Connection) -> zbus::Result<bool> {
    let reply = conn
        .request_name_with_flags(
            WATCHER_NAME,
            zbus::fdo::RequestNameFlags::DoNotQueue.into(),
        )
        .await?;
    Ok(matches!(
        reply,
        zbus::fdo::RequestNameReply::PrimaryOwner | zbus::fdo::RequestNameReply::AlreadyOwner
    ))
}

async fn get_all(
    conn: &Connection,
    bus: &str,
    path: &str,
    iface: &str,
) -> zbus::Result<HashMap<String, OwnedValue>> {
    let reply = conn
        .call_method(Some(bus), path, Some(PROPS_IFACE), "GetAll", &(iface,))
        .await?;
    reply.body().deserialize()
}

async fn fetch_menu_layout(
    conn: &Connection,
    owner: &str,
    menu_path: &str,
    about_to_show_id: Option<i32>,
) -> Result<(u32, MenuNode), String> {
    if let Some(id) = about_to_show_id {
        // AboutToShow lets the app populate/refresh before GetLayout;
        // its boolean reply is advisory, we always fetch fresh.
        let _ = conn
            .call_method(
                Some(owner),
                menu_path,
                Some(MENU_IFACE),
                "AboutToShow",
                &(id,),
            )
            .await;
    }
    let reply = conn
        .call_method(
            Some(owner),
            menu_path,
            Some(MENU_IFACE),
            "GetLayout",
            &(0i32, -1i32, Vec::<String>::new()),
        )
        .await
        .map_err(|e| format!("GetLayout: {e}"))?;
    let (revision, (id, props, children)): (
        u32,
        (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>),
    ) = reply
        .body()
        .deserialize()
        .map_err(|e| format!("GetLayout reply: {e}"))?;
    Ok((revision, menu_from_parts(id, &props, &children)))
}

async fn serve(
    conn: Connection,
    cmd_rx: &async_channel::Receiver<TrayCommand>,
    ev_tx: &async_channel::Sender<TrayEvent>,
) -> ServeEnd {
    let watcher_state = Arc::new(Mutex::new(WatcherState::default()));
    let (watcher_tx, watcher_rx) = async_channel::unbounded::<WatcherMsg>();
    if let Err(e) = conn
        .object_server()
        .at(
            WATCHER_PATH,
            Watcher {
                state: watcher_state.clone(),
                notify: watcher_tx,
            },
        )
        .await
    {
        return ServeEnd::Disconnected(format!("object server: {e}"));
    }

    // Acquire a unique owned host name before reconciling watcher ownership.
    let host_name = match claim_host_name(&conn).await {
        Ok(name) => name,
        Err(e) => return ServeEnd::Disconnected(format!("host name: {e}")),
    };

    // Establish match rules and start signal pump BEFORE claiming/registering
    // the watcher so no NameOwnerChanged or item signal is missed.
    let rules = [
        MatchRule::builder()
            .msg_type(MessageType::Signal)
            .interface(ITEM_IFACE)
            .unwrap()
            .build(),
        MatchRule::builder()
            .msg_type(MessageType::Signal)
            .interface(WATCHER_IFACE)
            .unwrap()
            .build(),
        MatchRule::builder()
            .msg_type(MessageType::Signal)
            .interface(MENU_IFACE)
            .unwrap()
            .build(),
        MatchRule::builder()
            .msg_type(MessageType::Signal)
            .interface(PROPS_IFACE)
            .unwrap()
            .member("PropertiesChanged")
            .unwrap()
            .build(),
        MatchRule::builder()
            .msg_type(MessageType::Signal)
            .sender(DBUS_NAME)
            .unwrap()
            .interface(DBUS_NAME)
            .unwrap()
            .member("NameOwnerChanged")
            .unwrap()
            .build(),
    ];
    for rule in rules {
        let added = match zbus::fdo::DBusProxy::new(&conn).await {
            Ok(proxy) => proxy.add_match_rule(rule).await.map_err(zbus::Error::from),
            Err(e) => Err(e),
        };
        if let Err(e) = added {
            let _ = ev_tx.try_send(TrayEvent::Log(format!("tray AddMatch failed: {e}")));
        }
    }

    // Bounded signal pump: on overflow set resync_flag so the loop performs
    // full reconciliation instead of silently losing lifecycle signals.
    let (sig_tx, sig_rx) = async_channel::bounded::<zbus::Message>(SIGNAL_QUEUE_CAP);
    let resync_flag = Arc::new(AtomicBool::new(false));
    let sig_task = {
        let sig_conn = conn.clone();
        let sig_resync = resync_flag.clone();
        conn.executor().spawn(
            async move {
                let mut stream = MessageStream::from(&sig_conn);
                use futures_lite::StreamExt;
                while let Some(msg) = stream.next().await {
                    if let Ok(msg) = msg {
                        if msg.message_type() == MessageType::Signal {
                            if let Err(err) = sig_tx.try_send(msg) {
                                if err.is_closed() {
                                    break;
                                }
                                sig_resync.store(true, Ordering::Release);
                            }
                        }
                    }
                }
            },
            "matcha-tray-signals",
        )
    };

    let (work_tx, work_rx) = async_channel::unbounded::<WorkResult>();
    let mut host = Host {
        conn,
        ev: ev_tx.clone(),
        work_tx,
        watcher_state,
        is_watcher: false,
        watcher_owner: None,
        ready_watcher: None,
        reconcile_attempts: 0,
        reconcile_retry_at: None,
        host_name,
        items: Vec::new(),
        dirty: HashSet::new(),
        debounce: Debounce::default(),
        menu_session: None,
        last_emitted_items: None,
        next_gen: 0,
    };

    let _ = host.reconcile_watcher(true).await;

    enum Wake {
        Cmd(Option<TrayCommand>),
        Signal(Option<zbus::Message>),
        Watcher(Option<WatcherMsg>),
        Work(Option<WorkResult>),
        Debounce,
        ReconcileRetry,
    }

    let end = loop {
        if host.conn.is_closed() {
            break ServeEnd::Disconnected("session bus connection closed".into());
        }
        if resync_flag.swap(false, Ordering::AcqRel) {
            host.full_resync().await;
        }
        if host.debounce.take_if_due(Instant::now()) {
            host.refresh_dirty();
        }
        if host
            .reconcile_retry_at
            .is_some_and(|at| Instant::now() >= at)
        {
            host.reconcile_retry_at = None;
            if host.reconcile_attempts > MAX_INIT_RETRIES && host.ready_watcher.is_none() {
                break ServeEnd::Disconnected("watcher initialization failed".into());
            }
            let _ = host.reconcile_watcher(true).await;
        }

        let cmd_fut = async { Wake::Cmd(cmd_rx.recv().await.ok()) };
        let sig_fut = async { Wake::Signal(sig_rx.recv().await.ok()) };
        let watch_fut = async { Wake::Watcher(watcher_rx.recv().await.ok()) };
        let work_fut = async { Wake::Work(work_rx.recv().await.ok()) };
        let debounce_dl = host.debounce.deadline();
        let debounce_fut = async {
            match debounce_dl {
                None => futures_lite::future::pending::<()>().await,
                Some(dl) => {
                    async_io::Timer::at(dl).await;
                }
            }
            Wake::Debounce
        };
        let retry_dl = host.reconcile_retry_at;
        let retry_fut = async {
            match retry_dl {
                None => futures_lite::future::pending::<()>().await,
                Some(dl) => {
                    async_io::Timer::at(dl).await;
                }
            }
            Wake::ReconcileRetry
        };

        futures_lite::pin!(cmd_fut, sig_fut, watch_fut, work_fut, debounce_fut, retry_fut);
        let wake = futures_lite::future::race(
            futures_lite::future::race(
                futures_lite::future::race(cmd_fut, sig_fut),
                futures_lite::future::race(watch_fut, work_fut),
            ),
            futures_lite::future::race(debounce_fut, retry_fut),
        )
        .await;

        match wake {
            Wake::Cmd(None) => break ServeEnd::Shutdown,
            Wake::Cmd(Some(cmd)) => {
                if let Some(end) = host.handle_command(cmd).await {
                    break end;
                }
            }
            Wake::Signal(None) => {
                break ServeEnd::Disconnected("session bus stream ended".into());
            }
            Wake::Signal(Some(msg)) => host.handle_signal(&msg).await,
            Wake::Watcher(Some(WatcherMsg::ItemRegistered {
                key,
                bus,
                owner,
                path,
            })) => {
                if host.is_watcher {
                    host.add_item_resolved(key, bus, owner, path);
                }
            }
            Wake::Watcher(Some(WatcherMsg::HostRegistered)) => {}
            Wake::Watcher(None) => {}
            Wake::Work(Some(work)) => host.handle_work_result(work).await,
            Wake::Work(None) => {}
            Wake::Debounce => {
                if host.debounce.take_if_due(Instant::now()) {
                    host.refresh_dirty();
                }
            }
            Wake::ReconcileRetry => {
                host.reconcile_retry_at = None;
                if host.reconcile_attempts > MAX_INIT_RETRIES && host.ready_watcher.is_none() {
                    break ServeEnd::Disconnected("watcher initialization failed".into());
                }
                let _ = host.reconcile_watcher(true).await;
            }
        }
    };
    drop(sig_task);
    let _ = host.conn.close().await;
    end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debounce_deadline_does_not_starve() {
        let t0 = Instant::now();
        let mut d = Debounce::default();
        assert_eq!(d.deadline(), None);

        // First mark fixes deadline at t0 + 120ms.
        d.mark_dirty(t0);
        let first_dl = d.deadline().unwrap();
        assert_eq!(first_dl, t0 + DEBOUNCE_DELAY);

        // Repeated marks every 30ms must NOT push the deadline forward.
        for step in [30, 60, 90] {
            d.mark_dirty(t0 + Duration::from_millis(step));
            assert_eq!(d.deadline(), Some(first_dl));
            assert!(!d.take_if_due(t0 + Duration::from_millis(step)));
        }

        // Fires right at t0 + 120ms even under a continuous burst.
        assert!(d.take_if_due(t0 + DEBOUNCE_DELAY));
        assert_eq!(d.deadline(), None);
    }

    #[test]
    fn debounce_respects_max_wait() {
        let t0 = Instant::now();
        let mut d = Debounce::default();
        d.burst_start = Some(t0);
        d.mark_dirty(t0 + Duration::from_millis(450));
        assert_eq!(d.deadline(), Some(t0 + DEBOUNCE_MAX_WAIT));
        assert!(d.take_if_due(t0 + DEBOUNCE_MAX_WAIT));
    }
}
