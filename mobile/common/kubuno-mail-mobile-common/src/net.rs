//! The Mail server calls and the records the screens bind to.
//!
//! Every call goes through the signed-in session's [`ApiClient`] (a fresh access token and one retry on 401 are the
//! client's job), to the Mail module the core proxies under `/api/v1/mail/`. The functions are `async` and pure of UI:
//! an event handler runs one on the background runtime ([`kubuno_mobile_account::spawn`]) and posts the result back to
//! the UI thread with the renderer's `post_ui`. Responses are parsed into the small records the screens bind to
//! ([`ThreadSummary`], [`MailMessage`]); the parsing is unit-tested off-device.
//!
//! The mailbox is organised in **conversations** (threads), not in flat messages: the list is a page of threads, and
//! opening one returns the thread with its messages. This pass is read-only: no call here changes anything on the
//! server (in particular opening a conversation does not mark it read; the server's `GET` does not either).

use kubuno_mobile_account::{ApiClient, ApiError, ApiRequest};
use serde::{Deserialize, Deserializer};

/// The conversations endpoint, under the server base URL (the core proxies the module at `/api/v1/mail/`).
const THREADS: &str = "/api/v1/mail/threads";

/// How many conversations one page of the list asks for (the server's default is 50 and its ceiling 100).
pub const PAGE_SIZE: u32 = 30;

/// The folder the list shows.
pub const INBOX_FOLDER: &str = "inbox";

/// A JSON `null` (or a missing field, with `#[serde(default)]`) reads as the type's default: one odd row in a mailbox
/// must not make the whole page unreadable.
fn null_default<'de, D, T>(de: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(de)?.unwrap_or_default())
}

// ── Records ───────────────────────────────────────────────────────────────────────────────────────────────────────

/// A conversation as the list returns it (only the fields the app reads; the rest is ignored).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ThreadSummary {
    pub id: String,
    #[serde(default, deserialize_with = "null_default")]
    pub subject: String,
    #[serde(default, deserialize_with = "null_default")]
    pub snippet: String,
    #[serde(default, deserialize_with = "null_default")]
    pub last_sender_name: String,
    #[serde(default, deserialize_with = "null_default")]
    pub last_sender_email: String,
    /// When the newest message arrived (ISO-8601); the list is sorted on it, newest first.
    #[serde(default, deserialize_with = "null_default")]
    pub last_message_at: String,
    #[serde(default, deserialize_with = "null_default")]
    pub message_count: i64,
    #[serde(default, deserialize_with = "null_default")]
    pub unread_count: i64,
    #[serde(default, deserialize_with = "null_default")]
    pub has_attachments: bool,
    #[serde(default, deserialize_with = "null_default")]
    pub is_starred: bool,
}

impl ThreadSummary {
    /// Whether the conversation has a message that was not read.
    pub fn is_unread(&self) -> bool {
        self.unread_count > 0
    }
}

/// One page of the conversation list, newest first.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ThreadPage {
    #[serde(default, deserialize_with = "null_default")]
    pub threads: Vec<ThreadSummary>,
    /// Whether the folder has older conversations than this page's last one.
    #[serde(default, deserialize_with = "null_default")]
    pub has_more: bool,
    /// The `before` value that asks for the page after this one (the last conversation's `last_message_at`).
    #[serde(default)]
    pub cursor: Option<String>,
}

/// A correspondent: a display name (often absent) and an address.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Address {
    #[serde(default, deserialize_with = "null_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_default")]
    pub email: String,
}

impl Address {
    /// The name when there is one, else the address.
    pub fn display(&self) -> String {
        crate::text::display_name(&self.name, &self.email)
    }
}

/// A file attached to a message (its name, type and size; the file itself is not fetched in this pass).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Attachment {
    #[serde(default, alias = "filename", deserialize_with = "null_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_default")]
    pub mime: String,
    #[serde(default, deserialize_with = "null_default")]
    pub size: i64,
}

