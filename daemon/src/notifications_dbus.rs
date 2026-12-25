//! Freedesktop Notifications D-Bus service
//! (`org.freedesktop.Notifications` at `/org/freedesktop/Notifications`).
//!
//! Claims the well-known name only when free (DoNotQueue): if another
//! daemon (Noctalia, mako, dunst) already owns it on matcha, Matcha
//! does not steal it; it logs honestly and retries every 30s so it
//! takes over cleanly if the other daemon exits. Disable entirely
//! with `MATCHA_NOTIFICATIONS_DBUS=off`.
//!
//! Notify ingests into the daemon NotificationCenter (banner surface
//! in shell-ui wakes via the subscribe revision stream). UI dismiss /
//! action / expiry queue signals in State; this thread drains them
//! and emits NotificationClosed / ActionInvoked.

use crate::state::NotifSignal;
use crate::Shared;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use surfaces_core::notifications::{
    CloseReason, FreedesktopPost, NotifAction, Urgency,
};
use zbus::zvariant::OwnedValue;
use zbus::interface;

pub const BUS_NAME: &str = "org.freedesktop.Notifications";
pub const OBJECT_PATH: &str = "/org/freedesktop/Notifications";

fn clamp(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control() || *c == '\n')
        .take(max).collect()
}

/// Body markup (<b>, <i>, <a href>) is rendered as plain text:
/// strip tags, decode the common entities. Never inject markup.
pub fn strip_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn hint_str(hints: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    hints.get(key).and_then(|v| <&str>::try_from(v).ok()).map(str::to_string)
}
fn hint_bool(hints: &HashMap<String, OwnedValue>, key: &str) -> bool {
    hints.get(key).and_then(|v| bool::try_from(v).ok()).unwrap_or(false)
}
fn hint_byte(hints: &HashMap<String, OwnedValue>, key: &str) -> Option<u8> {
    hints.get(key).and_then(|v| u8::try_from(v).ok())
}

/// Pure Notify-argument normalization (unit-tested without a bus).
pub fn normalize_post(
    app_name: &str,
    replaces_id: u32,
    app_icon: &str,
    summary: &str,
    body: &str,
    actions: &[String],
    hints: &HashMap<String, OwnedValue>,
    expire_timeout: i32,
) -> FreedesktopPost {
    let mut fd_actions = Vec::new();
    for pair in actions.chunks_exact(2).take(16) {
        let key = clamp(&pair[0], 128);
        let label = clamp(&pair[1], 128);
        // The common sender shape is ["default", ""]: body click,
        // no button, empty label. Keep it (banner body invokes
        // "default"); only non-default buttons need a label.
        if !key.is_empty() && (key == "default" || !label.is_empty()) {
            fd_actions.push(NotifAction { key, label });
        }
    }
    // image-path / image_path hints beat app_icon when present.
    let icon = hint_str(hints, "image-path")
        .or_else(|| hint_str(hints, "image_path"))
        .unwrap_or_else(|| app_icon.to_string());
    FreedesktopPost {
        app_name: clamp(app_name, 128),
        replaces_id,
        app_icon: clamp(&icon, 512),
        summary: clamp(&strip_markup(summary), 512),
        body: clamp(&strip_markup(body), 4096),
        actions: fd_actions.clone(),
        urgency: Urgency::from_hint(hint_byte(hints, "urgency").unwrap_or(1)),
        category: clamp(&hint_str(hints, "category").unwrap_or_default(), 128),
        resident: hint_bool(hints, "resident"),
        transient: hint_bool(hints, "transient"),
        expire_timeout_ms: expire_timeout,
    }
}

struct Notifications {
    shared: Arc<Shared>,
}

#[interface(name = "org.freedesktop.Notifications")]
impl Notifications {
    fn get_capabilities(&self) -> Vec<String> {
        // Truthful only: history is in-memory (no "persistence"),
        // markup is stripped to text (no "body-markup" claim beyond
        // accepting it), icons are theme names / paths.
        ["actions", "body", "icon-static"]
            .iter().map(|s| s.to_string()).collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
    ) -> u32 {
        let post = normalize_post(
            app_name, replaces_id, app_icon, summary, body,
            &actions, &hints, expire_timeout,
        );
        let (id, _) = self.shared.ingest_freedesktop(post);
        id as u32
    }

    fn close_notification(&self, id: u32) {
        self.shared.close_notification(id as u64, CloseReason::CloseNotification);
    }

    fn get_server_information(&self) -> (String, String, String, String) {
        (
            "Matcha".into(),
            "matcha-shell".into(),
            env!("CARGO_PKG_VERSION").into(),
            "1.2".into(),
        )
    }

    #[zbus(signal)]
    async fn notification_closed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        id: u32,
        reason: u32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        id: u32,
        action_key: &str,
    ) -> zbus::Result<()>;
}

