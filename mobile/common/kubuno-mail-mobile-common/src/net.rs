//! The Mail server calls and the records the screens bind to.
//!
//! Every call goes through the signed-in session's [`ApiClient`] (a fresh access token and one retry on 401 are the
//! client's job), to the Mail module the core proxies under `/api/v1/mail/`. The functions are `async` and pure of UI:
//! an event handler runs one on the background runtime ([`kubuno_mobile_account::spawn`]) and posts the result back to
//! the UI thread with the renderer's `post_ui`. Responses are parsed into the small records the screens bind to
//! ([`ThreadSummary`], [`MailMessage`]); the parsing is unit-tested off-device.
//!
//! The mailbox is organised in **conversations** (threads), not in flat messages: the list is a page of threads, and
//! opening one returns the thread with its messages. Reading changes nothing on the server (in particular the
//! server's `GET` of a conversation does not mark it read); the two writes of the app are separate calls: sending a
//! new message ([`send_mail`]) and marking a conversation read ([`mark_thread_read`]).

use kubuno_mobile_account::{ApiClient, ApiError, ApiRequest};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};

/// The conversations endpoint, under the server base URL (the core proxies the module at `/api/v1/mail/`).
const THREADS: &str = "/api/v1/mail/threads";

/// The user's mail accounts (a hosted mailbox is an account of kind `local`).
const ACCOUNTS: &str = "/api/v1/mail/accounts";

/// Sending a message.
const SEND: &str = "/api/v1/mail/send";

/// How many conversations one page of the list asks for (the server's default is 50 and its ceiling 100).
pub const PAGE_SIZE: u32 = 30;

/// The user's labels.
const LABELS: &str = "/api/v1/mail/labels";

/// The unread counters of the folders.
const COUNTS: &str = "/api/v1/mail/counts";

/// The drafts of the user.
const DRAFTS: &str = "/api/v1/mail/drafts";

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
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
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
    /// The user labels the conversation carries.
    #[serde(default, deserialize_with = "null_default")]
    pub labels: Vec<Label>,
    /// The system folders its messages sit in (`inbox`, `sent`, `archive`...).
    #[serde(default, deserialize_with = "null_default")]
    pub folders: Vec<String>,
}

impl ThreadSummary {
    /// Whether the conversation has a message that was not read.
    pub fn is_unread(&self) -> bool {
        self.unread_count > 0
    }
}

/// One page of the conversation list, newest first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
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
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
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
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    #[serde(default, alias = "filename", deserialize_with = "null_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_default")]
    pub mime: String,
    #[serde(default, deserialize_with = "null_default")]
    pub size: i64,
}

/// A message of a conversation.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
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
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ThreadDetail {
    pub thread: ThreadSummary,
    #[serde(default, deserialize_with = "null_default")]
    pub messages: Vec<MailMessage>,
}

/// One of the user's mail accounts, as `GET /accounts` lists it (only what choosing the sender needs).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MailAccount {
    pub id: String,
    #[serde(default, deserialize_with = "null_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_default")]
    pub email_address: String,
    /// `local` (a mailbox hosted by the instance) or `external` (the user's own IMAP/SMTP account).
    #[serde(default, deserialize_with = "null_default")]
    pub kind: String,
    #[serde(default, deserialize_with = "null_default")]
    pub is_default: bool,
    /// A deactivated account (its mailbox was deleted) cannot send.
    #[serde(default, deserialize_with = "null_default")]
    pub is_active: bool,
}

/// `{ "accounts": [ <account> ] }` from `GET /accounts`.
#[derive(Deserialize)]
struct AccountList {
    #[serde(default, deserialize_with = "null_default")]
    accounts: Vec<MailAccount>,
}

/// The account a new message leaves from: the default one among the active accounts, else the first active one (the
/// web composer's rule), else none (nothing can be sent).
pub fn pick_sender(accounts: &[MailAccount]) -> Option<&MailAccount> {
    let mut active = accounts.iter().filter(|a| a.is_active);
    let first = active.next()?;
    Some(if first.is_default { first } else { active.find(|a| a.is_default).unwrap_or(first) })
}

