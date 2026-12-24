//! Matcha launcher live logic (VM prototype, std-only Rust).
//!
//! Raycast shape: one search field, no tab strip, favorites row of 6 on
//! empty query, Airy (two-line, default) / Dense (single-line) density,
//! Mod+K action menu whose footer hint shows subtle/muted on the first
//! launcher screen only, then page actions inside pages. Selection never
//! jumps when async results land. Existing apps keep real/Breeze icons
//! untouched; custom icons are Matcha-owned surfaces only.
//!
//! Rust over Python here because this is daemon logic: it must merge into
//! the wgpu shell process, run per keystroke, and hold the selection /
//! generation invariants in types. The Python calculator in
//! `~/workspace/swarm-calculator` remains the behaviour spec; `calc`
//! ports its routing contract (claim vs fall-through), not every shape.

pub mod calc;
pub mod extras;
pub mod desktop;
pub mod state;

use std::collections::HashMap;

/// Which provider produced a hit. Order doubles as a ranking tiebreak:
/// a claimed calculator/translate answer outranks everything, apps are
/// the primary root content, files/clipboard/commands fill in below.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProviderId {
    Calculator,
    Translate,
    Apps,
    Commands,
    Files,
    Clipboard,
}

impl ProviderId {
    pub fn weight(self) -> i32 {
        match self {
            ProviderId::Calculator | ProviderId::Translate => 400,
            ProviderId::Apps => 200,
            ProviderId::Commands => 120,
            ProviderId::Files => 80,
            ProviderId::Clipboard => 40,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            ProviderId::Calculator => "Calculator",
            ProviderId::Translate => "Translate",
            ProviderId::Apps => "Apps",
            ProviderId::Commands => "Commands",
            ProviderId::Files => "Files",
            ProviderId::Clipboard => "Clipboard",
        }
    }
}

/// Icon reference. `Theme`/`Path` are the app's real icon (Breeze/hicolor
/// resolution happens in the shell; we never redraw these). `Matcha` is
/// only for Matcha-owned surfaces (Launcher, Clipboard, Settings,
/// ArtCraft). `Generic` is the honest fallback, not a fake app icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconRef {
    Theme(String),
    Path(String),
    Matcha(String),
    Generic,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Stable across queries and async batches: `app:vim`,
    /// `cmd:clipboard`, `file:/home/...`, `clip:<id>`, `calc`, ...
    /// Selection stability is keyed on this, never on row index.
    pub id: String,
    pub title: String,
    /// Second line in Airy; hidden in Dense. Keep it factual (path,
    /// formula, detail), never a vibecoded label.
    pub subtitle: String,
    pub provider: ProviderId,
    pub icon: IconRef,
    pub keywords: Vec<String>,
    /// Primary Enter verb for the footer, e.g. "Open", "Copy Result".
    pub primary_action: &'static str,
    /// Pinned state where relevant (clipboard). Typed, never inferred
    /// from subtitle text.
    pub pinned: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub item: Item,
    /// Effective score after ranking (base + provider + frecency).
    pub score: i32,
    /// Raw provider score. Ranking always recomputes from this, so
    /// re-ranking after frecency/clock changes cannot corrupt scores.
    pub base_score: i32,
}

impl Hit {
    pub fn new(item: Item, base_score: i32) -> Self {
        Hit { item, score: base_score, base_score }
    }
}

/// Context handed to providers per query. `today` is injected so date
/// math is testable and the daemon owns the clock.
#[derive(Clone, Debug)]
pub struct QueryCtx {
    pub text: String,
    pub today: (i32, u32, u32), // (year, month, day)
}

impl QueryCtx {
    pub fn new(text: impl Into<String>, today: (i32, u32, u32)) -> Self {
        QueryCtx { text: text.into(), today }
    }
    pub fn trimmed(&self) -> &str {
        self.text.trim()
    }
}

/// A result source. Sync providers (apps, calculator, translate,
/// commands) answer inline per keystroke; slow ones (files, clipboard
/// history) may answer in later batches via `Launcher::apply_batch`,
/// tagged with the query generation they belong to.
pub trait Provider {
    fn id(&self) -> ProviderId;
    fn query(&self, ctx: &QueryCtx) -> Vec<Hit>;
    /// True if this provider answers off the keystroke path.
    fn is_async(&self) -> bool {
        false
    }
}

// ------------------------------------------------------------------ fold

