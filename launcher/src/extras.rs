//! Parity quick wins from Raycast/Vicinae behavior study (clean-room):
//! aliases, fallback commands, snippets, quicklinks. Local data only,
//! no network, no extension code execution.
use crate::{fuzzy_score, Hit, IconRef, Item, Provider, ProviderId, QueryCtx};

#[derive(Clone, Debug, PartialEq)]
pub struct Alias { pub keyword: String, pub target_id: String }
/// Exact alias match outranks fuzzy: typing the alias is intent.
pub fn alias_hit<'a>(query: &str, aliases: &[Alias], items: &'a [Item]) -> Option<Hit> {
    let q = query.trim().to_lowercase();
    let a = aliases.iter().find(|a| a.keyword.to_lowercase() == q)?;
    let item = items.iter().find(|i| i.id == a.target_id)?.clone();
    Some(Hit::new(item, 1200))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Quicklink { pub name: String, pub template: String }
impl Quicklink {
    /// `{query}` placeholder, percent-encoded. No placeholder = static.
    pub fn expand(&self, arg: &str) -> String {
        self.template.replace("{query}", &percent_encode(arg.trim()))
    }
}
pub fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b { b'A'..=b'Z'|b'a'..=b'z'|b'0'..=b'9'|b'-'|b'_'|b'.'|b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")) }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snippet { pub name: String, pub keyword: String, pub body: String }
impl Snippet {
    /// Dynamic placeholders: {date} {clipboard} {cursor} removed with
    /// cursor offset reported. Shell placeholders deliberately absent:
    /// snippets must never execute code (make-better vs both).
    pub fn expand(&self, date: &str, clipboard: &str) -> (String, usize) {
        let mut s = self.body.replace("{date}", date).replace("{clipboard}", clipboard);
        let cursor = s.find("{cursor}").unwrap_or(s.len());
        s = s.replace("{cursor}", "");
        (s, cursor)
    }
}

pub struct ExtrasProvider { pub quicklinks: Vec<Quicklink>, pub snippets: Vec<Snippet> }
impl Provider for ExtrasProvider {
    fn id(&self) -> ProviderId { ProviderId::Commands }
    fn query(&self, ctx: &QueryCtx) -> Vec<Hit> {
        let q = ctx.trimmed(); if q.is_empty() { return vec![]; }
        let mut hits = vec![];
        for l in &self.quicklinks {
            if let Some(s) = fuzzy_score(q, &l.name) {
                hits.push(Hit::new(Item{ id: format!("quicklink:{}", l.name), title: l.name.clone(),
                    subtitle: l.template.clone(), provider: ProviderId::Commands,
                    icon: IconRef::Generic, keywords: vec!["link".into()],
                    primary_action: "Open Link", pinned: false }, s));
            }
        }
        for sn in &self.snippets {
            let s = fuzzy_score(q, &sn.name).into_iter()
                .chain(fuzzy_score(q, &sn.keyword)).max();
            if let Some(s) = s {
                hits.push(Hit::new(Item{ id: format!("snippet:{}", sn.keyword), title: sn.name.clone(),
                    subtitle: sn.body.chars().take(60).collect(), provider: ProviderId::Commands,
                    icon: IconRef::Generic, keywords: vec![sn.keyword.clone()],
                    primary_action: "Paste Snippet", pinned: false }, s));
            }
        }
        hits
    }
}

/// Fallback commands shown when nothing matches: search web, ask
/// translate, create quicklink/snippet. Query is data, encoded.
pub fn fallback_hits(query: &str) -> Vec<Hit> {
    let q = query.trim(); if q.is_empty() { return vec![]; }
    let mk = |id:&str,title:String,sub:&str,act:&'static str| Hit::new(Item{
        id:id.into(), title, subtitle:sub.into(), provider:ProviderId::Commands,
        icon:IconRef::Generic, keywords:vec![], primary_action:act, pinned:false }, 100);
    vec![
        mk("fallback:web", format!("Search web for \"{q}\""), "Opens default browser", "Search"),
        mk("fallback:translate", format!("Translate \"{q}\""), "Offline Spanish / English first", "Translate"),
        mk("fallback:quicklink", "Create Quicklink".into(), "Save this as a shortcut", "Create"),
    ]
}