/// A new message, ready to send: the account it leaves from, its recipients, a subject and a plain-text body (turned
/// into the HTML the server expects when the request is built), then what a reply or a forward adds: the quoted message
/// (already HTML) and the message answered.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OutgoingMail {
    pub account_id: String,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub bcc: Vec<Address>,
    pub subject: String,
    pub body: String,
    /// The quoted message of a reply or a forward, as the HTML that follows the body.
    pub quote_html: String,
    /// The message this one answers (the server threads the reply under it).
    pub reply_to_id: Option<String>,
    /// The draft this message was written from: the server removes it once the message is sent.
    pub draft_id: Option<String>,
    /// The files added to the message, their content already read.
    pub attachments: Vec<OutAttachment>,
}

/// A file attached to an outgoing message: the module reads its content as base64.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutAttachment {
    pub filename: String,
    pub mime: String,
    pub content: String,
}

// ── Calls ─────────────────────────────────────────────────────────────────────────────────────────────────────────

/// What a page of the conversation list asks for: a system folder (`inbox`, `sent`, `archive`, `spam`, `trash`, or
/// `all`), the starred conversations, one label, or a search over every folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListQuery {
    /// The server's `folder` value (empty: the inbox).
    pub folder: String,
    /// Only the starred conversations.
    pub starred: bool,
    /// Only the conversations carrying this label.
    pub label_id: Option<String>,
    /// A full-text search (the server's operator language: `from:`, `has:attachment`...).
    pub search: Option<String>,
}

impl ListQuery {
    /// The conversations of a system folder.
    pub fn folder(name: &str) -> Self {
        ListQuery { folder: name.to_string(), ..ListQuery::default() }
    }

    /// The request of one page of this query (`before` is the previous page's cursor).
    fn request(&self, before: Option<&str>) -> ApiRequest {
        let mut req = ApiRequest::get(THREADS);
        if let Some(search) = self.search.as_deref().filter(|s| !s.trim().is_empty()) {
            req = req.query("folder", "all").query("search", search.trim());
        } else if let Some(label) = self.label_id.as_deref().filter(|l| is_safe_id(l)) {
            req = req.query("label_id", label);
        } else if self.starred {
            req = req.query("starred", "true");
        } else {
            req = req.query("folder", if self.folder.is_empty() { "inbox" } else { self.folder.as_str() });
        }
        req = req.query("limit", PAGE_SIZE);
        if let Some(before) = before {
            req = req.query("before", before);
        }
        req
    }
}

/// One page of the conversations `query` selects (`GET /threads`): the newest ones, or, with `before` (the previous
/// page's [`ThreadPage::cursor`]), the ones older than that.
pub async fn list_threads(api: &ApiClient, query: &ListQuery, before: Option<&str>) -> Result<ThreadPage, ApiError> {
    api.send(query.request(before)).await?.json()
}

/// A label of the user (a coloured tag a conversation can carry).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    pub id: String,
    #[serde(default, deserialize_with = "null_default")]
    pub name: String,
    /// A system label (the folders' own tags) is not offered as a user label.
    #[serde(default, deserialize_with = "null_default")]
    pub is_system: bool,
}

/// `{ "labels": [ <label> ] }` from `GET /labels`.
#[derive(Deserialize)]
struct LabelList {
    #[serde(default, deserialize_with = "null_default")]
    labels: Vec<Label>,
}

/// The user's own labels (the system ones left out), by name (`GET /labels`).
pub async fn list_labels(api: &ApiClient) -> Result<Vec<Label>, ApiError> {
    let list: LabelList = api.send(ApiRequest::get(LABELS)).await?.json()?;
    let mut labels: Vec<Label> = list.labels.into_iter().filter(|l| !l.is_system && !l.name.trim().is_empty()).collect();
    labels.sort_by_key(|l| l.name.to_lowercase());
    Ok(labels)
}

/// The unread counters per folder (`{ "unread": { "inbox": 3 }, "total": { ... } }`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Counts {
    #[serde(default, deserialize_with = "null_default")]
    pub unread: std::collections::HashMap<String, i64>,
}

impl Counts {
    /// The unread count of a folder (0 when the server does not list it).
    pub fn unread_in(&self, folder: &str) -> i64 {
        self.unread.get(folder).copied().unwrap_or(0).max(0)
    }
}

/// The unread counters (`GET /counts`).
pub async fn get_counts(api: &ApiClient) -> Result<Counts, ApiError> {
    api.send(ApiRequest::get(COUNTS)).await?.json()
}

