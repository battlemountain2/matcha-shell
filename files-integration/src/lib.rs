//! Matcha Shell desktop surfaces, piece 4: Files integration.
//!
//! Std-only models, no real launch, no process spawn, no network:
//! - [`launch`]: Hermes Files launch integration (Mod+E, `trash:///`,
//!   pinned Favorites pin vs move-into, Details default / Columns
//!   optional).
//! - [`quicklook`]: spacebar Quick Look panel, zoom-from-file, one Open
//!   plus two quiet secondaries, Mod+K overflow, Convert popover,
//!   Show in folder.
//! - [`share`]: LocalSend share sheet.
//! - [`verbs`]: daemon verb registry additions spec for control-center,
//!   notifications, settings, wallpaper, lock, app-grid, overview.
//! - [`tokens`]: the glass/type/motion values these surfaces pin.
//!
//! Honest limits live in the README. The short version: Hermes is not
//! built or launched here, and the Hermes GTK LINK pin fix (pin drops
//! must negotiate LINK, never MOVE) is still owed in Hermes itself.

pub mod launch;
pub mod quicklook;
pub mod share;
pub mod tokens;
pub mod verbs;
