use crate::error;
const PANELS: [&str; 5] = ["launcher", "clipboard", "control-center", "notifications", "wallpaper"];
const VIS: &str = "toggle|show|hide";
pub const COMMANDS: &[(&str, &str, &str, &str)] = &[
    ("ping", "", "Check connectivity", ""),
    ("status", "", "Show daemon counts", ""),
    ("help", "", "List commands", ""),
    ("commands", "list", "List actions", "Mod+K"),
    ("launcher", VIS, "Control launcher", "Mod+Space"),
    ("clipboard", "toggle|show|hide|list [OFFSET] [LIMIT]|add TEXT|pin ID|unpin ID|remove ID|clear", "Manage history", "Super/Mod+V"),
    ("control-center", VIS, "Control settings panel", ""),
    ("notifications", "toggle|show|hide|clear|post TEXT", "Manage notifications", ""),
    ("wallpaper", "toggle|show|hide|next", "Control wallpaper", ""),
    ("dock", VIS, "Control dock", ""),
    ("lock", "", "Delegate lock", ""),
    ("files", "open", "Delegate Files", "Mod+E"),
    ("calculator", "query EXPR", "Calculate expression", ""),
    ("translate", "en-es|es-en TEXT", "Translate offline (stub)", ""),
    ("panel-toggle", "PANEL", "Toggle panel", ""),
    ("panel-show", "PANEL", "Show panel", ""),
    ("panel-hide", "PANEL", "Hide panel", ""),
    ("dock-toggle", "", "Toggle dock", ""),
    ("dock-show", "", "Show dock", ""),
    ("dock-hide", "", "Hide dock", ""),
    ("wallpaper-next", "", "Advance wallpaper", "")
];
pub struct State {
    panels: [bool; 5],
    dock: bool,
    notifications: u64,
    wallpaper: u64,
    serial: u64,
    history: Vec<Entry>,
}
impl Default for State {
    fn default() -> Self { Self { panels: [false; 5], dock: true, notifications: 0, wallpaper: 0, serial: 0, history: Vec::new() } }
}

struct Entry {
    id: u64,
    pinned: bool,
    text: String,
}
type Failure = (&'static str, &'static str);
type Reply = Result<Vec<String>, Failure>;
const BAD: Failure = ("E_BAD_ARGS", "invalid arguments");
const MISSING: Failure = ("E_NOT_FOUND", "entry not found");

fn one(value: impl ToString) -> Reply {
    Ok(vec![value.to_string()])
}

fn increment(n: &mut u64) -> Result<u64, Failure> {
    *n = n.checked_add(1).ok_or(("E_INTERNAL", "counter exhausted"))?;
    Ok(*n)
}

fn number(s: &str) -> Option<u64> {
    s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse().ok()).flatten()
}

impl State {
    pub fn request(&mut self, fields: &[String]) -> Vec<String> {
        let id = fields.get(1).and_then(|s| number(s)).map(|n| n.to_string());
        let Some(id) = id else {
            return error("0", "E_FRAME", "invalid request id");
        };
        if fields[0] != "1" {
            return error(&id, "E_VERSION", "expected protocol 1");
        }
        if fields.len() < 3 || fields[2].is_empty() {
            return error(&id, "E_FRAME", "missing verb");
        }
        let args = fields[2..].iter().map(String::as_str).collect::<Vec<_>>();
        match self.run(&args) {
            Ok(values) => {
                let mut out = vec!["1".into(), id, "ok".into()];
                out.extend(values);
                out
            }
            Err((code, msg)) => error(&id, code, msg)
        }
    }