/// A draft the user saved and did not send.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DraftRecord {
    pub id: String,
    #[serde(default, deserialize_with = "null_default")]
    pub account_id: String,
    #[serde(default, rename = "to_addresses", deserialize_with = "null_default")]
    pub to: Vec<Address>,
    #[serde(default, rename = "cc_addresses", deserialize_with = "null_default")]
    pub cc: Vec<Address>,
    #[serde(default, rename = "bcc_addresses", deserialize_with = "null_default")]
    pub bcc: Vec<Address>,
    #[serde(default, deserialize_with = "null_default")]
    pub subject: String,
    #[serde(default, deserialize_with = "null_default")]
    pub body_html: String,
    #[serde(default)]
    pub reply_to_id: Option<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub updated_at: String,
}

impl DraftRecord {
    /// The draft as a row of the conversation list: the recipients where the correspondent goes, the text where the
    /// preview goes, the time it was saved.
    pub fn as_row(&self) -> ThreadSummary {
        let who = if self.to.is_empty() {
            "(sans destinataire)".to_string()
        } else {
            self.to.iter().map(Address::display).collect::<Vec<_>>().join(", ")
        };
        ThreadSummary {
            id: self.id.clone(),
            subject: self.subject.clone(),
            snippet: crate::text::html_to_text(&self.body_html),
            last_sender_name: format!("Brouillon : {who}"),
            last_sender_email: self.to.first().map(|a| a.email.clone()).unwrap_or_default(),
            last_message_at: self.updated_at.clone(),
            message_count: 1,
            ..ThreadSummary::default()
        }
    }
}

/// `{ "drafts": [ <draft> ] }` from `GET /drafts`.
#[derive(Deserialize)]
struct DraftList {
    #[serde(default, deserialize_with = "null_default")]
    drafts: Vec<DraftRecord>,
}

/// The user's drafts, the most recently saved first (`GET /drafts`).
pub async fn list_drafts(api: &ApiClient) -> Result<Vec<DraftRecord>, ApiError> {
    let list: DraftList = api.send(ApiRequest::get(DRAFTS)).await?.json()?;
    Ok(list.drafts)
}

/// A conversation and its messages (`GET /threads/{id}`). The server does not mark it read.
pub async fn get_thread(api: &ApiClient, id: &str) -> Result<ThreadDetail, ApiError> {
    if !is_safe_id(id) {
        return Err(ApiError::InvalidRequest("not a conversation id".to_string()));
    }
    api.send(ApiRequest::get(format!("{THREADS}/{id}"))).await?.json()
}

/// What is saved of a message being written: the server keeps the recipients, the subject and the HTML body.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DraftSave {
    pub account_id: String,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub bcc: Vec<Address>,
    pub subject: String,
    pub body_html: String,
    pub reply_to_id: Option<String>,
}

fn draft_body(d: &DraftSave) -> Value {
    json!({
        "account_id": d.account_id,
        "to_addresses": addresses_json(&d.to),
        "cc_addresses": addresses_json(&d.cc),
        "bcc_addresses": addresses_json(&d.bcc),
        "subject": d.subject,
        "body_html": d.body_html,
        "reply_to_id": d.reply_to_id.as_deref().filter(|id| is_safe_id(id)),
    })
}

/// Save a draft: a new one (`POST /drafts`) or, when `id` is given, the changes of the one already saved
/// (`PATCH /drafts/{id}`; a draft that is gone from the server is saved again as a new one). Returns its id.
pub async fn save_draft(api: &ApiClient, id: Option<&str>, d: &DraftSave) -> Result<String, ApiError> {
    if let Some(id) = id.filter(|id| is_safe_id(id)) {
        match api.send(ApiRequest::patch(format!("/api/v1/mail/drafts/{id}")).json(draft_body(d))).await {
            Ok(_) => return Ok(id.to_string()),
            Err(ApiError::Http { status: 404, .. }) => {}
            Err(e) => return Err(e),
        }
    }
    let answer: Value = api.send(ApiRequest::post("/api/v1/mail/drafts").json(draft_body(d))).await?.json()?;
    answer.get("id").and_then(Value::as_str).map(str::to_string).ok_or_else(|| ApiError::InvalidRequest("the draft has no id".to_string()))
}

/// Delete a saved draft (`DELETE /drafts/{id}`).
pub async fn delete_draft(api: &ApiClient, id: &str) -> Result<(), ApiError> {
    if !is_safe_id(id) {
        return Err(ApiError::InvalidRequest("not a draft id".to_string()));
    }
    api.send(ApiRequest::delete(format!("/api/v1/mail/drafts/{id}"))).await?;
    Ok(())
}

