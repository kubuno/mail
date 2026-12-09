//! The offline cache: the inbox list and the messages of the conversations opened last, kept on the phone so the app
//! opens on something and reads without a connection.
//!
//! The shells give the app one place to keep data, the OS secret store (the Android Keystore wrapper encrypts every
//! entry; the iOS one is the Keychain), so the cache rides on it, as the Chat app's does: JSON entries keyed by account
//! (`kubuno.mail.cache.<server>.<user>.…`) - the inbox list, one entry per cached conversation (at most [`THREADS_MAX`],
//! the least recently opened one leaves first) and an index of them. An entry carries a format version; one that cannot
//! be read is ignored. Only the inbox is cached (the other folders always come from the server), and neither are
//! attachments. Signing out clears the account's entries.

use kubuno_mobile_account::{platform_store, spawn, SecretStore, Session};
use serde::{Deserialize, Serialize};

use crate::net::{MailMessage, ThreadSummary};
use crate::{State, STATE};

/// The most conversations whose messages are kept.
pub(crate) const THREADS_MAX: usize = 10;
/// The most messages kept per conversation (the newest).
pub(crate) const MESSAGES_MAX: usize = 30;
/// The version of the stored format.
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Entry<T> {
    v: u32,
    data: T,
}

/// The tests share one in-memory store for the whole process: the cache is off in them unless a test turns it on, so
/// what one test writes is not read by the next.
#[cfg(test)]
pub(crate) static TEST_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn on() -> bool {
    #[cfg(test)]
    {
        TEST_ON.load(std::sync::atomic::Ordering::SeqCst)
    }
    #[cfg(not(test))]
    {
        true
    }
}

fn key(account: &str, what: &str) -> String {
    format!("kubuno.mail.cache.{account}.{what}")
}

fn put<T: Serialize>(store: &dyn SecretStore, account: &str, what: &str, data: &T) {
    match serde_json::to_string(&Entry { v: VERSION, data }) {
        Ok(json) => {
            if let Err(e) = store.store(&key(account, what), &json) {
                log::warn!("KUBUNO: cache write failed: {e}");
            }
        }
        Err(e) => log::warn!("KUBUNO: cache encode failed: {e}"),
    }
}

fn get<T: for<'de> Deserialize<'de>>(store: &dyn SecretStore, account: &str, what: &str) -> Option<T> {
    let json = store.load(&key(account, what)).ok().flatten()?;
    let entry: Entry<T> = serde_json::from_str(&json).ok()?;
    (entry.v == VERSION).then_some(entry.data)
}

/// Keep the inbox list.
pub(crate) fn save_list(store: &dyn SecretStore, account: &str, rows: &[ThreadSummary]) {
    put(store, account, "inbox", &rows);
}

/// The inbox list kept last time.
pub(crate) fn load_list(store: &dyn SecretStore, account: &str) -> Option<Vec<ThreadSummary>> {
    get(store, account, "inbox")
}

/// Keep the newest messages of a conversation, and remember it among the most recently opened ones: when there are
/// more than [`THREADS_MAX`], the one opened longest ago is forgotten.
pub(crate) fn save_thread(store: &dyn SecretStore, account: &str, id: &str, messages: &[MailMessage]) {
    let start = messages.len().saturating_sub(MESSAGES_MAX);
    put(store, account, &format!("thread.{id}"), &&messages[start..]);
    let mut index: Vec<String> = get(store, account, "index").unwrap_or_default();
    index.retain(|c| c != id);
    index.push(id.to_string());
    while index.len() > THREADS_MAX {
        let old = index.remove(0);
        if let Err(e) = store.delete(&key(account, &format!("thread.{old}"))) {
            log::warn!("KUBUNO: cache delete failed: {e}");
        }
    }
    put(store, account, "index", &index);
}

/// The messages kept for a conversation (oldest first).
pub(crate) fn load_thread(store: &dyn SecretStore, account: &str, id: &str) -> Option<Vec<MailMessage>> {
    get(store, account, &format!("thread.{id}"))
}

/// Forget everything kept for the account.
pub(crate) fn clear(store: &dyn SecretStore, account: &str) {
    let index: Vec<String> = get(store, account, "index").unwrap_or_default();
    for id in index {
        let _ = store.delete(&key(account, &format!("thread.{id}")));
    }
    let _ = store.delete(&key(account, "index"));
    let _ = store.delete(&key(account, "inbox"));
}

/// The account part of the keys of `session`.
pub(crate) fn account_of_session(x: &Session) -> String {
    format!("{}.{}", x.account.server.trim_end_matches('/'), x.account.user_id)
}

