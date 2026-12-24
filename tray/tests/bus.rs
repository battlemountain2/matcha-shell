//! End-to-end integration test against a private `dbus-daemon`.
//!
//! Covers:
//! 1. Watcher mode: `matcha_tray::spawn()` claims
//!    `org.kde.StatusNotifierWatcher`, fake SNI + DBusMenu peer registers,
//!    parsed properties/pixmap/icon_candidates, Click/Scroll,
//!    OpenMenu/OpenSubmenu (lazy)/LayoutUpdated/MenuEvent (with timestamp)/
//!    CloseMenu/cancelled session/session replacement, independent `busctl`
//!    wire check (bogus name rejected cleanly), disconnect cleanup, and
//!    Shutdown releasing the watcher name while the handle stays alive.
//! 2. Owner-aware signal identity:
//!    - Well-known-name item emits `NewIcon` after changing `IconName`;
//!      snapshot updates.
//!    - Two items on one connection at different paths: updating the
//!      second refreshes only the second, not the first.
//! 3. Debounce deadline:
//!    - Updates emitted every 30ms still produce a refresh before the
//!      burst ends.
//! 4. Host-only mode + watcher reconciliation:
//!    - Stub watcher pre-claims the name with an existing item; tray emits
//!      `Ready { watcher: false }`, calls `RegisterStatusNotifierHost`, and
//!      mirrors the item.
//!    - Killing the stub watcher causes the tray to claim the watcher
//!      (`Ready { watcher: true }`), and a re-registered item appears.
//!
//! Runs in a single `#[test]` so `DBUS_SESSION_BUS_ADDRESS` is mutated
//! sequentially without racing other tests in the binary. Skips
//! gracefully if `dbus-daemon` is not installed.

use matcha_tray::{
    ClickKind, IconCandidate, Status, ToggleKind, TrayCommand, TrayEvent, TrayHandle,
};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Str, Value};
use zbus::{interface, Connection};

const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const WATCHER_IFACE: &str = "org.kde.StatusNotifierWatcher";
const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";

struct DaemonGuard {
    child: Child,
    address: String,
    prev_env: Option<String>,
}

impl DaemonGuard {
    fn start() -> Option<Self> {
        let mut child = match Command::new("dbus-daemon")
            .args(["--session", "--print-address", "--nofork"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("skipping bus integration test: dbus-daemon not found");
                return None;
            }
            Err(e) => panic!("failed to spawn dbus-daemon: {e}"),
        };
        let stdout = child.stdout.take().expect("dbus-daemon stdout piped");
        let mut address = String::new();
        BufReader::new(stdout)
            .read_line(&mut address)
            .expect("read dbus-daemon address");
        let address = address.trim().to_string();
        if address.is_empty() {
            let _ = child.kill();
            let _ = child.wait();
            panic!("dbus-daemon printed an empty bus address");
        }
        let prev_env = std::env::var("DBUS_SESSION_BUS_ADDRESS").ok();
        std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &address);
        Some(Self {
            child,
            address,
            prev_env,
        })
    }
}