/// A message of a conversation.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct MailMessage {
    pub id: String,
    #[serde(default, deserialize_with = "null_default")]
    pub from_name: String,
    #[serde(default, deserialize_with = "null_default")]
    pub from_email: String,
    #[serde(default, rename = "to_addresses", deserialize_with = "null_default")]
    pub to: Vec<Address>,
    #[serde(default, rename = "cc_addresses", deserialize_with = "null_default")]
    pub cc: Vec<Address>,
    #[serde(default, deserialize_with = "null_default")]
    pub subject: String,
    #[serde(default)]
    pub body_text: Option<String>,
    #[serde(default)]
    pub body_html: Option<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub attachments: Vec<Attachment>,
    #[serde(default, deserialize_with = "null_default")]
    pub received_at: String,
    #[serde(default)]
    pub sent_at: Option<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub is_read: bool,
}

impl MailMessage {
    /// When the message is dated: the time it was sent when the server knows it, else when it arrived.
    pub fn date(&self) -> &str {
        self.sent_at.as_deref().filter(|s| !s.is_empty()).unwrap_or(&self.received_at)
    }
}

/// A conversation with its messages, oldest first (the order the server returns them in).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ThreadDetail {
    pub thread: ThreadSummary,
    #[serde(default, deserialize_with = "null_default")]
    pub messages: Vec<MailMessage>,
}

// ── Calls ─────────────────────────────────────────────────────────────────────────────────────────────────────────

/// One page of the conversations of `folder` (`GET /threads?folder=&limit=`): the newest ones, or, with `before` (the
/// previous page's [`ThreadPage::cursor`]), the ones older than that.
pub async fn list_threads(api: &ApiClient, folder: &str, before: Option<&str>) -> Result<ThreadPage, ApiError> {
    let mut req = ApiRequest::get(THREADS).query("folder", folder).query("limit", PAGE_SIZE);
    if let Some(before) = before {
        req = req.query("before", before);
    }
    api.send(req).await?.json()
}

/// A conversation and its messages (`GET /threads/{id}`). The server does not mark it read.
pub async fn get_thread(api: &ApiClient, id: &str) -> Result<ThreadDetail, ApiError> {
    if !is_safe_id(id) {
        return Err(ApiError::InvalidRequest("not a conversation id".to_string()));
    }
    api.send(ApiRequest::get(format!("{THREADS}/{id}"))).await?.json()
}