/// The content of attachment `index` of message `id` (`GET /messages/{id}/attachments/{index}`).
pub async fn download_attachment(api: &ApiClient, id: &str, index: usize) -> Result<Vec<u8>, ApiError> {
    if !is_safe_id(id) {
        return Err(ApiError::InvalidRequest("not a message id".to_string()));
    }
    let req = ApiRequest::get(format!("/api/v1/mail/messages/{id}/attachments/{index}")).timeout(std::time::Duration::from_secs(120));
    Ok(api.send(req).await?.body)
}

/// The user's mail accounts (`GET /accounts`).
pub async fn list_accounts(api: &ApiClient) -> Result<Vec<MailAccount>, ApiError> {
    let list: AccountList = api.send(ApiRequest::get(ACCOUNTS)).await?.json()?;
    Ok(list.accounts)
}

/// A fresh idempotency key for a send: a random UUID (36 characters; the server accepts up to 255).
pub fn new_key() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// `text` as the HTML body the server expects (`body_html`): text escaped, a blank line starts a paragraph, a line
/// break inside one is a `<br>`. Nothing the user typed can be read as markup.
pub fn plain_to_html(text: &str) -> String {
    fn escape(line: &str) -> String {
        let mut out = String::with_capacity(line.len());
        for c in line.chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                '\'' => out.push_str("&#39;"),
                c => out.push(c),
            }
        }
        out
    }
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut paragraphs: Vec<Vec<String>> = vec![Vec::new()];
    for line in normalized.split('\n') {
        let line = line.trim_end();
        if line.trim().is_empty() {
            if paragraphs.last().is_some_and(|p| !p.is_empty()) {
                paragraphs.push(Vec::new());
            }
        } else if let Some(p) = paragraphs.last_mut() {
            p.push(escape(line));
        }
    }
    paragraphs.iter().filter(|p| !p.is_empty()).map(|p| format!("<p>{}</p>", p.join("<br>"))).collect()
}

/// The JSON body of a send (`SendMailDto` of the module): the account, the recipients, the subject and the HTML body.
fn send_body(mail: &OutgoingMail) -> Value {
    let mut body = json!({
        "account_id": mail.account_id,
        "to_addresses": addresses_json(&mail.to),
        "subject": mail.subject,
        "body_html": full_html(mail),
    });
    // What is empty is not sent: the module reads a missing list as none.
    if let Some(map) = body.as_object_mut() {
        if !mail.cc.is_empty() {
            map.insert("cc_addresses".to_string(), addresses_json(&mail.cc));
        }
        if !mail.bcc.is_empty() {
            map.insert("bcc_addresses".to_string(), addresses_json(&mail.bcc));
        }
        if let Some(id) = mail.reply_to_id.as_deref().filter(|id| is_safe_id(id)) {
            map.insert("reply_to_id".to_string(), json!(id));
        }
        if let Some(id) = mail.draft_id.as_deref().filter(|id| is_safe_id(id)) {
            map.insert("draft_id".to_string(), json!(id));
        }
        if !mail.attachments.is_empty() {
            let files: Vec<Value> = mail.attachments.iter().map(|a| json!({ "filename": a.filename, "mime": a.mime, "content": a.content })).collect();
            map.insert("attachments".to_string(), Value::Array(files));
        }
    }
    body
}

/// A recipient list as the module's JSON (`{ name, email }`, no name being a null name).
pub fn addresses_json(list: &[Address]) -> Value {
    Value::Array(
        list.iter()
            .map(|a| json!({ "name": if a.name.trim().is_empty() { Value::Null } else { Value::String(a.name.clone()) }, "email": a.email }))
            .collect(),
    )
}

/// The HTML of a message: the typed text, then the quoted message of a reply or a forward.
pub fn full_html(mail: &OutgoingMail) -> String {
    format!("{}{}", plain_to_html(&mail.body), mail.quote_html)
}

/// The request that sends `mail` (`POST /send`). `key` is the `Idempotency-Key`: the module remembers the answer of
/// a key for a day, so a retry of the same key (after a lost answer) returns it instead of sending a second message,
/// and the transport may replay the request after a transient failure.
fn send_request(mail: &OutgoingMail, key: &str) -> ApiRequest {
    ApiRequest::post(SEND).json(send_body(mail)).idempotency_key(key)
}

