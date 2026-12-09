//! The offline cache: the inbox list and the messages of the conversations opened last, kept on the phone so the app
//! opens on something and reads without a connection.
//!
//! It lives in the app's private cache directory (`kubuno_mobile_platform::storage::AppDir::cache()`, which the OS may
//! clear: the data is only a copy of the server's), one JSON file per entry under `mail/<account>/` - the inbox list
//! (`inbox.json`), one file per cached conversation (`thread-<id>.json`, at most [`THREADS_MAX`], the least recently
//! opened one leaves first) and an index of them (`index.json`). An entry carries a format version; one that cannot be
//! read is ignored. Only the inbox is cached (the other folders always come from the server), and neither are attachments.
//! Signing out clears the account's files. Earlier versions kept the same entries in the OS secret store: the first
//! read of an account moves them over and deletes them there ([`migrate_from_secret_store`]).

use kubuno_mobile_account::{platform_store, spawn, SecretStore, Session};
use kubuno_mobile_platform::storage::AppDir;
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

/// The folder of an account: its server and user id reduced to characters a path may hold.
fn folder(account: &str) -> String {
    let safe: String = account.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect();
    format!("mail/{safe}")
}

/// The path of an entry (`what` is `inbox`, `index` or `thread.<id>`).
fn rel(account: &str, what: &str) -> String {
    let file: String = what.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect();
    format!("{}/{file}.json", folder(account))
}

fn put<T: Serialize>(dir: &AppDir, account: &str, what: &str, data: &T) {
    match serde_json::to_vec(&Entry { v: VERSION, data }) {
        Ok(json) => {
            if let Err(e) = dir.write(&rel(account, what), &json) {
                log::warn!("KUBUNO: cache write failed: {e}");
            }
        }
        Err(e) => log::warn!("KUBUNO: cache encode failed: {e}"),
    }
}

fn get<T: for<'de> Deserialize<'de>>(dir: &AppDir, account: &str, what: &str) -> Option<T> {
    let bytes = dir.read(&rel(account, what)).ok().flatten()?;
    let entry: Entry<T> = serde_json::from_slice(&bytes).ok()?;
    (entry.v == VERSION).then_some(entry.data)
}

fn delete(dir: &AppDir, account: &str, what: &str) {
    if let Err(e) = dir.remove(&rel(account, what)) {
        log::warn!("KUBUNO: cache delete failed: {e}");
    }
}

/// Keep the inbox list.
pub(crate) fn save_list(dir: &AppDir, account: &str, rows: &[ThreadSummary]) {
    put(dir, account, "inbox", &rows);
}

/// The inbox list kept last time.
pub(crate) fn load_list(dir: &AppDir, account: &str) -> Option<Vec<ThreadSummary>> {
    get(dir, account, "inbox")
}

/// Keep the newest messages of a conversation, and remember it among the most recently opened ones: when there are
/// more than [`THREADS_MAX`], the one opened longest ago is forgotten.
pub(crate) fn save_thread(dir: &AppDir, account: &str, id: &str, messages: &[MailMessage]) {
    let start = messages.len().saturating_sub(MESSAGES_MAX);
    put(dir, account, &format!("thread.{id}"), &&messages[start..]);
    let mut index: Vec<String> = get(dir, account, "index").unwrap_or_default();
    index.retain(|c| c != id);
    index.push(id.to_string());
    while index.len() > THREADS_MAX {
        let old = index.remove(0);
        delete(dir, account, &format!("thread.{old}"));
    }
    put(dir, account, "index", &index);
}

/// The messages kept for a conversation (oldest first).
pub(crate) fn load_thread(dir: &AppDir, account: &str, id: &str) -> Option<Vec<MailMessage>> {
    get(dir, account, &format!("thread.{id}"))
}

