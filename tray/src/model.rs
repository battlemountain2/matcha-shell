//! Tray data model + pure parsing of StatusNotifierItem properties and
//! DBusMenu layouts. No bus access here: the host feeds `zvariant`
//! values in, the shell consumes plain structs. Every parser is total:
//! a malformed property from a broken app degrades to a default, never
//! a panic (tray apps are the least trustworthy peers on the bus).

use std::collections::HashMap;
use std::sync::Arc;
use zbus::names::BusName;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

/// Maximum number of pixmaps retained per icon slot (`IconPixmap`,
/// `AttentionIconPixmap`, `OverlayIconPixmap`).
pub const MAX_PIXMAPS_PER_SLOT: usize = 8;
/// Maximum allowed width or height (in pixels) for a tray pixmap.
pub const MAX_PIXMAP_SIDE: i32 = 256;
/// Maximum recursion depth when parsing a DBusMenu layout tree.
pub const MAX_MENU_DEPTH: usize = 8;
/// Maximum total number of nodes retained in a parsed DBusMenu layout.
pub const MAX_MENU_NODES: usize = 512;
/// Maximum size in bytes of an inline DBusMenu `icon-data` payload.
pub const MAX_ICON_DATA_BYTES: usize = 256 * 1024;

/// One icon pixmap as sent by the app: ARGB32, network byte order per
/// the StatusNotifierItem spec (`a(iiay)`), straight alpha.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pixmap {
    pub width: u32,
    pub height: u32,
    /// Shared ARGB bytes, 4 per pixel, length == width*height*4 (validated).
    pub argb: Arc<[u8]>,
}

impl Pixmap {
    /// Convert to straight-alpha RGBA8 (renderer order).
    pub fn to_rgba(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.argb.len());
        for px in self.argb.chunks_exact(4) {
            out.extend_from_slice(&[px[1], px[2], px[3], px[0]]);
        }
        out
    }
    /// Cheap content hash so the shell can key its icon cache on the
    /// pixmap revision (animated icons must not serve stale rasters).
    pub fn revision(&self) -> u64 {
        // FNV-1a over geometry + bytes.
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in self
            .width
            .to_le_bytes()
            .iter()
            .chain(&self.height.to_le_bytes())
            .chain(self.argb.iter())
        {
            h ^= *b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    }
}

