//! macOS-style notification stacks: grouped by app, collapsed stack with
//! peek layers, expandable, actions, Do Not Disturb (Focus) suppression.

use crate::geometry::Rect;
use crate::tokens::metric;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// App-defined primary action (e.g. "Reply", "Join").
    Named(String),
    Dismiss,
    Snooze,
}

#[derive(Clone, Debug)]
pub struct Notification {
    pub id: u64,
    pub app: String,
    pub title: String,
    pub body: String,
    /// Unix seconds; ordering and expiry only, formatting is renderer's.
    pub arrived_at: i64,
    pub actions: Vec<Action>,
    /// Seconds after arrival when it leaves the banner stack (stays in
    /// history). None = sticky until acted on.
    pub expires_after: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presentation {
    /// Show as a banner now.
    Banner,
    /// Stored silently (DND on, or app muted); visible in the stack panel.
    Stored,
}

#[derive(Clone, Debug, Default)]
pub struct NotificationCenter {
    items: Vec<Notification>, // newest first
    pub do_not_disturb: bool,
    pub expanded_app: Option<String>,
    next_id: u64,
}

impl NotificationCenter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn post(
        &mut self,
        app: &str,
        title: &str,
        body: &str,
        now: i64,
        actions: Vec<Action>,
    ) -> (u64, Presentation) {
        self.next_id += 1;
        let id = self.next_id;
        self.items.insert(
            0,
            Notification {
                id,
                app: app.to_string(),
                title: title.to_string(),
                body: body.to_string(),
                arrived_at: now,
                actions,
                expires_after: Some(8),
            },
        );
        let presentation = if self.do_not_disturb {
            Presentation::Stored
        } else {
            Presentation::Banner
        };
        (id, presentation)
    }

    pub fn set_do_not_disturb(&mut self, on: bool) {
        self.do_not_disturb = on;
    }

    /// All items, newest first (daemon list / panel rendering).
    pub fn items(&self) -> &[Notification] {
        &self.items
    }

    pub fn count(&self) -> usize {
        self.items.len()
    }

    /// App groups in order of their newest item, each newest-first.
    pub fn groups(&self) -> Vec<(&str, Vec<&Notification>)> {
        let mut out: Vec<(&str, Vec<&Notification>)> = Vec::new();
        for item in &self.items {
            match out.iter_mut().find(|(app, _)| *app == item.app) {
                Some((_, group)) => group.push(item),
                None => out.push((&item.app, vec![item])),
            }
        }
        out
    }

    pub fn expand(&mut self, app: &str) {
        self.expanded_app = Some(app.to_string());
    }
    pub fn collapse(&mut self) {
        self.expanded_app = None;
    }

    /// Invoke an action. Dismiss/Snooze/Named all remove the item from the
    /// stack (Named is handed to the app by the caller via the return).
    /// Returns the removed notification, or None for an unknown id/action.
    pub fn act(&mut self, id: u64, action: &Action) -> Option<Notification> {
        let pos = self.items.iter().position(|n| n.id == id)?;
        if !self.items[pos].actions.contains(action) && *action != Action::Dismiss {
            return None;
        }
        Some(self.items.remove(pos))
    }

    pub fn clear_app(&mut self, app: &str) -> usize {
        let before = self.items.len();
        self.items.retain(|n| n.app != app);
        if self.expanded_app.as_deref() == Some(app) {
            self.expanded_app = None;
        }
        before - self.items.len()
    }

    pub fn clear_all(&mut self) {
        self.items.clear();
        self.expanded_app = None;
    }

    /// Banner-visible items at `now`: unexpired, and none while DND is on.
    pub fn banners(&self, now: i64) -> Vec<&Notification> {
        if self.do_not_disturb {
            return Vec::new();
        }
        self.items
            .iter()
            .filter(|n| match n.expires_after {
                Some(ttl) => now - n.arrived_at < ttl,
                None => true,
            })
            .collect()
    }
}

pub const CARD_H: f32 = 76.0;
pub const STACK_GAP: f32 = 10.0;
/// Peek layers behind a collapsed stack: each inset further, dropped lower.
pub const PEEK_INSET: f32 = 8.0;
pub const PEEK_DROP: f32 = 6.0;
pub const MAX_PEEK_LAYERS: usize = 2;

