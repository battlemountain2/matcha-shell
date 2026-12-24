//! Matcha Shell system tray: real StatusNotifierItem/AppIndicator
//! integration over the session bus.
//!
//! `spawn()` starts one thread that owns the bus connection: it claims
//! `org.kde.StatusNotifierWatcher` when free (serving registrations
//! itself) or registers as a `StatusNotifierHost` with the existing
//! watcher, mirrors the item list, follows item signals, and fetches
//! DBusMenu layouts on demand. The shell UI only exchanges
//! `TrayCommand`/`TrayEvent` values; it never touches D-Bus.
//!
//! Fallback contract: no session bus, no watcher, or zero items all
//! surface as events (`Unavailable` / empty `Items`) so the menu bar
//! renders its honest fallback cluster instead of fake status icons.

pub mod host;
pub mod model;

pub use host::{spawn, ClickKind, TrayCommand, TrayEvent, TrayHandle};
pub use model::{best_pixmap, IconCandidate, MenuNode, Pixmap, Status, ToggleKind, TrayItem};