/// Forget everything kept for the account (the files, and any entry an earlier version left in the secret store).
pub(crate) fn clear(dir: &AppDir, store: &dyn SecretStore, account: &str) {
    let index: Vec<String> = get(dir, account, "index").unwrap_or_default();
    for id in index {
        delete(dir, account, &format!("thread.{id}"));
    }
    delete(dir, account, "index");
    delete(dir, account, "inbox");
    migrate_from_secret_store(dir, store, account, false);
}

/// The key of an entry an earlier version kept in the secret store.
fn legacy_key(account: &str, what: &str) -> String {
    format!("kubuno.mail.cache.{account}.{what}")
}

/// Move the entries an earlier version kept in the OS secret store into the cache directory and delete them there
/// (`keep` false: only delete). Best effort: an entry that cannot be moved is dropped, it is only a copy.
pub(crate) fn migrate_from_secret_store(dir: &AppDir, store: &dyn SecretStore, account: &str, keep: bool) {
    let index: Vec<String> = store
        .load(&legacy_key(account, "index"))
        .ok()
        .flatten()
        .and_then(|j| serde_json::from_str::<Entry<Vec<String>>>(&j).ok())
        .map(|e| e.data)
        .unwrap_or_default();
    let mut whats: Vec<String> = index.iter().map(|id| format!("thread.{id}")).collect();
    whats.push("index".into());
    whats.push("inbox".into());
    for what in whats {
        let key = legacy_key(account, &what);
        if let Ok(Some(json)) = store.load(&key) {
            if keep {
                if let Err(e) = dir.write(&rel(account, &what), json.as_bytes()) {
                    log::warn!("KUBUNO: cache migration failed: {e}");
                }
            }
            if let Err(e) = store.delete(&key) {
                log::warn!("KUBUNO: cache delete failed: {e}");
            }
        }
    }
}

/// The account part of the keys of `session`.
pub(crate) fn account_of_session(x: &Session) -> String {
    format!("{}.{}", x.account.server.trim_end_matches('/'), x.account.user_id)
}

fn account_of(s: &State) -> Option<String> {
    s.session.as_ref().map(account_of_session)
}

/// The accounts whose secret-store entries were already moved in this process.
static MIGRATED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Move an account's old secret-store cache into the cache directory, once per process.
fn migrate_once(account: &str) {
    let first = MIGRATED.lock().map(|mut m| if m.iter().any(|a| a == account) { false } else { m.push(account.to_string()); true }).unwrap_or(false);
    if first {
        migrate_from_secret_store(&AppDir::cache(), platform_store().as_ref(), account, true);
    }
}

/// Forget the cache of `session`'s account (signing out).
pub(crate) fn clear_session(session: &Session) {
    clear(&AppDir::cache(), platform_store().as_ref(), &account_of_session(session));
}