/// Send a new message (`POST /send`). Sending the same `key` again returns the first answer and sends nothing.
pub async fn send_mail(api: &ApiClient, mail: &OutgoingMail, key: &str) -> Result<(), ApiError> {
    api.send(send_request(mail, key)).await?;
    Ok(())
}

/// `{ "unread_count": n }` from `POST /threads/{id}/read`.
#[derive(Deserialize)]
struct ReadAnswer {
    #[serde(default, deserialize_with = "null_default")]
    unread_count: i64,
}

/// The request that marks every message of a conversation read or unread (`POST /threads/{id}/read`, `{ "is_read": … }`).
fn read_request(id: &str, is_read: bool) -> ApiRequest {
    ApiRequest::post(format!("{THREADS}/{id}/read")).json(json!({ "is_read": is_read }))
}

/// A conversation id for a path, or the error that keeps anything else off the network.
fn checked_id(id: &str) -> Result<&str, ApiError> {
    if is_safe_id(id) {
        Ok(id)
    } else {
        Err(ApiError::InvalidRequest("not a conversation id".to_string()))
    }
}

/// Mark a conversation read; the answer is how many of its messages are still unread (0). Marking an already read
/// conversation again changes nothing, so the call is safe to repeat.
pub async fn mark_thread_read(api: &ApiClient, id: &str) -> Result<i64, ApiError> {
    set_thread_read(api, id, true).await
}

/// Mark every message of a conversation read (`true`) or unread (`false`); the answer is how many are unread now.
pub async fn set_thread_read(api: &ApiClient, id: &str, is_read: bool) -> Result<i64, ApiError> {
    let answer: ReadAnswer = api.send(read_request(checked_id(id)?, is_read)).await?.json()?;
    Ok(answer.unread_count)
}

/// Move a conversation to `folder` (`inbox`, `archive`, `spam`, `sent`, `trash`: `POST /threads/{id}/move`).
pub async fn move_thread(api: &ApiClient, id: &str, folder: &str) -> Result<(), ApiError> {
    if !["inbox", "archive", "spam", "sent", "trash"].contains(&folder) {
        return Err(ApiError::InvalidRequest("not a folder".to_string()));
    }
    api.send(ApiRequest::post(format!("{THREADS}/{}/move", checked_id(id)?)).json(json!({ "folder": folder }))).await?;
    Ok(())
}

/// Put a conversation in the trash (`DELETE /threads/{id}`: the server's soft delete, as the web does it).
pub async fn trash_thread(api: &ApiClient, id: &str) -> Result<(), ApiError> {
    api.send(ApiRequest::delete(format!("{THREADS}/{}", checked_id(id)?))).await?;
    Ok(())
}

/// `{ "is_starred": b }` from `POST /threads/{id}/star`.
#[derive(Deserialize)]
struct StarAnswer {
    #[serde(default, deserialize_with = "null_default")]
    is_starred: bool,
}

/// Flip the star of a conversation (the server toggles; there is no explicit set); the answer is the star it has now.
pub async fn toggle_star(api: &ApiClient, id: &str) -> Result<bool, ApiError> {
    let answer: StarAnswer = api.send(ApiRequest::post(format!("{THREADS}/{}/star", checked_id(id)?))).await?.json()?;
    Ok(answer.is_starred)
}

/// Add (`true`) or remove (`false`) a label of a conversation (`POST` / `DELETE /threads/{id}/labels/{label}`).
pub async fn set_label(api: &ApiClient, id: &str, label: &str, add: bool) -> Result<(), ApiError> {
    if !is_safe_id(label) {
        return Err(ApiError::InvalidRequest("not a label id".to_string()));
    }
    let path = format!("{THREADS}/{}/labels/{label}", checked_id(id)?);
    api.send(if add { ApiRequest::post(path) } else { ApiRequest::delete(path) }).await?;
    Ok(())
}