/// Spawn the D-Bus thread. Never blocks daemon startup; no session
/// bus / name taken / disabled all degrade to a log line.
pub fn spawn(shared: Arc<Shared>) {
    if std::env::var("MATCHA_NOTIFICATIONS_DBUS").as_deref() == Ok("off") {
        eprintln!("notifications: D-Bus service disabled (MATCHA_NOTIFICATIONS_DBUS=off)");
        return;
    }
    let _ = std::thread::Builder::new()
        .name("matcha-notifications-dbus".into())
        .spawn(move || {
            zbus::block_on(run(shared));
        });
}

async fn run(shared: Arc<Shared>) {
    loop {
        match serve_once(shared.clone()).await {
            Ok(()) => {}
            Err(e) => {
                eprintln!("notifications: D-Bus unavailable ({e}); retry in 30s");
            }
        }
        async_io::Timer::after(Duration::from_secs(30)).await;
    }
}

async fn serve_once(shared: Arc<Shared>) -> zbus::Result<()> {
    let conn = zbus::connection::Builder::session()?
        .serve_at(OBJECT_PATH, Notifications { shared: shared.clone() })?
        .build()
        .await?;
    let mut owner = false;
    let mut logged_taken = false;
    loop {
        if !owner {
            // DoNotQueue: never steal from Noctalia/mako/dunst.
            let reply = conn
                .request_name_with_flags(
                    BUS_NAME,
                    zbus::fdo::RequestNameFlags::DoNotQueue.into(),
                )
                .await;
            match reply {
                Ok(zbus::fdo::RequestNameReply::PrimaryOwner)
                | Ok(zbus::fdo::RequestNameReply::AlreadyOwner) => {
                    owner = true;
                    eprintln!("notifications: serving {BUS_NAME} (freedesktop)");
                }
                Ok(_) => {
                    if !logged_taken {
                        eprintln!(
                            "notifications: {BUS_NAME} owned by another daemon; \
                             banners stay with it (retrying, set \
                             MATCHA_NOTIFICATIONS_DBUS=off to silence)"
                        );
                        logged_taken = true;
                    }
                }
                Err(e) => return Err(e),
            }
        }
        // Drain outbound signals + banner expiry tick.
        shared.expire_notifications();
        let signals = shared.drain_notif_signals();
        if owner && !signals.is_empty() {
            if let Ok(emitter) =
                zbus::object_server::SignalEmitter::new(&conn, OBJECT_PATH)
            {
                for sig in signals {
                    match sig {
                        NotifSignal::Closed { id, reason } => {
                            let _ = Notifications::notification_closed(
                                &emitter, id as u32, reason as u32,
                            ).await;
                        }
                        NotifSignal::Action { id, key } => {
                            let _ = Notifications::action_invoked(
                                &emitter, id as u32, &key,
                            ).await;
                        }
                    }
                }
            }
        }
        async_io::Timer::after(if owner {
            Duration::from_millis(250)
        } else {
            Duration::from_secs(30)
        }).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    fn hints() -> HashMap<String, OwnedValue> {
        let mut h = HashMap::new();
        h.insert("urgency".into(), OwnedValue::try_from(Value::U8(2)).unwrap());
        h.insert("category".into(),
                 OwnedValue::try_from(Value::from("im.received")).unwrap());
        h.insert("resident".into(),
                 OwnedValue::try_from(Value::Bool(true)).unwrap());
        h
    }

    #[test]
    fn normalize_pairs_hints_markup_and_clamps() {
        let actions = vec!["default".into(), "Open".into(),
                           "reply".into(), "Reply".into(), "orphan".into()];
        let post = normalize_post(
            "Chat", 7, "chat-icon", "<b>Ada</b>", "hi &amp; bye <i>now</i>",
            &actions, &hints(), 5000,
        );
        assert_eq!(post.replaces_id, 7);
        assert_eq!(post.summary, "Ada");
        assert_eq!(post.body, "hi & bye now");
        assert_eq!(post.actions.len(), 2);
        assert_eq!(post.urgency, Urgency::Critical);
        assert_eq!(post.category, "im.received");
        assert!(post.resident && !post.transient);
        assert_eq!(post.expire_timeout_ms, 5000);
        assert_eq!(strip_markup("<a href=\"x\">link</a>"), "link");
    }

    #[test]
    fn empty_label_default_action_kept() {
        // Freedesktop body-click shape: ["default", ""].
        let actions = vec!["default".into(), "".into(),
                           "reply".into(), "".into(),
                           "".into(), "Ghost".into()];
        let post = normalize_post(
            "Chat", 0, "", "Ada", "hi", &actions, &HashMap::new(), -1,
        );
        assert_eq!(post.actions.len(), 1, "{:?}", post.actions);
        assert_eq!(post.actions[0].key, "default");
        assert_eq!(post.actions[0].label, "");
    }
}
