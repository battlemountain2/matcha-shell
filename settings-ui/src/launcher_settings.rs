//! Launcher settings depth (Raycast-settings principles, Matcha identity):
//! root-search sensitivity, history reset, customize-search toggles,
//! fallback command editor, optional widgets. Pure model, TOML-ready.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sensitivity { Low, Medium, High }
impl Sensitivity {
    pub fn label(self) -> &'static str {
        match self { Self::Low => "Low", Self::Medium => "Medium", Self::High => "High" }
    }
    /// Minimum fuzzy score a result needs; High = fewer, tighter results.
    pub fn min_score(self) -> i32 {
        match self { Self::Low => 1, Self::Medium => 40, Self::High => 80 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FallbackCommand {
    pub name: String,
    pub group: String,
    pub template: String, // contains {query}
}

#[derive(Clone, Debug, PartialEq)]
pub struct LauncherSettings {
    pub sensitivity: Sensitivity,
    pub include_files: bool,
    pub include_file_content: bool,
    pub include_contacts: bool,
    pub widgets: bool,
    pub history: Vec<String>,
    pub fallbacks: Vec<FallbackCommand>,
}
impl Default for LauncherSettings {
    fn default() -> Self {
        Self {
            sensitivity: Sensitivity::High,
            include_files: true,
            include_file_content: false,
            include_contacts: true,
            widgets: true,
            history: Vec::new(),
            fallbacks: vec![
                // Google is the default web search everywhere
                // (root fallback, Internet Search page, quicklink q0).
                FallbackCommand { name: "Search Google".into(), group: "Web".into(),
                    template: "https://www.google.com/search?q={query}".into() },
                FallbackCommand { name: "Translate".into(), group: "Matcha".into(),
                    template: "matcha://translate?q={query}".into() },
                FallbackCommand { name: "Search Snippets".into(), group: "Snippets".into(),
                    template: "matcha://snippets?q={query}".into() },
                FallbackCommand { name: "Search Menu Bar Items".into(), group: "Navigation".into(),
                    template: "matcha://menu?q={query}".into() },
            ],
        }
    }
}
impl LauncherSettings {
    pub fn reset_history(&mut self) { self.history.clear(); }
    pub fn record(&mut self, q: &str) {
        let q = q.trim();
        if q.is_empty() { return; }
        self.history.retain(|h| h != q);
        self.history.insert(0, q.to_string());
        self.history.truncate(50);
    }
    pub fn add_fallback(&mut self, name: &str, group: &str, template: &str) -> bool {
        if name.trim().is_empty() || !template.contains("{query}") { return false; }
        if self.fallbacks.iter().any(|f| f.name == name) { return false; }
        self.fallbacks.push(FallbackCommand {
            name: name.into(), group: group.into(), template: template.into() });
        true
    }
    /// One-time migration for settings persisted before Google
    /// became the default web search: the exact old seeded
    /// fallback ("Web Search" -> DuckDuckGo) becomes Search
    /// Google in place. A user-renamed or retemplated DuckDuckGo
    /// fallback is theirs and stays; if Google already exists the
    /// legacy duplicate is dropped. Returns true if anything
    /// changed (caller persists).
    pub fn migrate_legacy_fallbacks(&mut self) -> bool {
        let legacy = self.fallbacks.iter().position(|f| {
            f.name == "Web Search"
                && f.template == "https://duckduckgo.com/?q={query}"
        });
        let Some(idx) = legacy else { return false };
        let has_google = self.fallbacks.iter().any(|f| {
            f.template.starts_with("https://www.google.com/search")
                || f.template.starts_with("https://google.com/search")
        });
        if has_google {
            self.fallbacks.remove(idx);
        } else {
            self.fallbacks[idx].name = "Search Google".into();
            self.fallbacks[idx].template =
                "https://www.google.com/search?q={query}".into();
        }
        true
    }
    pub fn remove_fallback(&mut self, name: &str) -> bool {
        let n = self.fallbacks.len();
        self.fallbacks.retain(|f| f.name != name);
        self.fallbacks.len() != n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_match_reference_depth() {
        let s = LauncherSettings::default();
        assert_eq!(s.sensitivity, Sensitivity::High);
        assert!(s.include_files && !s.include_file_content && s.include_contacts);
        assert!(s.widgets);
        assert_eq!(s.fallbacks.len(), 4);
    }
    #[test]
    fn history_reset_and_fallback_editor() {
        let mut s = LauncherSettings::default();
        s.record("files"); s.record("calc"); s.record("files");
        assert_eq!(s.history, vec!["files", "calc"]);
        s.reset_history(); assert!(s.history.is_empty());
        assert!(s.add_fallback("Define Word", "Dictionary", "matcha://define?q={query}"));
        assert!(!s.add_fallback("Bad", "X", "no placeholder"));
        assert!(s.remove_fallback("Define Word"));
    }
    #[test]
    fn legacy_duckduckgo_fallback_migrates_to_google() {
        // Persisted pre-Google settings: exact seeded DDG fallback.
        let mut s = LauncherSettings::default();
        s.fallbacks[0] = FallbackCommand {
            name: "Web Search".into(), group: "Web".into(),
            template: "https://duckduckgo.com/?q={query}".into() };
        assert!(s.migrate_legacy_fallbacks());
        assert_eq!(s.fallbacks[0].name, "Search Google");
        assert!(s.fallbacks[0].template.contains("google.com"));
        assert!(!s.migrate_legacy_fallbacks(), "idempotent");
        // User's own DuckDuckGo fallback is not the seed: untouched.
        let mut custom = LauncherSettings::default();
        custom.fallbacks.push(FallbackCommand {
            name: "Private Search".into(), group: "Web".into(),
            template: "https://duckduckgo.com/?q={query}".into() });
        assert!(!custom.migrate_legacy_fallbacks());
        assert_eq!(custom.fallbacks.len(), 5);
        // Legacy + Google both present: legacy duplicate drops.
        let mut both = LauncherSettings::default();
        both.fallbacks.push(FallbackCommand {
            name: "Web Search".into(), group: "Web".into(),
            template: "https://duckduckgo.com/?q={query}".into() });
        assert!(both.migrate_legacy_fallbacks());
        assert_eq!(both.fallbacks.len(), 4);
    }
}