/// Whether `id` can sit in a URL path as it is: the server's ids are UUIDs, so letters, digits and hyphens only. The
/// id comes from the server's own list, but a path built from text is validated anyway.
pub(crate) fn is_safe_id(id: &str) -> bool {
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

    fn account(id: &str, default: bool, active: bool) -> MailAccount {
        MailAccount { id: id.into(), name: id.into(), email_address: format!("{id}@kubuno.test"), kind: "local".into(), is_default: default, is_active: active }
    }

    #[test]
    fn accounts_parse_and_the_sender_is_the_default_active_one() {
        let json = r#"{ "accounts": [
            { "id": "a1", "user_id": "u", "name": "Zoe", "email_address": "zoe@kubuno.test", "kind": "local", "mailbox_id": "m",
              "imap_host": "", "is_default": true, "is_active": true, "last_error": null },
            { "id": "a2", "name": null, "email_address": "zoe@x.org", "kind": "external" } ] }"#;
        let list: AccountList = serde_json::from_str(json).unwrap();
        assert_eq!(list.accounts.len(), 2);
        assert_eq!(list.accounts[0].email_address, "zoe@kubuno.test");
        assert!(list.accounts[0].is_default && list.accounts[0].is_active);
        assert!(!list.accounts[1].is_active, "a missing flag is not active: that account cannot send");
        assert_eq!(list.accounts[1].name, "");

        // The default among the active ones, else the first active one, else none.
        assert_eq!(pick_sender(&[account("a", false, true), account("b", true, true)]).map(|a| a.id.as_str()), Some("b"));
        assert_eq!(pick_sender(&[account("a", false, true), account("b", false, true)]).map(|a| a.id.as_str()), Some("a"));
        assert_eq!(pick_sender(&[account("a", true, false), account("b", false, true)]).map(|a| a.id.as_str()), Some("b"), "an inactive default does not send");
        assert_eq!(pick_sender(&[account("a", true, true), account("b", true, true)]).map(|a| a.id.as_str()), Some("a"));
        assert!(pick_sender(&[account("a", true, false)]).is_none());
        assert!(pick_sender(&[]).is_none());
    }

    #[test]
    fn a_send_key_is_unique_and_fits_the_modules_limit() {
        let (a, b) = (new_key(), new_key());
        assert_ne!(a, b);
        assert!(!a.is_empty() && a.len() <= 255, "the module accepts a key of up to 255 characters");
        assert!(a.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
    }

    #[test]
    fn plain_text_becomes_escaped_paragraphs() {
        assert_eq!(plain_to_html("Bonjour"), "<p>Bonjour</p>");
        assert_eq!(plain_to_html("a & b <c> \"d\" 'e'"), "<p>a &amp; b &lt;c&gt; &quot;d&quot; &#39;e&#39;</p>");
        assert_eq!(plain_to_html("un\ndeux\r\n\r\n\r\n\ntrois  \n"), "<p>un<br>deux</p><p>trois</p>", "a blank line is a paragraph, a line break a <br>");
        assert_eq!(plain_to_html("  \n\n "), "");
        assert_eq!(plain_to_html("<script>alert(1)</script>"), "<p>&lt;script&gt;alert(1)&lt;/script&gt;</p>", "typed markup is text, never markup");
        assert_eq!(plain_to_html("Élève : « garçon » 😀"), "<p>Élève : « garçon » 😀</p>");
    }

    fn mail() -> OutgoingMail {
        OutgoingMail {
            account_id: "7040b4d0-8201-49c1-a298-a5905b90766b".into(),
            to: vec![Address { name: String::new(), email: "zoe@kubuno.test".into() }, Address { name: "Léa".into(), email: "lea@x.org".into() }],
            subject: "Test".into(),
            body: "Bonjour\n\nA bientôt".into(),
            ..OutgoingMail::default()
        }
    }

    #[test]
    fn a_send_posts_the_message_to_the_module_with_its_idempotency_key() {
        let req = send_request(&mail(), "key-1");
        assert_eq!(req.method, kubuno_mobile_account::Method::POST);
        assert_eq!(req.path, "/api/v1/mail/send");
        assert!(req.authenticated && req.query.is_empty());
        assert_eq!(req.idempotency_key.as_deref(), Some("key-1"), "the key is the Idempotency-Key, so a replay cannot send twice");
        assert!(req.is_replayable());
        // The wire body, as the module's `SendMailDto` reads it.
        let body = send_body(&mail());
        assert_eq!(body["account_id"], "7040b4d0-8201-49c1-a298-a5905b90766b");
        assert_eq!(body["subject"], "Test");
        assert_eq!(body["body_html"], "<p>Bonjour</p><p>A bientôt</p>");
        assert_eq!(body["to_addresses"][0], json!({ "name": null, "email": "zoe@kubuno.test" }), "no name is a null name");
        assert_eq!(body["to_addresses"][1], json!({ "name": "Léa", "email": "lea@x.org" }));
        assert_eq!(body.as_object().map(serde_json::Map::len), Some(4), "nothing else rides along: no cc, bcc, draft, schedule or PGP");
        let debug = format!("{:?}", req.body);
        assert!(debug.contains("zoe@kubuno.test") && debug.contains("body_html"), "{debug}");
    }

    #[test]
    fn the_list_query_asks_for_a_folder_the_starred_a_label_or_a_search() {
        let q = |query: ListQuery, before: Option<&str>| {
            let r = query.request(before);
            r.query.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&")
        };
        assert_eq!(q(ListQuery::default(), None), "folder=inbox&limit=30");
        assert_eq!(q(ListQuery::folder("archive"), Some("c1")), "folder=archive&limit=30&before=c1");
        assert_eq!(q(ListQuery { starred: true, ..ListQuery::default() }, None), "starred=true&limit=30");
        assert_eq!(q(ListQuery { label_id: Some("l-1".into()), ..ListQuery::default() }, None), "label_id=l-1&limit=30");
        // A label that is not an id is not sent (the list falls back to the folder).
        assert_eq!(q(ListQuery { label_id: Some("a/b".into()), ..ListQuery::default() }, None), "folder=inbox&limit=30");
        let search = ListQuery { search: Some("  from:alice rapport ".into()), folder: "sent".into(), ..ListQuery::default() };
        assert_eq!(q(search, None), "folder=all&search=from:alice rapport&limit=30", "a search covers every folder");
        assert_eq!(q(ListQuery { search: Some("  ".into()), ..ListQuery::default() }, None), "folder=inbox&limit=30", "a blank search is no search");
    }

    #[test]
    fn labels_counters_and_drafts_parse() {
        let labels: LabelList = serde_json::from_str(r#"{"labels":[{"id":"a","name":"Zèbre","is_system":false},{"id":"b","name":null},{"id":"c","name":"INBOX","is_system":true}]}"#).unwrap();
        assert_eq!(labels.labels.len(), 3);
        assert!(labels.labels[2].is_system);
        let counts: Counts = serde_json::from_str(r#"{"unread":{"inbox":4,"spam":-2},"total":{"inbox":9}}"#).unwrap();
        assert_eq!((counts.unread_in("inbox"), counts.unread_in("spam"), counts.unread_in("sent")), (4, 0, 0));
        let none: Counts = serde_json::from_str(r#"{"unread":null}"#).unwrap();
        assert_eq!(none.unread_in("inbox"), 0);
        let drafts: DraftList = serde_json::from_str(
            r#"{"drafts":[{"id":"d1","to_addresses":[{"name":"Léa","email":"lea@x.org"}],"cc_addresses":null,"subject":"Hello","body_html":"<p>Salut</p>","reply_to_id":"m9","updated_at":"2026-10-19T08:00:00Z","attachments":[]}]}"#,
        )
        .unwrap();
        let row = drafts.drafts[0].as_row();
        assert_eq!((row.id.as_str(), row.subject.as_str(), row.snippet.as_str()), ("d1", "Hello", "Salut"));
        assert_eq!(row.last_sender_name, "Brouillon : Léa");
        assert_eq!(row.last_sender_email, "lea@x.org");
        assert_eq!(drafts.drafts[0].reply_to_id.as_deref(), Some("m9"));
        assert!(drafts.drafts[0].cc.is_empty());
    }

    #[test]
    fn marking_read_posts_is_read_true_to_the_conversation() {
        let req = read_request("bd6b3e64-9e72-4685-b5eb-72a571737940", true);
        assert_eq!(req.method, kubuno_mobile_account::Method::POST);
        assert_eq!(req.path, "/api/v1/mail/threads/bd6b3e64-9e72-4685-b5eb-72a571737940/read");
        assert!(req.authenticated && req.query.is_empty() && req.idempotency_key.is_none());
        let debug = format!("{:?}", req.body);
        assert!(debug.contains("is_read") && debug.contains("true"), "{debug}");
        let answer: ReadAnswer = serde_json::from_str(r#"{"unread_count":0}"#).unwrap();
        assert_eq!(answer.unread_count, 0);
        let odd: ReadAnswer = serde_json::from_str(r#"{"unread_count":null}"#).unwrap();
        assert_eq!(odd.unread_count, 0);
    }
}
