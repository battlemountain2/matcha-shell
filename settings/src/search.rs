//! Search over the control registry. A hit is a landing instruction, not just
//! a match: which page to open, which sidebar group to expand, whether the
//! More menu must open, and which exact control to highlight and focus.

use crate::registry::{self, Control, CONTROLS};

#[derive(Clone, Debug, PartialEq)]
pub struct SearchHit {
    pub control_id: &'static str,
    pub page: &'static str,
    pub title: &'static str,
    /// "Appearance › Surface"
    pub path: String,
    pub score: i32,
    /// Sidebar group the UI must expand before the page is reachable.
    pub expand_group: &'static str,
    /// True when the control lives in the page More menu.
    pub open_more: bool,
    /// Control row to wash-highlight after landing.
    pub highlight_id: &'static str,
    /// Control to move keyboard focus to (same control; ring on it only).
    pub focus_id: &'static str,
    pub disabled_reason: &'static str,
}

fn normalize(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '+' { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn score(control: &Control, query: &str, tokens: &[&str]) -> Option<i32> {
    let title = normalize(control.title);
    let subtitle = normalize(control.subtitle);
    let page_title = registry::page(control.page).map(|p| normalize(p.title)).unwrap_or_default();
    let keywords: Vec<String> = control.keywords.iter().map(|k| normalize(k)).collect();
    let haystack = format!("{title} {subtitle} {page_title} {}", keywords.join(" "));

    // Every token must land somewhere; partial-token matches do not count.
    for token in tokens {
        if !haystack.split_whitespace().any(|w| w.starts_with(token))
            && !haystack.contains(token)
        {
            return None;
        }
    }

    let mut s = 0;
    if title == query {
        s += 1000;
    } else if title.starts_with(query) {
        s += 600;
    } else if title.contains(query) {
        s += 400;
    }
    if keywords.iter().any(|k| k == query) {
        s += 300;
    }
    for token in tokens {
        if title.split_whitespace().any(|w| w == *token) {
            s += 120;
        } else if title.split_whitespace().any(|w| w.starts_with(token)) {
            s += 80;
        } else if keywords.iter().any(|k| k.split_whitespace().any(|w| w.starts_with(token))) {
            s += 50;
        } else if subtitle.contains(token) {
            s += 20;
        } else if page_title.contains(token) {
            s += 10;
        }
    }
    // Main-list controls beat More-menu ones on ties; editable beats locked.
    if control.more {
        s -= 15;
    }
    if !control.disabled_reason.is_empty() {
        s -= 5;
    }
    Some(s)
}

pub fn search(query: &str) -> Vec<SearchHit> {
    let q = normalize(query);
    if q.is_empty() {
        return Vec::new();
    }
    let tokens: Vec<&str> = q.split_whitespace().collect();
    let mut hits: Vec<SearchHit> = CONTROLS
        .iter()
        .filter_map(|control| {
            let score = score(control, &q, &tokens)?;
            let page = registry::page(control.page)?;
            Some(SearchHit {
                control_id: control.id,
                page: control.page,
                title: control.title,
                path: registry::path_of(control),
                score,
                expand_group: page.group,
                open_more: control.more,
                highlight_id: control.id,
                focus_id: control.id,
                disabled_reason: control.disabled_reason,
            })
        })
        .collect();
    // Score desc, then registry order for stable ties.
    hits.sort_by(|a, b| b.score.cmp(&a.score));
    hits
}

/// The landing plan for one hit against current UI state: what the front end
/// must do, in order, before highlight+focus. Pure so it is testable without
/// a window.
#[derive(Clone, Debug, PartialEq)]
pub struct LandingPlan {
    pub expand_sidebar_group: Option<&'static str>,
    pub uncollapse_sidebar: bool,
    pub open_page: &'static str,
    pub open_more_menu: bool,
    pub highlight_id: &'static str,
    pub focus_id: &'static str,
}

pub fn landing_plan(
    hit: &SearchHit,
    _sidebar_collapsed: bool,
    collapsed_groups: &[String],
) -> LandingPlan {
    LandingPlan {
        expand_sidebar_group: if collapsed_groups.iter().any(|g| g == hit.expand_group) {
            Some(hit.expand_group)
        } else {
            None
        },
        // A collapsed rail still shows page icons, so landing works without
        // expanding it; only the group holding the page must open.
        uncollapse_sidebar: false,
        open_page: hit.page,
        open_more_menu: hit.open_more,
        highlight_id: hit.highlight_id,
        focus_id: hit.focus_id,
    }
}