/// Rects for one app group. Collapsed: top card + up to 2 peek layers
/// behind it (count beyond that folds into the "+N" badge the renderer
/// draws from `group_len`). Expanded: every card, stacked with STACK_GAP.
pub fn group_layout(group_len: usize, expanded: bool, top_y: f32) -> Vec<Rect> {
    let w = metric::NOTIFICATION_WIDTH;
    if group_len == 0 {
        return Vec::new();
    }
    if expanded {
        return (0..group_len)
            .map(|i| Rect::new(0.0, top_y + i as f32 * (CARD_H + STACK_GAP), w, CARD_H))
            .collect();
    }
    let layers = group_len.min(MAX_PEEK_LAYERS + 1);
    // Back layer first so painters can draw in order.
    (0..layers)
        .rev()
        .map(|depth| {
            let inset = PEEK_INSET * depth as f32;
            Rect::new(
                inset,
                top_y + PEEK_DROP * depth as f32,
                w - 2.0 * inset,
                CARD_H,
            )
        })
        .collect()
}

/// Total height a group occupies, for stacking groups vertically.
pub fn group_height(group_len: usize, expanded: bool) -> f32 {
    match group_layout(group_len, expanded, 0.0).last() {
        // Collapsed: front card is last; peek layers extend below it.
        Some(_) if !expanded => {
            CARD_H + PEEK_DROP * (group_len.min(MAX_PEEK_LAYERS + 1) - 1) as f32
        }
        Some(last) => last.bottom(),
        None => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeded() -> NotificationCenter {
        let mut nc = NotificationCenter::new();
        nc.post("Messages", "M!ke", "yo", 100, vec![Action::Named("Reply".into())]);
        nc.post("Mail", "UNM", "Grades posted", 110, vec![]);
        nc.post("Messages", "M!ke", "clip?", 120, vec![Action::Named("Reply".into())]);
        nc.post("Messages", "jay", "gg", 130, vec![]);
        nc
    }

    #[test]
    fn groups_by_app_newest_first() {
        let nc = seeded();
        let groups = nc.groups();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, "Messages"); // newest item overall
        assert_eq!(groups[0].1.len(), 3);
        assert_eq!(groups[0].1[0].title, "jay");
        assert_eq!(groups[1].0, "Mail");
    }

    #[test]
    fn dnd_stores_silently_and_hides_banners() {
        let mut nc = seeded();
        nc.set_do_not_disturb(true);
        let (_, p) = nc.post("Mail", "x", "y", 140, vec![]);
        assert_eq!(p, Presentation::Stored);
        assert!(nc.banners(140).is_empty());
        assert_eq!(nc.count(), 5, "DND stores, never drops");
        nc.set_do_not_disturb(false);
        assert_eq!(nc.banners(141).len(), 1, "only unexpired banner shows");
    }

    #[test]
    fn actions_remove_and_validate() {
        let mut nc = seeded();
        let id = nc.groups()[0].1[1].id; // "clip?" with Reply
        assert!(nc.act(id, &Action::Named("Nope".into())).is_none());
        assert_eq!(nc.count(), 4);
        let gone = nc.act(id, &Action::Named("Reply".into())).unwrap();
        assert_eq!(gone.body, "clip?");
        assert_eq!(nc.count(), 3);
        // Dismiss is always available even if not listed.
        let id2 = nc.groups()[0].1[0].id;
        assert!(nc.act(id2, &Action::Dismiss).is_some());
    }

    #[test]
    fn clear_app_collapses_expansion() {
        let mut nc = seeded();
        nc.expand("Messages");
        assert_eq!(nc.clear_app("Messages"), 3);
        assert_eq!(nc.expanded_app, None);
        assert_eq!(nc.count(), 1);
    }

    #[test]
    fn collapsed_stack_peek_geometry_centered() {
        let rects = group_layout(5, false, 0.0);
        assert_eq!(rects.len(), 3, "front + 2 peek layers max");
        let front = *rects.last().unwrap();
        assert_eq!(front.w, 380.0);
        for r in &rects {
            assert!((r.center_x() - front.center_x()).abs() < 0.001, "peek off-center");
            assert_eq!(r.h, CARD_H);
        }
        assert_eq!(group_height(5, false), CARD_H + 2.0 * PEEK_DROP);
        assert_eq!(group_height(1, false), CARD_H);
        assert_eq!(group_height(0, false), 0.0);
    }

    #[test]
    fn expanded_stack_spacing() {
        let rects = group_layout(3, true, 20.0);
        assert_eq!(rects.len(), 3);
        assert!((rects[1].y - rects[0].bottom() - STACK_GAP).abs() < 0.001);
        assert_eq!(group_height(3, true), 3.0 * CARD_H + 2.0 * STACK_GAP);
        for pair in rects.windows(2) {
            assert!(!pair[0].overlaps(&pair[1]));
        }
    }
}