/// Show the cached inbox while the network catches up (a session just opened, the inbox still empty).
pub(crate) fn restore_inbox() {
    if !on() {
        return;
    }
    if let Some(account) = STATE.with(|s| account_of(&s.borrow())) {
        migrate_once(&account);
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.folder != crate::Folder::Inbox || !s.threads.is_empty() {
            return;
        }
        if let Some(rows) = account_of(&s).and_then(|a| load_list(&AppDir::cache(), &a)).filter(|r| !r.is_empty()) {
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
    load_thread(&AppDir::cache(), &account, id).filter(|m| !m.is_empty())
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
    spawn(async move { save_list(&AppDir::cache(), &account, &rows) });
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
    spawn(async move { save_thread(&AppDir::cache(), &account, &id, &messages) });
}

#[cfg(test)]
mod tests {
    use super::*;
    use kubuno_mobile_account::MemorySecretStore;

    /// A fresh cache directory per test.
    pub(crate) fn temp_dir() -> AppDir {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        AppDir::at(std::env::temp_dir().join(format!("kubuno-mail-cache-test-{}-{n}", std::process::id())))
    }

    fn msg(id: &str) -> MailMessage {
        MailMessage { id: id.into(), from_email: "a@x.org".into(), body_text: Some("Bonjour".into()), ..MailMessage::default() }
    }

    #[test]
    fn the_list_and_a_thread_survive_a_restart_and_stay_per_account() {
        let dir = temp_dir();
        let rows = vec![ThreadSummary { id: "t1".into(), subject: "Plan".into(), unread_count: 2, ..ThreadSummary::default() }];
        assert_eq!(load_list(&dir, "https://srv/.me"), None);
        save_list(&dir, "https://srv/.me", &rows);
        assert_eq!(load_list(&dir, "https://srv/.me"), Some(rows));
        assert_eq!(load_list(&dir, "srv.other"), None);
        save_thread(&dir, "srv.me", "t1", &[msg("m1"), msg("m2")]);
        assert_eq!(load_thread(&dir, "srv.me", "t1").map(|m| m.len()), Some(2));
        assert_eq!(load_thread(&dir, "srv.me", "t2"), None);
        dir.write(&rel("srv.me", "inbox"), br#"{"v":99,"data":[]}"#).ok();
        assert_eq!(load_list(&dir, "srv.me"), None, "an entry of another format is ignored");
        assert_eq!(load_list(&dir, "srv.me/../x"), None, "an account name cannot climb out of the cache folder");
        std::fs::remove_dir_all(dir.root()).ok();
    }

    #[test]
    fn only_the_newest_messages_and_the_most_recent_threads_are_kept() {
        let dir = temp_dir();
        let many: Vec<MailMessage> = (0..MESSAGES_MAX + 5).map(|i| msg(&format!("m{i}"))).collect();
        save_thread(&dir, "a", "t0", &many);
        let kept = load_thread(&dir, "a", "t0").unwrap_or_default();
        assert_eq!((kept.len(), kept[0].id.as_str()), (MESSAGES_MAX, "m5"));
        for i in 1..=THREADS_MAX {
            save_thread(&dir, "a", &format!("t{i}"), &[msg("m")]);
        }
        assert_eq!(load_thread(&dir, "a", "t0"), None, "the one opened longest ago is forgotten");
        assert!(load_thread(&dir, "a", "t1").is_some());
        std::fs::remove_dir_all(dir.root()).ok();
    }

    #[test]
    fn clearing_forgets_the_inbox_and_every_thread() {
        let (dir, store) = (temp_dir(), MemorySecretStore::new());
        save_list(&dir, "a", &[ThreadSummary { id: "t1".into(), ..ThreadSummary::default() }]);
        save_thread(&dir, "a", "t1", &[msg("m")]);
        clear(&dir, &store, "a");
        assert_eq!((load_list(&dir, "a"), load_thread(&dir, "a", "t1")), (None, None));
        std::fs::remove_dir_all(dir.root()).ok();
    }

    #[test]
    fn an_old_secret_store_cache_moves_to_the_directory_and_leaves_the_store() {
        let (dir, store) = (temp_dir(), MemorySecretStore::new());
        let rows = vec![ThreadSummary { id: "t1".into(), subject: "Ancien".into(), ..ThreadSummary::default() }];
        store.store(&legacy_key("a", "inbox"), &serde_json::to_string(&Entry { v: VERSION, data: &rows }).unwrap_or_default()).ok();
        store.store(&legacy_key("a", "index"), r#"{"v":1,"data":["t1"]}"#).ok();
        store.store(&legacy_key("a", "thread.t1"), &serde_json::to_string(&Entry { v: VERSION, data: [msg("m1")] }).unwrap_or_default()).ok();
        migrate_from_secret_store(&dir, &store, "a", true);
        assert_eq!(load_list(&dir, "a"), Some(rows));
        assert_eq!(load_thread(&dir, "a", "t1").map(|m| m.len()), Some(1));
        for what in ["inbox", "index", "thread.t1"] {
            assert_eq!(store.load(&legacy_key("a", what)).ok().flatten(), None, "{what} left the secret store");
        }
        std::fs::remove_dir_all(dir.root()).ok();
    }
}
