//! Keeping up while the app is open or woken by the system: a sync tick the shell calls now and then (the engine has no
//! timer and no pull-to-refresh gesture), the notification hook it raises for new mail, and the deep link a tap on the
//! notification comes back through.
//!
//! The Mail module pushes nothing to a phone yet, so "new mail" is what a tick finds: unread conversations of the inbox
//! that the previous tick did not know. The first tick of a session only learns what is there.

use std::sync::Mutex;

use kubuno_mobile_account::spawn;
use kubuno_mobile_render::post_ui;

use crate::net::{self, ListQuery, ThreadSummary};
use crate::{api, cache, publish, session_expired, Folder, Screen, STATE};

/// What a notification says: who wrote, about what, and the conversation a tap opens ([`deep_link_thread`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub thread_id: String,
    /// The sender.
    pub title: String,
    /// The subject.
    pub body: String,
    /// How many conversations are new in this tick (the shell may group them).
    pub new_count: usize,
}

/// What the shell offers to show a notification (core's platform API, once the shells wire it).
pub type NotifyHook = fn(&Notification);

static NOTIFY: Mutex<Option<NotifyHook>> = Mutex::new(None);

/// Install the shell's notifier. Without one a tick still refreshes the list, and announces nothing.
pub fn set_notify_hook(hook: NotifyHook) {
    if let Ok(mut h) = NOTIFY.lock() {
        *h = Some(hook);
    }
}

fn notify(n: &Notification) {
    let hook = NOTIFY.lock().ok().and_then(|h| *h);
    if let Some(h) = hook {
        h(n);
    }
}

/// The conversations of `rows` that are unread and were not in `known`: the new mail.
pub(crate) fn new_unread<'a>(rows: &'a [ThreadSummary], known: &[String]) -> Vec<&'a ThreadSummary> {
    rows.iter().filter(|t| t.unread_count > 0 && !known.contains(&t.id)).collect()
}

/// Refresh the inbox and the counters quietly and announce the new mail through the notification hook. Called by the
/// shell on a schedule while the app lives (or from a background task); does nothing signed out.
pub fn sync_tick() {
    let Some(api) = api() else { return };
    if STATE.with(|s| s.borrow().screen == Screen::SignIn) {
        return;
    }
    spawn(async move {
        let result = net::list_threads(&api, &ListQuery::folder("inbox"), None).await;
        post_ui(move || finish_tick(result));
    });
}

fn finish_tick(result: Result<net::ThreadPage, kubuno_mobile_account::ApiError>) {
    let page = match result {
        Ok(page) => page,
        Err(e) if session_expired(&e) => return crate::begin_sign_in(),
        Err(e) => return log::warn!("KUBUNO: sync tick failed: {e}"),
    };
    let (fresh, first) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let first = s.synced_unread.is_none();
        let fresh: Vec<ThreadSummary> = new_unread(&page.threads, s.synced_unread.as_deref().unwrap_or(&[])).into_iter().cloned().collect();
        s.synced_unread = Some(page.threads.iter().filter(|t| t.unread_count > 0).map(|t| t.id.clone()).collect());
        // The list on screen follows only when it is the quiet inbox: not while the user selects, reads or searches.
        if s.folder == Folder::Inbox && s.screen == Screen::Inbox && !s.selecting {
            s.threads = page.threads.clone();
            s.has_more = page.has_more && page.cursor.is_some();
            s.cursor = page.cursor.clone();
        }
        (fresh, first)
    });
    if first {
        crate::platform::ask_notification_permission();
    } else if let Some(latest) = fresh.first() {
        notify(&Notification {
            thread_id: latest.id.clone(),
            title: crate::text::display_name(&latest.last_sender_name, &latest.last_sender_email),
            body: crate::text::one_line(&latest.subject),
            new_count: fresh.len(),
        });
    }
    cache::persist_inbox();
    crate::load_counts();
    publish();
}

/// How often the app ticks by itself while the user is using it.
const TICK_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// The shells have no timer, no resume callback and no background task for an app yet, so the app ticks on its own
/// events: when the user touches the app and the last tick is older than a minute. (Mail arriving while nobody touches
/// the app, or while it is closed, is not announced: that needs remote push, or a shell timer calling [`sync_tick`].)
pub(crate) fn tick_if_due() {
    let due = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.session.is_none() {
            return false;
        }
        // The first event only starts the clock: opening the app already loaded the inbox.
        let due = s.last_tick.is_some_and(|t| t.elapsed() >= TICK_EVERY);
        if due || s.last_tick.is_none() {
            s.last_tick = Some(std::time::Instant::now());
        }
        due
    });
    if due {
        sync_tick();
    }
}

/// The conversation a notification points at: the reader opens on it (back goes to the inbox). Ignored while signed out.
pub fn deep_link_thread(id: &str) {
    if !net::is_safe_id(id) || STATE.with(|s| s.borrow().session.is_none() || s.borrow().screen == Screen::SignIn) {
        return;
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.search.open = false;
        s.selecting = false;
        s.selection.clear();
    });
    let known = STATE.with(|s| s.borrow().threads.iter().find(|t| t.id == id).cloned());
    crate::open_summary(known.unwrap_or_else(|| ThreadSummary { id: id.to_string(), ..ThreadSummary::default() }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: &str, unread: i64) -> ThreadSummary {
        ThreadSummary { id: id.into(), unread_count: unread, ..ThreadSummary::default() }
    }

    #[test]
    fn only_unread_conversations_that_were_not_known_are_new() {
        let rows = [t("a", 1), t("b", 0), t("c", 2), t("d", 3)];
        let known = vec!["a".to_string()];
        let ids: Vec<&str> = new_unread(&rows, &known).iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["c", "d"]);
        assert!(new_unread(&rows, &["a".into(), "c".into(), "d".into()]).is_empty());
    }
}