/// Lowercase + accent fold for matching. Display strings are never
/// folded; this is match-only (`traduce` finds `traducé`-style text and
/// Spanish queries match unaccented titles).
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let c = c.to_lowercase().next().unwrap_or(c);
        out.push(match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            other => other,
        });
    }
    out
}

// ----------------------------------------------------------------- fuzzy

/// Fuzzy score of `query` against `candidate`, or `None` if the query
/// is not a subsequence. Tiers, highest first: exact, prefix,
/// word-prefix, substring, subsequence with consecutive/start bonuses
/// and gap/length penalties. Deterministic; no floats, so ranking is
/// reproducible in tests and across machines.
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let q = fold(query.trim());
    let c = fold(candidate);
    if q.is_empty() {
        return Some(0);
    }
    if q == c {
        return Some(1000);
    }
    if c.starts_with(&q) {
        return Some(850 - (c.len() - q.len()).min(60) as i32);
    }
    // Word-prefix: "set" in "System Settings", "clip" in "Clipboard History".
    for word in c.split(|ch: char| !ch.is_alphanumeric()) {
        if !word.is_empty() && word.starts_with(&q) {
            return Some(760 - (word.len() - q.len()).min(40) as i32);
        }
    }
    if let Some(pos) = c.find(&q) {
        return Some(650 - (pos as i32).min(60));
    }
    // Subsequence walk.
    let qc: Vec<char> = q.chars().collect();
    let cc: Vec<char> = c.chars().collect();
    let (mut qi, mut score, mut prev_match) = (0usize, 300i32, false);
    let mut last_pos: Option<usize> = None;
    for (ci, ch) in cc.iter().enumerate() {
        if qi < qc.len() && *ch == qc[qi] {
            score += 12;
            if prev_match {
                score += 18; // consecutive run
            }
            if ci == 0 || !cc[ci - 1].is_alphanumeric() {
                score += 22; // word start
            }
            if let Some(lp) = last_pos {
                score -= ((ci - lp - 1) as i32).min(24); // gap penalty
            }
            last_pos = Some(ci);
            prev_match = true;
            qi += 1;
        } else {
            prev_match = false;
        }
    }
    if qi < qc.len() {
        return None;
    }
    score -= (cc.len() as i32 - qc.len() as i32).min(50);
    Some(score.max(1))
}

/// Best score over title + keywords. Keywords score slightly lower so a
/// title match always beats a keyword-only match of the same shape.
pub fn item_score(query: &str, item: &Item) -> Option<i32> {
    let title = fuzzy_score(query, &item.title);
    let kw = item
        .keywords
        .iter()
        .filter_map(|k| fuzzy_score(query, k))
        .max()
        .map(|s| s - 40);
    match (title, kw) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

/// Usage history for frecency. The daemon records activations; ranking
/// reads a capped, decaying boost so a heavily used app wins ties but
/// never buries an exact match for something else.
#[derive(Clone, Debug, Default)]
pub struct Frecency {
    /// item id -> (use count, last used as days since epoch-ish counter)
    entries: HashMap<String, (u32, i64)>,
}

impl Frecency {
    pub fn record(&mut self, id: &str, now_day: i64) {
        let e = self.entries.entry(id.to_string()).or_insert((0, now_day));
        e.0 += 1;
        e.1 = now_day;
    }
    pub fn boost(&self, id: &str, now_day: i64) -> i32 {
        match self.entries.get(id) {
            None => 0,
            Some(&(count, last)) => {
                let age = (now_day - last).max(0);
                let recency = if age == 0 {
                    30
                } else if age <= 7 {
                    20
                } else if age <= 30 {
                    10
                } else {
                    0
                };
                (count.min(20) as i32) * 3 + recency // cap 90
            }
        }
    }
}

/// Rank hits: score + provider weight + frecency, ties broken by
/// provider order then title, so equal inputs always order identically
/// (no hash-map or arrival-order nondeterminism in the UI).
pub fn rank(hits: &mut Vec<Hit>, frecency: &Frecency, now_day: i64) {
    for h in hits.iter_mut() {
        h.score = h.base_score + h.item.provider.weight() + frecency.boost(&h.item.id, now_day);
    }
    hits.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then(a.item.provider.cmp(&b.item.provider))
            .then(a.item.title.cmp(&b.item.title))
            .then(a.item.id.cmp(&b.item.id))
    });
    // Dedup by id keeping the best-ranked copy (async batches may
    // re-send an item a sync provider already returned).
    let mut seen = std::collections::HashSet::new();
    hits.retain(|h| seen.insert(h.item.id.clone()));
}