/// Whether `id` can sit in a URL path as it is: the server's ids are UUIDs, so letters, digits and hyphens only. The
/// id comes from the server's own list, but a path built from text is validated anyway.
fn is_safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_page_parses_and_ignores_unknown_fields() {
        let json = r#"{
            "threads": [
              { "id": "11111111-1111-1111-1111-111111111111", "account_id": "a", "user_id": "u",
                "subject": "Rapport trimestriel", "message_count": 3, "unread_count": 1, "has_attachments": true,
                "is_starred": true, "is_important": false, "snippet": "Bonjour Camille, peux-tu relire",
                "last_sender_name": "Alice Nguyen", "last_sender_email": "alice@kubuno.com",
                "last_message_at": "2026-10-19T08:12:03.123456Z", "created_at": "2026-10-01T00:00:00Z",
                "labels": [], "folders": ["inbox"], "list_unsubscribe": null, "category": "main", "attachments": [] }
            ],
            "has_more": true, "cursor": "2026-10-19T08:12:03.123456Z", "total": 120
        }"#;
        let page: ThreadPage = serde_json::from_str(json).unwrap();
        assert_eq!(page.threads.len(), 1);
        assert!(page.has_more);
        assert_eq!(page.cursor.as_deref(), Some("2026-10-19T08:12:03.123456Z"));
        let t = &page.threads[0];
        assert_eq!(t.subject, "Rapport trimestriel");
        assert_eq!((t.message_count, t.unread_count), (3, 1));
        assert!(t.is_unread() && t.has_attachments && t.is_starred);
        assert_eq!(t.last_sender_name, "Alice Nguyen");
    }

    #[test]
    fn nulls_and_missing_fields_read_as_defaults() {
        let json = r#"{ "threads": [
            { "id": "t1", "subject": null, "snippet": null, "last_sender_name": null, "last_sender_email": "a@b.c",
              "message_count": null },
            { "id": "t2" }
        ], "has_more": null, "cursor": null }"#;
        let page: ThreadPage = serde_json::from_str(json).unwrap();
        assert_eq!(page.threads.len(), 2, "a bad row does not hide the others");
        assert_eq!(page.threads[0].subject, "");
        assert_eq!(page.threads[0].message_count, 0);
        assert_eq!(page.threads[1], ThreadSummary { id: "t2".into(), ..ThreadSummary::default() });
        assert!(!page.has_more);
        assert_eq!(page.cursor, None);
        let empty: ThreadPage = serde_json::from_str("{}").unwrap();
        assert!(empty.threads.is_empty());
    }

    #[test]
    fn a_conversation_parses_with_its_messages() {
        let json = r#"{
            "thread": { "id": "t1", "subject": "Re: Planning", "message_count": 2, "unread_count": 0 },
            "messages": [
              { "id": "m1", "thread_id": "t1", "from_name": "Alice Nguyen", "from_email": "alice@kubuno.com",
                "to_addresses": [ { "name": "Camille", "email": "camille@kubuno.com" }, { "name": null, "email": "bob@x.org" } ],
                "cc_addresses": null, "bcc_addresses": [], "subject": "Planning", "body_text": "Salut", "body_html": "<p>Salut</p>",
                "attachments": [ { "name": "plan.pdf", "mime": "application/pdf", "size": 2516582, "storage_path": null } ],
                "is_read": false, "folder": "inbox", "sent_at": "2026-10-19T08:00:00Z", "received_at": "2026-10-19T08:00:05Z",
                "label_ids": [], "structured_data": null },
              { "id": "m2", "from_email": "camille@kubuno.com", "to_addresses": null, "body_text": null, "body_html": null,
                "received_at": "2026-10-19T09:00:00Z", "sent_at": null }
            ]
        }"#;
        let d: ThreadDetail = serde_json::from_str(json).unwrap();
        assert_eq!(d.thread.subject, "Re: Planning");
        assert_eq!(d.messages.len(), 2);
        let m = &d.messages[0];
        assert_eq!(m.to.len(), 2);
        assert_eq!(m.to[0].display(), "Camille");
        assert_eq!(m.to[1].display(), "bob@x.org");
        assert!(m.cc.is_empty(), "a null list is an empty list");
        assert_eq!(m.attachments.len(), 1);
        assert_eq!(m.attachments[0].name, "plan.pdf");
        assert_eq!(m.attachments[0].size, 2_516_582);
        assert!(!m.is_read);
        assert_eq!(m.date(), "2026-10-19T08:00:00Z", "the sent time wins");
        let m2 = &d.messages[1];
        assert_eq!(m2.date(), "2026-10-19T09:00:00Z", "no sent time: the arrival time");
        assert_eq!((m2.body_text.as_deref(), m2.body_html.as_deref()), (None, None));
        assert!(m2.to.is_empty());
    }

    #[test]
    fn an_attachment_may_call_its_name_filename() {
        let a: Attachment = serde_json::from_str(r#"{ "filename": "photo.jpg", "mime": "image/jpeg", "size": 10 }"#).unwrap();
        assert_eq!(a.name, "photo.jpg");
    }

    #[test]
    fn only_plain_ids_can_build_a_path() {
        assert!(is_safe_id("3f2b8a9c-0d4e-4b7a-9a51-2c6f8e1d7b30"));
        assert!(is_safe_id("t1"));
        for bad in ["", "../etc/passwd", "a/b", "a?x=1", "a b", "a#b", &"a".repeat(65)] {
            assert!(!is_safe_id(bad), "{bad:?}");
        }
    }
}
