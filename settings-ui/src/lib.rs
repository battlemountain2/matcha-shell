//! Matcha Settings window, wallpaper picker, and lock screen models.
//!
//! Piece 2 of the desktop surfaces. Everything here is a pure model plus
//! layout geometry plus an HTML proof renderer; there is no window server,
//! no compositor blur, and no authentication yet (see README for stubs).
//!
//! Locked decisions encoded here:
//! - Dark first; light is the same layout with the light token set.
//! - Frosted glass at fixed 0.76 opacity with a Solid toggle. There is no
//!   opacity picker anywhere, by design and by test.
//! - Settings sidebar is frosted over the wallpaper: 0.62 dark, 0.55 light
//!   (`matcha_theme::SIDEBAR_OPACITY_*`). Content stays solid.
//! - Sidebar/template tiles: Variant A color plate + white glyph in light
//!   mode, Variant B black plate + color glyph in dark mode, every glyph
//!   optically centered and weight-matched ([`tiles`]).
//! - Search lands on the exact control, expanding a collapsed sidebar
//!   group (and opening the More menu) on the way ([`model`]).
//! - Wallpaper apply tints the shell first, then per-app templates
//!   ([`wallpaper`]).
//! - Lock screen holds a dot count, never password characters ([`lock`]).

pub mod launcher_settings;
pub mod layout;
pub mod lock;
pub mod model;
pub mod registry;
pub mod render;
pub mod tiles;
pub mod wallpaper;

pub use lock::{LockScreen, Submit};
pub use model::{Density, Landing, Mode, SettingsWindow};
pub use registry::{Control, Page, CONTROLS, PAGES};
pub use wallpaper::{ApplyPlan, ApplyStep, Picker, TemplateApp};