/// Pick the pixmap to display at `target_px` physical pixels: the
/// smallest one that is at least target (downsample, never upscale),
/// else the largest available.
pub fn best_pixmap(pixmaps: &[Pixmap], target_px: u32) -> Option<&Pixmap> {
    let mut best: Option<&Pixmap> = None;
    for p in pixmaps {
        let side = p.width.max(p.height);
        best = Some(match best {
            None => p,
            Some(b) => {
                let bs = b.width.max(b.height);
                if side >= target_px && (bs < target_px || side < bs) {
                    p
                } else if bs < target_px && side > bs {
                    p
                } else {
                    b
                }
            }
        });
    }
    best
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Passive,
    Active,
    NeedsAttention,
}
impl Status {
    pub fn parse(s: &str) -> Status {
        match s {
            "Passive" => Status::Passive,
            "NeedsAttention" => Status::NeedsAttention,
            _ => Status::Active,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tooltip {
    pub icon_name: String,
    pub title: String,
    pub text: String,
}

/// Ordered icon source candidates returned by [`TrayItem::icon_candidates`].
/// Renderers try each candidate in order so an attention-only pixmap is not
/// shadowed by a regular themed icon name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconCandidate<'a> {
    AttentionName(&'a str),
    AttentionPixmaps(&'a [Pixmap]),
    Name(&'a str),
    Pixmaps(&'a [Pixmap]),
}

/// One registered StatusNotifierItem, fully resolved.
#[derive(Clone, Debug, PartialEq)]
pub struct TrayItem {
    /// Stable key: `bus-name/object/path`. Unique per registration.
    pub key: String,
    /// Advertised bus name (well-known or unique `:1.x`).
    pub bus_name: String,
    /// Object path of the item interface.
    pub path: String,
    pub id: String,
    pub title: String,
    pub category: String,
    pub status: Status,
    pub icon_name: String,
    pub icon_theme_path: String,
    pub icon_pixmaps: Vec<Pixmap>,
    pub attention_icon_name: String,
    pub attention_pixmaps: Vec<Pixmap>,
    pub overlay_icon_name: String,
    pub overlay_pixmaps: Vec<Pixmap>,
    pub tooltip: Tooltip,
    /// DBusMenu object path (`Menu` property), if the app exports one.
    pub menu_path: Option<String>,
    /// `ItemIsMenu`: primary click opens the menu instead of Activate.
    pub item_is_menu: bool,
    pub window_id: i32,
}

impl TrayItem {
    /// Display label for menus/tooltips: title, else id, else bus name.
    pub fn label(&self) -> &str {
        if !self.title.is_empty() {
            &self.title
        } else if !self.id.is_empty() {
            &self.id
        } else {
            &self.bus_name
        }
    }

    /// Ordered icon candidates to resolve in sequence.
    ///
    /// When `status == Status::NeedsAttention`, attention sources precede
    /// regular sources (`AttentionName`, `AttentionPixmaps`, `Name`,
    /// `Pixmaps`). Otherwise only regular sources (`Name`, `Pixmaps`) are
    /// returned. Overlay icons stay separate.
    pub fn icon_candidates(&self) -> Vec<IconCandidate<'_>> {
        let mut out = Vec::with_capacity(4);
        if self.status == Status::NeedsAttention {
            if !self.attention_icon_name.is_empty() {
                out.push(IconCandidate::AttentionName(&self.attention_icon_name));
            }
            if !self.attention_pixmaps.is_empty() {
                out.push(IconCandidate::AttentionPixmaps(&self.attention_pixmaps));
            }
        }
        if !self.icon_name.is_empty() {
            out.push(IconCandidate::Name(&self.icon_name));
        }
        if !self.icon_pixmaps.is_empty() {
            out.push(IconCandidate::Pixmaps(&self.icon_pixmaps));
        }
        out
    }
}

/// Normalize a `RegisterStatusNotifierItem` service argument (or a
/// `RegisteredStatusNotifierItems` entry) into (bus_name, path).
/// Apps pass a bare bus name (path defaults to `/StatusNotifierItem`),
/// `bus.name/object/path`, or just `/object/path` (bus = sender).
pub fn normalize_service(service: &str, sender: &str) -> Option<(String, String)> {
    let service = service.trim();
    if service.is_empty() {
        if sender.is_empty() {
            return None;
        }
        return Some((sender.to_string(), "/StatusNotifierItem".into()));
    }
    if let Some(path) = service.strip_prefix('/') {
        if sender.is_empty() {
            return None;
        }
        return Some((sender.to_string(), format!("/{path}")));
    }
    match service.find('/') {
        Some(i) => Some((service[..i].to_string(), service[i..].to_string())),
        None => Some((service.to_string(), "/StatusNotifierItem".into())),
    }
}

/// Validate that `bus_name` is a legal D-Bus bus name and `path` is a legal
/// non-root D-Bus object path.
pub fn validate_service(bus_name: &str, path: &str) -> bool {
    BusName::try_from(bus_name).is_ok()
        && path.len() > 1
        && ObjectPath::try_from(path).is_ok()
}

pub fn item_key(bus_name: &str, path: &str) -> String {
    format!("{bus_name}{path}")
}

// --- zvariant extraction helpers (all total, default on mismatch) ---

fn as_str<'a>(v: &'a Value<'_>) -> Option<&'a str> {
    match v {
        Value::Str(s) => Some(s.as_str()),
        Value::ObjectPath(p) => Some(p.as_str()),
        Value::Value(inner) => as_str(inner),
        _ => None,
    }
}
fn as_bool(v: &Value<'_>) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Value(inner) => as_bool(inner),
        _ => None,
    }
}
fn as_i32(v: &Value<'_>) -> Option<i32> {
    match v {
        Value::I32(n) => Some(*n),
        Value::I16(n) => Some(*n as i32),
        Value::U32(n) => i32::try_from(*n).ok(),
        Value::Value(inner) => as_i32(inner),
        _ => None,
    }
}
fn unwrap<'a, 'v>(v: &'a Value<'v>) -> &'a Value<'v> {
    match v {
        Value::Value(inner) => unwrap(inner),
        other => other,
    }
}

fn parse_pixmaps(v: &Value<'_>) -> Vec<Pixmap> {
    let Value::Array(arr) = unwrap(v) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in arr.inner() {
        if out.len() >= MAX_PIXMAPS_PER_SLOT {
            break;
        }
        let Value::Structure(st) = unwrap(entry) else {
            continue;
        };
        let f = st.fields();
        if f.len() != 3 {
            continue;
        }
        let (Some(w), Some(h)) = (as_i32(&f[0]), as_i32(&f[1])) else {
            continue;
        };
        if w <= 0 || h <= 0 || w > MAX_PIXMAP_SIDE || h > MAX_PIXMAP_SIDE {
            continue; // absurd geometry: broken/hostile peer
        }
        let Some(expected_len) = (w as usize)
            .checked_mul(h as usize)
            .and_then(|px| px.checked_mul(4))
        else {
            continue;
        };
        let Value::Array(bytes) = unwrap(&f[2]) else {
            continue;
        };
        if bytes.inner().len() != expected_len {
            continue; // truncated or oversized pixmap: skip
        }
        let mut argb = Vec::with_capacity(expected_len);
        let mut valid = true;
        for b in bytes.inner() {
            match unwrap(b) {
                Value::U8(n) => argb.push(*n),
                _ => {
                    valid = false;
                    break;
                }
            }
        }
        if !valid || argb.len() != expected_len {
            continue;
        }
        out.push(Pixmap {
            width: w as u32,
            height: h as u32,
            argb: Arc::from(argb),
        });
    }
    out
}

fn parse_tooltip(v: &Value<'_>) -> Tooltip {
    let Value::Structure(st) = unwrap(v) else {
        return Tooltip::default();
    };
    let f = st.fields();
    if f.len() != 4 {
        return Tooltip::default();
    }
    Tooltip {
        icon_name: as_str(&f[0]).unwrap_or_default().to_string(),
        title: as_str(&f[2]).unwrap_or_default().to_string(),
        text: as_str(&f[3]).unwrap_or_default().to_string(),
    }
}

/// Build a TrayItem from a `Properties.GetAll` reply. Missing or
/// mistyped properties fall back to spec defaults.
pub fn item_from_properties(
    bus_name: &str,
    path: &str,
    props: &HashMap<String, OwnedValue>,
) -> TrayItem {
    let get = |k: &str| props.get(k).map(|v| &**v);
    let s = |k: &str| get(k).and_then(as_str).unwrap_or_default().to_string();
    TrayItem {
        key: item_key(bus_name, path),
        bus_name: bus_name.to_string(),
        path: path.to_string(),
        id: s("Id"),
        title: s("Title"),
        category: s("Category"),
        status: Status::parse(&s("Status")),
        icon_name: s("IconName"),
        icon_theme_path: s("IconThemePath"),
        icon_pixmaps: get("IconPixmap").map(parse_pixmaps).unwrap_or_default(),
        attention_icon_name: s("AttentionIconName"),
        attention_pixmaps: get("AttentionIconPixmap")
            .map(parse_pixmaps)
            .unwrap_or_default(),
        overlay_icon_name: s("OverlayIconName"),
        overlay_pixmaps: get("OverlayIconPixmap")
            .map(parse_pixmaps)
            .unwrap_or_default(),
        tooltip: get("ToolTip").map(parse_tooltip).unwrap_or_default(),
        menu_path: get("Menu")
            .and_then(as_str)
            .filter(|p| p.starts_with('/') && *p != "/" && ObjectPath::try_from(*p).is_ok())
            .map(str::to_string),
        item_is_menu: get("ItemIsMenu").and_then(as_bool).unwrap_or(false),
        window_id: get("WindowId").and_then(as_i32).unwrap_or(0),
    }
}

// --- DBusMenu ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToggleKind {
    None,
    Checkmark,
    Radio,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MenuNode {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub visible: bool,
    pub separator: bool,
    pub icon_name: String,
    /// PNG bytes (`icon-data`), if provided (capped at `MAX_ICON_DATA_BYTES`).
    pub icon_data: Vec<u8>,
    pub toggle: ToggleKind,
    /// -1 unknown, 0 off, 1 on (DBusMenu toggle-state).
    pub toggle_state: i32,
    /// All shortcut chords in display form, e.g. `["Ctrl+K", "Ctrl+C"]`.
    pub shortcuts: Vec<String>,
    /// True when the peer declared `children-display = "submenu"`, even
    /// if `children` is currently empty (lazy submenu).
    pub children_display: bool,
    pub children: Vec<MenuNode>,
}

impl MenuNode {
    /// True if this node represents a submenu (either explicitly declared
    /// via `children-display="submenu"` or already populated with children).
    pub fn is_submenu(&self) -> bool {
        self.children_display || !self.children.is_empty()
    }
    /// Visible children only (hidden entries never render or take keys).
    pub fn visible_children(&self) -> Vec<&MenuNode> {
        self.children.iter().filter(|c| c.visible).collect()
    }
    /// Display string for `shortcuts`, joining multiple chords with `" then "`.
    pub fn shortcut_display(&self) -> String {
        self.shortcuts.join(" then ")
    }
}

/// Strip the mnemonic marker from a DBusMenu label. GTK exports `_`,
/// Qt/KDE may export `&`; a doubled marker is a literal. `&` only
/// counts when glued to a following word character and not preceded by an
/// alphanumeric character (`Save &Close` -> `Save Close`, while
/// `Fish & Chips` and `R&D` stay unchanged).
pub fn strip_mnemonic(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut chars = label.chars().peekable();
    let mut prev: Option<char> = None;
    while let Some(c) = chars.next() {
        if c == '_' {
            match chars.peek() {
                Some(&'_') => {
                    out.push('_');
                    chars.next();
                    prev = Some('_');
                }
                Some(&next) if next.is_alphanumeric() => {
                    // mnemonic marker: drop it, keep the letter
                }
                _ => {
                    out.push('_');
                    prev = Some('_');
                }
            }
        } else if c == '&' {
            match chars.peek() {
                Some(&'&') => {
                    out.push('&');
                    chars.next();
                    prev = Some('&');
                }
                Some(&next)
                    if next.is_alphanumeric() && !prev.is_some_and(char::is_alphanumeric) =>
                {
                    // mnemonic marker: drop it, keep the letter
                }
                _ => {
                    out.push('&');
                    prev = Some('&');
                }
            }
        } else {
            out.push(c);
            prev = Some(c);
        }
    }
    out
}

fn parse_shortcuts(v: &Value<'_>) -> Vec<String> {
    // aas: [["Control", "k"], ["Control", "c"]]
    let Value::Array(outer) = unwrap(v) else {
        return Vec::new();
    };
    let mut chords = Vec::new();
    for chord_val in outer.inner() {
        let Value::Array(keys) = unwrap(chord_val) else {
            continue;
        };
        let parts: Vec<String> = keys
            .inner()
            .iter()
            .filter_map(as_str)
            .map(|k| match k {
                "Control" | "Ctrl" => "Ctrl".to_string(),
                "Mod4" | "Super" | "Meta" => "Super".to_string(),
                "Mod1" | "Alt" => "Alt".to_string(),
                other if other.chars().count() == 1 => other.to_uppercase(),
                other => other.to_string(),
            })
            .collect();
        if !parts.is_empty() {
            chords.push(parts.join("+"));
        }
    }
    chords
}

fn empty_menu_node(id: i32) -> MenuNode {
    MenuNode {
        id,
        label: String::new(),
        enabled: true,
        visible: true,
        separator: false,
        icon_name: String::new(),
        icon_data: Vec::new(),
        toggle: ToggleKind::None,
        toggle_state: -1,
        shortcuts: Vec::new(),
        children_display: false,
        children: Vec::new(),
    }
}

/// Build a MenuNode from a concrete DBusMenu `(ia{sv}av)` reply root.
/// `GetLayout` returns `(u(ia{sv}av))` on the wire (a concrete struct,
/// not a variant), while nested children arrive inside `av`.
pub fn menu_from_parts(
    id: i32,
    props: &HashMap<String, OwnedValue>,
    children: &[OwnedValue],
) -> MenuNode {
    let mut budget = MAX_MENU_NODES.saturating_sub(1);
    let mut node = empty_menu_node(id);
    for (k, val) in props {
        apply_menu_prop(&mut node, k, val);
    }
    node.children = children
        .iter()
        .filter_map(|c| menu_from_layout_depth(c, 1, &mut budget))
        .collect();
    node
}

fn apply_menu_prop(node: &mut MenuNode, k: &str, val: &Value<'_>) {
    match k {
        "label" => node.label = strip_mnemonic(as_str(val).unwrap_or_default()),
        "enabled" => node.enabled = as_bool(val).unwrap_or(true),
        "visible" => node.visible = as_bool(val).unwrap_or(true),
        "icon-name" => node.icon_name = as_str(val).unwrap_or_default().to_string(),
        "icon-data" => {
            if let Value::Array(bytes) = unwrap(val) {
                if bytes.inner().len() <= MAX_ICON_DATA_BYTES {
                    let mut data = Vec::with_capacity(bytes.inner().len());
                    let mut valid = true;
                    for b in bytes.inner() {
                        match unwrap(b) {
                            Value::U8(n) => data.push(*n),
                            _ => {
                                valid = false;
                                break;
                            }
                        }
                    }
                    if valid {
                        node.icon_data = data;
                    }
                }
            }
        }
        "type" => node.separator = as_str(val) == Some("separator"),
        "toggle-type" => {
            node.toggle = match as_str(val) {
                Some("checkmark") => ToggleKind::Checkmark,
                Some("radio") => ToggleKind::Radio,
                _ => ToggleKind::None,
            }
        }
        "toggle-state" => node.toggle_state = as_i32(val).unwrap_or(-1),
        "shortcut" => node.shortcuts = parse_shortcuts(val),
        "children-display" => node.children_display = as_str(val) == Some("submenu"),
        _ => {}
    }
}

/// Parse one DBusMenu layout node `(ia{sv}av)` recursively.
/// Depth- and node-count-capped: a cyclic/hostile menu cannot blow the stack
/// or exhaust memory.
pub fn menu_from_layout(v: &Value<'_>) -> Option<MenuNode> {
    let mut budget = MAX_MENU_NODES;
    menu_from_layout_depth(v, 0, &mut budget)
}

fn menu_from_layout_depth(v: &Value<'_>, depth: usize, budget: &mut usize) -> Option<MenuNode> {
    if depth > MAX_MENU_DEPTH || *budget == 0 {
        return None;
    }
    let Value::Structure(st) = unwrap(v) else {
        return None;
    };
    let f = st.fields();
    if f.len() != 3 {
        return None;
    }
    let id = as_i32(&f[0])?;
    *budget -= 1;
    let mut node = empty_menu_node(id);
    if let Value::Dict(dict) = unwrap(&f[1]) {
        for (k, val) in dict.iter() {
            let Some(k) = as_str(k) else { continue };
            apply_menu_prop(&mut node, k, val);
        }
    }
    if let Value::Array(children) = unwrap(&f[2]) {
        node.children = children
            .inner()
            .iter()
            .filter_map(|c| menu_from_layout_depth(c, depth + 1, budget))
            .collect();
    }
    Some(node)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::{Array, Dict, ObjectPath, Str, Structure};

    fn owned(v: Value<'static>) -> OwnedValue {
        OwnedValue::try_from(v).unwrap()
    }
    fn pixmap_value(w: i32, h: i32, argb: Vec<u8>) -> Value<'static> {
        let bytes: Vec<Value<'static>> = argb.into_iter().map(Value::U8).collect();
        let arr = Array::from(bytes);
        Value::Structure(Structure::from((w, h, arr)))
    }

    #[test]
    fn normalize_and_validate_service_forms() {
        assert_eq!(
            normalize_service("org.example.App", ":1.9"),
            Some(("org.example.App".into(), "/StatusNotifierItem".into()))
        );
        assert_eq!(
            normalize_service("org.example.App/StatusNotifierItem", ":1.9"),
            Some(("org.example.App".into(), "/StatusNotifierItem".into()))
        );
        assert_eq!(
            normalize_service(":1.42/org/ayatana/NotificationItem/x", ""),
            Some((":1.42".into(), "/org/ayatana/NotificationItem/x".into()))
        );
        assert_eq!(
            normalize_service("/StatusNotifierItem", ":1.9"),
            Some((":1.9".into(), "/StatusNotifierItem".into()))
        );
        assert_eq!(
            normalize_service("", ":1.9"),
            Some((":1.9".into(), "/StatusNotifierItem".into()))
        );
        assert_eq!(normalize_service("", ""), None);
        assert_eq!(normalize_service("/x", ""), None);

        assert!(validate_service("org.example.App", "/StatusNotifierItem"));
        assert!(validate_service(":1.42", "/x"));
        assert!(!validate_service("not a bus name", "/StatusNotifierItem"));
        assert!(!validate_service("org.example.App", "/"));
        assert!(!validate_service("org.example.App", "/bad//path"));
    }

    #[test]
    fn pixmap_argb_to_rgba_best_pick_and_caps() {
        let p = Pixmap {
            width: 1,
            height: 1,
            argb: Arc::from([0x80, 0x10, 0x20, 0x30]),
        };
        assert_eq!(p.to_rgba(), vec![0x10, 0x20, 0x30, 0x80]);
        let mk = |s: u32| Pixmap {
            width: s,
            height: s,
            argb: Arc::from(vec![0u8; (s * s * 4) as usize]),
        };
        let set = vec![mk(16), mk(22), mk(48), mk(24)];
        assert_eq!(best_pixmap(&set, 36).unwrap().width, 48, "smallest >= target");
        assert_eq!(best_pixmap(&set, 20).unwrap().width, 22);
        assert_eq!(best_pixmap(&set, 96).unwrap().width, 48, "largest when all small");
        assert!(best_pixmap(&[], 36).is_none());
        let mut q_bytes = vec![0u8; 16 * 16 * 4];
        q_bytes[0] = 1;
        let q = Pixmap {
            width: 16,
            height: 16,
            argb: Arc::from(q_bytes),
        };
        assert_ne!(mk(16).revision(), q.revision());

        // Aggregate cap: max 8 pixmaps per slot; side > 256 rejected.
        let mut many = vec![pixmap_value(257, 257, vec![])];
        for _ in 0..12 {
            many.push(pixmap_value(1, 1, vec![255, 1, 2, 3]));
        }
        let parsed = parse_pixmaps(&Value::Array(Array::from(many)));
        assert_eq!(parsed.len(), MAX_PIXMAPS_PER_SLOT);
        assert!(parsed.iter().all(|p| p.width == 1 && p.height == 1));
    }

    #[test]
    fn properties_parse_and_attention_icon_candidates() {
        let mut props: HashMap<String, OwnedValue> = HashMap::new();
        props.insert("Id".into(), owned(Value::Str(Str::from("nm-applet"))));
        props.insert("Title".into(), owned(Value::Str(Str::from("Network"))));
        props.insert(
            "Status".into(),
            owned(Value::Str(Str::from("NeedsAttention"))),
        );
        props.insert(
            "IconName".into(),
            owned(Value::Str(Str::from("network-wireless"))),
        );
        props.insert(
            "AttentionIconName".into(),
            owned(Value::Str(Str::from("network-error"))),
        );
        props.insert("ItemIsMenu".into(), owned(Value::Bool(true)));
        props.insert(
            "Menu".into(),
            owned(Value::ObjectPath(ObjectPath::try_from("/MenuBar").unwrap())),
        );
        let good = pixmap_value(2, 1, vec![255, 1, 2, 3, 255, 4, 5, 6]);
        let bad = pixmap_value(4, 4, vec![0; 8]);
        let huge = pixmap_value(300, 300, vec![]);
        let attn_px = pixmap_value(1, 1, vec![255, 9, 8, 7]);
        props.insert(
            "IconPixmap".into(),
            owned(Value::Array(Array::from(vec![good, bad, huge]))),
        );
        props.insert(
            "AttentionIconPixmap".into(),
            owned(Value::Array(Array::from(vec![attn_px]))),
        );
        let item = item_from_properties(":1.7", "/StatusNotifierItem", &props);
        assert_eq!(item.key, ":1.7/StatusNotifierItem");
        assert_eq!(item.label(), "Network");
        assert_eq!(item.status, Status::NeedsAttention);
        assert_eq!(item.icon_pixmaps.len(), 1);
        assert_eq!(
            item.icon_pixmaps[0].to_rgba(),
            vec![1, 2, 3, 255, 4, 5, 6, 255]
        );
        assert_eq!(item.menu_path.as_deref(), Some("/MenuBar"));
        assert!(item.item_is_menu);

        // Full attention ordering: AttentionName, AttentionPixmaps, Name, Pixmaps.
        assert_eq!(
            item.icon_candidates(),
            vec![
                IconCandidate::AttentionName("network-error"),
                IconCandidate::AttentionPixmaps(&item.attention_pixmaps),
                IconCandidate::Name("network-wireless"),
                IconCandidate::Pixmaps(&item.icon_pixmaps),
            ]
        );

        // Regular icon name + attention-only pixmap: AttentionPixmaps precedes Name.
        let mut mixed = item.clone();
        mixed.attention_icon_name.clear();
        assert_eq!(
            mixed.icon_candidates(),
            vec![
                IconCandidate::AttentionPixmaps(&mixed.attention_pixmaps),
                IconCandidate::Name("network-wireless"),
                IconCandidate::Pixmaps(&mixed.icon_pixmaps),
            ]
        );

        // Active status: only regular candidates.
        let mut active = item;
        active.status = Status::Active;
        assert_eq!(
            active.icon_candidates(),
            vec![
                IconCandidate::Name("network-wireless"),
                IconCandidate::Pixmaps(&active.icon_pixmaps),
            ]
        );

        // Empty props: spec defaults, no panic.
        let bare = item_from_properties("org.x", "/StatusNotifierItem", &HashMap::new());
        assert_eq!(bare.status, Status::Active);
        assert_eq!(bare.label(), "org.x");
        assert!(bare.menu_path.is_none());
        assert!(bare.icon_candidates().is_empty());
    }

    #[test]
    fn mnemonic_stripping() {
        assert_eq!(strip_mnemonic("_File"), "File");
        assert_eq!(strip_mnemonic("Save _As..."), "Save As...");
        assert_eq!(strip_mnemonic("a__b"), "a_b");
        assert_eq!(strip_mnemonic("&Close"), "Close");
        assert_eq!(strip_mnemonic("Save &Close"), "Save Close");
        assert_eq!(strip_mnemonic("R&D"), "R&D");
        assert_eq!(strip_mnemonic("R&&D"), "R&D");
        assert_eq!(strip_mnemonic("Fish & Chips"), "Fish & Chips");
        assert_eq!(strip_mnemonic("100%"), "100%");
    }

    fn menu_node(
        id: i32,
        props: Vec<(&'static str, Value<'static>)>,
        children: Vec<Value<'static>>,
    ) -> Value<'static> {
        let mut dict = Dict::new(
            &zbus::zvariant::Signature::Str,
            &zbus::zvariant::Signature::Variant,
        );
        for (k, v) in props {
            dict.add(Str::from(k), Value::Value(Box::new(v))).unwrap();
        }
        Value::Structure(Structure::from((
            id,
            Value::Dict(dict),
            Value::Array(Array::from(children)),
        )))
    }

    #[test]
    fn dbusmenu_layout_parse_shortcuts_lazy_submenu_and_caps() {
        let sep = menu_node(
            2,
            vec![("type", Value::Str(Str::from("separator")))],
            vec![],
        );
        let check = menu_node(
            3,
            vec![
                ("label", Value::Str(Str::from("_Mute"))),
                ("toggle-type", Value::Str(Str::from("checkmark"))),
                ("toggle-state", Value::I32(1)),
                (
                    "shortcut",
                    Value::Array(Array::from(vec![
                        Value::Array(Array::from(vec![
                            Value::Str(Str::from("Control")),
                            Value::Str(Str::from("k")),
                        ])),
                        Value::Array(Array::from(vec![
                            Value::Str(Str::from("Control")),
                            Value::Str(Str::from("m")),
                        ])),
                    ])),
                ),
            ],
            vec![],
        );
        let hidden = menu_node(
            4,
            vec![
                ("label", Value::Str(Str::from("Secret"))),
                ("visible", Value::Bool(false)),
            ],
            vec![],
        );
        let sub = menu_node(
            5,
            vec![
                ("label", Value::Str(Str::from("Output"))),
                ("children-display", Value::Str(Str::from("submenu"))),
                ("enabled", Value::Bool(false)),
            ],
            vec![check],
        );
        let lazy = menu_node(
            6,
            vec![
                ("label", Value::Str(Str::from("Lazy"))),
                ("children-display", Value::Str(Str::from("submenu"))),
            ],
            vec![],
        );
        let root = menu_node(0, vec![], vec![sep, hidden, sub, lazy]);
        let parsed = menu_from_layout(&root).unwrap();
        assert_eq!(parsed.children.len(), 4);
        assert!(parsed.children[0].separator);
        assert_eq!(parsed.visible_children().len(), 3, "hidden filtered");
        let sub = &parsed.children[2];
        assert!(sub.is_submenu() && sub.children_display && !sub.enabled);
        let check = &sub.children[0];
        assert_eq!(check.label, "Mute");
        assert_eq!(check.toggle, ToggleKind::Checkmark);
        assert_eq!(check.toggle_state, 1);
        assert_eq!(check.shortcuts, vec!["Ctrl+K", "Ctrl+M"]);
        assert_eq!(check.shortcut_display(), "Ctrl+K then Ctrl+M");

        // Lazy submenu with no children yet still reports is_submenu() == true.
        let lazy = &parsed.children[3];
        assert!(lazy.children.is_empty());
        assert!(lazy.children_display);
        assert!(lazy.is_submenu());

        // Oversized icon-data (> 256 KiB) is dropped.
        let big_bytes: Vec<Value<'static>> =
            std::iter::repeat_n(Value::U8(0xaa), MAX_ICON_DATA_BYTES + 1).collect();
        let big_icon_node = menu_node(
            7,
            vec![("icon-data", Value::Array(Array::from(big_bytes)))],
            vec![],
        );
        let big_parsed = menu_from_layout(&big_icon_node).unwrap();
        assert!(big_parsed.icon_data.is_empty());

        // Total node count cap (MAX_MENU_NODES).
        let many_kids: Vec<Value<'static>> = (1..=(MAX_MENU_NODES + 50) as i32)
            .map(|id| menu_node(id, vec![], vec![]))
            .collect();
        let wide_root = menu_node(0, vec![], many_kids);
        let wide_parsed = menu_from_layout(&wide_root).unwrap();
        assert_eq!(1 + wide_parsed.children.len(), MAX_MENU_NODES);

        // Garbage in, None out.
        assert!(menu_from_layout(&Value::I32(3)).is_none());
    }
}
