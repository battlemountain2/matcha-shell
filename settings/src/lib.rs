//! Matcha Settings core.
//!
//! Source of truth for the settings app: config schema + TOML persistence
//! ([`config`]), the stable control-ID registry ([`registry`]), search that
//! lands on an exact control ([`search`]), and an interactive HTML proof
//! generated from that same registry ([`render`]). A future GTK4 front end
//! consumes this crate unchanged; only the renderer is swapped.

pub mod config;
pub mod registry;
pub mod render;
pub mod search;
pub mod toml;

pub use config::{Config, ConfigError};
pub use registry::{Control, Page, CONTROLS, PAGES};
pub use search::{search, SearchHit};