    fn run(&mut self, args: &[&str]) -> Reply {
        match args {
            ["ping"] => one("pong"),
            ["status"] => Ok(vec![
                "protocol=1".into(),
                format!("panels={}", self.panels.iter().filter(|&&v| v).count()),
                format!("launcher={}", self.panels[0] as u8),
                format!("clipboard_panel={}", self.panels[1] as u8),
                format!("control_center={}", self.panels[2] as u8),
                format!("dock={}", self.dock as u8),
                format!("clipboard={}", self.history.len()),
                format!("notifications={}", self.notifications),
                format!("wallpaper={}", self.wallpaper),
            ]),
            ["help"] | ["commands", "list"] => Ok(COMMANDS.iter().map(|(v, u, d, k)|format!("{v}\t{u}\t{d}\t{k}")).collect()),
            ["panel-toggle" | "panel-hide" | "panel-show", panel] if PANELS.contains(panel) => self.run(&[panel, &args[0][6..]]),
            ["dock-toggle" | "dock-hide" | "dock-show"] => self.run(&["dock", &args[0][5..]]),
            [name, action @ ("toggle" | "show" | "hide")] if *name == "dock" || PANELS.contains(name) => {
                let visible = if *name == "dock" {
                    &mut self.dock
                } else {
                    &mut self.panels[PANELS.iter().position(|s| s == name).ok_or(BAD)?]
                };
                *visible = match *action {
                    "toggle" => !*visible,
                    "show" => true,
                    _ => false
                };
                one(if *visible {
                    "shown"
                } else {
                    "hidden"
                })
            }
            ["wallpaper", "next"] | ["wallpaper-next"] => one(increment(&mut self.wallpaper)?),
            ["notifications", "post", text] if !text.is_empty() => one(increment(&mut self.notifications)?),
            ["notifications", "clear"] => {
                self.notifications = 0;
                one(0)
            }
            ["lock"] | ["files", "open"] => Ok(vec![format!("delegated=matcha-{}", args[0]), "executed=false".into()]),
            ["calculator", "query", expr] => one(crate::calc::query(expr).ok_or(("E_CALC", "invalid calculation"))?),
            ["translate", dir @ ("en-es" | "es-en"), text] if !text.trim().is_empty() => Ok(vec![translate(dir, text), "stub=true".into()]),
            ["clipboard", "list"] => self.run(&["clipboard", "list", "0", "20"]),
            ["clipboard", "list", offset] => self.run(&["clipboard", "list", offset, "20"]),
            ["clipboard", "list", offset, limit] => {
                let (offset, limit) = (number(offset).ok_or(BAD)? as usize, number(limit).ok_or(BAD)? as usize);
                if limit == 0 || limit > 100 { return Err(BAD); }
                Ok(self.history.iter().skip(offset).take(limit).map(|e| {
                let label = if e.pinned { "pinned" } else { "unpinned" };
                format!("{} {} {}", e.id, label, e.text)
                }).collect())
            }
            ["clipboard", "clear"] => {
                self.history.retain(|e| e.pinned);
                one(self.history.len())
            }
            ["clipboard", "add", text] if !text.is_empty() && text.len() <= 8192 => {
                let entry = if let Some(i) = self.history.iter().position(|e| e.text == *text) {
                    self.history.remove(i)
                } else {
                    if self.history.len() == 100 {
                        let i = self.history.iter().rposition(|e| !e.pinned).ok_or(("E_BAD_ARGS", "all entries pinned"))?;
                        self.history.remove(i);
                    }
                    Entry {
                        id: increment(&mut self.serial)?, pinned: false, text: text.to_string()
                    }
                };
                let id = entry.id;
                self.history.insert(0, entry);
                one(id)
            }
            ["clipboard", action @ ("pin" | "unpin" | "remove"), s] => {
                let id = number(s).ok_or(BAD)?;
                let i = self.history.iter().position(|e| e.id == id).ok_or(MISSING)?;
                if *action == "remove" {
                    self.history.remove(i);
                } else {
                    self.history[i].pinned = *action == "pin";
                }
                one(id)
            }
            [verb, ..] if COMMANDS.iter().any(|c| c.0 == *verb) => Err(BAD),
            _ => Err(("E_UNKNOWN_VERB", "unknown verb"))
        }
    }
}

fn translate(dir: &str, text: &str) -> String {
    let dict = [("good morning", "buenos dias"), ("hello", "hola"), ("thanks", "gracias"), ("goodbye", "adios"), ("yes", "si"), ("friend", "amigo"), ("water", "agua")];
    let words = text.split_whitespace().collect::<Vec<_>>();
    let mut rest = &words[..];
    let mut out = Vec::new();
    while let Some(first) = rest.first() {
        let mut consumed = 1;
        let mut translated = None;
        for (en, es) in dict {
            let (from, to) = if dir == "en-es" {
                (en, es)
            } else {
                (es, en)
            };
            let n = from.split_whitespace().count();
            if rest.len() >= n && rest[..n].join(" ").eq_ignore_ascii_case(from) {
                translated = Some(to.to_string());
                consumed = n;
                break;
            }
        }
        out.push(translated.unwrap_or_else(|| format!("[{first}]")));
        rest = &rest[consumed..];
    }
    out.join(" ")
}