impl Drop for DaemonGuard {
    fn drop(&mut self) {
        match self.prev_env.take() {
            Some(v) => std::env::set_var("DBUS_SESSION_BUS_ADDRESS", v),
            None => std::env::remove_var("DBUS_SESSION_BUS_ADDRESS"),
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// --- Fake StatusNotifierItem + DBusMenu ---

#[derive(Clone, Debug, PartialEq, Eq)]
enum ItemCall {
    Activate(i32, i32),
    SecondaryActivate(i32, i32),
    ContextMenu(i32, i32),
    Scroll(i32, String),
}

fn make_22x22_argb() -> Vec<u8> {
    let mut bytes = Vec::with_capacity(22 * 22 * 4);
    for y in 0..22u8 {
        for x in 0..22u8 {
            if x == 0 && y == 0 {
                bytes.extend_from_slice(&[0xff, 0x10, 0x80, 0xe0]);
            } else {
                bytes.extend_from_slice(&[0xff, x.wrapping_mul(11), y.wrapping_mul(11), 0x40]);
            }
        }
    }
    bytes
}

struct FakeItem {
    id: String,
    title: Arc<Mutex<String>>,
    icon_name: Arc<Mutex<String>>,
    status: String,
    pixmap: Vec<u8>,
    menu_path: Option<String>,
    calls: Arc<Mutex<Vec<ItemCall>>>,
    icon_reads: Arc<AtomicUsize>,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl FakeItem {
    #[zbus(property)]
    fn id(&self) -> String {
        self.id.clone()
    }

    #[zbus(property)]
    fn title(&self) -> String {
        self.title.lock().unwrap().clone()
    }

    #[zbus(property)]
    fn category(&self) -> String {
        "ApplicationStatus".into()
    }

    #[zbus(property)]
    fn status(&self) -> String {
        self.status.clone()
    }

    #[zbus(property)]
    fn icon_name(&self) -> String {
        self.icon_reads.fetch_add(1, Ordering::SeqCst);
        self.icon_name.lock().unwrap().clone()
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        vec![(22, 22, self.pixmap.clone())]
    }

    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from(self.menu_path.as_deref().unwrap_or("/")).unwrap()
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    fn activate(&self, x: i32, y: i32) {
        self.calls.lock().unwrap().push(ItemCall::Activate(x, y));
    }

    fn secondary_activate(&self, x: i32, y: i32) {
        self.calls
            .lock()
            .unwrap()
            .push(ItemCall::SecondaryActivate(x, y));
    }

    fn context_menu(&self, x: i32, y: i32) {
        self.calls.lock().unwrap().push(ItemCall::ContextMenu(x, y));
    }

    fn scroll(&self, delta: i32, orientation: &str) {
        self.calls
            .lock()
            .unwrap()
            .push(ItemCall::Scroll(delta, orientation.to_string()));
    }

    #[zbus(signal)]
    async fn new_icon(emitter: &zbus::object_server::SignalEmitter<'_>) -> zbus::Result<()>;
}

struct FakeMenu {
    about_to_show: Arc<Mutex<Vec<i32>>>,
    events: Arc<Mutex<Vec<(i32, String, u32)>>>,
    layout_calls: Arc<Mutex<Vec<(i32, i32, Vec<String>)>>>,
    submenu_populated: Arc<AtomicBool>,
    open_label: Arc<Mutex<String>>,
    revision: Arc<AtomicU32>,
    delay_ms: Arc<AtomicU32>,
}

fn owned(v: Value<'static>) -> OwnedValue {
    OwnedValue::try_from(v).unwrap()
}

fn menu_tuple(
    id: i32,
    props: Vec<(&'static str, Value<'static>)>,
    children: Vec<OwnedValue>,
) -> (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>) {
    let mut map = HashMap::new();
    for (k, v) in props {
        map.insert(k.to_string(), owned(v));
    }
    (id, map, children)
}

fn menu_child(
    id: i32,
    props: Vec<(&'static str, Value<'static>)>,
    children: Vec<OwnedValue>,
) -> OwnedValue {
    let (id, map, kids) = menu_tuple(id, props, children);
    let mut dict = zbus::zvariant::Dict::new(
        &zbus::zvariant::Signature::Str,
        &zbus::zvariant::Signature::Variant,
    );
    for (k, v) in map {
        let inner: Value<'static> = v.into();
        dict.add(Str::from(k), Value::Value(Box::new(inner))).unwrap();
    }
    let kid_vals: Vec<Value<'static>> = kids.into_iter().map(|c| c.into()).collect();
    owned(Value::Structure(zbus::zvariant::Structure::from((
        id,
        Value::Dict(dict),
        Value::Array(zbus::zvariant::Array::from(kid_vals)),
    ))))
}

#[interface(name = "com.canonical.dbusmenu")]
impl FakeMenu {
    async fn about_to_show(&self, id: i32) -> bool {
        let delay = self.delay_ms.load(Ordering::SeqCst);
        if delay > 0 {
            async_io::Timer::after(Duration::from_millis(delay as u64)).await;
        }
        self.about_to_show.lock().unwrap().push(id);
        if id == 6 {
            self.submenu_populated.store(true, Ordering::SeqCst);
            return true;
        }
        false
    }

    async fn get_layout(
        &self,
        parent_id: i32,
        recursion_depth: i32,
        property_names: Vec<String>,
    ) -> (u32, (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>)) {
        self.layout_calls
            .lock()
            .unwrap()
            .push((parent_id, recursion_depth, property_names));
        let delay = self.delay_ms.load(Ordering::SeqCst);
        if delay > 0 {
            async_io::Timer::after(Duration::from_millis(delay as u64)).await;
        }
        let open_text = self.open_label.lock().unwrap().clone();
        let open = menu_child(1, vec![("label", Value::Str(Str::from(open_text)))], vec![]);
        let muted = menu_child(
            2,
            vec![
                ("label", Value::Str(Str::from("_Muted"))),
                ("toggle-type", Value::Str(Str::from("checkmark"))),
                ("toggle-state", Value::I32(1)),
                (
                    "shortcut",
                    Value::Array(zbus::zvariant::Array::from(vec![
                        Value::Array(zbus::zvariant::Array::from(vec![
                            Value::Str(Str::from("Control")),
                            Value::Str(Str::from("k")),
                        ])),
                        Value::Array(zbus::zvariant::Array::from(vec![
                            Value::Str(Str::from("Control")),
                            Value::Str(Str::from("m")),
                        ])),
                    ])),
                ),
            ],
            vec![],
        );
        let sep = menu_child(
            3,
            vec![("type", Value::Str(Str::from("separator")))],
            vec![],
        );
        let disabled = menu_child(
            4,
            vec![
                ("label", Value::Str(Str::from("Disabled Item"))),
                ("enabled", Value::Bool(false)),
            ],
            vec![],
        );
        let hidden = menu_child(
            5,
            vec![
                ("label", Value::Str(Str::from("Hidden Item"))),
                ("visible", Value::Bool(false)),
            ],
            vec![],
        );
        let sub_children = if self.submenu_populated.load(Ordering::SeqCst) {
            vec![menu_child(
                7,
                vec![
                    ("label", Value::Str(Str::from("Speakers"))),
                    ("toggle-type", Value::Str(Str::from("radio"))),
                    ("toggle-state", Value::I32(1)),
                ],
                vec![],
            )]
        } else {
            vec![]
        };
        let submenu = menu_child(
            6,
            vec![
                ("label", Value::Str(Str::from("Output"))),
                ("children-display", Value::Str(Str::from("submenu"))),
            ],
            sub_children,
        );
        let root = menu_tuple(0, vec![], vec![open, muted, sep, disabled, hidden, submenu]);
        (self.revision.load(Ordering::SeqCst), root)
    }

    fn event(&self, id: i32, event_id: &str, _data: Value<'_>, timestamp: u32) {
        self.events
            .lock()
            .unwrap()
            .push((id, event_id.to_string(), timestamp));
    }

    #[zbus(signal)]
    async fn layout_updated(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        revision: u32,
        parent: i32,
    ) -> zbus::Result<()>;
}

// --- Stub StatusNotifierWatcher for host-only mode ---

struct StubWatcher {
    items: Arc<Mutex<Vec<String>>>,
    hosts: Arc<Mutex<Vec<String>>>,
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl StubWatcher {
    fn register_status_notifier_item(&self, _service: &str) {}

    fn register_status_notifier_host(&self, service: &str) {
        self.hosts.lock().unwrap().push(service.to_string());
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.items.lock().unwrap().clone()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        !self.hosts.lock().unwrap().is_empty()
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }
}

// --- Helpers ---

fn wait_event<T>(
    tray: &TrayHandle,
    timeout: Duration,
    label: &str,
    mut pred: impl FnMut(TrayEvent) -> Option<T>,
) -> T {
    let deadline = Instant::now() + timeout;
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        if let Some(ev) = tray.try_recv() {
            let dbg = format!("{ev:?}");
            if let Some(val) = pred(ev) {
                return val;
            }
            seen.push(dbg);
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    panic!("timed out waiting for {label}; saw: {seen:#?}");
}

fn wait_until(timeout: Duration, label: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if cond() {
            return;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    panic!("timed out waiting for {label}");
}

fn have_cmd(cmd: &str) -> bool {
    Command::new(cmd)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn make_item(
    id: &str,
    title: &str,
    icon_name: &str,
    pixmap: Vec<u8>,
    menu_path: Option<&str>,
) -> (
    FakeItem,
    Arc<Mutex<String>>,
    Arc<Mutex<Vec<ItemCall>>>,
    Arc<AtomicUsize>,
) {
    let icon = Arc::new(Mutex::new(icon_name.to_string()));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let icon_reads = Arc::new(AtomicUsize::new(0));
    let item = FakeItem {
        id: id.into(),
        title: Arc::new(Mutex::new(title.into())),
        icon_name: icon.clone(),
        status: "NeedsAttention".into(),
        pixmap,
        menu_path: menu_path.map(str::to_string),
        calls: calls.clone(),
        icon_reads: icon_reads.clone(),
    };
    (item, icon, calls, icon_reads)
}

fn run_busctl_check(bus_addr: &str, expected_item_key: &str) {
    if !have_cmd("busctl") {
        eprintln!("skipping independent busctl check: busctl not available");
        return;
    }

    let introspect = Command::new("busctl")
        .env("DBUS_SESSION_BUS_ADDRESS", bus_addr)
        .args(["--user", "introspect", WATCHER_NAME, WATCHER_PATH])
        .output()
        .expect("run busctl introspect");
    assert!(
        introspect.status.success(),
        "busctl introspect failed: {}",
        String::from_utf8_lossy(&introspect.stderr)
    );
    let text = String::from_utf8_lossy(&introspect.stdout);
    for needle in [
        "RegisterStatusNotifierItem",
        "RegisterStatusNotifierHost",
        "RegisteredStatusNotifierItems",
        "IsStatusNotifierHostRegistered",
        "ProtocolVersion",
    ] {
        assert!(text.contains(needle), "introspect missing {needle}:\n{text}");
    }

    let get_prop = Command::new("busctl")
        .env("DBUS_SESSION_BUS_ADDRESS", bus_addr)
        .args([
            "--user",
            "get-property",
            WATCHER_NAME,
            WATCHER_PATH,
            WATCHER_IFACE,
            "RegisteredStatusNotifierItems",
        ])
        .output()
        .expect("run busctl get-property");
    assert!(
        get_prop.status.success(),
        "busctl get-property failed: {}",
        String::from_utf8_lossy(&get_prop.stderr)
    );
    let prop_text = String::from_utf8_lossy(&get_prop.stdout);
    assert!(
        prop_text.contains(expected_item_key),
        "RegisteredStatusNotifierItems missing {expected_item_key}: {prop_text}"
    );

    // Bogus service must be rejected immediately (never stored in watcher state).
    let bogus = "org.matcha.BogusDoesNotExist";
    let reg = Command::new("busctl")
        .env("DBUS_SESSION_BUS_ADDRESS", bus_addr)
        .args([
            "--user",
            "call",
            WATCHER_NAME,
            WATCHER_PATH,
            WATCHER_IFACE,
            "RegisterStatusNotifierItem",
            "s",
            bogus,
        ])
        .output()
        .expect("run busctl call RegisterStatusNotifierItem");
    assert!(
        reg.status.success(),
        "busctl RegisterStatusNotifierItem failed: {}",
        String::from_utf8_lossy(&reg.stderr)
    );

    let after = Command::new("busctl")
        .env("DBUS_SESSION_BUS_ADDRESS", bus_addr)
        .args([
            "--user",
            "get-property",
            WATCHER_NAME,
            WATCHER_PATH,
            WATCHER_IFACE,
            "RegisteredStatusNotifierItems",
        ])
        .output()
        .expect("run busctl get-property after bogus");
    assert!(after.status.success());
    let s = String::from_utf8_lossy(&after.stdout);
    assert!(!s.contains(bogus), "bogus item must not be accepted: {s}");
    assert!(s.contains(expected_item_key), "real item must remain: {s}");
}

#[test]
fn session_bus_end_to_end() {
    let Some(daemon) = DaemonGuard::start() else {
        return;
    };
    let timeout = Duration::from_secs(5);
    let pixmap = make_22x22_argb();

    // =========================================================================
    // Phase 1: watcher mode + menu sessions + lazy submenus + busctl
    // =========================================================================
    let tray = matcha_tray::spawn();
    let is_watcher = wait_event(&tray, timeout, "Ready", |ev| match ev {
        TrayEvent::Ready { watcher } => Some(watcher),
        _ => None,
    });
    assert!(is_watcher, "expected Ready {{ watcher: true }} in Phase 1");

    let (fake_item, fake_icon, calls, _fake_reads) =
        make_item("fake-app", "Fake App", "fake-icon", pixmap.clone(), Some(MENU_PATH));
    let about_to_show = Arc::new(Mutex::new(Vec::new()));
    let menu_events = Arc::new(Mutex::new(Vec::new()));
    let layout_calls = Arc::new(Mutex::new(Vec::new()));
    let submenu_populated = Arc::new(AtomicBool::new(false));
    let open_label = Arc::new(Mutex::new("_Open".to_string()));
    let menu_rev = Arc::new(AtomicU32::new(1));
    let menu_delay_ms = Arc::new(AtomicU32::new(0));

    let item_conn = zbus::block_on(async {
        let conn = zbus::connection::Builder::session()
            .unwrap()
            .serve_at(ITEM_PATH, fake_item)
            .unwrap()
            .serve_at(
                MENU_PATH,
                FakeMenu {
                    about_to_show: about_to_show.clone(),
                    events: menu_events.clone(),
                    layout_calls: layout_calls.clone(),
                    submenu_populated: submenu_populated.clone(),
                    open_label: open_label.clone(),
                    revision: menu_rev.clone(),
                    delay_ms: menu_delay_ms.clone(),
                },
            )
            .unwrap()
            .build()
            .await
            .unwrap();
        conn.call_method(
            Some(WATCHER_NAME),
            WATCHER_PATH,
            Some(WATCHER_IFACE),
            "RegisterStatusNotifierItem",
            &(ITEM_PATH,),
        )
        .await
        .unwrap();
        conn
    });

    let items = wait_event(&tray, timeout, "Items with fake-app", |ev| match ev {
        TrayEvent::Items(list) if list.iter().any(|i| i.id == "fake-app") => Some(list),
        _ => None,
    });
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item.title, "Fake App");
    assert_eq!(item.status, Status::NeedsAttention);
    assert_eq!(item.icon_name, "fake-icon");
    assert_eq!(
        item.icon_candidates(),
        vec![
            IconCandidate::Name("fake-icon"),
            IconCandidate::Pixmaps(&item.icon_pixmaps),
        ]
    );
    assert_eq!(item.menu_path.as_deref(), Some(MENU_PATH));
    assert!(!item.item_is_menu);
    assert_eq!(item.icon_pixmaps.len(), 1);
    assert_eq!(item.icon_pixmaps[0].width, 22);
    assert_eq!(item.icon_pixmaps[0].height, 22);
    assert_eq!(&*item.icon_pixmaps[0].argb, pixmap.as_slice());
    assert_eq!(&item.icon_pixmaps[0].to_rgba()[..4], &[0x10, 0x80, 0xe0, 0xff]);
    let item_key = item.key.clone();

    // Click + Scroll reach the fake item.
    assert!(tray.send(TrayCommand::Click {
        key: item_key.clone(),
        kind: ClickKind::Primary,
        x: 10,
        y: 20,
    }));
    assert!(tray.send(TrayCommand::Click {
        key: item_key.clone(),
        kind: ClickKind::Secondary,
        x: 11,
        y: 21,
    }));
    assert!(tray.send(TrayCommand::Click {
        key: item_key.clone(),
        kind: ClickKind::Context,
        x: 12,
        y: 22,
    }));
    assert!(tray.send(TrayCommand::Scroll {
        key: item_key.clone(),
        delta: -120,
        horizontal: false,
    }));
    wait_until(timeout, "item click/scroll calls", || {
        calls.lock().unwrap().len() == 4
    });
    assert_eq!(
        *calls.lock().unwrap(),
        vec![
            ItemCall::Activate(10, 20),
            ItemCall::SecondaryActivate(11, 21),
            ItemCall::ContextMenu(12, 22),
            ItemCall::Scroll(-120, "vertical".into()),
        ]
    );

    // OpenMenu (session 1): lazy submenu starts empty with children_display=true.
    assert!(tray.send(TrayCommand::OpenMenu {
        request_id: 1,
        key: item_key.clone(),
    }));
    let root = wait_event(&tray, timeout, "MenuOpened(1)", |ev| match ev {
        TrayEvent::MenuOpened {
            request_id: 1,
            key,
            root,
        } if key == item_key => Some(root),
        TrayEvent::MenuFailed { reason, .. } => panic!("MenuFailed: {reason}"),
        _ => None,
    });
    assert_eq!(*about_to_show.lock().unwrap(), vec![0]);
    assert_eq!(
        *layout_calls.lock().unwrap(),
        vec![(0, -1, Vec::<String>::new())]
    );
    let visible = root.visible_children();
    assert_eq!(visible.len(), 5, "hidden entry must be filtered");
    assert_eq!(visible[0].label, "Open");
    assert_eq!(visible[1].label, "Muted");
    assert_eq!(visible[1].toggle, ToggleKind::Checkmark);
    assert_eq!(visible[1].toggle_state, 1);
    assert_eq!(visible[1].shortcuts, vec!["Ctrl+K", "Ctrl+M"]);
    assert_eq!(visible[1].shortcut_display(), "Ctrl+K then Ctrl+M");
    assert!(visible[2].separator);
    assert_eq!(visible[3].label, "Disabled Item");
    assert!(!visible[3].enabled);
    assert_eq!(visible[4].label, "Output");
    assert!(visible[4].children_display);
    assert!(visible[4].is_submenu());
    assert!(
        visible[4].children.is_empty(),
        "lazy submenu must start empty before AboutToShow(6)"
    );

    // OpenSubmenu calls AboutToShow(6) and populates the lazy submenu.
    assert!(tray.send(TrayCommand::OpenSubmenu {
        request_id: 1,
        id: 6,
    }));
    let updated_sub = wait_event(&tray, timeout, "MenuUpdated(1) submenu", |ev| match ev {
        TrayEvent::MenuUpdated {
            request_id: 1,
            key,
            root,
        } if key == item_key => Some(root),
        _ => None,
    });
    assert_eq!(*about_to_show.lock().unwrap(), vec![0, 6]);
    let sub = updated_sub.visible_children()[4];
    assert_eq!(sub.children.len(), 1);
    assert_eq!(sub.children[0].label, "Speakers");
    assert_eq!(sub.children[0].toggle, ToggleKind::Radio);
    assert_eq!(sub.children[0].toggle_state, 1);

    // LayoutUpdated refresh fetches WITHOUT AboutToShow.
    *open_label.lock().unwrap() = "_Updated".into();
    menu_rev.store(2, Ordering::SeqCst);
    zbus::block_on(async {
        let emitter = zbus::object_server::SignalEmitter::new(&item_conn, MENU_PATH).unwrap();
        FakeMenu::layout_updated(&emitter, 2, 0).await.unwrap();
    });
    let refreshed = wait_event(&tray, timeout, "MenuUpdated(1) layout", |ev| match ev {
        TrayEvent::MenuUpdated {
            request_id: 1,
            key,
            root,
        } if key == item_key && root.visible_children()[0].label == "Updated" => Some(root),
        _ => None,
    });
    assert_eq!(refreshed.visible_children()[0].label, "Updated");
    assert_eq!(
        *about_to_show.lock().unwrap(),
        vec![0, 6],
        "LayoutUpdated must not call AboutToShow"
    );

    // MenuEvent carries caller timestamp; CloseMenu sends closed.
    assert!(tray.send(TrayCommand::MenuEvent {
        request_id: 1,
        key: item_key.clone(),
        id: 2,
        timestamp: 12345,
    }));
    wait_until(timeout, "menu clicked event with timestamp", || {
        menu_events
            .lock()
            .unwrap()
            .contains(&(2, "clicked".to_string(), 12345))
    });
    assert!(tray.send(TrayCommand::CloseMenu { request_id: 1 }));
    wait_until(timeout, "menu closed event", || {
        menu_events
            .lock()
            .unwrap()
            .contains(&(0, "closed".to_string(), 0))
    });

    // Cancelled pending open emits nothing (neither MenuOpened nor MenuFailed).
    menu_delay_ms.store(150, Ordering::SeqCst);
    assert!(tray.send(TrayCommand::OpenMenu {
        request_id: 99,
        key: item_key.clone(),
    }));
    std::thread::sleep(Duration::from_millis(20));
    assert!(tray.send(TrayCommand::CloseMenu { request_id: 99 }));
    let cancel_deadline = Instant::now() + Duration::from_millis(450);
    while Instant::now() < cancel_deadline {
        if let Some(ev) = tray.try_recv() {
            match ev {
                TrayEvent::MenuOpened { request_id: 99, .. }
                | TrayEvent::MenuUpdated { request_id: 99, .. }
                | TrayEvent::MenuFailed { request_id: 99, .. } => {
                    panic!("cancelled session 99 must not emit: {ev:?}");
                }
                _ => {}
            }
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    menu_delay_ms.store(0, Ordering::SeqCst);

    // Independent peer check via busctl subprocess.
    run_busctl_check(&daemon.address, &item_key);

    // Debounce burst test: emit updates every 30ms for 450ms; expect a
    // snapshot change to arrive BEFORE the burst ends (absolute 120ms deadline).
    let burst_start = Instant::now();
    let burst_end = burst_start + Duration::from_millis(450);
    let mut seq = 0u32;
    let mut saw_mid_burst_refresh = false;
    while Instant::now() < burst_end {
        seq += 1;
        *fake_icon.lock().unwrap() = format!("burst-{seq}");
        zbus::block_on(async {
            let emitter = zbus::object_server::SignalEmitter::new(&item_conn, ITEM_PATH).unwrap();
            FakeItem::new_icon(&emitter).await.unwrap();
        });
        while let Some(ev) = tray.try_recv() {
            if let TrayEvent::Items(list) = ev {
                if list
                    .iter()
                    .any(|i| i.id == "fake-app" && i.icon_name.starts_with("burst-"))
                {
                    saw_mid_burst_refresh = true;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(
        saw_mid_burst_refresh,
        "debounce must flush during a continuous 30ms signal burst"
    );

    // =========================================================================
    // Phase 1b: well-known-name signals + two items on one connection
    // =========================================================================
    let named_bus = "org.matcha.NamedItem";
    let (named_item, named_icon, _, _named_reads) =
        make_item("named-app", "Named App", "named-v1", pixmap.clone(), None);
    let named_conn = zbus::block_on(async {
        let conn = zbus::connection::Builder::session()
            .unwrap()
            .name(named_bus)
            .unwrap()
            .serve_at(ITEM_PATH, named_item)
            .unwrap()
            .build()
            .await
            .unwrap();
        conn.call_method(
            Some(WATCHER_NAME),
            WATCHER_PATH,
            Some(WATCHER_IFACE),
            "RegisterStatusNotifierItem",
            &(named_bus,),
        )
        .await
        .unwrap();
        conn
    });
    wait_event(&tray, timeout, "named-app registered", |ev| match ev {
        TrayEvent::Items(list)
            if list
                .iter()
                .any(|i| i.id == "named-app" && i.icon_name == "named-v1") =>
        {
            Some(())
        }
        _ => None,
    });
    // Change IconName on well-known-name item and emit NewIcon (wire sender is :1.x).
    *named_icon.lock().unwrap() = "named-v2".into();
    zbus::block_on(async {
        let emitter = zbus::object_server::SignalEmitter::new(&named_conn, ITEM_PATH).unwrap();
        FakeItem::new_icon(&emitter).await.unwrap();
    });
    wait_event(&tray, timeout, "named-app updated to named-v2", |ev| match ev {
        TrayEvent::Items(list)
            if list
                .iter()
                .any(|i| i.id == "named-app" && i.icon_name == "named-v2") =>
        {
            Some(())
        }
        _ => None,
    });

    // Two items on ONE connection at different object paths.
    let (item_a, _icon_a, _, reads_a) =
        make_item("multi-a", "Multi A", "multi-a-v1", pixmap.clone(), None);
    let (item_b, icon_b, _, _reads_b) =
        make_item("multi-b", "Multi B", "multi-b-v1", pixmap.clone(), None);
    let multi_conn = zbus::block_on(async {
        let conn = zbus::connection::Builder::session()
            .unwrap()
            .serve_at("/ItemA", item_a)
            .unwrap()
            .serve_at("/ItemB", item_b)
            .unwrap()
            .build()
            .await
            .unwrap();
        for p in ["/ItemA", "/ItemB"] {
            conn.call_method(
                Some(WATCHER_NAME),
                WATCHER_PATH,
                Some(WATCHER_IFACE),
                "RegisterStatusNotifierItem",
                &(p,),
            )
            .await
            .unwrap();
        }
        conn
    });
    wait_event(&tray, timeout, "multi-a and multi-b registered", |ev| match ev {
        TrayEvent::Items(list)
            if list.iter().any(|i| i.id == "multi-a")
                && list.iter().any(|i| i.id == "multi-b") =>
        {
            Some(())
        }
        _ => None,
    });
    let reads_a_before = reads_a.load(Ordering::SeqCst);
    *icon_b.lock().unwrap() = "multi-b-v2".into();
    zbus::block_on(async {
        let emitter = zbus::object_server::SignalEmitter::new(&multi_conn, "/ItemB").unwrap();
        FakeItem::new_icon(&emitter).await.unwrap();
    });
    let after_multi = wait_event(&tray, timeout, "multi-b updated to v2", |ev| match ev {
        TrayEvent::Items(list)
            if list
                .iter()
                .any(|i| i.id == "multi-b" && i.icon_name == "multi-b-v2") =>
        {
            Some(list)
        }
        _ => None,
    });
    assert_eq!(
        after_multi
            .iter()
            .find(|i| i.id == "multi-a")
            .unwrap()
            .icon_name,
        "multi-a-v1"
    );
    assert_eq!(
        reads_a.load(Ordering::SeqCst),
        reads_a_before,
        "updating /ItemB must not refetch /ItemA"
    );

    // Unrelated PropertiesChanged on /ItemA must NOT trigger a refetch.
    zbus::block_on(async {
        let msg = zbus::Message::signal(
            "/ItemA",
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
        )
        .unwrap()
        .build(&(
            "org.example.Unrelated",
            HashMap::<String, OwnedValue>::new(),
            Vec::<String>::new(),
        ))
        .unwrap();
        multi_conn.send(&msg).await.unwrap();
    });
    std::thread::sleep(Duration::from_millis(220));
    assert_eq!(
        reads_a.load(Ordering::SeqCst),
        reads_a_before,
        "unrelated PropertiesChanged interface must be ignored"
    );
    let _ = ITEM_IFACE;

    // Disconnecting all items clears Items.
    drop(multi_conn);
    drop(named_conn);
    drop(item_conn);
    wait_event(&tray, timeout, "empty Items after disconnect", |ev| match ev {
        TrayEvent::Items(list) if list.is_empty() => Some(()),
        _ => None,
    });

    // Cleanly shut down Phase 1 tray while keeping `tray` alive so channel
    // closure cannot mask a broken Shutdown command.
    assert!(tray.send(TrayCommand::Shutdown));
    zbus::block_on(async {
        let probe = Connection::session().await.unwrap();
        let dbus = zbus::fdo::DBusProxy::new(&probe).await.unwrap();
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            let owned = dbus
                .name_has_owner(WATCHER_NAME.try_into().unwrap())
                .await
                .unwrap();
            if !owned {
                return;
            }
            async_io::Timer::after(Duration::from_millis(20)).await;
        }
        panic!("watcher name was not released after Shutdown");
    });
    drop(tray);

    // =========================================================================
    // Phase 2: host-only mode -> kill stub watcher -> claim watcher -> re-register
    // =========================================================================
    let host_items = Arc::new(Mutex::new(Vec::<String>::new()));
    let stub_hosts = Arc::new(Mutex::new(Vec::<String>::new()));
    let (stub_watcher_conn, host_item_conn) = zbus::block_on(async {
        let watcher_conn = zbus::connection::Builder::session()
            .unwrap()
            .name(WATCHER_NAME)
            .unwrap()
            .serve_at(
                WATCHER_PATH,
                StubWatcher {
                    items: host_items.clone(),
                    hosts: stub_hosts.clone(),
                },
            )
            .unwrap()
            .build()
            .await
            .unwrap();
        let (mirrored_item, _, _, _) =
            make_item("mirrored-app", "Mirrored App", "mirrored-icon", pixmap.clone(), None);
        let item_conn = zbus::connection::Builder::session()
            .unwrap()
            .serve_at(ITEM_PATH, mirrored_item)
            .unwrap()
            .build()
            .await
            .unwrap();
        let unique = item_conn.unique_name().unwrap().to_string();
        host_items
            .lock()
            .unwrap()
            .push(format!("{unique}{ITEM_PATH}"));
        (watcher_conn, item_conn)
    });

    let host_tray = matcha_tray::spawn();
    let is_watcher = wait_event(&host_tray, timeout, "Phase 2 Ready(false)", |ev| match ev {
        TrayEvent::Ready { watcher } => Some(watcher),
        _ => None,
    });
    assert!(!is_watcher, "expected Ready {{ watcher: false }} in Phase 2");

    let mirrored = wait_event(&host_tray, timeout, "mirrored item", |ev| match ev {
        TrayEvent::Items(list) if list.iter().any(|i| i.id == "mirrored-app") => Some(list),
        _ => None,
    });
    assert_eq!(mirrored.len(), 1);
    assert_eq!(mirrored[0].title, "Mirrored App");
    assert!(
        !stub_hosts.lock().unwrap().is_empty(),
        "expected tray to call RegisterStatusNotifierHost"
    );

    // Kill the stub watcher: tray must claim StatusNotifierWatcher and emit Ready(true).
    drop(stub_watcher_conn);
    let claimed = wait_event(&host_tray, timeout, "Ready(true) after stub death", |ev| {
        match ev {
            TrayEvent::Ready { watcher: true } => Some(true),
            _ => None,
        }
    });
    assert!(claimed);

    // Re-register an item against our newly-claimed watcher and verify it appears.
    let (rereg_item, _, _, _) =
        make_item("rereg-app", "Reregistered App", "rereg-icon", pixmap.clone(), None);
    let _rereg_conn = zbus::block_on(async {
        let conn = zbus::connection::Builder::session()
            .unwrap()
            .serve_at(ITEM_PATH, rereg_item)
            .unwrap()
            .build()
            .await
            .unwrap();
        conn.call_method(
            Some(WATCHER_NAME),
            WATCHER_PATH,
            Some(WATCHER_IFACE),
            "RegisterStatusNotifierItem",
            &(ITEM_PATH,),
        )
        .await
        .unwrap();
        conn
    });
    wait_event(&host_tray, timeout, "rereg-app appears", |ev| match ev {
        TrayEvent::Items(list) if list.iter().any(|i| i.id == "rereg-app") => Some(()),
        _ => None,
    });

    drop(host_item_conn);
    assert!(host_tray.send(TrayCommand::Shutdown));
    zbus::block_on(async {
        let probe = Connection::session().await.unwrap();
        let dbus = zbus::fdo::DBusProxy::new(&probe).await.unwrap();
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            let owned = dbus
                .name_has_owner(WATCHER_NAME.try_into().unwrap())
                .await
                .unwrap();
            if !owned {
                return;
            }
            async_io::Timer::after(Duration::from_millis(20)).await;
        }
        panic!("Phase 2 watcher name was not released after Shutdown");
    });
    drop(host_tray);

    // =========================================================================
    // Phase 3: named item ownership transfer between two live owners
    // (old owner stays connected, key unchanged) -> snapshot follows new owner
    // and open menu session receives TrayEvent::MenuInvalidated.
    // =========================================================================
    let xfer_tray = matcha_tray::spawn();
    let xfer_watcher = wait_event(&xfer_tray, timeout, "Phase 3 Ready", |ev| match ev {
        TrayEvent::Ready { watcher } => Some(watcher),
        _ => None,
    });
    assert!(xfer_watcher);

    let shared_name = "org.matcha.TestXferItem";
    let mk_menu = || FakeMenu {
        about_to_show: Arc::new(Mutex::new(Vec::new())),
        events: Arc::new(Mutex::new(Vec::new())),
        layout_calls: Arc::new(Mutex::new(Vec::new())),
        submenu_populated: Arc::new(AtomicBool::new(false)),
        open_label: Arc::new(Mutex::new("Open".into())),
        revision: Arc::new(AtomicU32::new(1)),
        delay_ms: Arc::new(AtomicU32::new(0)),
    };
    let (old_item, _, _, _) =
        make_item("xfer-app", "Old Owner", "old-icon", pixmap.clone(), Some(MENU_PATH));
    let (new_item, _, _, _) =
        make_item("xfer-app", "New Owner", "new-icon", pixmap.clone(), Some(MENU_PATH));
    let (old_conn, new_conn) = zbus::block_on(async {
        let old_conn = zbus::connection::Builder::session()
            .unwrap()
            .serve_at(ITEM_PATH, old_item)
            .unwrap()
            .serve_at(MENU_PATH, mk_menu())
            .unwrap()
            .build()
            .await
            .unwrap();
        let old_dbus = zbus::fdo::DBusProxy::new(&old_conn).await.unwrap();
        old_dbus
            .request_name(
                shared_name.try_into().unwrap(),
                zbus::fdo::RequestNameFlags::AllowReplacement.into(),
            )
            .await
            .unwrap();
        old_conn
            .call_method(
                Some(WATCHER_NAME),
                WATCHER_PATH,
                Some(WATCHER_IFACE),
                "RegisterStatusNotifierItem",
                &(shared_name,),
            )
            .await
            .unwrap();

        let new_conn = zbus::connection::Builder::session()
            .unwrap()
            .serve_at(ITEM_PATH, new_item)
            .unwrap()
            .serve_at(MENU_PATH, mk_menu())
            .unwrap()
            .build()
            .await
            .unwrap();
        (old_conn, new_conn)
    });

    let old_list = wait_event(&xfer_tray, timeout, "xfer old owner visible", |ev| match ev {
        TrayEvent::Items(list) if list.iter().any(|i| i.title == "Old Owner") => Some(list),
        _ => None,
    });
    let xfer_key = old_list
        .iter()
        .find(|i| i.title == "Old Owner")
        .unwrap()
        .key
        .clone();

    // Open a menu session on the old owner.
    assert!(xfer_tray.send(TrayCommand::OpenMenu {
        request_id: 99,
        key: xfer_key.clone(),
    }));
    wait_event(&xfer_tray, timeout, "xfer MenuOpened", |ev| match ev {
        TrayEvent::MenuOpened { request_id: 99, .. } => Some(()),
        _ => None,
    });

    // Atomically transfer ownership of `shared_name` while `old_conn` stays live!
    zbus::block_on(async {
        let new_dbus = zbus::fdo::DBusProxy::new(&new_conn).await.unwrap();
        let reply = new_dbus
            .request_name(
                shared_name.try_into().unwrap(),
                zbus::fdo::RequestNameFlags::ReplaceExisting.into(),
            )
            .await
            .unwrap();
        assert_eq!(reply, zbus::fdo::RequestNameReply::PrimaryOwner);
    });
    let mut got_invalidated = false;
    let mut got_new_owner = false;
    let deadline = Instant::now() + timeout;
    while (!got_invalidated || !got_new_owner) && Instant::now() < deadline {
        if let Some(ev) = xfer_tray.try_recv() {
            match ev {
                TrayEvent::MenuInvalidated { request_id: 99 } => got_invalidated = true,
                TrayEvent::Items(list)
                    if list.iter().any(|i| i.key == xfer_key && i.title == "New Owner") =>
                {
                    got_new_owner = true;
                }
                _ => {}
            }
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    assert!(got_invalidated, "expected MenuInvalidated(99) on live owner transfer");
    assert!(got_new_owner, "expected snapshot to follow New Owner with same key");

    drop(new_conn);
    drop(old_conn);
    assert!(xfer_tray.send(TrayCommand::Shutdown));
    drop(xfer_tray);
}