fn account_of(s: &State) -> Option<String> {
    s.session.as_ref().map(account_of_session)
}

/// Show the cached inbox while the network catches up (a session just opened, the inbox still empty).
pub(crate) fn restore_inbox() {
    if !on() {
        return;
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.folder != crate::Folder::Inbox || !s.threads.is_empty() {
            return;
        }
        if let Some(rows) = account_of(&s).and_then(|a| load_list(platform_store().as_ref(), &a)).filter(|r| !r.is_empty()) {
            s.threads = rows;
        }
    });
}

/// The cached messages of a conversation about to open.
pub(crate) fn restore_thread(id: &str) -> Option<Vec<MailMessage>> {
    if !on() {
        return None;
    }
    let account = STATE.with(|s| account_of(&s.borrow()))?;
    load_thread(platform_store().as_ref(), &account, id).filter(|m| !m.is_empty())
}

/// Write the inbox list as it is now (on the background runtime): only when the list on screen is the inbox.
pub(crate) fn persist_inbox() {
    if !on() {
        return;
    }
    let Some((account, rows)) = STATE.with(|s| {
        let s = s.borrow();
        (s.folder == crate::Folder::Inbox).then(|| account_of(&s).map(|a| (a, s.threads.clone()))).flatten()
    }) else {
        return;
    };
    spawn(async move { save_list(platform_store().as_ref(), &account, &rows) });
}

/// Write the messages of conversation `id` (on the background runtime).
pub(crate) fn persist_thread(id: &str, messages: &[MailMessage]) {
    if !on() {
        return;
    }
    let Some(account) = STATE.with(|s| account_of(&s.borrow())) else { return };
    if messages.is_empty() {
        return;
    }
    let (id, messages) = (id.to_string(), messages.to_vec());
    spawn(async move { save_thread(platform_store().as_ref(), &account, &id, &messages) });
}

#[cfg(test)]
mod tests {
    use super::*;
    use kubuno_mobile_account::MemorySecretStore;

    fn msg(id: &str) -> MailMessage {
        MailMessage { id: id.into(), from_email: "a@x.org".into(), body_text: Some("Bonjour".into()), ..MailMessage::default() }
    }

    #[test]
    fn the_list_and_a_thread_survive_a_restart_and_stay_per_account() {
        let store = MemorySecretStore::new();
        let rows = vec![ThreadSummary { id: "t1".into(), subject: "Plan".into(), unread_count: 2, ..ThreadSummary::default() }];
        assert_eq!(load_list(&store, "srv.me"), None);
        save_list(&store, "srv.me", &rows);
        assert_eq!(load_list(&store, "srv.me"), Some(rows));
        assert_eq!(load_list(&store, "srv.other"), None);
        save_thread(&store, "srv.me", "t1", &[msg("m1"), msg("m2")]);
        assert_eq!(load_thread(&store, "srv.me", "t1").map(|m| m.len()), Some(2));
        assert_eq!(load_thread(&store, "srv.me", "t2"), None);
        store.store(&key("srv.me", "inbox"), r#"{"v":99,"data":[]}"#).ok();
        assert_eq!(load_list(&store, "srv.me"), None, "an entry of another format is ignored");
    }

    #[test]
    fn only_the_newest_messages_and_the_most_recent_threads_are_kept() {
        let store = MemorySecretStore::new();
        let many: Vec<MailMessage> = (0..MESSAGES_MAX + 5).map(|i| msg(&format!("m{i}"))).collect();
        save_thread(&store, "a", "t0", &many);
        let kept = load_thread(&store, "a", "t0").unwrap_or_default();
        assert_eq!((kept.len(), kept[0].id.as_str()), (MESSAGES_MAX, "m5"));
        for i in 1..=THREADS_MAX {
            save_thread(&store, "a", &format!("t{i}"), &[msg("m")]);
        }
        assert_eq!(load_thread(&store, "a", "t0"), None, "the one opened longest ago is forgotten");
        assert!(load_thread(&store, "a", "t1").is_some());
    }

    #[test]
    fn clearing_forgets_the_inbox_and_every_thread() {
        let store = MemorySecretStore::new();
        save_list(&store, "a", &[ThreadSummary { id: "t1".into(), ..ThreadSummary::default() }]);
        save_thread(&store, "a", "t1", &[msg("m")]);
        clear(&store, "a");
        assert_eq!((load_list(&store, "a"), load_thread(&store, "a", "t1")), (None, None));
    }
}
