//! Matcha Shell launcher extras (piece 3): the surfaces around the core
//! launcher list in `../launcher`.
//!
//! - [`grid`] — Mac-style app grid: search, paged grid, favorites first.
//! - [`rows`] — calculator + offline ES/EN translate launcher rows.
//! - [`modk`] — Mod+K actions menu, first-screen hint, per-page actions.
//!
//! Std-only model code. No rendering, no I/O, no clock reads: callers inject
//! "today" and own persistence, icons, and launching. Glass is 0.62 (Raycast calibration)
//! ([`GLASS_OPACITY`]); type is Geist / Maple Mono by token, not by crate.

pub mod ai;
pub mod grid;
pub mod pages;
pub mod modk;
pub mod rows;

/// Frosted glass opacity: Raycast calibration 0.62 (polish round;
/// was 0.76 / 0.88). Mirrors matcha-theme GLASS_OPACITY; solid toggle is 1.0.
pub const GLASS_OPACITY: f32 = 0.68;
pub const FONT_UI: &str = "Geist";
pub const FONT_MONO: &str = "Maple Mono";

/// Lowercase + fold common Latin accents, for search/ranking only.
/// Display strings are never folded.
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            other => other,
        })
        .collect()
}

/// Fuzzy tier score for `query` against `title` (both pre-folded).
/// Exact > prefix > word-prefix > substring > subsequence; `None` = no hit.
/// Shorter titles win inside a tier via a small length penalty.
pub fn fuzzy_score(query: &str, title: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let len_penalty = (title.chars().count() as i32).min(40);
    if title == query {
        return Some(1000 - len_penalty);
    }
    if title.starts_with(query) {
        return Some(800 - len_penalty);
    }
    if title.split([' ', '-', '_']).any(|w| w.starts_with(query)) {
        return Some(650 - len_penalty);
    }
    if title.contains(query) {
        return Some(500 - len_penalty);
    }
    // Subsequence: every query char in order.
    let mut rest = title.chars();
    for qc in query.chars() {
        match rest.by_ref().find(|&tc| tc == qc) {
            Some(_) => {}
            None => return None,
        }
    }
    Some(300 - len_penalty)
}
