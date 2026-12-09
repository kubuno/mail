//! Kubuno Mail for mobile - the app, portable (no OS, no window system).
//!
//! The app is a set of `.kbview` screens (`views/`, edited in Visual Studio like every Kubuno view) rendered by the
//! shared Kubuno mobile renderer (`kubuno-mobile-render`, core repository). The account comes from the core: the
//! shared sign-in screens (`kubuno-mobile-signin`) and the session (`kubuno-mobile-account`). The Android and iOS
//! entry points (`../android`, `../ios`) hand [`APP`] to the shared shell of their OS.
//!
//! This module is the view-model: it holds the app state on the UI thread, runs the real Mail server calls off it
//! ([`net`]), and publishes the state to the data-bound screens. What it does: sign in (or restore the session), list
//! the inbox's conversations (newest first, older ones on demand, unread ones in bold, starred ones with a star), open
//! one to read its messages (sender, date, recipients and the text of the body; rich HTML rendering is a known hard
//! part and not attempted, the text of an HTML message is read instead) - which marks it read on the server -, and
//! write a new plain-text message to one or more addresses and send it. Reply, forward, attachments, drafts, rich
//! text, archive, delete, star, mark unread, the other folders, labels, search, settings and attachment download are
//! still to be ported.
// Clippy on the Android target wrongly reports the (already `const`) thread-local initializers as non-const.
#![allow(clippy::missing_const_for_thread_local)]

mod actions;
mod attach;
mod cache;
mod sync;
mod compose;
mod folders;
mod net;
mod platform;
mod preview;
mod reply;
mod search;
mod selection;
mod text;
#[cfg(test)]
mod testing;
mod time;

use std::cell::RefCell;

pub use sync::{deep_link_thread, set_notify_hook, sync_tick, Notification};
pub use attach::{set_picker, set_save_hook, PickedFile, Reader as FileReader};
pub use preview::{preview_scene, SCENES as PREVIEW_SCENES};

use kubuno_mobile_account::{platform_store, spawn, ApiClient, ApiError, ErrorClass, Session};
use kubuno_mobile_render::{input_blur, input_focus, input_set_value, input_value, post_ui, set_data, App, Scope, TapEvent};

use compose::Draft;
use reply::Kind;
use folders::Folder;
use net::{Address, Counts, DraftRecord, Label, MailAccount, MailMessage, ThreadDetail, ThreadPage, ThreadSummary};

/// The `inbox.kbview` screen: the conversation list.
pub const INBOX: &str = include_str!("views/inbox.kbview");
/// The `compose.kbview` screen.
pub const COMPOSE: &str = include_str!("views/compose.kbview");
/// The `search.kbview` screen.
pub const SEARCH: &str = include_str!("views/search.kbview");
/// The `settings.kbview` screen: the account (and the sign-out).
pub const SETTINGS: &str = include_str!("views/settings.kbview");
/// The `thread.kbview` screen: an opened conversation.
pub const THREAD: &str = include_str!("views/thread.kbview");
/// The `menu.kbview` screen: the folders and labels.
pub const MENU: &str = include_str!("views/menu.kbview");
/// The `confirm.kbview` screen: the confirmation of a delete.
pub const CONFIRM: &str = include_str!("views/confirm.kbview");
/// The `thread_menu.kbview` screen: the less frequent actions on a conversation.
pub const THREAD_MENU: &str = include_str!("views/thread_menu.kbview");
/// The `move.kbview` screen: where to move conversations to.
pub const MOVE: &str = include_str!("views/move.kbview");
/// The `labels.kbview` screen: the labels of conversations.
pub const LABELS: &str = include_str!("views/labels.kbview");

/// Where each wired screen sits in [`VIEWS`].
const IDX_INBOX: usize = 0;
const IDX_SEARCH: usize = 2;
const IDX_COMPOSE: usize = 1;
const IDX_SETTINGS: usize = 3;
const IDX_THREAD: usize = 4;
const IDX_MENU: usize = 5;
const IDX_CONFIRM: usize = 6;
const IDX_THREAD_MENU: usize = 7;
const IDX_MOVE: usize = 8;
const IDX_LABELS: usize = 9;
/// Where the shared sign-in screens start in [`VIEWS`].
const SIGNIN_FIRST: usize = 10;

/// Every screen: the app's own (the inbox first; the screens not wired yet stay for the next passes), then the shared
/// sign-in screens of the core.
pub const VIEWS: &[&str] = &[
    INBOX,
    COMPOSE,
    SEARCH,
    SETTINGS,
    THREAD,
    MENU,
    CONFIRM,
    THREAD_MENU,
    MOVE,
    LABELS,
    kubuno_mobile_signin::SERVER,
    kubuno_mobile_signin::LOGIN,
    kubuno_mobile_signin::TOTP,
];

/// The most conversations the list keeps (older ones are not offered): the list holds what is on screen, no more.
const MAX_THREADS: usize = 300;

/// The most messages of one conversation the reader lays out (the newest ones); older ones are announced, not shown.
const MAX_MESSAGES: usize = 30;

/// The most correspondents one recipient line names before it says how many more there are.
const MAX_RECIPIENTS_SHOWN: usize = 4;

/// The `x:Name`s of the compose screen's three fields (`compose.kbview`); the app reads what was typed by them.
const FIELD_TO: &str = "compose_to";
const FIELD_CC: &str = "compose_cc";
const FIELD_BCC: &str = "compose_bcc";
const FIELD_SUBJECT: &str = "compose_subject";
const FIELD_BODY: &str = "compose_body";

/// How much of the quoted message the compose screen shows.
const QUOTE_PREVIEW_CHARS: usize = 500;

/// The "From" line of the compose screen: the account the message leaves from, and that it can be changed when the user
/// has several.
fn sender_line(s: &State, sender: &Sender) -> String {
    let others = s.accounts.iter().filter(|a| a.is_active).count();
    if others > 1 {
        format!("De : {} (changer)", sender.email)
    } else {
        format!("De : {}", sender.email)
    }
}

/// How much of the message typed so far the compose screen reads back under the fields (the end of it: that is where
/// the typing is).
const PREVIEW_MAX_CHARS: usize = 600;

/// The colours the data gives the screens (`ForeColor` / `BackColor` bindings).
const DATE_UNREAD: &str = "#1A73E8";
const DATE_READ: &str = "#80868B";
/// An unread row is white; a read one is the web's pale blue-grey.
const ROW_UNREAD: &str = "#FFFFFF";
const ROW_READ: &str = "#F2F6FC";
const SEND_READY: &str = "#1A73E8";
const SEND_BUSY: &str = "#A8C7FA";
const NOTICE_ERROR: &str = "#D93025";
const NOTICE_INFO: &str = "#5F6368";

/// The avatar colours, one per sender (the web's ten, in the same order).
const AVATAR_COLORS: [&str; 10] =
    ["#1A73E8", "#D93025", "#188038", "#E37400", "#8430CE", "#007B83", "#E52592", "#185ABC", "#137333", "#C5221F"];

/// Which full-screen view is shown; the whole-screen navigation is the app's state machine (data bindings fill each
/// screen's dynamic text and lists).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Screen {
    SignIn,
    /// The conversation list.
    Inbox,
    /// An opened conversation.
    Thread,
    /// A new message being written.
    Compose,
    /// The account (and the sign-out).
    Account,
    /// The folders and labels.
    Menu,
    /// The search field and its results.
    Search,
    /// The confirmation of a delete.
    Confirm,
    /// The sheets over the reader or the list: more actions, move to, labels.
    ThreadMenu,
    MoveSheet,
    LabelSheet,
}

/// A message as the reader shows it: everything but the date is prepared once, when the conversation arrives, so a
/// repaint never parses a body again and the raw HTML is not kept.
#[derive(Clone, Debug, PartialEq)]
struct MessageView {
    sender: String,
    /// The sender's address, shown under a name; empty when the sender has no name (the address is then the name).
    address: String,
    initials: String,
    /// The colour of the sender's avatar.
    avatar_bg: &'static str,
    recipients: String,
    /// The message's date, ISO-8601, formatted at publish time (it depends on "now").
    date: String,
    body: String,
}

/// What the reader holds of the conversation being opened.
#[derive(Clone, Debug, PartialEq)]
enum Reader {
    Loading,
    Failed,
    /// The newest messages (at most [`MAX_MESSAGES`], oldest first) and how many older ones are not shown.
    Loaded { messages: Vec<MessageView>, hidden: usize },
}

/// The account new messages leave from.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Sender {
    id: String,
    email: String,
}

/// A send that was started: the key it was sent under and what was sent, so that trying again the same message (after
/// a failure, or a lost answer) uses the same key and can never be delivered twice, while a changed message is a new
/// send under a new key.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Attempt {
    key: String,
    draft: Draft,
    sender_id: String,
    /// What surrounds the text (the message answered, the quote): a changed quote is another message.
    context: compose::Context,
}

/// The compose screen's state (what is typed lives in the engine's fields, read by name when sending).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Compose {
    /// How the screen was opened (new message, reply, reply to all, forward, draft) and the screen it goes back to.
    kind: Kind,
    back: Screen,
    /// The quoted message of a reply / forward: shown under the fields, appended to the body on send. Empty: none.
    quote_text: String,
    quote_html: String,
    /// The message answered.
    reply_to_id: Option<String>,
    /// Cc and Bcc are shown.
    show_cc: bool,
    /// The draft this message was written from (saved on the server), if any.
    draft_id: Option<String>,
    /// The files added to the message (read when it is sent).
    files: Vec<attach::PickedFile>,
    /// A draft save is on its way.
    saving: bool,
    /// The line under the fields (what is missing, the send in progress, why it failed), and whether it is an error.
    notice: String,
    notice_is_error: bool,
    /// A message is on its way: the send button waits.
    sending: bool,
    /// The send in progress or the one that failed, kept for a retry.
    attempt: Option<Attempt>,
    /// The end of the message typed so far, read back under the fields.
    body_preview: String,
}

impl Compose {
    const fn new() -> Self {
        Compose {
            kind: Kind::New,
            back: Screen::Inbox,
            quote_text: String::new(),
            quote_html: String::new(),
            reply_to_id: None,
            show_cc: false,
            draft_id: None,
            files: Vec::new(),
            saving: false,
            notice: String::new(),
            notice_is_error: false,
            sending: false,
            attempt: None,
            body_preview: String::new(),
        }
    }
}

/// The app state, on the UI thread (the shell runs `setup`, the events and the rendering on one thread). Every change
/// is published to the renderer's data context with [`publish`]; background calls post their results back here.
struct State {
    screen: Screen,
    session: Option<Session>,
    account_label: String,
    account_email: String,
    account_username: String,
    account_server: String,

    /// The place the list shows.
    folder: Folder,
    /// The user's labels and the unread counters (menu), once the server has said.
    labels: Vec<Label>,
    counts: Option<Counts>,
    /// The drafts behind the list while it shows the drafts (the rows are in `threads`).
    drafts: Vec<DraftRecord>,
    /// The folder's conversations loaded so far, newest first.
    threads: Vec<ThreadSummary>,
    /// The conversations selected in the list (their ids), and the delete that waits for a yes.
    selection: Vec<String>,
    /// The list is in selection mode (taps tick rows).
    selecting: bool,
    confirm: Option<actions::Confirm>,
    /// The screen a sheet goes back to.
    sheet_back: Screen,
    /// Whether the server has conversations older than the last one loaded, and the cursor that asks for them.
    has_more: bool,
    cursor: Option<String>,
    /// The loading / empty / error line above the list.
    status: String,
    /// Bumped on every (re)load of the list, so a late answer for a list already replaced is ignored.
    list_gen: u64,
    /// An older page is being fetched / the last attempt to fetch one failed (shown in the list's footer).
    loading_more: bool,
    more_failed: bool,

    /// The conversation being read, its messages, and the generation guarding their fetch.
    open: Option<ThreadSummary>,
    reader: Reader,
    reader_gen: u64,

    /// The account a new message leaves from, once the server has said which (`GET /accounts`); `sender_checked` is
    /// true once it answered (so a missing sender then means the user has no active account).
    sender: Option<Sender>,
    /// The user's mail accounts (the sender is one of them; the compose screen can switch) and the raw messages of the
    /// conversation being read (a reply or a forward quotes the last one).
    accounts: Vec<MailAccount>,
    thread_msgs: Vec<MailMessage>,
    /// The line under the attachments of the reader (downloading, saved, failed).
    att_status: String,
    search: search::Search,
    /// The ids of the inbox's unread conversations the last sync saw (none: no sync yet, so nothing is announced).
    synced_unread: Option<Vec<String>>,
    /// When the app last ran a sync tick (see [`sync::tick_if_due`]).
    last_tick: Option<std::time::Instant>,
    sender_checked: bool,
    sender_loading: bool,
    /// Bumped when the account changes, so a late answer for another account's list is ignored.
    sender_gen: u64,
    /// The compose screen.
    compose: Compose,
    /// A one-time confirmation above the list ("Message envoyé."), until the user moves on.
    flash: String,
}

impl State {
    const fn new() -> Self {
        State {
            screen: Screen::SignIn,
            session: None,
            account_label: String::new(),
            account_email: String::new(),
            account_username: String::new(),
            account_server: String::new(),
            folder: Folder::Inbox,
            labels: Vec::new(),
            counts: None,
            drafts: Vec::new(),
            threads: Vec::new(),
            selection: Vec::new(),
            selecting: false,
            confirm: None,
            sheet_back: Screen::Inbox,
            has_more: false,
            cursor: None,
            status: String::new(),
            list_gen: 0,
            loading_more: false,
            more_failed: false,
            open: None,
            reader: Reader::Loading,
            reader_gen: 0,
            sender: None,
            accounts: Vec::new(),
            thread_msgs: Vec::new(),
            att_status: String::new(),
            search: search::Search::new(),
            synced_unread: None,
            last_tick: None,
            sender_checked: false,
            sender_loading: false,
            sender_gen: 0,
            compose: Compose::new(),
            flash: String::new(),
        }
    }

    /// Whether the footer offers older conversations.
    fn can_load_more(&self) -> bool {
        self.has_more && self.cursor.is_some() && self.threads.len() < MAX_THREADS
    }
}

thread_local! {
    static STATE: RefCell<State> = const { RefCell::new(State::new()) };
}

fn screen() -> Screen {
    STATE.with(|s| s.borrow().screen)
}

/// The authenticated API client of the current session, if signed in (cheap to clone, `Send`, moved into a worker).
fn api() -> Option<ApiClient> {
    STATE.with(|s| s.borrow().session.as_ref().map(|x| x.api.clone()))
}

/// Whether a transport error means the session is over (the refresh token was rejected): the user must sign in again.
/// Any other failure (offline, a server hiccup) leaves the session intact.
fn session_expired(e: &ApiError) -> bool {
    e.class() == ErrorClass::SessionExpired
}

/// The server's host (`dev.kubuno.com`), without its scheme, for the account screen.
fn host_of(server: &str) -> String {
    server.split_once("://").map_or(server.to_string(), |(_, h)| h.to_string())
}

// ── What the screens bind to ──────────────────────────────────────────────────────────────────────────────────────

/// "Now" and the phone's zone, for the dates (a parameter of the pure scope builder, so it is unit-tested).
#[derive(Clone, Copy, Debug)]
struct Clock {
    now: i64,
    offset: i64,
}

impl Clock {
    fn current() -> Self {
        let now = time::now_epoch();
        Clock { now, offset: time::local_offset_secs(now) }
    }
}

/// The correspondent a conversation row is shown under: the last sender, with the message count of a long thread.
fn row_sender(t: &ThreadSummary) -> String {
    let who = text::display_name(&t.last_sender_name, &t.last_sender_email);
    if t.message_count > 1 {
        format!("{who} ({})", t.message_count)
    } else {
        who
    }
}

/// The text of a flag a view tests with `Visible="{Bind …}"`: `1` when on, empty when off (the renderer drops an element
/// whose flag is empty, `false`, `0`, `no` or `off`, or absent).
fn flag(on: bool) -> &'static str {
    if on {
        "1"
    } else {
        ""
    }
}

/// The colour of the avatar of a sender, one of ten by a hash of the name shown (the web's `avatarColor`: the same
/// hash over the UTF-16 units of the name, so a sender has the same colour here as in the web app).
fn avatar_color(display: &str) -> &'static str {
    let mut hash: i32 = 0;
    for unit in display.encode_utf16() {
        hash = hash.wrapping_mul(31).wrapping_add(i32::from(unit));
    }
    AVATAR_COLORS[(hash.unsigned_abs() as usize) % AVATAR_COLORS.len()]
}

/// One row of the conversation list. The conditional parts are flags (`unread`, `read`, `flagged`, `has_attachments`)
/// the view shows or drops with `Visible`, and the colours (`avatar_bg`, `row_bg`, `date_color`) are bound too.
fn thread_row(t: &ThreadSummary, clock: Clock, selected: bool) -> Scope {
    let subject = text::one_line(&t.subject);
    let initials_of = if t.last_sender_name.trim().is_empty() { &t.last_sender_email } else { &t.last_sender_name };
    // A draft row is labelled "Brouillon : <recipient>": the avatar is the recipient's.
    let initials_of = initials_of.strip_prefix("Brouillon : ").filter(|r| !r.starts_with('(')).unwrap_or(initials_of);
    let unread = t.is_unread();
    Scope::new()
        .set("initials", text::initials(initials_of))
        .set("avatar_bg", avatar_color(initials_of))
        .set("sender", row_sender(t))
        .set("subject", if subject.is_empty() { "(sans objet)".to_string() } else { subject })
        .set("snippet", text::truncate_chars(&text::clean_preview(&t.snippet), 140))
        .set("date", time::fmt_row_date(&t.last_message_at, clock.now, clock.offset))
        .set("date_color", if unread { DATE_UNREAD } else { DATE_READ })
        .set("row_bg", if selected { selection::ROW_SELECTED } else if unread { ROW_UNREAD } else { ROW_READ })
        .set("selected", flag(selected))
        .set("unselected", flag(!selected))
        .set("unread", flag(unread))
        .set("read", flag(!unread))
        .set("flagged", flag(t.is_starred))
        .set("has_attachments", flag(t.has_attachments))
}

/// The recipient line of a message: `À : Camille, bob@x.org`, with the first few names then a count.
fn recipients_line(m: &MailMessage) -> String {
    fn names(list: &[Address]) -> String {
        let mut parts: Vec<String> = list.iter().take(MAX_RECIPIENTS_SHOWN).map(Address::display).collect();
        if list.len() > MAX_RECIPIENTS_SHOWN {
            parts.push(format!("+{} autres", list.len() - MAX_RECIPIENTS_SHOWN));
        }
        parts.join(", ")
    }
    match (m.to.is_empty(), m.cc.is_empty()) {
        (true, true) => "À : (aucun destinataire visible)".to_string(),
        (false, true) => format!("À : {}", names(&m.to)),
        (true, false) => format!("Cc : {}", names(&m.cc)),
        (false, false) => format!("À : {} - Cc : {}", names(&m.to), names(&m.cc)),
    }
}

impl MessageView {
    /// Prepare a message for the reader: the sender, the recipients and the text of the body, with the attachments
    /// listed after it (their names and sizes; downloading them is not wired).
    fn from_message(m: &MailMessage) -> Self {
        let has_name = !m.from_name.trim().is_empty();
        let mut body = text::body_text(m.body_text.as_deref(), m.body_html.as_deref());
        if body.is_empty() && m.attachments.is_empty() {
            body = "(Message sans contenu)".to_string();
        }
        MessageView {
            sender: text::display_name(&m.from_name, &m.from_email),
            address: if has_name { text::one_line(&m.from_email) } else { String::new() },
            initials: text::initials(if has_name { &m.from_name } else { &m.from_email }),
            avatar_bg: avatar_color(if has_name { &m.from_name } else { &m.from_email }),
            recipients: recipients_line(m),
            date: m.date().to_string(),
            body,
        }
    }
}

/// The attachments of the messages the reader shows, flat: `(message id, index in the message, attachment)`.
fn attachment_targets(s: &State) -> Vec<(String, usize, &net::Attachment)> {
    let hidden = s.thread_msgs.len().saturating_sub(MAX_MESSAGES);
    s.thread_msgs[hidden..].iter().flat_map(|m| m.attachments.iter().enumerate().map(move |(i, a)| (m.id.clone(), i, a))).collect()
}

/// The reader's attachment rows: the file's name and its size and type.
fn attachment_rows(s: &State) -> Vec<Scope> {
    attachment_targets(s)
        .into_iter()
        .map(|(_, _, a)| {
            let name = text::one_line(&a.name);
            let info = [text::fmt_size(a.size), text::one_line(&a.mime)].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ");
            Scope::new().set("att_name", if name.is_empty() { "sans nom".to_string() } else { name }).set("att_info", info)
        })
        .collect()
}

/// A tap on an attachment of the reader: it is downloaded, then handed to the shell's saver.
fn open_attachment(item: Option<usize>) {
    let Some(item) = item else { return };
    let Some(api) = api() else { return };
    let Some((id, index, name, mime)) = STATE.with(|s| {
        let s = s.borrow();
        attachment_targets(&s).get(item).map(|(id, i, a)| (id.clone(), *i, text::one_line(&a.name), a.mime.clone()))
    }) else {
        return;
    };
    let name = if name.is_empty() { "piece-jointe".to_string() } else { name };
    STATE.with(|s| s.borrow_mut().att_status = format!("Téléchargement de « {name} »…"));
    publish();
    spawn(async move {
        let result = net::download_attachment(&api, &id, index).await;
        post_ui(move || {
            let line = match result {
                Ok(bytes) => attach::save(&name, &mime, &bytes),
                Err(e) => match e.class() {
                    ErrorClass::Transient => "Pas de connexion : la pièce jointe n'a pas été téléchargée.".to_string(),
                    _ => "Impossible de télécharger la pièce jointe.".to_string(),
                },
            };
            STATE.with(|s| s.borrow_mut().att_status = line);
            publish();
        });
    });
}

/// The "Joindre un fichier" button: the shell's picker opens, and calls [`add_attachments`] with the files.
fn pick_file() {
    if !attach::open_picker() {
        set_notice("Le choix de fichiers n'est pas encore disponible dans cette version.", true);
    }
}

/// The files the user picked, to attach to the message being written (called by the shell, on the UI thread). A file is
/// left out, and the notice says so, when the message would exceed the count or the weight the module accepts.
pub fn add_attachments(files: Vec<PickedFile>) {
    let mut refused = String::new();
    STATE.with(|s| {
        let c = &mut s.borrow_mut().compose;
        for f in files {
            let total: u64 = c.files.iter().map(|x| x.size).sum();
            if c.files.len() >= attach::MAX_FILES {
                refused = format!("Pas plus de {} fichiers par message.", attach::MAX_FILES);
            } else if total + f.size > attach::MAX_TOTAL_BYTES {
                refused = format!("« {} » dépasse la taille maximale des pièces jointes ({} Mo).", text::one_line(&f.name), attach::MAX_TOTAL_BYTES / 1_048_576);
            } else {
                c.files.push(f);
            }
        }
    });
    if refused.is_empty() {
        publish();
    } else {
        set_notice(&refused, true);
    }
}

/// The cross of an attached file: it leaves the message.
fn remove_file(item: Option<usize>) {
    STATE.with(|s| {
        let c = &mut s.borrow_mut().compose;
        if let Some(i) = item.filter(|i| *i < c.files.len()) {
            c.files.remove(i);
        }
    });
    publish();
}

/// The messages the reader shows (the newest [`MAX_MESSAGES`]) and how many older ones are left out.
fn reader_from(messages: &[MailMessage]) -> Reader {
    let hidden = messages.len().saturating_sub(MAX_MESSAGES);
    Reader::Loaded { messages: messages[hidden..].iter().map(MessageView::from_message).collect(), hidden }
}

/// The footer line under the list: the way to older conversations, or what is happening with them.
fn footer_text(s: &State) -> String {
    if s.loading_more {
        "Chargement…".to_string()
    } else if s.more_failed {
        "Impossible de charger la suite. Touchez pour réessayer.".to_string()
    } else if s.can_load_more() {
        "Charger d'autres conversations".to_string()
    } else if s.has_more {
        "Les conversations plus anciennes ne sont pas affichées.".to_string()
    } else {
        String::new()
    }
}

/// The colours of the active place and of the others.
const NAV_ACTIVE: &str = "#1A73E8";
const NAV_IDLE: &str = "#5F6368";
const MENU_ACTIVE_BG: &str = "#E8F0FE";
const MENU_IDLE_BG: &str = "#FFFFFF";

/// The `x:Name` of a place's row in the bottom bar and the menu (`folder_inbox`...), the key of its bound data.
fn folder_key(f: &Folder) -> &'static str {
    match f {
        Folder::Inbox => "inbox",
        Folder::Starred => "starred",
        Folder::Sent => "sent",
        Folder::Drafts => "drafts",
        Folder::Archive => "archive",
        Folder::Spam => "spam",
        Folder::Trash => "trash",
        Folder::All => "all",
        Folder::Label { .. } => "label",
    }
}

/// The place a `folder_<key>` element names.
fn folder_of_name(name: &str) -> Option<Folder> {
    folders::MENU.iter().find(|f| format!("folder_{}", folder_key(f)) == name).cloned()
}

/// The data of the bottom bar and the folder menu, and of the sheets.
trait NavScope {
    fn scope_nav(self, s: &State) -> Self;
    fn with_sheets(self, s: &State) -> Self;
}

impl NavScope for Scope {
    fn scope_nav(mut self, s: &State) -> Self {
        for f in &folders::MENU {
            let key = folder_key(f);
            let active = *f == s.folder;
            let unread = f.server_folder().zip(s.counts.as_ref()).map_or(0, |(name, c)| c.unread_in(name));
            self = self
                .set(format!("tab_{key}"), if active { NAV_ACTIVE } else { NAV_IDLE })
                .set(format!("tab_on_{key}"), flag(active))
                .set(format!("tab_off_{key}"), flag(!active))
                .set(format!("menu_bg_{key}"), if active { MENU_ACTIVE_BG } else { MENU_IDLE_BG })
                .set(format!("menu_has_unread_{key}"), flag(unread > 0 && *f != Folder::All))
                .set(format!("menu_unread_{key}"), if unread > 99 { "99+".to_string() } else { unread.to_string() });
        }
        let labels = s
            .labels
            .iter()
            .map(|l| {
                let active = matches!(&s.folder, Folder::Label { id, .. } if *id == l.id);
                Scope::new()
                    .set("label_name", text::truncate_chars(&text::one_line(&l.name), 60))
                    .set("label_bg", if active { MENU_ACTIVE_BG } else { MENU_IDLE_BG })
            })
            .collect();
        self.set("menu_has_labels", flag(!s.labels.is_empty())).list("menu_labels", labels)
    }

    fn with_sheets(self, s: &State) -> Self {
        actions::sheet_scope(s, self)
    }
}

/// The data the screens bind to, built from the state (pure, so it is unit-tested).
fn build_scope(s: &State, clock: Clock) -> Scope {
    search::scope(s, clock, build_base(s, clock))
}

fn build_base(s: &State, clock: Clock) -> Scope {
    let (thread_status, messages) = match &s.reader {
        Reader::Loading => ("Chargement…".to_string(), Vec::new()),
        Reader::Failed => ("Impossible d'ouvrir la conversation. Touchez pour réessayer.".to_string(), Vec::new()),
        Reader::Loaded { messages, hidden } => {
            let status = match *hidden {
                0 => String::new(),
                1 => "1 message plus ancien n'est pas affiché.".to_string(),
                n => format!("{n} messages plus anciens ne sont pas affichés."),
            };
            let rows = messages
                .iter()
                .map(|m| {
                    Scope::new()
                        .set("initials", m.initials.clone())
                        .set("avatar_bg", m.avatar_bg)
                        .set("sender", m.sender.clone())
                        .set("address", m.address.clone())
                        .set("date", time::fmt_message_date(&m.date, clock.now, clock.offset))
                        .set("recipients", m.recipients.clone())
                        .set("body", m.body.clone())
                })
                .collect();
            (status, rows)
        }
    };
    // The title is the opened conversation's subject (the web shows the thread's, not a message's).
    let subject = s.open.as_ref().map(|t| text::one_line(&t.subject)).unwrap_or_default();
    let footer = footer_text(s);

    Scope::new()
        .set("title", s.folder.title())
        .set("initials", text::initials(&s.account_label))
        .set("has_status", flag(!s.status.is_empty()))
        .set("status", s.status.clone())
        .set("has_flash", flag(!s.flash.is_empty()))
        .set("flash", s.flash.clone())
        .set("has_footer", flag(!footer.is_empty()))
        .set("footer", footer)
        .list("threads", s.threads.iter().map(|t| thread_row(t, clock, selection::is_selected(s, &t.id))).collect())
        // The selection bar replaces the list's bar while ticking.
        .set("bar_normal", flag(!selection::active(s)))
        .set("bar_select", flag(selection::active(s)))
        .set("can_select", flag(true))
        .set("select_mail_actions", flag(!s.folder.is_drafts()))
        .set("select_count", selection::count_text(s.selection.len()))
        .set("select_has_unread", flag(s.threads.iter().any(|t| selection::is_selected(s, &t.id) && t.unread_count > 0)))
        .set("select_all_read", flag(!s.folder.is_drafts() && !s.threads.iter().any(|t| selection::is_selected(s, &t.id) && t.unread_count > 0)))
        .set("fab", flag(!selection::active(s)))
        .set("thread_subject", if subject.is_empty() && s.open.is_some() { "(sans objet)".to_string() } else { subject })
        .set("thread_flagged", flag(s.open.as_ref().is_some_and(|t| t.is_starred)))
        .set("thread_unflagged", flag(s.open.as_ref().is_some_and(|t| !t.is_starred)))
        .set("thread_has_status", flag(!thread_status.is_empty()))
        .set("thread_status", thread_status)
        .set("has_att_status", flag(!s.att_status.is_empty()))
        .set("att_status", s.att_status.clone())
        .set("has_attachments_list", flag(!attachment_rows(s).is_empty()))
        .list("attachments", attachment_rows(s))
        .set("compose_has_files", flag(!s.compose.files.is_empty()))
        .list("compose_files", s.compose.files.iter().map(|f| Scope::new().set("file_name", f.name.clone()).set("file_size", text::fmt_size(i64::try_from(f.size).unwrap_or(i64::MAX)))).collect::<Vec<_>>())
        .list("messages", messages)
        // The bottom bar, the folder menu and the labels.
        .scope_nav(s)
        .with_sheets(s)
        // Compose.
        .set("compose_title", s.compose.kind.title())
        .set("compose_has_cc", flag(s.compose.show_cc))
        .set("compose_cc_label", if s.compose.show_cc { "Masquer Cc/Cci" } else { "Cc/Cci" })
        .set("compose_has_quote", flag(!s.compose.quote_text.is_empty()))
        .set("compose_quote", text::truncate_chars(&s.compose.quote_text, QUOTE_PREVIEW_CHARS))
        .set("compose_has_from", flag(s.sender.is_some()))
        .set("compose_from", s.sender.as_ref().map(|x| sender_line(s, x)).unwrap_or_default())
        .set("compose_has_status", flag(!s.compose.notice.is_empty()))
        .set("compose_status", s.compose.notice.clone())
        .set("compose_status_color", if s.compose.notice_is_error { NOTICE_ERROR } else { NOTICE_INFO })
        .set("compose_send_bg", if s.compose.sending { SEND_BUSY } else { SEND_READY })
        .set("compose_has_preview", flag(!s.compose.body_preview.is_empty()))
        .set("compose_body_preview", s.compose.body_preview.clone())
        // Account.
        .set("account_name", s.account_label.clone())
        .set("account_email", s.account_email.clone())
        .set("account_username", s.account_username.clone())
        .set("account_server", s.account_server.clone())
        .set("has_mail_accounts", flag(!s.accounts.is_empty()))
        .list("mail_accounts", account_rows(s))
        .set("app_version", format!("Kubuno Mail {}", env!("CARGO_PKG_VERSION")))
}

/// Publish the app state to the views (`{Bind …}` / `Repeater`). While signing in, the shared sign-in publishes its
/// own data instead.
fn publish() {
    if screen() == Screen::SignIn {
        return;
    }
    let clock = Clock::current();
    let scope = STATE.with(|s| build_scope(&s.borrow(), clock));
    set_data(scope);
}

/// The index into [`VIEWS`] the current screen maps to (the shell renders this).
fn view_index() -> usize {
    STATE.with(|s| match s.borrow().screen {
        Screen::SignIn => SIGNIN_FIRST + kubuno_mobile_signin::view_index(),
        Screen::Inbox => IDX_INBOX,
        Screen::Thread => IDX_THREAD,
        Screen::Compose => IDX_COMPOSE,
        Screen::Account => IDX_SETTINGS,
        Screen::Menu => IDX_MENU,
        Screen::Search => IDX_SEARCH,
        Screen::Confirm => IDX_CONFIRM,
        Screen::ThreadMenu => IDX_THREAD_MENU,
        Screen::MoveSheet => IDX_MOVE,
        Screen::LabelSheet => IDX_LABELS,
    })
}

/// Handle an event of the view on screen. While signing in, the shared sign-in handles it; otherwise this is the
/// app's whole interaction: opening a conversation by the row tapped (`ev.item` is the row of the list's repeater),
/// going back, reloading, loading older conversations, writing and sending a message, the account and signing out.
fn on_event(ev: &TapEvent) {
    if screen() == Screen::SignIn {
        kubuno_mobile_signin::handle(ev);
        return;
    }
    sync::tick_if_due();
    match ev.handler.as_str() {
        "select_row" => selection::long_press(ev.item),
        "open_thread" => {
            if STATE.with(|s| selection::active(&s.borrow())) {
                selection::toggle(ev.item);
            } else {
                open_thread(ev.item);
            }
        }
        "select_mode" => selection::enter(),
        "cancel_select" => selection::exit(),
        "select_all" => selection::toggle_all(),
        "bulk_archive" => selection::archive(),
        "bulk_trash" => selection::trash(),
        "bulk_read" => selection::read_toggle(),
        "bulk_more" => selection::more(),
        "close_thread" => close_thread(),
        "retry_thread" => retry_thread(),
        "refresh" => refresh(),
        "load_more" => load_more(),
        "go_folder" => {
            if let Some(f) = ev.name.as_deref().and_then(folder_of_name) {
                go_folder(f);
            }
        }
        "open_label" => open_label(ev.item),
        "toggle_star" => actions::toggle_star_open(),
        "archive_thread" => actions::archive_open(),
        "trash_thread" => actions::trash_open(),
        "unread_thread" => actions::unread_open(),
        "thread_menu" => actions::open_thread_menu(),
        "close_sheet" => actions::close_sheet(),
        "sheet_star" => actions::sheet_star(),
        "sheet_unread" => actions::sheet_unread(),
        "sheet_spam" => actions::sheet_spam(),
        "sheet_move" => actions::open_move_sheet(),
        "sheet_labels" => actions::open_label_sheet(),
        "move_to" => actions::move_to(ev.name.as_deref()),
        "toggle_label" => actions::toggle_label(ev.item),
        "confirm_yes" => actions::confirm_trash(),
        "confirm_no" => actions::cancel_confirm(),
        "open_menu" => open_menu(),
        "close_menu" => close_menu(),
        "open_compose" => open_compose(),
        "reply_thread" => start_reply(Kind::Reply),
        "replyall_thread" => start_reply(Kind::ReplyAll),
        "forward_thread" => start_reply(Kind::Forward),
        "toggle_cc" => toggle_cc(),
        "open_search" => search::open(),
        "close_search" => search::close(),
        "search_submit" => search::submit(),
        "open_result" => search::open_result(ev.item),
        "open_attachment" => open_attachment(ev.item),
        "pick_file" => pick_file(),
        "remove_file" => remove_file(ev.item),
        "drop_quote" => drop_quote(),
        "cycle_sender" => cycle_sender(),
        "close_compose" => close_compose(),
        "compose_changed" => compose_changed(ev),
        "send_mail" => send_mail(),
        "open_account" => open_account(),
        "close_account" => close_account(),
        "sign_out" => sign_out(),
        _ => {}
    }
}

// ── The conversation list ─────────────────────────────────────────────────────────────────────────────────────────

/// The refresh button and a tap on the status line: reload the list (and let the last confirmation go).
fn refresh() {
    STATE.with(|s| s.borrow_mut().flash.clear());
    load_list();
}

/// Load the newest conversations of the current place (`GET /threads?folder=...`, or the drafts): the loading line shows
/// now (the rows already on screen stay while a reload runs); the real call runs on a worker and posts the page back,
/// which replaces the list. Called on entering the app and a place, and by the refresh button and a tap on the status
/// line.
fn load_list() {
    let Some(api) = api() else { return };
    let gen = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.list_gen = s.list_gen.wrapping_add(1);
        s.loading_more = false;
        s.more_failed = false;
        s.status = String::from(if s.threads.is_empty() { "Chargement…" } else { "Actualisation…" });
        (s.list_gen, s.folder.clone())
    });
    publish();
    let (gen, folder) = gen;
    spawn(async move {
        if folder.is_drafts() {
            let result = net::list_drafts(&api).await;
            post_ui(move || finish_drafts(gen, result));
        } else {
            let result = net::list_threads(&api, &folder.query(), None).await;
            post_ui(move || finish_load(gen, result));
        }
    });
}

/// The drafts arrived: keep them (a resume needs the whole draft) and show them as the list's rows.
fn finish_drafts(gen: u64, result: Result<Vec<DraftRecord>, ApiError>) {
    if STATE.with(|s| s.borrow().list_gen) != gen {
        return;
    }
    match result {
        Ok(drafts) => {
            let page = ThreadPage { threads: drafts.iter().map(DraftRecord::as_row).collect(), has_more: false, cursor: None };
            STATE.with(|s| s.borrow_mut().drafts = drafts);
            finish_load(gen, Ok(page));
        }
        Err(e) => finish_load(gen, Err(e)),
    }
}

fn finish_load(gen: u64, result: Result<ThreadPage, ApiError>) {
    if STATE.with(|s| s.borrow().list_gen) != gen {
        return; // the list was reloaded, or the account changed, meanwhile
    }
    let result_ok = result.is_ok();
    match result {
        Ok(page) => STATE.with(|s| {
            let mut s = s.borrow_mut();
            log::info!("KUBUNO: inbox loaded: {} conversations (more: {})", page.threads.len(), page.has_more);
            s.status = if page.threads.is_empty() { s.folder.empty_text() } else { String::new() };
            s.has_more = page.has_more && page.cursor.is_some();
            s.cursor = page.cursor;
            s.threads = page.threads;
            selection::prune(&mut s);
        }),
        Err(e) if session_expired(&e) => return begin_sign_in(),
        Err(e) => {
            log::warn!("KUBUNO: inbox listing failed: {e}");
            STATE.with(|s| s.borrow_mut().status = "Impossible de charger la liste. Touchez pour réessayer.".into());
        }
    }
    publish();
    if result_ok {
        cache::persist_inbox();
    }
}

/// Fetch the page of conversations older than the last one loaded and append it (`GET /threads?before=<cursor>`).
fn load_more() {
    let Some(api) = api() else { return };
    let started = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.loading_more || !s.can_load_more() {
            return None;
        }
        s.loading_more = true;
        s.more_failed = false;
        Some((s.cursor.clone().unwrap_or_default(), s.list_gen, s.folder.query()))
    });
    let Some((cursor, gen, query)) = started else { return };
    publish();
    spawn(async move {
        let result = net::list_threads(&api, &query, Some(&cursor)).await;
        post_ui(move || finish_more(gen, cursor, result));
    });
}

fn finish_more(gen: u64, asked: String, result: Result<ThreadPage, ApiError>) {
    if STATE.with(|s| s.borrow().list_gen) != gen {
        return; // the list was reloaded meanwhile: this page no longer follows it
    }
    match result {
        Ok(page) => STATE.with(|s| {
            let mut s = s.borrow_mut();
            log::info!("KUBUNO: older conversations loaded: {}", page.threads.len());
            s.loading_more = false;
            for t in page.threads {
                // A conversation that moved while the list was open can come back in the next page: keep one row.
                if !s.threads.iter().any(|known| known.id == t.id) {
                    s.threads.push(t);
                }
            }
            // A cursor that does not move would ask for the same page forever: stop there.
            s.has_more = page.has_more && page.cursor.as_deref().is_some_and(|c| c != asked);
            s.cursor = page.cursor;
        }),
        Err(e) if session_expired(&e) => return begin_sign_in(),
        Err(e) => {
            log::warn!("KUBUNO: older conversations failed: {e}");
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.loading_more = false;
                s.more_failed = true;
            });
        }
    }
    publish();
}

// ── The places: folders, labels, the menu ───────────────────────────────────────────────────────────────────────────

/// Show another place: the list empties (the rows were another place's) and loads, back on the list screen.
fn go_folder(folder: Folder) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.screen = Screen::Inbox;
        s.flash.clear();
        if s.folder != folder {
            s.selection.clear();
            s.selecting = false;
            s.folder = folder;
            s.threads.clear();
            s.drafts.clear();
            s.has_more = false;
            s.cursor = None;
            s.status.clear();
        }
    });
    load_list();
    load_counts();
}

/// A label of the menu was tapped (`ev.item` is its row).
fn open_label(item: Option<usize>) {
    let label = STATE.with(|s| item.and_then(|i| s.borrow().labels.get(i).cloned()));
    if let Some(label) = label {
        go_folder(Folder::of_label(&label));
    }
}

/// The menu button: the folders and labels (the labels and the counters are asked again).
fn open_menu() {
    STATE.with(|s| s.borrow_mut().screen = Screen::Menu);
    publish();
    load_labels();
    load_counts();
}

fn close_menu() {
    STATE.with(|s| s.borrow_mut().screen = Screen::Inbox);
    publish();
}

/// Ask for the user's labels (`GET /labels`).
fn load_labels() {
    let Some(api) = api() else { return };
    spawn(async move {
        let result = net::list_labels(&api).await;
        post_ui(move || match result {
            Ok(labels) => {
                STATE.with(|s| s.borrow_mut().labels = labels);
                publish();
            }
            Err(e) if session_expired(&e) => begin_sign_in(),
            Err(e) => log::warn!("KUBUNO: labels failed: {e}"),
        });
    });
}

/// Ask for the unread counters (`GET /counts`).
fn load_counts() {
    let Some(api) = api() else { return };
    spawn(async move {
        let result = net::get_counts(&api).await;
        post_ui(move || match result {
            Ok(counts) => {
                STATE.with(|s| s.borrow_mut().counts = Some(counts));
                publish();
            }
            Err(e) if session_expired(&e) => begin_sign_in(),
            Err(e) => log::warn!("KUBUNO: counts failed: {e}"),
        });
    });
}

// ── Reading a conversation ────────────────────────────────────────────────────────────────────────────────────────

/// A row of the list was tapped: show that conversation and fetch its messages (`GET /threads/{id}`).
fn open_thread(item: Option<usize>) {
    if STATE.with(|s| s.borrow().folder.is_drafts()) {
        return resume_draft(item);
    }
    let thread: Option<ThreadSummary> = STATE.with(|s| item.and_then(|i| s.borrow().threads.get(i).cloned()));
    if let Some(thread) = thread {
        open_summary(thread);
    }
}

/// Open the reader on `thread` (a row of the list or of the search results).
fn open_summary(thread: ThreadSummary) {
    log::info!("KUBUNO: conversation opened ({} messages)", thread.message_count);
    let id = thread.id.clone();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.open = Some(thread);
        s.screen = Screen::Thread;
    });
    fetch_thread(id);
}

/// A tap on the reader's error line: ask for the conversation again.
fn retry_thread() {
    if let Some(id) = STATE.with(|s| s.borrow().open.as_ref().map(|t| t.id.clone())) {
        fetch_thread(id);
    }
}

/// Start (or restart) the fetch of the open conversation's messages; the loading line shows now.
fn fetch_thread(id: String) {
    let gen = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.reader = Reader::Loading;
        s.thread_msgs.clear();
        s.att_status.clear();
        s.reader_gen = s.reader_gen.wrapping_add(1);
        s.reader_gen
    });
    // What was kept the last time shows at once, while the network catches up (and stays when it cannot).
    if let Some(kept) = cache::restore_thread(&id) {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.reader = reader_from(&kept);
            s.thread_msgs = kept;
        });
    }
    publish();
    let Some(api) = api() else { return };
    spawn(async move {
        let result = net::get_thread(&api, &id).await;
        post_ui(move || finish_thread(gen, result));
    });
}

fn finish_thread(gen: u64, result: Result<ThreadDetail, ApiError>) {
    if STATE.with(|s| s.borrow().reader_gen) != gen {
        return; // another conversation was opened (or this one closed) meanwhile
    }
    // Reading the conversation marks it read (the web does the same once it has loaded). Needs the session's client.
    let api = api();
    let mut mark_read: Option<(String, i64)> = None;
    match result {
        Ok(detail) => STATE.with(|s| {
            let mut s = s.borrow_mut();
            log::info!("KUBUNO: conversation loaded: {} messages", detail.messages.len());
            // The conversation's own subject is the fresher one when the list was a few minutes old.
            if let Some(open) = s.open.as_mut() {
                if !detail.thread.subject.trim().is_empty() {
                    open.subject = detail.thread.subject.clone();
                }
            }
            s.reader = reader_from(&detail.messages);
            s.thread_msgs = detail.messages.clone();
            cache::persist_thread(&detail.thread.id, &detail.messages);
            if api.is_some() {
                let id = s.open.as_ref().map_or_else(|| detail.thread.id.clone(), |t| t.id.clone());
                if let Some(unread) = clear_unread(&mut s, &id, detail.thread.unread_count) {
                    mark_read = Some((id, unread));
                }
            }
        }),
        Err(e) if session_expired(&e) => return begin_sign_in(),
        Err(e) => {
            log::warn!("KUBUNO: conversation failed: {e}");
            // A cached copy stays on screen; without one the reader says it failed.
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                if s.thread_msgs.is_empty() {
                    s.reader = Reader::Failed;
                }
            });
        }
    }
    publish();
    if let (Some(api), Some((id, unread))) = (api, mark_read) {
        dispatch_mark_read(api, id, unread);
    }
}

// ── Marking a conversation read ─────────────────────────────────────────────────────────────────────────────────────

/// Clear the unread mark of conversation `id` in the list and in the open conversation, at once, and return how many
/// messages were unread (the larger of what the list, the open conversation and the server's fresh count say) when
/// there was something to clear, so the server is told and a failure can bring the mark back. `None` when nothing was
/// unread: the server is not asked.
fn clear_unread(s: &mut State, id: &str, server_unread: i64) -> Option<i64> {
    let mut unread = server_unread.max(0);
    if let Some(row) = s.threads.iter_mut().find(|t| t.id == id) {
        unread = unread.max(row.unread_count);
        row.unread_count = 0;
    }
    if let Some(open) = s.open.as_mut().filter(|t| t.id == id) {
        unread = unread.max(open.unread_count);
        open.unread_count = 0;
    }
    (unread > 0).then_some(unread)
}

/// Set the unread count of conversation `id` where it is shown (the list's row and the open conversation).
fn set_unread(s: &mut State, id: &str, unread: i64) {
    if let Some(row) = s.threads.iter_mut().find(|t| t.id == id) {
        row.unread_count = unread;
    }
    if let Some(open) = s.open.as_mut().filter(|t| t.id == id) {
        open.unread_count = unread;
    }
}

/// Tell the server the conversation was read (`POST /threads/{id}/read`); the answer settles the unread count.
fn dispatch_mark_read(api: ApiClient, id: String, unread: i64) {
    spawn(async move {
        let result = net::mark_thread_read(&api, &id).await;
        post_ui(move || finish_mark_read(id, unread, result));
    });
}

/// The server's answer to a mark-read: it says how many messages are still unread (new mail may have landed meanwhile);
/// if it could not be told, the mark comes back where the user has not moved it since, so the list never claims a
/// conversation is read when the server holds it unread.
fn finish_mark_read(id: String, unread_before: i64, result: Result<i64, ApiError>) {
    match result {
        Ok(still_unread) => STATE.with(|s| set_unread(&mut s.borrow_mut(), &id, still_unread)),
        Err(e) if session_expired(&e) => return begin_sign_in(),
        Err(e) => {
            log::warn!("KUBUNO: marking the conversation read failed: {e}");
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                let cleared = s.threads.iter().find(|t| t.id == id).is_none_or(|t| t.unread_count == 0);
                if cleared {
                    set_unread(&mut s, &id, unread_before);
                }
            });
        }
    }
    publish();
}

/// Back from the opened conversation to the list it was opened from (the list is still there; nothing is reloaded).
fn close_thread() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.reader_gen = s.reader_gen.wrapping_add(1);
        s.open = None;
        s.thread_msgs.clear();
        s.reader = Reader::Loading;
        s.screen = if s.search.open { Screen::Search } else { Screen::Inbox };
    });
    publish();
}

// ── Writing and sending a message ─────────────────────────────────────────────────────────────────────────────────────

/// What the user has typed in the compose fields (the engine keeps each field's text by its `x:Name`).
fn typed_draft() -> Draft {
    Draft {
        to: input_value(FIELD_TO).unwrap_or_default(),
        cc: input_value(FIELD_CC).unwrap_or_default(),
        bcc: input_value(FIELD_BCC).unwrap_or_default(),
        subject: input_value(FIELD_SUBJECT).unwrap_or_default(),
        body: input_value(FIELD_BODY).unwrap_or_default(),
    }
}

/// What surrounds the typed text of the message being written.
fn compose_context() -> compose::Context {
    STATE.with(|s| {
        let c = &s.borrow().compose;
        compose::Context {
            reply_to_id: c.reply_to_id.clone(),
            quote_html: c.quote_html.clone(),
            forward: c.kind == Kind::Forward,
            draft_id: c.draft_id.clone(),
            files: c.files.iter().map(|f| (f.name.clone(), f.size)).collect(),
        }
    })
}

/// Empty the compose fields and drop the keyboard.
fn reset_compose_fields() {
    for field in [FIELD_TO, FIELD_CC, FIELD_BCC, FIELD_SUBJECT, FIELD_BODY] {
        input_set_value(field, "");
    }
    input_blur();
}

/// Set the line under the compose fields.
fn set_notice(text: &str, is_error: bool) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.compose.notice = text.to_string();
        s.compose.notice_is_error = is_error;
    });
    publish();
}

/// The pencil button: show the compose screen, with what was typed before still in it (closing it keeps the text, a
/// send or a sign-out empties it), the keyboard on the first field that is still empty, and the sender looked up.
fn open_compose() {
    let draft = typed_draft();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.flash.clear();
        s.compose.body_preview = text::tail_chars(&draft.body, PREVIEW_MAX_CHARS);
        s.compose.back = if s.screen == Screen::Thread { Screen::Thread } else { Screen::Inbox };
        s.screen = Screen::Compose;
    });
    if draft.to.is_empty() {
        input_focus(FIELD_TO);
    } else if draft.subject.is_empty() {
        input_focus(FIELD_SUBJECT);
    } else if draft.body.is_empty() {
        input_focus(FIELD_BODY);
    }
    load_sender();
    publish();
}

/// Back to the list. The text typed stays for the next time; a send that is on its way goes on.
fn close_compose() {
    save_draft();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !s.compose.sending {
            s.compose.notice.clear();
        }
        s.screen = if s.compose.back == Screen::Thread && s.open.is_some() { Screen::Thread } else { Screen::Inbox };
    });
    input_blur();
    publish();
}

/// Save what is typed as a draft on the server, when it is worth keeping (the app has no timer to save as the user types:
/// leaving the screen is the moment). A reply nothing was written in is not kept, nor a blank message.
fn save_draft() {
    let draft = typed_draft();
    let (sender, sending, saving, kind, draft_id, reply_to, quote) = STATE.with(|s| {
        let s = s.borrow();
        let c = &s.compose;
        (s.sender.clone(), c.sending, c.saving, c.kind, c.draft_id.clone(), c.reply_to_id.clone(), c.quote_html.clone())
    });
    let typed = |t: &str| !t.trim().is_empty();
    let worth = typed(&draft.body) || (kind == Kind::New && [&draft.to, &draft.cc, &draft.bcc, &draft.subject].into_iter().any(|f| typed(f)));
    let Some(sender) = sender else { return };
    if sending || saving || !worth {
        return;
    }
    let Some(api) = api() else { return };
    let save = net::DraftSave {
        account_id: sender.id,
        to: compose::loose_recipients(&draft.to),
        cc: compose::loose_recipients(&draft.cc),
        bcc: compose::loose_recipients(&draft.bcc),
        subject: text::one_line(&draft.subject),
        body_html: format!("{}{quote}", net::plain_to_html(draft.body.trim())),
        reply_to_id: reply_to,
    };
    STATE.with(|s| s.borrow_mut().compose.saving = true);
    spawn(async move {
        let result = net::save_draft(&api, draft_id.as_deref(), &save).await;
        post_ui(move || finish_save_draft(result));
    });
}

fn finish_save_draft(result: Result<String, ApiError>) {
    let ok = result.is_ok();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.compose.saving = false;
        match result {
            Ok(id) => {
                log::info!("KUBUNO: draft saved");
                s.compose.draft_id = Some(id);
                if s.screen != Screen::Compose {
                    s.flash = "Brouillon enregistré.".to_string();
                }
            }
            Err(e) => {
                log::warn!("KUBUNO: draft not saved: {e}");
                if s.screen != Screen::Compose {
                    s.flash = "Le brouillon n'a pas pu être enregistré.".to_string();
                }
            }
        }
    });
    if ok && STATE.with(|s| s.borrow().folder.is_drafts()) {
        load_list();
    }
    publish();
}

/// A tap on a draft of the Drafts list: the compose screen opens on it, to go on writing (and to send).
fn resume_draft(item: Option<usize>) {
    let Some(draft) = STATE.with(|s| {
        let s = s.borrow();
        let id = item.and_then(|i| s.threads.get(i)).map(|t| t.id.clone())?;
        s.drafts.iter().find(|d| d.id == id).cloned()
    }) else {
        return;
    };
    let lines = |list: &[Address]| list.iter().map(reply::line_of).collect::<Vec<_>>().join(", ");
    input_set_value(FIELD_TO, &lines(&draft.to));
    input_set_value(FIELD_CC, &lines(&draft.cc));
    input_set_value(FIELD_BCC, &lines(&draft.bcc));
    input_set_value(FIELD_SUBJECT, &draft.subject);
    input_set_value(FIELD_BODY, &text::body_text(None, Some(&draft.body_html)));
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.compose = Compose {
            kind: Kind::New,
            back: Screen::Inbox,
            reply_to_id: draft.reply_to_id.clone(),
            show_cc: !draft.cc.is_empty() || !draft.bcc.is_empty(),
            draft_id: Some(draft.id.clone()),
            ..Compose::new()
        };
        s.flash.clear();
        s.screen = Screen::Compose;
    });
    input_focus(FIELD_BODY);
    load_sender();
    publish();
}

/// A compose field changed (`OnTextChanged`): the line about what was missing is stale now, and the message read back
/// under the fields follows what is typed in the body.
fn compose_changed(ev: &TapEvent) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !s.compose.sending && s.compose.notice_is_error {
            s.compose.notice.clear();
            s.compose.notice_is_error = false;
        }
        if ev.name.as_deref() == Some(FIELD_BODY) {
            s.compose.body_preview = text::tail_chars(ev.text.as_deref().unwrap_or_default(), PREVIEW_MAX_CHARS);
        }
    });
    publish();
}

/// The user's own addresses (what a reply to all leaves out).
fn my_addresses(s: &State) -> Vec<String> {
    let mut me: Vec<String> = s.accounts.iter().map(|a| a.email_address.clone()).filter(|e| !e.is_empty()).collect();
    if !s.account_email.is_empty() {
        me.push(s.account_email.clone());
    }
    me
}

/// The reader's reply, reply to all and forward buttons: the compose screen opens on the conversation's last message.
fn start_reply(kind: Kind) {
    let Some((msg, me)) = STATE.with(|s| {
        let s = s.borrow();
        s.thread_msgs.last().cloned().map(|m| (m, my_addresses(&s)))
    }) else {
        return;
    };
    let clock = Clock::current();
    let date = time::fmt_message_date(msg.date(), clock.now, clock.offset);
    begin_compose(&reply::prefill(&msg, kind, &me, &date), kind);
}

/// Open the compose screen filled with `prefill`: the fields are replaced (what was typed before is not kept: the
/// message was already saved as a draft when it mattered), the keyboard goes to the first field left to fill.
fn begin_compose(prefill: &reply::Prefill, kind: Kind) {
    input_set_value(FIELD_TO, &prefill.to);
    input_set_value(FIELD_CC, &prefill.cc);
    input_set_value(FIELD_BCC, "");
    input_set_value(FIELD_SUBJECT, &prefill.subject);
    input_set_value(FIELD_BODY, "");
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let back = if s.screen == Screen::Thread { Screen::Thread } else { Screen::Inbox };
        s.compose = Compose {
            kind,
            back,
            quote_text: prefill.quote_text.clone(),
            quote_html: prefill.quote_html.clone(),
            reply_to_id: prefill.reply_to_id.clone(),
            show_cc: !prefill.cc.trim().is_empty(),
            ..Compose::new()
        };
        s.flash.clear();
        s.screen = Screen::Compose;
    });
    input_focus(if prefill.to.trim().is_empty() { FIELD_TO } else { FIELD_BODY });
    load_sender();
    publish();
}

/// The "Cc/Cci" button: shows or hides the two fields.
fn toggle_cc() {
    STATE.with(|s| {
        let c = &mut s.borrow_mut().compose;
        c.show_cc = !c.show_cc;
    });
    publish();
}

/// The cross of the quoted message: the reply is sent without it.
fn drop_quote() {
    STATE.with(|s| {
        let c = &mut s.borrow_mut().compose;
        c.quote_text.clear();
        c.quote_html.clear();
    });
    publish();
}

/// A tap on the "From" line: the next active mail account becomes the sender (when the user has several).
fn cycle_sender() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let active: Vec<&MailAccount> = s.accounts.iter().filter(|a| a.is_active).collect();
        if active.len() < 2 {
            return;
        }
        let at = s.sender.as_ref().and_then(|cur| active.iter().position(|a| a.id == cur.id)).map_or(0, |i| (i + 1) % active.len());
        let next = Sender { id: active[at].id.clone(), email: active[at].email_address.clone() };
        s.sender = Some(next);
    });
    publish();
}

/// Ask the server which account new messages leave from (`GET /accounts`), once per session: the compose screen shows
/// it, and the send needs its id. Called as the session opens and again when the compose screen opens without one.
fn load_sender() {
    let Some(api) = api() else { return };
    let started = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.sender.is_some() || s.sender_loading {
            return None;
        }
        s.sender_loading = true;
        Some(s.sender_gen)
    });
    let Some(gen) = started else { return };
    spawn(async move {
        let result = net::list_accounts(&api).await;
        post_ui(move || finish_sender(gen, result));
    });
}

fn finish_sender(gen: u64, result: Result<Vec<MailAccount>, ApiError>) {
    if STATE.with(|s| s.borrow().sender_gen) != gen {
        return; // the account changed meanwhile
    }
    match result {
        Ok(accounts) => STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.sender_loading = false;
            s.sender_checked = true;
            // Keep the user's choice of sender when the list comes again.
            let kept = s.sender.as_ref().and_then(|cur| accounts.iter().find(|a| a.id == cur.id && a.is_active));
            s.sender = kept.or_else(|| net::pick_sender(&accounts)).map(|a| Sender { id: a.id.clone(), email: a.email_address.clone() });
            s.accounts = accounts.clone();
            log::info!("KUBUNO: {} mail account(s), sender: {}", accounts.len(), s.sender.is_some());
        }),
        Err(e) if session_expired(&e) => return begin_sign_in(),
        Err(e) => {
            log::warn!("KUBUNO: mail accounts failed: {e}");
            STATE.with(|s| s.borrow_mut().sender_loading = false);
        }
    }
    publish();
}

/// The send button: check what was typed, then send it from the user's account (`POST /send`, under an idempotency
/// key) on a worker. The line under the fields says what is happening; the answer closes the screen (sent) or says
/// why not (the text stays, a tap on the button tries again).
fn send_mail() {
    let draft = typed_draft();
    let (sender, checked, sending) = STATE.with(|s| {
        let s = s.borrow();
        (s.sender.clone(), s.sender_checked, s.compose.sending)
    });
    if sending {
        return; // one send at a time: a second tap is not a second message
    }
    let Some(sender) = sender else {
        if checked {
            return set_notice("Aucune boîte d'envoi n'est active sur ce compte.", true);
        }
        load_sender();
        return set_notice("Votre boîte d'envoi n'est pas encore prête. Touchez Envoyer dans un instant.", true);
    };
    let context = compose_context();
    let mail = match compose::build(&draft, &sender.id, &context) {
        Ok(mail) => mail,
        Err(e) => return set_notice(&e.message(), true),
    };
    let Some(api) = api() else { return };
    // The same message tried again (it failed, or its answer was lost) keeps its key: the server then returns the first
    // answer instead of sending a second message. Anything else is a new send under a new key.
    let key = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let key = match &s.compose.attempt {
            Some(a) if a.draft == draft && a.sender_id == sender.id && a.context == context => a.key.clone(),
            _ => net::new_key(),
        };
        s.compose.attempt = Some(Attempt { key: key.clone(), draft: draft.clone(), sender_id: sender.id.clone(), context: context.clone() });
        s.compose.sending = true;
        s.compose.notice = "Envoi en cours…".to_string();
        s.compose.notice_is_error = false;
        key
    });
    log::info!("KUBUNO: sending a message to {} recipient(s)", mail.to.len());
    let files = STATE.with(|s| s.borrow().compose.files.clone());
    publish();
    spawn(async move {
        let mut mail = mail;
        let result = match load_files(&files) {
            Ok(list) => {
                mail.attachments = list;
                net::send_mail(&api, &mail, &key).await
            }
            Err(why) => Err(ApiError::InvalidRequest(why)),
        };
        post_ui(move || finish_send(key, result));
    });
}

/// The content of the attached files, as the send carries it.
fn load_files(files: &[attach::PickedFile]) -> Result<Vec<net::OutAttachment>, String> {
    files
        .iter()
        .map(|f| {
            let bytes = attach::read_all(f).map_err(|e| format!("Lecture de « {} » impossible : {e}", f.name))?;
            let mime = if f.mime.trim().is_empty() { "application/octet-stream".to_string() } else { f.mime.clone() };
            Ok(net::OutAttachment { filename: f.name.clone(), mime, content: attach::base64(&bytes) })
        })
        .collect()
}

/// The line that says why a send failed, in the app's language.
fn send_failure_text(e: &ApiError) -> String {
    match e {
        // The server refused the message and says why, in its own words (a policy, an address it will not deliver to).
        ApiError::Http { status: 422, message: Some(m), .. } if !text::one_line(m).is_empty() => {
            text::truncate_chars(&text::one_line(m), 200)
        }
        ApiError::InvalidRequest(why) if !why.is_empty() => text::truncate_chars(&text::one_line(why), 200),
        ApiError::Http { status: 409, .. } => "Cet envoi est déjà en cours. Touchez Envoyer dans un instant.".to_string(),
        ApiError::Network { maybe_sent: true, .. } => {
            "La connexion a été interrompue : le message est peut-être parti. Touchez Envoyer pour réessayer, il ne sera pas envoyé deux fois.".to_string()
        }
        ApiError::Network { .. } => "Pas de connexion : le message n'est pas parti. Touchez Envoyer pour réessayer.".to_string(),
        _ => "L'envoi a échoué. Touchez Envoyer pour réessayer.".to_string(),
    }
}

/// The server's answer to the send under `key`. Sent: the screen closes (unless the user started another message in the
/// meantime), the fields empty, the list reloads (a message to oneself is in it) and says « Message envoyé ». Not sent:
/// the text stays and the line under the fields says why.
fn finish_send(key: String, result: Result<(), ApiError>) {
    let attempt = STATE.with(|s| s.borrow().compose.attempt.clone().filter(|a| a.key == key));
    let Some(attempt) = attempt else { return }; // the account changed meanwhile
    match result {
        Ok(()) => {
            log::info!("KUBUNO: message sent");
            // The fields still hold what was sent unless the user has begun another message since.
            let unchanged = typed_draft() == attempt.draft;
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.compose = Compose::new();
                s.flash = "Message envoyé.".to_string();
                if unchanged && s.screen == Screen::Compose {
                    s.screen = Screen::Inbox;
                    // A reply was written from the reader: the list it came from is shown again.
                    s.reader_gen = s.reader_gen.wrapping_add(1);
                    s.open = None;
                    s.thread_msgs.clear();
                    s.reader = Reader::Loading;
                }
            });
            if unchanged {
                reset_compose_fields();
            }
            publish();
            load_list();
        }
        Err(e) if session_expired(&e) => begin_sign_in(),
        Err(e) => {
            log::warn!("KUBUNO: send failed: {e}");
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.compose.sending = false;
                s.compose.notice = send_failure_text(&e);
                s.compose.notice_is_error = true;
            });
            publish();
        }
    }
}

// ── Account ─────────────────────────────────────────────────────────────────────────────────────────────────────

fn open_account() {
    STATE.with(|s| s.borrow_mut().screen = Screen::Account);
    publish();
    refresh_accounts();
}

/// Ask the server for the user's mail accounts again (the settings list them), keeping the sender the user chose.
fn refresh_accounts() {
    let Some(api) = api() else { return };
    let gen = STATE.with(|s| s.borrow().sender_gen);
    spawn(async move {
        let result = net::list_accounts(&api).await;
        post_ui(move || {
            if STATE.with(|s| s.borrow().sender_gen) != gen {
                return; // the account changed meanwhile
            }
            if let Ok(accounts) = result {
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    if s.sender.is_none() {
                        s.sender = net::pick_sender(&accounts).map(|a| Sender { id: a.id.clone(), email: a.email_address.clone() });
                    }
                    s.sender_checked = true;
                    s.accounts = accounts;
                });
                publish();
            }
        });
    });
}

/// The rows of the settings' list of mail accounts.
fn account_rows(s: &State) -> Vec<Scope> {
    s.accounts
        .iter()
        .map(|a| {
            let kind = if a.kind == "external" { "Compte externe" } else { "Boîte hébergée" };
            let state = if a.is_active { kind.to_string() } else { format!("{kind} - désactivée") };
            Scope::new()
                .set("mail_name", if a.name.trim().is_empty() { a.email_address.clone() } else { a.name.clone() })
                .set("mail_email", a.email_address.clone())
                .set("mail_kind", state)
                .set("mail_default", flag(a.is_default))
        })
        .collect()
}

fn close_account() {
    STATE.with(|s| s.borrow_mut().screen = Screen::Inbox);
    publish();
}

/// Show the shared sign-in screens; the session comes back to [`signed_in`]. Whatever the previous account had on
/// screen is dropped.
fn begin_sign_in() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.session = None;
        s.screen = Screen::SignIn;
        s.folder = Folder::Inbox;
        s.selection.clear();
        s.selecting = false;
        s.confirm = None;
        s.labels.clear();
        s.counts = None;
        s.drafts.clear();
        s.threads.clear();
        s.has_more = false;
        s.cursor = None;
        s.status.clear();
        s.loading_more = false;
        s.more_failed = false;
        s.open = None;
        s.reader = Reader::Loading;
        s.list_gen = s.list_gen.wrapping_add(1);
        s.reader_gen = s.reader_gen.wrapping_add(1);
        // The next session may be another account: its sender is looked up again, and nothing of the last compose
        // (a send in flight included) is answered into it.
        s.sender = None;
        s.accounts.clear();
        s.thread_msgs.clear();
        s.search = search::Search::new();
        s.synced_unread = None;
        s.sender_checked = false;
        s.sender_loading = false;
        s.sender_gen = s.sender_gen.wrapping_add(1);
        s.compose = Compose::new();
        s.flash.clear();
    });
    kubuno_mobile_signin::start("Kubuno Mail", signed_in);
}

/// A session is open (just signed in, or restored at launch): show the inbox and load it.
fn signed_in(session: Session) {
    log::info!("KUBUNO: Mail session for {} on {}", session.account.label, session.account.server);
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.account_label = session.account.label.clone();
        s.account_server = host_of(&session.account.server);
        s.account_email.clear();
        s.account_username.clear();
        s.session = Some(session);
        s.screen = Screen::Inbox;
    });
    cache::restore_inbox();
    load_list();
    load_sender();
    load_labels();
    load_counts();
    refresh_profile();
}

/// Fetch the user's profile through the session (`GET /api/v1/me`, refreshing the access token when needed): it keeps
/// the account name current and proves the session works. An expired session sends the user back to sign in.
fn refresh_profile() {
    let Some(session) = STATE.with(|s| s.borrow().session.clone()) else { return };
    spawn(async move {
        let result = session.me().await;
        post_ui(move || match result {
            Ok(user) => {
                log::info!("KUBUNO: profile OK ({})", user.label());
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    s.account_label = user.label();
                    s.account_email = user.email.clone().unwrap_or_default();
                    s.account_username = user.username.clone().unwrap_or_default();
                });
                publish();
            }
            Err(e) if e.is_session_expired() => {
                log::warn!("KUBUNO: the session has expired: sign in again");
                begin_sign_in();
            }
            // Offline or a server hiccup: the session stays, the last known name too.
            Err(e) => log::warn!("KUBUNO: profile not refreshed: {e}"),
        });
    });
}

/// Sign out: close the server session (best effort), forget the account here, back to the sign-in screens.
fn sign_out() {
    // What was typed belongs to the account that is leaving.
    reset_compose_fields();
    let Some(session) = STATE.with(|s| s.borrow_mut().session.take()) else { return begin_sign_in() };
    cache::clear_session(&session);
    spawn(async move {
        let result = session.sign_out(platform_store()).await;
        post_ui(move || {
            if let Err(e) = result {
                log::warn!("KUBUNO: sign-out: {e}");
            }
            log::info!("KUBUNO: signed out");
            begin_sign_in();
        });
    });
}

/// Reopen the last session (or start the sign-in). The shell calls it once, on its UI thread, after installing the OS
/// secret store and before the first frame (through [`APP`]); a tool rendering the views off-device calls it first
/// too.
pub fn setup() {
    match Session::restore_last(platform_store()) {
        Ok(Some(session)) => signed_in(session),
        Ok(None) => begin_sign_in(),
        Err(e) => {
            log::error!("KUBUNO: cannot restore the session: {e}");
            begin_sign_in();
        }
    }
    // After the session: a notification that launched the app is delivered as soon as its handler exists.
    platform::install();
}

/// The Kubuno Mail app, as the shells run it: its screens, the setup, and the navigation wiring (the shell asks
/// [`view_index`] which screen to show and hands events to [`on_event`]).
pub const APP: App =
    App { id: "mail", label: "Kubuno Mail", views: VIEWS, setup, on_event: Some(on_event), view_index: Some(view_index) };

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Attachment;
    use kubuno_mobile_account::AuthError;
    use kubuno_mobile_render::input_focused;
    use kubuno_mobile_render::render_view;

    /// 2026-10-19 14:00:00 UTC, the "now" of the scope tests; the zone is UTC.
    const CLOCK: Clock = Clock { now: 1_792_418_400, offset: 0 };

    /// Reset the state (and the engine's typed fields) between tests (they share the one thread-local).
    fn reset() {
        STATE.with(|s| *s.borrow_mut() = State::new());
        kubuno_mobile_render::input_clear();
    }

    fn state_scope() -> Scope {
        STATE.with(|s| build_scope(&s.borrow(), CLOCK))
    }

    fn thread(id: &str, subject: &str, sender: &str, at: &str) -> ThreadSummary {
        ThreadSummary {
            id: id.into(),
            subject: subject.into(),
            snippet: "Bonjour Camille, peux-tu relire le rapport avant la réunion".into(),
            last_sender_name: sender.into(),
            last_sender_email: format!("{}@kubuno.test", sender.to_lowercase().replace(' ', ".")),
            last_message_at: at.into(),
            message_count: 1,
            unread_count: 0,
            has_attachments: false,
            is_starred: false,
            labels: Vec::new(),
            folders: Vec::new(),
        }
    }

    fn message(id: &str, name: &str, email: &str, text: &str) -> MailMessage {
        MailMessage {
            id: id.into(),
            from_name: name.into(),
            from_email: email.into(),
            to: vec![Address { name: "Camille".into(), email: "camille@kubuno.test".into() }],
            body_text: Some(text.into()),
            received_at: "2026-10-19T09:42:00Z".into(),
            is_read: true,
            ..MailMessage::default()
        }
    }

    /// An inbox state with `n` conversations loaded.
    fn inbox(n: usize) {
        reset();
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.screen = Screen::Inbox;
            s.account_label = "Zoé Test".into();
            s.threads = (0..n).map(|i| thread(&format!("t{i}"), &format!("Sujet {i}"), "Alice Nguyen", "2026-10-19T09:42:00Z")).collect();
        });
    }

    fn page(ids: &[&str], has_more: bool, cursor: Option<&str>) -> ThreadPage {
        ThreadPage {
            threads: ids.iter().map(|id| thread(id, &format!("Sujet {id}"), "Bob", "2026-10-18T10:00:00Z")).collect(),
            has_more,
            cursor: cursor.map(str::to_string),
        }
    }

    #[test]
    fn every_screen_renders() {
        let _ui = testing::ui_lock();
        for src in VIEWS {
            assert!(render_view(src, 1080, 2340, None, None).is_some());
        }
    }

    #[test]
    fn the_screen_indexes_point_at_their_views() {
        let _ui = testing::ui_lock();
        assert_eq!(VIEWS[IDX_INBOX], INBOX);
        assert_eq!(VIEWS[IDX_COMPOSE], COMPOSE);
        assert_eq!(VIEWS[IDX_SETTINGS], SETTINGS);
        assert_eq!(VIEWS[IDX_THREAD], THREAD);
        assert_eq!(VIEWS[IDX_MENU], MENU);
        assert_eq!(VIEWS[IDX_CONFIRM], CONFIRM);
        assert_eq!(VIEWS[IDX_THREAD_MENU], THREAD_MENU);
        assert_eq!(VIEWS[IDX_MOVE], MOVE);
        assert_eq!(VIEWS[IDX_LABELS], LABELS);
        assert_eq!(VIEWS[SIGNIN_FIRST], kubuno_mobile_signin::SERVER);
        assert_eq!(VIEWS.len(), SIGNIN_FIRST + 3);
    }

    #[test]
    fn a_launch_without_an_account_opens_the_sign_in() {
        let _ui = testing::ui_lock();
        reset();
        assert_eq!(screen(), Screen::SignIn);
        assert_eq!(view_index(), SIGNIN_FIRST, "the server screen of the shared sign-in");
    }

    #[test]
    fn a_row_shows_the_sender_subject_snippet_and_date() {
        let _ui = testing::ui_lock();
        inbox(0);
        let mut t = thread("t1", "Rapport trimestriel à valider", "Alice Nguyen", "2026-10-19T09:42:00Z");
        t.unread_count = 1;
        t.message_count = 3;
        t.is_starred = true;
        t.has_attachments = true;
        STATE.with(|s| s.borrow_mut().threads = vec![t]);
        let scope = state_scope();
        let row = &scope.items("threads").expect("threads")[0];
        assert_eq!(row.text("sender"), Some("Alice Nguyen (3)"));
        assert_eq!(row.text("initials"), Some("AN"));
        assert_eq!(row.text("subject"), Some("Rapport trimestriel à valider"));
        assert_eq!(row.text("snippet"), Some("Bonjour Camille, peux-tu relire le rapport avant la réunion"));
        assert_eq!(row.text("date"), Some("09:42"), "today: the time");
        // The conditional parts are flags the view shows or drops, and the colours are bound.
        assert_eq!((row.text("unread"), row.text("read")), (Some("1"), Some("")));
        assert_eq!((row.text("flagged"), row.text("has_attachments")), (Some("1"), Some("1")));
        assert_eq!((row.text("date_color"), row.text("row_bg")), (Some(DATE_UNREAD), Some(ROW_UNREAD)));
        assert_eq!(scope.text("title"), Some("Boîte de réception"));
        assert_eq!(scope.text("tab_inbox"), Some(NAV_ACTIVE));
        assert_eq!(scope.text("initials"), Some("ZT"));
    }

    #[test]
    fn a_read_plain_row_has_no_marks_and_falls_back_on_the_address() {
        let _ui = testing::ui_lock();
        inbox(0);
        let mut t = thread("t1", "  \n ", "", "2026-05-02T08:00:00Z");
        t.last_sender_email = "no-reply@github.com".into();
        t.snippet = "Ligne 1\nLigne 2\u{200B}".into();
        STATE.with(|s| s.borrow_mut().threads = vec![t]);
        let scope = state_scope();
        let row = &scope.items("threads").expect("threads")[0];
        assert_eq!(row.text("sender"), Some("no-reply@github.com"));
        assert_eq!(row.text("initials"), Some("NR"));
        assert_eq!(row.text("subject"), Some("(sans objet)"));
        assert_eq!(row.text("snippet"), Some("Ligne 1 Ligne 2"), "one line, no invisible padding");
        assert_eq!(row.text("date"), Some("2 mai"), "this year: the day and month");
        assert_eq!((row.text("unread"), row.text("read")), (Some(""), Some("1")));
        assert_eq!((row.text("flagged"), row.text("has_attachments")), (Some(""), Some("")));
        assert_eq!((row.text("date_color"), row.text("row_bg")), (Some(DATE_READ), Some(ROW_READ)));
    }

    #[test]
    fn the_footer_follows_the_paging_state() {
        let _ui = testing::ui_lock();
        inbox(2);
        let footer = || state_scope().text("footer").map(str::to_string);
        assert_eq!(footer().as_deref(), Some(""), "nothing older");
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.has_more = true;
            s.cursor = Some("2026-10-18T00:00:00Z".into());
        });
        assert_eq!(footer().as_deref(), Some("Charger d'autres conversations"));
        STATE.with(|s| s.borrow_mut().loading_more = true);
        assert_eq!(footer().as_deref(), Some("Chargement…"));
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.loading_more = false;
            s.more_failed = true;
        });
        assert!(footer().unwrap().starts_with("Impossible de charger la suite"));
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.more_failed = false;
            s.threads = (0..MAX_THREADS).map(|i| thread(&format!("x{i}"), "s", "A", "2026-10-18T00:00:00Z")).collect();
        });
        assert_eq!(footer().as_deref(), Some("Les conversations plus anciennes ne sont pas affichées."), "the list is capped");
    }

    #[test]
    fn tapping_a_row_opens_that_conversation() {
        let _ui = testing::ui_lock();
        inbox(5);
        open_thread(Some(3)); // no session: the fetch bails, but the navigation is recorded
        assert_eq!(view_index(), IDX_THREAD);
        assert_eq!(STATE.with(|s| s.borrow().open.as_ref().map(|t| t.id.clone())).as_deref(), Some("t3"));
        let scope = state_scope();
        assert_eq!(scope.text("thread_subject"), Some("Sujet 3"));
        assert_eq!(scope.text("thread_status"), Some("Chargement…"));
        assert_eq!(scope.items("messages").map(<[_]>::len), Some(0));
        close_thread();
        assert_eq!(view_index(), IDX_INBOX);
        assert_eq!(STATE.with(|s| s.borrow().threads.len()), 5, "the list is still there");
    }

    #[test]
    fn a_tap_outside_the_rows_does_nothing() {
        let _ui = testing::ui_lock();
        inbox(2);
        open_thread(None);
        open_thread(Some(9));
        assert_eq!(screen(), Screen::Inbox);
        assert!(STATE.with(|s| s.borrow().open.is_none()));
    }

    #[test]
    fn the_reader_shows_each_message_with_sender_date_recipients_and_body() {
        let _ui = testing::ui_lock();
        inbox(1);
        open_thread(Some(0));
        let mut m1 = message("m1", "Alice Nguyen", "alice@kubuno.test", "Bonjour Camille,\n\nPeux-tu relire le rapport ?");
        m1.to.push(Address { name: String::new(), email: "bob@x.org".into() });
        m1.attachments = vec![Attachment { name: "Rapport_T3.pdf".into(), mime: "application/pdf".into(), size: 2_516_582 }];
        let mut m2 = message("m2", "", "camille@kubuno.test", "");
        m2.body_html = Some("<p>Merci <b>Alice</b> !</p><p>Je regarde ça&nbsp;cet après-midi.</p>".into());
        m2.received_at = "2025-12-24T17:05:00Z".into();
        m2.to = vec![];
        let gen = STATE.with(|s| s.borrow().reader_gen);
        finish_thread(gen, Ok(ThreadDetail { thread: thread("t0", "Rapport T3", "Alice Nguyen", "2026-10-19T09:42:00Z"), messages: vec![m1, m2] }));
        let scope = state_scope();
        assert_eq!(scope.text("thread_subject"), Some("Rapport T3"), "the conversation's own subject wins");
        assert_eq!(scope.text("thread_status"), Some(""));
        let rows = scope.items("messages").expect("messages");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].text("sender"), Some("Alice Nguyen"));
        assert_eq!(rows[0].text("address"), Some("alice@kubuno.test"));
        assert_eq!(rows[0].text("initials"), Some("AN"));
        assert_eq!(rows[0].text("date"), Some("19 oct., 09:42"));
        assert_eq!(rows[0].text("recipients"), Some("À : Camille, bob@x.org"));
        assert_eq!(
            rows[0].text("body"),
            Some("Bonjour Camille,\n\nPeux-tu relire le rapport ?")
        );
        assert_eq!(rows[1].text("sender"), Some("camille@kubuno.test"), "no name: the address is the name");
        assert_eq!(rows[1].text("address"), Some(""));
        assert_eq!(rows[1].text("initials"), Some("C"));
        assert_eq!(rows[1].text("date"), Some("24 déc. 2025, 17:05"));
        assert_eq!(rows[1].text("recipients"), Some("À : (aucun destinataire visible)"));
        assert_eq!(rows[1].text("body"), Some("Merci Alice !\n\nJe regarde ça cet après-midi."), "an HTML-only body reads as text");
    }

    #[test]
    fn an_empty_message_and_a_long_recipient_list_are_handled() {
        let _ui = testing::ui_lock();
        let mut m = message("m", "Liste", "liste@x.org", "");
        m.body_text = None;
        m.to = (0..7).map(|i| Address { name: format!("Dest {i}"), email: format!("d{i}@x.org") }).collect();
        m.cc = vec![Address { name: String::new(), email: "cc@x.org".into() }];
        let v = MessageView::from_message(&m);
        assert_eq!(v.body, "(Message sans contenu)");
        assert_eq!(v.recipients, "À : Dest 0, Dest 1, Dest 2, Dest 3, +3 autres - Cc : cc@x.org");
        m.to.clear();
        assert_eq!(MessageView::from_message(&m).recipients, "Cc : cc@x.org");
        m.body_text = Some("Texte".into());
        m.attachments = vec![Attachment { name: " ".into(), mime: String::new(), size: 0 }];
        assert_eq!(MessageView::from_message(&m).body, "Texte", "the attachments are their own list");
    }

    #[test]
    fn a_long_conversation_shows_its_newest_messages_and_says_so() {
        let _ui = testing::ui_lock();
        let messages: Vec<MailMessage> = (0..MAX_MESSAGES + 2).map(|i| message(&format!("m{i}"), "A", "a@x.org", &format!("corps {i}"))).collect();
        let Reader::Loaded { messages: shown, hidden } = reader_from(&messages) else { panic!("loaded") };
        assert_eq!(hidden, 2);
        assert_eq!(shown.len(), MAX_MESSAGES);
        assert_eq!(shown[0].body, "corps 2", "the oldest two are the ones left out");
        assert_eq!(shown.last().map(|m| m.body.as_str()), Some("corps 31"));
        inbox(1);
        open_thread(Some(0));
        STATE.with(|s| s.borrow_mut().reader = reader_from(&messages));
        assert_eq!(state_scope().text("thread_status"), Some("2 messages plus anciens ne sont pas affichés."));
        STATE.with(|s| s.borrow_mut().reader = reader_from(&messages[..MAX_MESSAGES + 1]));
        assert_eq!(state_scope().text("thread_status"), Some("1 message plus ancien n'est pas affiché."));
    }

    #[test]
    fn a_late_conversation_answer_is_ignored() {
        let _ui = testing::ui_lock();
        inbox(2);
        open_thread(Some(0));
        let first = STATE.with(|s| s.borrow().reader_gen);
        close_thread();
        open_thread(Some(1));
        let detail = ThreadDetail { thread: thread("t0", "x", "A", ""), messages: vec![message("m", "A", "a@x.org", "ancien")] };
        finish_thread(first, Ok(detail.clone()));
        assert_eq!(STATE.with(|s| s.borrow().reader.clone()), Reader::Loading, "the answer for the first conversation is dropped");
        let second = STATE.with(|s| s.borrow().reader_gen);
        finish_thread(second, Ok(detail));
        assert!(matches!(STATE.with(|s| s.borrow().reader.clone()), Reader::Loaded { .. }));
    }

    #[test]
    fn a_failed_conversation_says_so_and_an_offline_error_keeps_the_session_screens() {
        let _ui = testing::ui_lock();
        inbox(1);
        open_thread(Some(0));
        let gen = STATE.with(|s| s.borrow().reader_gen);
        finish_thread(gen, Err(ApiError::Network { message: "offline".into(), maybe_sent: false }));
        assert_eq!(STATE.with(|s| s.borrow().reader.clone()), Reader::Failed);
        assert_eq!(state_scope().text("thread_status"), Some("Impossible d'ouvrir la conversation. Touchez pour réessayer."));
        assert_eq!(screen(), Screen::Thread, "an offline error does not sign the user out");
    }

    #[test]
    fn an_expired_session_sends_the_user_back_to_sign_in() {
        let _ui = testing::ui_lock();
        inbox(2);
        open_thread(Some(0));
        let gen = STATE.with(|s| s.borrow().reader_gen);
        finish_thread(gen, Err(ApiError::Auth(AuthError::SessionExpired)));
        assert_eq!(screen(), Screen::SignIn);
        assert_eq!(view_index(), SIGNIN_FIRST);
        assert!(STATE.with(|s| s.borrow().threads.is_empty() && s.borrow().open.is_none()), "nothing of the old account stays");
    }

    #[test]
    fn a_late_list_answer_is_ignored_and_a_fresh_one_replaces_the_list() {
        let _ui = testing::ui_lock();
        inbox(1);
        STATE.with(|s| s.borrow_mut().list_gen = 5);
        finish_load(4, Ok(page(&["a", "b"], false, None)));
        assert_eq!(STATE.with(|s| s.borrow().threads.len()), 1, "stale: unchanged");
        finish_load(5, Ok(page(&["a", "b"], true, Some("2026-10-18T10:00:00Z"))));
        assert_eq!(STATE.with(|s| s.borrow().threads.iter().map(|t| t.id.clone()).collect::<Vec<_>>()), vec!["a", "b"]);
        let (more, cursor, status) = STATE.with(|s| {
            let s = s.borrow();
            (s.has_more, s.cursor.clone(), s.status.clone())
        });
        assert!(more);
        assert_eq!(cursor.as_deref(), Some("2026-10-18T10:00:00Z"));
        assert_eq!(status, "");
    }

    #[test]
    fn an_empty_inbox_and_a_failed_load_say_so_and_keep_the_rows() {
        let _ui = testing::ui_lock();
        inbox(0);
        finish_load(0, Ok(ThreadPage::default()));
        assert_eq!(STATE.with(|s| s.borrow().status.clone()), "Aucun message dans la boîte de réception.");
        inbox(3);
        finish_load(0, Err(ApiError::Network { message: "offline".into(), maybe_sent: false }));
        assert!(STATE.with(|s| s.borrow().status.clone()).starts_with("Impossible de charger"));
        assert_eq!(STATE.with(|s| s.borrow().threads.len()), 3, "the rows already shown stay");
        assert_eq!(screen(), Screen::Inbox);
    }

    #[test]
    fn a_page_that_claims_more_without_a_cursor_does_not_loop() {
        let _ui = testing::ui_lock();
        inbox(0);
        finish_load(0, Ok(page(&["a"], true, None)));
        assert!(!STATE.with(|s| s.borrow().has_more), "no cursor, no way to ask for the next page");
    }

    #[test]
    fn older_conversations_are_appended_without_duplicates() {
        let _ui = testing::ui_lock();
        inbox(0);
        finish_load(0, Ok(page(&["a", "b"], true, Some("c1"))));
        STATE.with(|s| s.borrow_mut().loading_more = true);
        finish_more(0, "c1".into(), Ok(page(&["b", "c", "d"], true, Some("c2"))));
        let (ids, more, cursor, loading) = STATE.with(|s| {
            let s = s.borrow();
            (s.threads.iter().map(|t| t.id.clone()).collect::<Vec<_>>(), s.has_more, s.cursor.clone(), s.loading_more)
        });
        assert_eq!(ids, vec!["a", "b", "c", "d"], "b came back in the next page and is kept once");
        assert!(more && !loading);
        assert_eq!(cursor.as_deref(), Some("c2"));
        // The last page.
        finish_more(0, "c2".into(), Ok(page(&["e"], false, Some("c3"))));
        assert!(!STATE.with(|s| s.borrow().has_more));
        assert_eq!(STATE.with(|s| s.borrow().threads.len()), 5);
    }

    #[test]
    fn a_cursor_that_does_not_move_ends_the_paging() {
        let _ui = testing::ui_lock();
        inbox(0);
        finish_load(0, Ok(page(&["a"], true, Some("c1"))));
        finish_more(0, "c1".into(), Ok(page(&["b"], true, Some("c1"))));
        assert!(!STATE.with(|s| s.borrow().has_more));
    }

    #[test]
    fn a_late_or_failed_older_page_is_handled() {
        let _ui = testing::ui_lock();
        inbox(0);
        finish_load(0, Ok(page(&["a"], true, Some("c1"))));
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.list_gen = 3;
            s.loading_more = true;
        });
        finish_more(2, "c1".into(), Ok(page(&["z"], false, None)));
        assert_eq!(STATE.with(|s| s.borrow().threads.len()), 1, "a page for a replaced list is dropped");
        finish_more(3, "c1".into(), Err(ApiError::Network { message: "offline".into(), maybe_sent: false }));
        let (failed, loading, more) = STATE.with(|s| {
            let s = s.borrow();
            (s.more_failed, s.loading_more, s.has_more)
        });
        assert!(failed && !loading && more, "the failure is shown in the footer and a tap can retry");
    }

    #[test]
    fn load_more_needs_a_next_page_and_never_runs_twice() {
        let _ui = testing::ui_lock();
        inbox(1);
        load_more(); // no session
        assert!(!STATE.with(|s| s.borrow().loading_more));
        // With a (never contacted) session, the guards decide before anything is sent.
        let session = testing::test_session("http://127.0.0.1:9");
        STATE.with(|s| s.borrow_mut().session = Some(session));
        load_more(); // nothing older
        assert!(!STATE.with(|s| s.borrow().loading_more), "no next page: nothing starts");
    }

    #[test]
    fn the_account_screen_shows_who_is_signed_in() {
        let _ui = testing::ui_lock();
        inbox(0);
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.account_label = "Zoé Test".into();
            s.account_email = "zoe@kubuno.test".into();
            s.account_username = "zoe".into();
            s.account_server = host_of("https://dev.kubuno.com");
        });
        open_account();
        assert_eq!(view_index(), IDX_SETTINGS);
        let scope = state_scope();
        assert_eq!(scope.text("account_name"), Some("Zoé Test"));
        assert_eq!(scope.text("account_email"), Some("zoe@kubuno.test"));
        assert_eq!(scope.text("account_server"), Some("dev.kubuno.com"));
        assert!(scope.text("app_version").is_some_and(|v| v.starts_with("Kubuno Mail ")));
        close_account();
        assert_eq!(view_index(), IDX_INBOX);
    }

    #[test]
    fn events_are_routed_by_handler() {
        let _ui = testing::ui_lock();
        inbox(3);
        let ev = |handler: &str, item: Option<usize>| TapEvent {
            name: None,
            handler: handler.to_string(),
            x: 0.0,
            y: 0.0,
            text: None,
            key: None,
            item,
        };
        on_event(&ev("open_thread", Some(1)));
        assert_eq!(screen(), Screen::Thread);
        on_event(&ev("close_thread", None));
        assert_eq!(screen(), Screen::Inbox);
        on_event(&ev("open_account", None));
        assert_eq!(screen(), Screen::Account);
        on_event(&ev("close_account", None));
        assert_eq!(screen(), Screen::Inbox);
        on_event(&ev("something_unwired", Some(0)));
        assert_eq!(screen(), Screen::Inbox, "an unwired handler does nothing");
    }

    // ── Against a mock server: the real client, requests and parsing, end to end ─────────────────────────────────

    fn threads_json(ids: &[&str], has_more: bool, cursor: &str) -> String {
        let rows: Vec<String> = ids
            .iter()
            .map(|id| {
                format!(
                    r#"{{"id":"{id}","subject":"Sujet {id}","snippet":"Aperçu {id}","last_sender_name":"Alice Nguyen","last_sender_email":"alice@kubuno.test","last_message_at":"2026-10-19T08:12:03.123456Z","message_count":2,"unread_count":1,"has_attachments":false,"is_starred":false}}"#
                )
            })
            .collect();
        format!(r#"{{"threads":[{}],"has_more":{has_more},"cursor":"{cursor}","total":99}}"#, rows.join(","))
    }

    fn detail_json(id: &str) -> String {
        format!(
            r#"{{"thread":{{"id":"{id}","subject":"Sujet {id}"}},"messages":[
              {{"id":"m1","from_name":"Alice Nguyen","from_email":"alice@kubuno.test","to_addresses":[{{"name":"Zoé","email":"zoe@kubuno.test"}}],
                "cc_addresses":[],"subject":"Sujet","body_text":"Premier message","body_html":null,"attachments":[],"is_read":true,
                "received_at":"2026-10-19T08:00:00Z","sent_at":null}},
              {{"id":"m2","from_name":"Zoé Test","from_email":"zoe@kubuno.test","to_addresses":[{{"name":"Alice Nguyen","email":"alice@kubuno.test"}}],
                "cc_addresses":[],"subject":"Re: Sujet","body_text":null,"body_html":"<p>Réponse en <i>HTML</i></p>","attachments":[],"is_read":true,
                "received_at":"2026-10-19T09:00:00Z","sent_at":null}}]}}"#
        )
    }

    /// `GET /accounts` of a user with an inactive default account and an active local mailbox.
    fn accounts_json() -> String {
        r#"{"accounts":[
            {"id":"acc-old","name":"Ancien","email_address":"old@kubuno.test","kind":"external","is_default":true,"is_active":false},
            {"id":"acc-1","name":"Zoé Test","email_address":"zoe@kubuno.test","kind":"local","is_default":false,"is_active":true}]}"#
            .to_string()
    }

    /// The Mail module as the core proxies it: two pages of conversations, a conversation with two messages, the mark-read,
    /// the accounts and the send.
    fn mail_routes(path: &str, query: &str) -> (u16, String) {
        match path {
            "/api/v1/mail/threads" if query.contains("before=") => (200, threads_json(&["t3", "t4"], false, "2026-10-17T00:00:00Z")),
            "/api/v1/mail/threads" => (200, threads_json(&["t1", "t2"], true, "2026-10-18T10:00:00.5Z")),
            "/api/v1/mail/threads/t1" => (200, detail_json("t1")),
            "/api/v1/mail/threads/t1/read" => (200, r#"{"unread_count":0}"#.to_string()),
            p if p.starts_with("/api/v1/mail/threads/") && p.ends_with("/star") => (200, r#"{"is_starred":true}"#.to_string()),
            p if p.starts_with("/api/v1/mail/threads/") && p.ends_with("/read") => (200, r#"{"unread_count":1}"#.to_string()),
            p if p.starts_with("/api/v1/mail/threads/") && (p.ends_with("/move") || p.contains("/labels/")) => (200, r#"{"message":"ok"}"#.to_string()),
            p if p.starts_with("/api/v1/mail/threads/") && p.matches('/').count() == 5 && p != "/api/v1/mail/threads/t1" && !p.ends_with("/nope") => (200, r#"{"message":"Thread supprimé"}"#.to_string()),
            p if p.contains("/attachments/") => (200, "PDFDATA".to_string()),
            "/api/v1/mail/accounts" => (200, accounts_json()),
            "/api/v1/mail/labels" => (
                200,
                r#"{"labels":[{"id":"l2","name":"Voyages","is_system":false},{"id":"l0","name":"INBOX","is_system":true},{"id":"l1","name":"factures","is_system":false}]}"#.to_string(),
            ),
            "/api/v1/mail/counts" => (200, r#"{"unread":{"inbox":3,"spam":120,"sent":0},"total":{"inbox":9}}"#.to_string()),
            "/api/v1/mail/drafts" => (
                200,
                r#"{"id":"d-new","drafts":[{"id":"d1","account_id":"acc-1","to_addresses":[{"name":"Alice Nguyen","email":"alice@kubuno.test"}],"cc_addresses":[],"bcc_addresses":[],
                    "subject":"Planning","body_html":"<p>Bonjour Alice</p>","reply_to_id":null,"attachments":[],"updated_at":"2026-10-19T08:00:00Z"},
                  {"id":"d2","to_addresses":null,"subject":null,"body_html":null,"updated_at":"2026-10-18T08:00:00Z"}]}"#
                    .to_string(),
            ),
            p if p.starts_with("/api/v1/mail/drafts/") => (200, r#"{"id":"d1","message":"ok"}"#.to_string()),
            "/api/v1/mail/send" => (200, r#"{"message":"Message envoyé"}"#.to_string()),
            "/api/v1/me" => (200, r#"{"user":{"id":"u-test","email":"zoe@kubuno.test","display_name":"Zoé Test","username":"zoe"}}"#.to_string()),
            _ => (404, r#"{"error":"NOT_FOUND","message":"no such route"}"#.to_string()),
        }
    }

    fn mail_server() -> testing::Mock {
        testing::serve(mail_routes)
    }

    /// The same module, but the first `refusals` sends are refused (422, with the reason in the server's words).
    fn refusing_server(refusals: usize) -> testing::Mock {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        testing::serve(move |path, query| {
            if path == "/api/v1/mail/send" && calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < refusals {
                return (422, r#"{"error":"VALIDATION","message":"Message refusé par la politique de contenu de l'instance : pièce jointe interdite."}"#.to_string());
            }
            mail_routes(path, query)
        })
    }

    #[test]
    fn the_client_sends_the_right_requests_and_parses_the_answers() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        let session = testing::test_session(&mock.base);
        let api = session.api.clone();

        let first = testing::block_on({
            let api = api.clone();
            async move { net::list_threads(&api, &net::ListQuery::folder("inbox"), None).await }
        })
        .expect("first page");
        assert_eq!(first.threads.len(), 2);
        assert!(first.has_more);
        assert_eq!(first.threads[0].subject, "Sujet t1");
        assert_eq!(first.threads[0].unread_count, 1);

        let second = testing::block_on({
            let (api, cursor) = (api.clone(), first.cursor.clone().expect("cursor"));
            async move { net::list_threads(&api, &net::ListQuery::folder("inbox"), Some(&cursor)).await }
        })
        .expect("second page");
        assert_eq!(second.threads.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["t3", "t4"]);
        assert!(!second.has_more);

        let detail = testing::block_on({
            let api = api.clone();
            async move { net::get_thread(&api, "t1").await }
        })
        .expect("conversation");
        assert_eq!(detail.messages.len(), 2);
        assert_eq!(detail.messages[1].body_html.as_deref(), Some("<p>Réponse en <i>HTML</i></p>"));

        let missing = testing::block_on({
            let api = api.clone();
            async move { net::get_thread(&api, "nope").await }
        })
        .expect_err("unknown conversation");
        assert_eq!(missing.status(), Some(404));
        assert_eq!(missing.class(), ErrorClass::NotFound);

        let seen = mock.seen();
        assert_eq!(seen[0].target, "/api/v1/mail/threads?folder=inbox&limit=30");
        assert_eq!(seen[1].target, "/api/v1/mail/threads?folder=inbox&limit=30&before=2026-10-18T10%3A00%3A00.5Z", "the cursor is URL-encoded");
        assert_eq!(seen[2].target, "/api/v1/mail/threads/t1");
        assert!(seen.iter().all(|r| r.bearer && r.device_key), "every call is authenticated and carries the device key");
        // A path that is not an id never reaches the network.
        let before = mock.seen().len();
        let bad = testing::block_on(async move { net::get_thread(&api, "../admin").await }).expect_err("refused");
        assert!(matches!(bad, ApiError::InvalidRequest(_)));
        assert_eq!(mock.seen().len(), before);
    }

    #[test]
    fn signing_in_loads_the_inbox_and_opening_a_row_reads_the_conversation() {
        let _ui = testing::ui_lock();
        reset();
        let mock = mail_server();
        signed_in(testing::test_session(&mock.base));
        assert_eq!(screen(), Screen::Inbox);
        assert_eq!(state_scope().text("status"), Some("Chargement…"), "the loading line shows at once");

        testing::wait_until(|| STATE.with(|s| s.borrow().threads.len() == 2));
        let scope = state_scope();
        assert_eq!(scope.text("status"), Some(""));
        assert_eq!(scope.text("footer"), Some("Charger d'autres conversations"));
        let rows = scope.items("threads").expect("threads");
        assert_eq!(rows[0].text("sender"), Some("Alice Nguyen (2)"));
        assert_eq!(rows[0].text("subject"), Some("Sujet t1"));
        assert_eq!((rows[0].text("unread"), rows[0].text("row_bg")), (Some("1"), Some(ROW_UNREAD)));
        testing::wait_until(|| STATE.with(|s| s.borrow().account_email == "zoe@kubuno.test"));
        assert_eq!(state_scope().text("account_name"), Some("Zoé Test"), "the profile was fetched through the session");

        // Older conversations, on demand.
        load_more();
        assert_eq!(state_scope().text("footer"), Some("Chargement…"));
        testing::wait_until(|| STATE.with(|s| s.borrow().threads.len() == 4));
        assert_eq!(state_scope().text("footer"), Some(""), "the last page: nothing older");
        assert_eq!(state_scope().items("threads").map(<[_]>::len), Some(4));

        // Tap the first row (the repeater item index routes it).
        on_event(&TapEvent {
            name: Some("thread_row".into()),
            handler: "open_thread".into(),
            x: 0.0,
            y: 0.0,
            text: None,
            key: None,
            item: Some(0),
        });
        assert_eq!(view_index(), IDX_THREAD);
        assert_eq!(state_scope().text("thread_status"), Some("Chargement…"));
        testing::wait_until(|| matches!(STATE.with(|s| s.borrow().reader.clone()), Reader::Loaded { .. }));
        let scope = state_scope();
        assert_eq!(scope.text("thread_subject"), Some("Sujet t1"));
        let messages = scope.items("messages").expect("messages");
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].text("body"), Some("Premier message"));
        assert_eq!(messages[0].text("recipients"), Some("À : Zoé"));
        assert_eq!(messages[1].text("body"), Some("Réponse en HTML"));
        assert_eq!(messages[1].text("sender"), Some("Zoé Test"));

        // Reading marked it read: the row lost its unread styling at once, and the server was told.
        let read_row = |scope: &Scope| scope.items("threads").expect("threads")[0].clone();
        let row = read_row(&scope);
        assert_eq!((row.text("unread"), row.text("read"), row.text("row_bg")), (Some(""), Some("1"), Some(ROW_READ)));
        testing::wait_until(|| mock.seen().iter().any(|r| r.method == "POST"));
        close_thread();
        assert_eq!(view_index(), IDX_INBOX);
        let seen = mock.seen();
        let writes: Vec<_> = seen.iter().filter(|r| r.method != "GET").collect();
        assert_eq!(writes.len(), 1, "the only write of the whole flow is the mark-read: {seen:?}");
        assert_eq!((writes[0].method.as_str(), writes[0].target.as_str()), ("POST", "/api/v1/mail/threads/t1/read"));
        assert_eq!(writes[0].json(), serde_json::json!({ "is_read": true }));
        assert!(writes[0].bearer && writes[0].device_key);
        assert!(seen.iter().filter(|r| r.method == "GET").all(|r| {
            ["/api/v1/me", "/api/v1/mail/accounts", "/api/v1/mail/labels", "/api/v1/mail/counts"].contains(&r.target.as_str()) || r.target.starts_with("/api/v1/mail/threads")
        }), "{seen:?}");
        assert_eq!(state_scope().items("threads").expect("threads")[0].text("unread"), Some(""), "the server's answer keeps it read");
    }

    #[test]
    fn a_rejected_session_goes_back_to_the_sign_in() {
        let _ui = testing::ui_lock();
        reset();
        // The server rejects the access token and the refresh both: the session is over.
        let mock = testing::serve(|_, _| (401, r#"{"error":"UNAUTHORIZED"}"#.to_string()));
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.session = Some(testing::test_session(&mock.base));
            s.screen = Screen::Inbox;
        });
        load_list();
        testing::wait_until(|| screen() == Screen::SignIn);
        assert!(STATE.with(|s| s.borrow().threads.is_empty() && s.borrow().session.is_none()));
        assert_eq!(view_index(), SIGNIN_FIRST);
    }

    // ── Marking read ──────────────────────────────────────────────────────────────────────────────────────────────

    fn unread_of(id: &str) -> Option<i64> {
        STATE.with(|s| s.borrow().threads.iter().find(|t| t.id == id).map(|t| t.unread_count))
    }

    #[test]
    fn clearing_the_unread_mark_reports_what_there_was_to_clear() {
        let _ui = testing::ui_lock();
        inbox(3);
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.threads[0].unread_count = 3;
            s.threads[1].unread_count = 1;
        });
        open_thread(Some(0));
        // The row and the open conversation both clear, at once; the count is what the server must be told about.
        assert_eq!(STATE.with(|s| clear_unread(&mut s.borrow_mut(), "t0", 0)), Some(3));
        assert_eq!(unread_of("t0"), Some(0));
        assert_eq!(STATE.with(|s| s.borrow().open.as_ref().map(|t| t.unread_count)), Some(0));
        assert_eq!(STATE.with(|s| clear_unread(&mut s.borrow_mut(), "t0", 0)), None, "already read: the server is not asked again");
        assert_eq!(STATE.with(|s| clear_unread(&mut s.borrow_mut(), "t2", 0)), None, "a read conversation has nothing to mark");
        assert_eq!(STATE.with(|s| clear_unread(&mut s.borrow_mut(), "nope", 0)), None);
        // The conversation's own, fresher count counts too: the list was a few minutes old.
        assert_eq!(STATE.with(|s| clear_unread(&mut s.borrow_mut(), "t2", 2)), Some(2));
        // Another conversation is not touched.
        assert_eq!(unread_of("t1"), Some(1));
    }

    #[test]
    fn a_conversation_opened_without_a_session_is_not_marked_read() {
        let _ui = testing::ui_lock();
        inbox(1);
        STATE.with(|s| s.borrow_mut().threads[0].unread_count = 2);
        open_thread(Some(0));
        let gen = STATE.with(|s| s.borrow().reader_gen);
        finish_thread(gen, Ok(ThreadDetail { thread: thread("t0", "x", "A", ""), messages: vec![message("m", "A", "a@x.org", "texte")] }));
        assert_eq!(unread_of("t0"), Some(2), "nothing is cleared behind the server's back: with no session it could not be told");
    }

    #[test]
    fn the_servers_answer_settles_the_mark_and_a_failure_brings_it_back() {
        let _ui = testing::ui_lock();
        inbox(2);
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.threads[0].unread_count = 2;
            s.threads[1].unread_count = 1;
        });
        // Cleared at once; the server accepts: it says how many are still unread (0, or a message that landed meanwhile).
        STATE.with(|s| clear_unread(&mut s.borrow_mut(), "t0", 0));
        finish_mark_read("t0".into(), 2, Ok(0));
        assert_eq!(unread_of("t0"), Some(0));
        STATE.with(|s| clear_unread(&mut s.borrow_mut(), "t1", 0));
        finish_mark_read("t1".into(), 1, Ok(1));
        assert_eq!(unread_of("t1"), Some(1), "a new message came in meanwhile: still unread");
        // The server could not be told: the mark returns.
        STATE.with(|s| clear_unread(&mut s.borrow_mut(), "t0", 0));
        finish_mark_read("t0".into(), 2, Err(ApiError::Network { message: "offline".into(), maybe_sent: false }));
        assert_eq!(unread_of("t0"), Some(2));
        assert_eq!(state_scope().items("threads").expect("threads")[0].text("unread"), Some("1"), "the row is unread again");
        // ... unless a newer count has arrived since: it is not overwritten.
        STATE.with(|s| s.borrow_mut().threads[0].unread_count = 1);
        finish_mark_read("t0".into(), 2, Err(ApiError::Network { message: "offline".into(), maybe_sent: false }));
        assert_eq!(unread_of("t0"), Some(1));
    }

    // ── Writing and sending ───────────────────────────────────────────────────────────────────────────────────────

    fn tap(handler: &str) -> TapEvent {
        TapEvent { name: None, handler: handler.to_string(), x: 0.0, y: 0.0, text: None, key: None, item: None }
    }

    fn type_message(to: &str, subject: &str, body: &str) {
        input_set_value(FIELD_TO, to);
        input_set_value(FIELD_SUBJECT, subject);
        input_set_value(FIELD_BODY, body);
    }

    /// The compose screen of a signed-in user whose sender is known, against `base` (a server that is never contacted
    /// by the tests that do not send).
    fn composing(base: &str) {
        inbox(0);
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.session = Some(testing::test_session(base));
            s.sender = Some(Sender { id: "acc-1".into(), email: "zoe@kubuno.test".into() });
            s.sender_checked = true;
        });
        open_compose();
    }

    fn notice() -> String {
        state_scope().text("compose_status").unwrap_or_default().to_string()
    }

    /// The sends the mock received, oldest first.
    fn sends(mock: &testing::Mock) -> Vec<testing::Seen> {
        mock.seen().into_iter().filter(|r| r.method == "POST" && r.target == "/api/v1/mail/send").collect()
    }

    #[test]
    fn the_pencil_opens_the_compose_screen_on_the_first_empty_field_and_closing_keeps_the_text() {
        let _ui = testing::ui_lock();
        inbox(2);
        on_event(&tap("open_compose"));
        assert_eq!(view_index(), IDX_COMPOSE);
        assert_eq!(input_focused().as_deref(), Some(FIELD_TO), "the keyboard opens on the recipient");
        type_message("zoe@kubuno.test", "", "");
        on_event(&tap("close_compose"));
        assert_eq!(view_index(), IDX_INBOX);
        assert!(input_focused().is_none());
        assert_eq!(STATE.with(|s| s.borrow().threads.len()), 2, "the list is as it was");
        on_event(&tap("open_compose"));
        assert_eq!(input_focused().as_deref(), Some(FIELD_SUBJECT), "the recipient is there: the keyboard goes to the next empty field");
        assert_eq!(input_value(FIELD_TO).as_deref(), Some("zoe@kubuno.test"), "what was typed before is still there");
        type_message("zoe@kubuno.test", "Sujet", "Corps");
        on_event(&tap("close_compose"));
        on_event(&tap("open_compose"));
        assert!(input_focused().is_none(), "nothing left to fill: no keyboard");
        assert_eq!(state_scope().text("compose_body_preview"), Some("Corps"), "the message typed is read back");
    }

    #[test]
    fn a_draft_that_is_not_ready_says_what_is_missing_and_nothing_is_sent() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        composing(&mock.base);
        assert_eq!(state_scope().text("compose_from"), Some("De : zoe@kubuno.test"));
        on_event(&tap("send_mail"));
        assert_eq!(notice(), "Indiquez au moins un destinataire.");
        assert_eq!((state_scope().text("compose_has_status"), state_scope().text("compose_status_color")), (Some("1"), Some(NOTICE_ERROR)));
        type_message("bob@gmail", "Sujet", "Corps");
        on_event(&tap("send_mail"));
        assert_eq!(notice(), "« bob@gmail » n'est pas une adresse valide.");
        type_message("bob@x.org", " ", "Corps");
        on_event(&tap("send_mail"));
        assert_eq!(notice(), "Indiquez l'objet du message.");
        type_message("bob@x.org", "Sujet", " \n ");
        on_event(&tap("send_mail"));
        assert_eq!(notice(), "Écrivez votre message.");
        assert!(mock.seen().is_empty(), "nothing reached the server");
        assert!(!STATE.with(|s| s.borrow().compose.sending));
        // Typing in a field lets the stale line go.
        on_event(&TapEvent { name: Some(FIELD_SUBJECT.into()), text: Some("S".into()), ..tap("compose_changed") });
        assert_eq!(notice(), "");
        assert_eq!(state_scope().text("compose_has_status"), Some(""));
    }

    #[test]
    fn the_body_typed_is_read_back_by_its_end_as_it_is_typed() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        composing(&mock.base);
        let changed = |name: &str, text: &str| on_event(&TapEvent { name: Some(name.into()), text: Some(text.into()), ..tap("compose_changed") });
        changed(FIELD_BODY, "Bonjour");
        assert_eq!((state_scope().text("compose_has_preview"), state_scope().text("compose_body_preview")), (Some("1"), Some("Bonjour")));
        changed(FIELD_TO, "x@y.org");
        assert_eq!(state_scope().text("compose_body_preview"), Some("Bonjour"), "another field does not touch it");
        changed(FIELD_BODY, &"mot ".repeat(400));
        let preview = state_scope().text("compose_body_preview").unwrap_or_default().to_string();
        assert!(preview.starts_with('…') && preview.chars().count() <= PREVIEW_MAX_CHARS + 1, "only the end of a long message: {}", preview.chars().count());
        changed(FIELD_BODY, "");
        assert_eq!(state_scope().text("compose_has_preview"), Some(""));
    }

    #[test]
    fn a_message_without_a_known_sender_asks_for_the_accounts_and_says_when_there_is_none() {
        let _ui = testing::ui_lock();
        reset();
        let mock = mail_server();
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.session = Some(testing::test_session(&mock.base));
            s.screen = Screen::Compose;
        });
        type_message("bob@x.org", "Sujet", "Corps");
        on_event(&tap("send_mail"));
        assert_eq!(notice(), "Votre boîte d'envoi n'est pas encore prête. Touchez Envoyer dans un instant.");
        // The accounts come: the default account is inactive, so the active one is the sender.
        testing::wait_until(|| STATE.with(|s| s.borrow().sender.is_some()));
        assert_eq!(STATE.with(|s| s.borrow().sender.clone()), Some(Sender { id: "acc-1".into(), email: "zoe@kubuno.test".into() }));
        assert_eq!(state_scope().text("compose_from"), Some("De : zoe@kubuno.test"));
        assert!(sends(&mock).is_empty(), "the first tap sent nothing");
        // A user whose accounts are all inactive cannot send, and is told so.
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.sender = None;
            s.sender_checked = true;
        });
        on_event(&tap("send_mail"));
        assert_eq!(notice(), "Aucune boîte d'envoi n'est active sur ce compte.");
        assert!(sends(&mock).is_empty());
    }

    #[test]
    fn sending_posts_the_message_under_a_key_and_returns_to_the_list() {
        let _ui = testing::ui_lock();
        reset();
        let mock = mail_server();
        signed_in(testing::test_session(&mock.base));
        testing::wait_until(|| STATE.with(|s| s.borrow().sender.is_some() && s.borrow().threads.len() == 2));
        on_event(&tap("open_compose"));
        type_message("zoe@kubuno.test, Léa <lea@x.org>", "  Test   mobile ", "Bonjour & merci <b>gras</b>\n\nÀ bientôt");
        on_event(&tap("send_mail"));
        assert_eq!(notice(), "Envoi en cours…");
        assert_eq!(state_scope().text("compose_send_bg"), Some(SEND_BUSY), "the button waits");
        on_event(&tap("send_mail")); // a second tap while it is on its way is not a second message
        testing::wait_until(|| screen() == Screen::Inbox);
        let scope = state_scope();
        assert_eq!((scope.text("has_flash"), scope.text("flash")), (Some("1"), Some("Message envoyé.")));
        assert_eq!(typed_draft(), Draft::default(), "the fields are empty again");
        assert_eq!(STATE.with(|s| s.borrow().compose.clone()), Compose::new());
        // The list is reloaded: a message to oneself is in it.
        testing::wait_until(|| mock.seen().iter().filter(|r| r.target.starts_with("/api/v1/mail/threads?")).count() >= 2);
        testing::wait_until(|| state_scope().text("status") == Some(""));

        let all = sends(&mock);
        assert_eq!(all.len(), 1, "one message sent, not two");
        let key = all[0].idempotency_key.clone().expect("an Idempotency-Key");
        assert!(key.len() >= 32, "a UUID: {key}");
        assert_eq!(
            all[0].json(),
            serde_json::json!({
                "account_id": "acc-1",
                "to_addresses": [ { "name": null, "email": "zoe@kubuno.test" }, { "name": "Léa", "email": "lea@x.org" } ],
                "subject": "Test mobile",
                "body_html": "<p>Bonjour &amp; merci &lt;b&gt;gras&lt;/b&gt;</p><p>À bientôt</p>",
            })
        );
        assert!(all[0].bearer && all[0].device_key, "authenticated, with the device key");
        // Tapping the refresh line lets the confirmation go.
        on_event(&tap("refresh"));
        assert_eq!(state_scope().text("has_flash"), Some(""));
        testing::wait_until(|| state_scope().text("status") == Some(""));
    }

    #[test]
    fn a_refused_send_keeps_the_text_and_sending_the_same_message_again_reuses_its_key() {
        let _ui = testing::ui_lock();
        reset();
        let mock = refusing_server(1);
        signed_in(testing::test_session(&mock.base));
        testing::wait_until(|| STATE.with(|s| s.borrow().sender.is_some() && s.borrow().threads.len() == 2));
        on_event(&tap("open_compose"));
        type_message("bob@x.org", "Sujet", "Corps");
        on_event(&tap("send_mail"));
        testing::wait_until(|| !STATE.with(|s| s.borrow().compose.sending));
        assert_eq!(screen(), Screen::Compose, "refused: the screen stays");
        assert!(notice().starts_with("Message refusé par la politique de contenu"), "the server's reason is shown: {}", notice());
        let scope = state_scope();
        assert_eq!((scope.text("compose_status_color"), scope.text("compose_send_bg")), (Some(NOTICE_ERROR), Some(SEND_READY)));
        assert_eq!(typed_draft(), Draft { to: "bob@x.org".into(), subject: "Sujet".into(), body: "Corps".into(), ..Draft::default() }, "the text is still there");
        // The same message again (a tap on Send): same key, so the server can never deliver it twice.
        on_event(&tap("send_mail"));
        testing::wait_until(|| screen() == Screen::Inbox);
        let all = sends(&mock);
        assert_eq!(all.len(), 2);
        assert!(all[0].idempotency_key.is_some());
        assert_eq!(all[0].idempotency_key, all[1].idempotency_key);
        testing::wait_until(|| state_scope().text("status") == Some(""));
    }

    #[test]
    fn a_changed_message_is_a_new_send_under_a_new_key() {
        let _ui = testing::ui_lock();
        reset();
        let mock = refusing_server(2);
        signed_in(testing::test_session(&mock.base));
        testing::wait_until(|| STATE.with(|s| s.borrow().sender.is_some() && s.borrow().threads.len() == 2));
        on_event(&tap("open_compose"));
        type_message("bob@x.org", "Sujet", "Corps");
        on_event(&tap("send_mail"));
        testing::wait_until(|| !STATE.with(|s| s.borrow().compose.sending));
        input_set_value(FIELD_BODY, "Corps corrigé");
        on_event(&tap("send_mail"));
        testing::wait_until(|| !STATE.with(|s| s.borrow().compose.sending));
        let all = sends(&mock);
        assert_eq!(all.len(), 2);
        assert_ne!(all[0].idempotency_key, all[1].idempotency_key, "the message changed: it is another send");
        // Now the second message goes through, under its own key.
        on_event(&tap("send_mail"));
        testing::wait_until(|| screen() == Screen::Inbox);
        let all = sends(&mock);
        assert_eq!(all.len(), 3);
        assert_eq!(all[1].idempotency_key, all[2].idempotency_key);
        assert_eq!(all[2].json()["body_html"], "<p>Corps corrigé</p>");
        testing::wait_until(|| state_scope().text("status") == Some(""));
    }

    /// Pretend a send under `key` is on its way for what is typed.
    fn arm_send(key: &str) {
        let draft = typed_draft();
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.compose.attempt = Some(Attempt { key: key.into(), draft, sender_id: "acc-1".into(), context: compose::Context::default() });
            s.compose.sending = true;
        });
    }

    #[test]
    fn a_lost_connection_a_late_answer_or_an_ended_session_while_sending() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        composing(&mock.base);
        type_message("bob@x.org", "Sujet", "Corps");
        // The answer may have been lost: the message may have left. Say so, keep the text and the key for the retry.
        arm_send("k1");
        finish_send("k1".into(), Err(ApiError::Network { message: "reset".into(), maybe_sent: true }));
        assert!(notice().contains("peut-être parti") && notice().contains("pas envoyé deux fois"), "{}", notice());
        assert!(!STATE.with(|s| s.borrow().compose.sending));
        assert_eq!(STATE.with(|s| s.borrow().compose.attempt.as_ref().map(|a| a.key.clone())).as_deref(), Some("k1"));
        // No connection at all: it did not leave.
        arm_send("k2");
        finish_send("k2".into(), Err(ApiError::Network { message: "refused".into(), maybe_sent: false }));
        assert!(notice().starts_with("Pas de connexion"), "{}", notice());
        // Any other failure.
        arm_send("k3");
        finish_send("k3".into(), Err(ApiError::Http { status: 500, code: None, message: None, retry_after: None, body: None }));
        assert!(notice().starts_with("L'envoi a échoué"), "{}", notice());
        // The same message is being sent already (the key is held): wait.
        arm_send("k4");
        finish_send("k4".into(), Err(ApiError::Http { status: 409, code: Some("CONFLICT".into()), message: None, retry_after: None, body: None }));
        assert!(notice().contains("déjà en cours"), "{}", notice());
        // An answer for a send that is no longer the pending one is ignored.
        finish_send("old".into(), Ok(()));
        assert_eq!(screen(), Screen::Compose);
        assert_eq!(state_scope().text("has_flash"), Some(""));
        assert_eq!(typed_draft().body, "Corps");
        // The session ended while sending: back to the sign-in.
        arm_send("k5");
        finish_send("k5".into(), Err(ApiError::Auth(AuthError::SessionExpired)));
        assert_eq!(screen(), Screen::SignIn);
        assert_eq!(STATE.with(|s| (s.borrow().sender.clone(), s.borrow().compose.clone())), (None, Compose::new()), "nothing of the old session stays");
    }

    #[test]
    fn a_message_that_was_sent_does_not_wipe_the_one_being_written_next() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        composing(&mock.base);
        type_message("bob@x.org", "Sujet", "Corps");
        arm_send("k1");
        // The user closed the screen and began another message before the answer came.
        type_message("lea@x.org", "Autre", "Autre corps");
        finish_send("k1".into(), Ok(()));
        assert_eq!(screen(), Screen::Compose, "the new message keeps the screen");
        assert_eq!(typed_draft(), Draft { to: "lea@x.org".into(), subject: "Autre".into(), body: "Autre corps".into(), ..Draft::default() });
        assert_eq!(state_scope().text("flash"), Some("Message envoyé."));
        assert!(!STATE.with(|s| s.borrow().compose.sending));
        testing::wait_until(|| state_scope().text("status") == Some(""));
        // When the fields still hold what was sent, the screen closes and they empty.
        type_message("bob@x.org", "Sujet", "Corps");
        arm_send("k2");
        finish_send("k2".into(), Ok(()));
        assert_eq!(screen(), Screen::Inbox);
        assert_eq!(typed_draft(), Draft::default());
        testing::wait_until(|| state_scope().text("status") == Some(""));
    }

    #[test]
    fn signing_out_forgets_the_sender_the_draft_and_a_late_account_list() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        composing(&mock.base);
        type_message("bob@x.org", "Sujet", "Corps");
        let gen = STATE.with(|s| s.borrow().sender_gen);
        begin_sign_in();
        assert_eq!(STATE.with(|s| (s.borrow().sender.clone(), s.borrow().sender_checked)), (None, false));
        // An account list that was on its way for the old session is dropped.
        finish_sender(gen, Ok(vec![MailAccount { id: "acc-9".into(), email_address: "old@x.org".into(), is_active: true, ..MailAccount::default() }]));
        assert_eq!(STATE.with(|s| s.borrow().sender.clone()), None);
        sign_out();
        assert_eq!(typed_draft(), Draft::default(), "what was typed belongs to the account that left");
    }

    #[test]
    fn typing_in_the_compose_fields_reaches_the_app_through_the_engine() {
        let _ui = testing::ui_lock();
        use kubuno_mobile_render::{input_key, register_input_fields, InputKey};
        let mock = mail_server();
        composing(&mock.base);
        register_input_fields(&kubuno_mobile_render::view_hits(COMPOSE, 1080, 2340, None, None));
        input_focus(FIELD_TO);
        assert_eq!(input_key(InputKey::Text("zoe@kubuno.test".into())).len(), 1);
        // Enter walks To -> Subject -> Message, then closes the keyboard (the fields have no OnKeyDown).
        assert!(input_key(InputKey::Enter).is_empty());
        assert_eq!(input_focused().as_deref(), Some(FIELD_SUBJECT));
        input_key(InputKey::Text("Sujet".into()));
        input_key(InputKey::Enter);
        assert_eq!(input_focused().as_deref(), Some(FIELD_BODY));
        let events = input_key(InputKey::Text("Bonjour".into()));
        assert_eq!((events[0].handler.as_str(), events[0].name.as_deref(), events[0].text.as_deref()), ("compose_changed", Some(FIELD_BODY), Some("Bonjour")));
        on_event(&events[0]);
        assert_eq!(state_scope().text("compose_body_preview"), Some("Bonjour"));
        input_key(InputKey::Enter);
        assert!(input_focused().is_none());
        assert_eq!(typed_draft(), Draft { to: "zoe@kubuno.test".into(), subject: "Sujet".into(), body: "Bonjour".into(), ..Draft::default() });
        // The fields cap what is typed, as the checks do.
        for (name, cap) in [(FIELD_TO, compose::MAX_TO_CHARS), (FIELD_SUBJECT, compose::MAX_SUBJECT_CHARS), (FIELD_BODY, compose::MAX_BODY_CHARS)] {
            assert!(COMPOSE.contains(&format!(r#"x:Name="{name}""#)) && COMPOSE.contains(&format!(r#"MaxLength="{cap}""#)), "{name}");
        }
    }

    // ── The binding primitives, with the real renderer ───────────────────────────────────────────────────────────

    /// How many pixels of `pm` are exactly the opaque colour `#RRGGBB`.
    fn pixels_of(pm: &kubuno_mobile_render::tiny_skia::Pixmap, hex: &str) -> usize {
        let v = u32::from_str_radix(&hex[1..], 16).expect("hex");
        let (r, g, b) = ((v >> 16) as u8, (v >> 8) as u8, v as u8);
        pm.pixels().iter().filter(|p| (p.red(), p.green(), p.blue(), p.alpha()) == (r, g, b, 255)).count()
    }

    fn render(view: &str) -> kubuno_mobile_render::tiny_skia::Pixmap {
        set_data(state_scope());
        render_view(view, 1080, 2340, None, None).expect("render")
    }

    fn row(id: &str, who: &str, unread: bool, starred: bool, attachment: bool) -> ThreadSummary {
        let mut t = thread(id, "Sujet", who, "2026-10-19T09:42:00Z");
        t.unread_count = i64::from(unread);
        t.is_starred = starred;
        t.has_attachments = attachment;
        t
    }

    fn list_of(rows: Vec<ThreadSummary>) {
        inbox(0);
        STATE.with(|s| s.borrow_mut().threads = rows);
    }

    #[test]
    fn the_star_and_the_paperclip_are_there_only_for_the_rows_that_have_them() {
        let _ui = testing::ui_lock();
        list_of(vec![row("a", "Alice Nguyen", true, false, false), row("b", "Alice Nguyen", true, false, false)]);
        let none = render(INBOX);
        assert_eq!(pixels_of(&none, "#F9AB00"), 0, "no star");
        assert_eq!(pixels_of(&none, "#80868B"), 0, "no paperclip");
        list_of(vec![row("a", "Alice Nguyen", true, true, true), row("b", "Alice Nguyen", true, false, false)]);
        let one = render(INBOX);
        let stars = pixels_of(&one, "#F9AB00");
        assert!(stars > 100, "the starred row has its star: {stars}");
        assert!(pixels_of(&one, "#80868B") > 20, "and its paperclip");
        list_of(vec![row("a", "Alice Nguyen", true, true, false), row("b", "Alice Nguyen", true, true, false)]);
        let two = pixels_of(&render(INBOX), "#F9AB00");
        assert!(two > stars + stars / 2 && two < stars * 3, "one star per starred row: {stars} then {two}");
        assert_eq!(pixels_of(&render(INBOX), "#80868B"), 0, "no attachment: no paperclip");
    }

    #[test]
    fn the_read_rows_are_tinted_and_the_unread_ones_are_white() {
        let _ui = testing::ui_lock();
        list_of(vec![row("a", "Alice Nguyen", true, false, false), row("b", "Alice Nguyen", true, false, false)]);
        assert_eq!(pixels_of(&render(INBOX), ROW_READ), 0, "all unread: no tinted row");
        list_of(vec![row("a", "Alice Nguyen", false, false, false), row("b", "Alice Nguyen", true, false, false)]);
        let one = pixels_of(&render(INBOX), ROW_READ);
        assert!(one > 100_000, "one read row, a band the width of the screen: {one}");
        list_of(vec![row("a", "Alice Nguyen", false, false, false), row("b", "Alice Nguyen", false, false, false)]);
        let two = pixels_of(&render(INBOX), ROW_READ);
        assert!(two > one + one / 2, "two read rows: {one} then {two}");
    }

    #[test]
    fn an_avatar_has_the_colour_the_web_gives_its_sender() {
        let _ui = testing::ui_lock();
        // Values taken from the web client's `avatarColor` (mail-app/helpers.ts) for the same names.
        for (name, web) in [
            ("Alice Nguyen", "#1A73E8"),
            ("Support Kubuno", "#D93025"),
            ("Léa Rousseau", "#007B83"),
            ("Thomas Petit", "#188038"),
            ("Marc Dubois", "#185ABC"),
            ("Éloïse", "#C5221F"),
            ("😀 Smile", "#185ABC"),
            ("zzandroid2@kubuno.local", "#1A73E8"),
            ("", "#1A73E8"),
        ] {
            assert_eq!(avatar_color(name), web, "{name:?}");
        }
        // And it reaches the pixels, in the list and in the reader.
        list_of(vec![row("a", "Support Kubuno", false, false, false), row("b", "Léa Rousseau", false, false, false), row("c", "Thomas Petit", false, false, false)]);
        let list = render(INBOX);
        for web in ["#D93025", "#007B83", "#188038"] {
            assert!(pixels_of(&list, web) > 1000, "{web}");
        }
        inbox(1);
        open_thread(Some(0));
        let mut m = message("m1", "Support Kubuno", "support@kubuno.local", "texte");
        m.received_at = "2026-10-19T09:42:00Z".into();
        let gen = STATE.with(|s| s.borrow().reader_gen);
        finish_thread(gen, Ok(ThreadDetail { thread: thread("t0", "x", "A", ""), messages: vec![m] }));
        assert!(pixels_of(&render(THREAD), "#D93025") > 1000, "the message's avatar in the reader");
    }

    #[test]
    fn the_send_button_is_paler_while_a_message_is_on_its_way() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        composing(&mock.base);
        assert!(pixels_of(&render(COMPOSE), SEND_READY) > 1000);
        assert_eq!(pixels_of(&render(COMPOSE), SEND_BUSY), 0);
        type_message("bob@x.org", "Sujet", "Corps");
        arm_send("k1");
        let busy = render(COMPOSE);
        assert!(pixels_of(&busy, SEND_BUSY) > 1000, "the button is pale");
        assert!(pixels_of(&busy, SEND_READY) < 500, "only the caret of the focused field is that blue");
    }

    #[test]
    fn a_starred_conversation_shows_its_star_in_the_reader() {
        let _ui = testing::ui_lock();
        inbox(1);
        STATE.with(|s| s.borrow_mut().threads[0].is_starred = true);
        open_thread(Some(0));
        assert_eq!(state_scope().text("thread_flagged"), Some("1"));
        assert!(pixels_of(&render(THREAD), "#F9AB00") > 100);
        STATE.with(|s| {
            if let Some(t) = s.borrow_mut().open.as_mut() {
                t.is_starred = false;
            }
        });
        assert_eq!(pixels_of(&render(THREAD), "#F9AB00"), 0);
    }

    #[test]
    fn the_empty_status_lines_are_dropped_not_left_as_blank_rows() {
        let _ui = testing::ui_lock();
        list_of(Vec::new());
        STATE.with(|s| s.borrow_mut().status = String::new());
        let scope = state_scope();
        assert_eq!((scope.text("has_status"), scope.text("has_flash"), scope.text("has_footer")), (Some(""), Some(""), Some("")));
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.status = "Chargement…".into();
            s.flash = "Message envoyé.".into();
        });
        let scope = state_scope();
        assert_eq!((scope.text("has_status"), scope.text("has_flash")), (Some("1"), Some("1")));
        // The status line takes no space when it is empty: the first row sits higher.
        let first_row_y = |scope: Scope| {
            set_data(scope);
            kubuno_mobile_render::view_hits(INBOX, 1080, 2340, None, None).iter().filter(|h| h.name.as_deref() == Some("thread_row")).map(|h| h.rect.y).fold(f32::MAX, f32::min)
        };
        list_of(vec![row("a", "Alice Nguyen", false, false, false)]);
        let without = first_row_y(state_scope());
        STATE.with(|s| s.borrow_mut().status = "Actualisation…".into());
        let with = first_row_y(state_scope());
        assert!(with > without, "a line above the rows pushes them down ({without} then {with}), none leaves them where they were");
    }

    #[test]
    fn the_views_hold_only_the_lists_repeater_and_declare_what_the_app_relies_on() {
        let _ui = testing::ui_lock();
        // The conditionals are Visible flags: the only Repeaters are the lists themselves.
        assert_eq!(INBOX.matches("<Repeater").count(), 1);
        assert_eq!(THREAD.matches("<Repeater").count(), 2);
        assert_eq!(COMPOSE.matches("<Repeater").count(), 1);
        assert_eq!(SEARCH.matches("<Repeater").count(), 1);
        assert_eq!(SETTINGS.matches("<Repeater").count(), 1);
        // The real star and paperclip, and the unread styling: a pair of labels each for the sender and the subject, one
        // bold for an unread conversation and one regular for a read one, plus the bound colours.
        for binding in [r#"Visible="{Bind flagged}""#, r#"Visible="{Bind has_attachments}""#, r#"BackColor="{Bind row_bg}""#, r#"BackColor="{Bind avatar_bg}""#, r#"ForeColor="{Bind date_color}""#] {
            assert_eq!(INBOX.matches(binding).count(), 1, "{binding}");
        }
        assert_eq!(INBOX.matches(r#"Visible="{Bind unread}""#).count(), 2, "the sender and the subject, bold");
        assert_eq!(INBOX.matches(r#"Visible="{Bind read}""#).count(), 2, "the sender and the subject, regular");
        assert!(!INBOX.contains("unread_mark") && !INBOX.contains("{Bind flags}"), "no more dot or « Suivi » text");
        // The handlers the app answers.
        for (view, handler) in [
            (INBOX, "open_thread"), (INBOX, "refresh"), (INBOX, "load_more"), (INBOX, "open_account"), (INBOX, "open_compose"),
            (THREAD, "close_thread"), (THREAD, "retry_thread"),
            (COMPOSE, "close_compose"), (COMPOSE, "send_mail"), (COMPOSE, "compose_changed"),
        ] {
            assert!(view.contains(&format!(r#"="{handler}""#)), "{handler}");
        }
    }

    /// Render the wired screens with sample data to PNG files, to look at the layout without a device:
    /// `KUBUNO_FONT=<font.ttf> KUBUNO_OUT=<dir> cargo test -p kubuno-mail-mobile-common -- --ignored render_wired`.
    #[test]
    #[ignore = "writes PNG files; needs KUBUNO_FONT and KUBUNO_OUT"]
    fn render_wired_screens_to_png() {
        use kubuno_mobile_render::FontHandle;
        let (Ok(font), Ok(out)) = (std::env::var("KUBUNO_FONT"), std::env::var("KUBUNO_OUT")) else { return };
        let font = FontHandle::from_bytes(std::fs::read(font).expect("read font"));
        std::fs::create_dir_all(&out).expect("create out dir");
        let shot = |name: &str, view: &str| {
            let clock = Clock::current();
            set_data(STATE.with(|s| build_scope(&s.borrow(), clock)));
            let pm = render_view(view, 1080, 2340, Some(&font), None).expect("render");
            pm.save_png(std::path::Path::new(&out).join(format!("{name}.png"))).expect("save png");
        };
        // The list: an unread starred conversation with an attachment, long names and subjects, an old one.
        inbox(0);
        let now = time::now_epoch();
        let iso = |ago: i64| epoch_iso((now - ago).max(0));
        let mut rows = Vec::new();
        for (i, (who, subject, ago, unread, star, att)) in [
            ("Alice Nguyen", "Rapport trimestriel à valider avant la réunion de direction de lundi matin", 3600, true, true, true),
            ("Marc Dupont", "Re: Planning de la semaine", 20 * 3600, false, false, false),
            ("Service Comptabilité et Paie du groupe", "Votre note de frais a été approuvée", 5 * 86_400, false, false, false),
            ("", "Photos de l'événement", 400 * 86_400, true, false, true),
        ]
        .into_iter()
        .enumerate()
        {
            let mut t = thread(&format!("t{i}"), subject, who, &iso(ago));
            if who.is_empty() {
                t.last_sender_email = "lea.rousseau@exemple.fr".into();
            }
            t.unread_count = i64::from(unread);
            t.is_starred = star;
            t.has_attachments = att;
            t.message_count = if i == 0 { 4 } else { 1 };
            rows.push(t);
        }
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.threads = rows;
            s.has_more = true;
            s.cursor = Some("c".into());
        });
        shot("inbox", INBOX);
        // The reader.
        open_thread(Some(0));
        let mut m1 = message("m1", "Alice Nguyen", "alice.nguyen@kubuno.com", "Bonjour Camille,\n\nPeux-tu relire le rapport trimestriel avant la réunion de lundi ? J'ai mis à jour les chiffres du T3 et ajouté une section sur les perspectives.\n\nLien : https://exemple.com/tres/long/chemin/vers/un/document/partage/qui-ne-tient-pas/sur-une-ligne/du-tout-du-tout\n\nMerci d'avance !");
        m1.attachments = vec![Attachment { name: "Rapport_T3_2026.pdf".into(), mime: "application/pdf".into(), size: 2_516_582 }];
        m1.received_at = iso(3 * 3600);
        let mut m2 = message("m2", "Camille Martin", "camille@kubuno.com", "Merci Alice ! Je regarde ça cet après-midi.");
        m2.received_at = iso(3600);
        let gen = STATE.with(|s| s.borrow().reader_gen);
        finish_thread(gen, Ok(ThreadDetail { thread: thread("t0", "Rapport trimestriel à valider avant la réunion de direction de lundi matin", "Alice Nguyen", &iso(3600)), messages: vec![m1, m2] }));
        shot("thread", THREAD);
        // The account.
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.account_label = "Zoé Test".into();
            s.account_email = "zoe@kubuno.test".into();
            s.account_username = "zoe".into();
            s.account_server = "dev.kubuno.com".into();
        });
        shot("settings", SETTINGS);
        // The rich HTML message, as the old reader showed the server's text part and as the new one reads it.
        use crate::text::tests::{RICH_HTML, RICH_PLAIN};
        let reader_of = |plain: Option<&str>, html: Option<&str>| {
            inbox(1);
            open_thread(Some(0));
            let mut m = message("m1", "Support Kubuno", "support@kubuno.local", "");
            m.body_text = plain.map(str::to_string);
            m.body_html = html.map(str::to_string);
            m.received_at = iso(3600);
            let gen = STATE.with(|s| s.borrow().reader_gen);
            finish_thread(gen, Ok(ThreadDetail { thread: thread("t0", "Rapport trimestriel", "Support Kubuno", &iso(3600)), messages: vec![m] }));
        };
        // Before: the text part alone (what the reader showed). After: with the HTML part beside it.
        reader_of(Some(&text::tidy(RICH_PLAIN)), None);
        shot("html-before", THREAD);
        reader_of(Some(RICH_PLAIN), Some(RICH_HTML));
        shot("html-after", THREAD);
        // The compose screen: empty and focused, typed, and refused.
        inbox(0);
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.sender = Some(Sender { id: "acc-1".into(), email: "zoe@kubuno.local".into() });
            s.screen = Screen::Compose;
        });
        input_focus(FIELD_TO);
        shot("compose-empty", COMPOSE);
        type_message("alice.nguyen@kubuno.com, bob@exemple.org", "Re: Rapport trimestriel", "Bonjour Alice, voici mes remarques sur le rapport : dans l'ensemble c'est très clair, j'ai juste quelques suggestions sur la section des perspectives.");
        STATE.with(|s| s.borrow_mut().compose.body_preview = text::tail_chars(&typed_draft().body, PREVIEW_MAX_CHARS));
        input_focus(FIELD_BODY);
        shot("compose-typed", COMPOSE);
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.compose.notice = "Indiquez l'objet du message.".into();
            s.compose.notice_is_error = true;
        });
        shot("compose-error", COMPOSE);
        kubuno_mobile_render::input_clear();
    }

    // ── The folders, the labels and the menu ──────────────────────────────────────────────────────────────────────────

    fn named(handler: &str, name: &str) -> TapEvent {
        TapEvent { name: Some(name.to_string()), ..tap(handler) }
    }

    /// A signed-in inbox against the mock `base`.
    fn inbox_on(base: &str) {
        inbox(2);
        STATE.with(|s| s.borrow_mut().session = Some(testing::test_session(base)));
    }

    /// The conversation listings the mock received (their query strings), oldest first.
    fn listings(mock: &testing::Mock) -> Vec<String> {
        mock.seen().into_iter().filter(|r| r.target.starts_with("/api/v1/mail/threads?")).map(|r| r.target).collect()
    }

    #[test]
    fn a_place_of_the_bottom_bar_loads_its_own_list() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        inbox_on(&mock.base);
        on_event(&named("go_folder", "folder_sent"));
        assert_eq!(STATE.with(|s| s.borrow().folder.clone()), Folder::Sent);
        assert!(STATE.with(|s| s.borrow().threads.is_empty()), "the rows of the other place are gone at once");
        let scope = state_scope();
        assert_eq!(scope.text("title"), Some("Envoyés"));
        assert_eq!((scope.text("tab_sent"), scope.text("tab_inbox")), (Some(NAV_ACTIVE), Some(NAV_IDLE)));
        assert_eq!((scope.text("tab_on_sent"), scope.text("tab_off_sent"), scope.text("tab_on_inbox")), (Some("1"), Some(""), Some("")));
        testing::wait_until(|| STATE.with(|s| s.borrow().threads.len() == 2));
        assert_eq!(listings(&mock), ["/api/v1/mail/threads?folder=sent&limit=30"]);

        on_event(&named("go_folder", "folder_starred"));
        testing::wait_until(|| listings(&mock).len() == 2);
        assert_eq!(listings(&mock)[1], "/api/v1/mail/threads?starred=true&limit=30");
        on_event(&named("go_folder", "folder_trash"));
        testing::wait_until(|| listings(&mock).len() == 3);
        assert_eq!(listings(&mock)[2], "/api/v1/mail/threads?folder=trash&limit=30");
        on_event(&named("go_folder", "folder_nonsense"));
        assert_eq!(STATE.with(|s| s.borrow().folder.clone()), Folder::Trash, "an unknown place changes nothing");
    }

    #[test]
    fn the_menu_lists_the_labels_and_the_unread_counters_and_a_label_opens_its_conversations() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        inbox_on(&mock.base);
        on_event(&tap("open_menu"));
        assert_eq!(view_index(), IDX_MENU);
        testing::wait_until(|| STATE.with(|s| !s.borrow().labels.is_empty() && s.borrow().counts.is_some()));
        let scope = state_scope();
        let names: Vec<&str> = scope.items("menu_labels").expect("labels").iter().filter_map(|l| l.text("label_name")).collect();
        assert_eq!(names, ["factures", "Voyages"], "the user's labels by name, the system ones left out");
        assert_eq!((scope.text("menu_has_labels"), scope.text("menu_has_unread_inbox"), scope.text("menu_unread_inbox")), (Some("1"), Some("1"), Some("3")));
        assert_eq!(scope.text("menu_unread_spam"), Some("99+"));
        assert_eq!(scope.text("menu_has_unread_sent"), Some(""), "a folder with nothing unread shows no counter");
        assert_eq!(scope.text("menu_bg_inbox"), Some(MENU_ACTIVE_BG));

        let mut tapped = tap("open_label");
        tapped.item = Some(1);
        on_event(&tapped);
        assert_eq!(screen(), Screen::Inbox, "the label's list is shown");
        assert_eq!(STATE.with(|s| s.borrow().folder.clone()), Folder::Label { id: "l2".into(), name: "Voyages".into() });
        assert_eq!(state_scope().text("title"), Some("Voyages"));
        testing::wait_until(|| !listings(&mock).is_empty());
        assert_eq!(listings(&mock)[0], "/api/v1/mail/threads?label_id=l2&limit=30");
        on_event(&tap("open_menu"));
        on_event(&tap("close_menu"));
        assert_eq!(screen(), Screen::Inbox);
    }

    #[test]
    fn the_drafts_are_listed_as_rows() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        inbox_on(&mock.base);
        on_event(&named("go_folder", "folder_drafts"));
        testing::wait_until(|| STATE.with(|s| s.borrow().threads.len() == 2));
        let scope = state_scope();
        let rows = scope.items("threads").expect("rows");
        assert_eq!(rows[0].text("sender"), Some("Brouillon : Alice Nguyen"));
        assert_eq!(rows[0].text("subject"), Some("Planning"));
        assert_eq!(rows[0].text("snippet"), Some("Bonjour Alice"));
        assert_eq!(rows[1].text("sender"), Some("Brouillon : (sans destinataire)"));
        assert_eq!(rows[1].text("subject"), Some("(sans objet)"));
        assert_eq!(STATE.with(|s| s.borrow().drafts.len()), 2);
        assert!(listings(&mock).is_empty(), "the drafts have their own endpoint, not the conversation listing");
    }

    #[test]
    fn an_empty_place_says_so_and_a_reply_for_another_place_is_dropped() {
        let _ui = testing::ui_lock();
        inbox(1);
        go_folder(Folder::Archive); // no session: nothing is asked, the list is empty
        assert!(STATE.with(|s| s.borrow().threads.is_empty()));
        let gen = STATE.with(|s| s.borrow().list_gen);
        finish_load(gen.wrapping_sub(1), Ok(page(&["old"], false, None)));
        assert!(STATE.with(|s| s.borrow().threads.is_empty()), "the answer of the place left behind is ignored");
        finish_load(gen, Ok(ThreadPage::default()));
        assert_eq!(state_scope().text("status"), Some("Aucun message archivé."));
    }

    // ── Acting on conversations ───────────────────────────────────────────────────────────────────────────────────────

    /// The writes (anything but a GET) the mock received, as `METHOD path`, oldest first.
    fn writes(mock: &testing::Mock) -> Vec<String> {
        mock.seen().into_iter().filter(|r| r.method != "GET").map(|r| format!("{} {}", r.method, r.target.trim_start_matches("/api/v1/mail"))).collect()
    }

    fn ids() -> Vec<String> {
        STATE.with(|s| s.borrow().threads.iter().map(|t| t.id.clone()).collect())
    }

    fn flash() -> String {
        state_scope().text("flash").unwrap_or_default().to_string()
    }

    /// The reader on conversation `id` (no fetch), over the list of `inbox_on`.
    fn reader_on(id: &str) {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.open = s.threads.iter().find(|t| t.id == id).cloned();
            s.screen = Screen::Thread;
        });
    }

    #[test]
    fn archiving_takes_the_row_out_at_once_and_tells_the_server() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        inbox_on(&mock.base);
        actions::apply(actions::Action::Move(actions::Dest::Archive), vec!["t0".into()]);
        assert_eq!(ids(), ["t1"], "the row left before the server answered");
        testing::wait_until(|| flash() == "Conversation archivée.");
        assert_eq!(writes(&mock), ["POST /threads/t0/move"]);
        let body = mock.seen().into_iter().find(|r| r.method == "POST").map(|r| r.json());
        assert_eq!(body, Some(serde_json::json!({ "folder": "archive" })));
        // From the archive itself, "archive" leaves the row where it is; from the starred list too.
        go_folder(Folder::Archive);
        STATE.with(|s| s.borrow_mut().threads = vec![thread("a1", "x", "A", "")]);
        actions::apply(actions::Action::Move(actions::Dest::Archive), vec!["a1".into()]);
        assert_eq!(ids(), ["a1"]);
    }

    #[test]
    fn a_failed_move_puts_the_row_back_where_it_was_and_says_so() {
        let _ui = testing::ui_lock();
        let mock = testing::serve(|path, query| if path.ends_with("/move") { (500, r#"{"error":"INTERNAL"}"#.to_string()) } else { mail_routes(path, query) });
        inbox_on(&mock.base);
        STATE.with(|s| s.borrow_mut().threads = (0..4).map(|i| thread(&format!("t{i}"), "s", "A", "")).collect());
        actions::apply(actions::Action::Move(actions::Dest::Spam), vec!["t1".into(), "t2".into()]);
        assert_eq!(ids(), ["t0", "t3"]);
        testing::wait_until(|| flash().starts_with("L'action a échoué"));
        assert_eq!(ids(), ["t0", "t1", "t2", "t3"], "both rows are back, in their places");
    }

    #[test]
    fn the_star_flips_at_once_and_the_servers_answer_settles_it() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        inbox_on(&mock.base);
        reader_on("t0");
        on_event(&named("toggle_star", "star_off"));
        assert!(STATE.with(|s| s.borrow().threads[0].is_starred && s.borrow().open.as_ref().is_some_and(|t| t.is_starred)));
        assert_eq!((state_scope().text("thread_flagged"), state_scope().text("thread_unflagged")), (Some("1"), Some("")));
        testing::wait_until(|| flash() == "Conversation suivie.");
        assert_eq!(writes(&mock), ["POST /threads/t0/star"]);
        // Starring what is starred already asks nothing.
        actions::apply(actions::Action::SetStar(true), vec!["t0".into()]);
        assert_eq!(writes(&mock).len(), 1);
        // In the starred list, unstarring removes the row.
        go_folder(Folder::Starred);
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.threads = vec![ThreadSummary { is_starred: true, ..thread("s1", "x", "A", "") }];
        });
        actions::apply(actions::Action::SetStar(false), vec!["s1".into()]);
        assert!(ids().is_empty());
    }

    #[test]
    fn a_delete_asks_first_and_only_a_yes_puts_the_conversation_in_the_trash() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        inbox_on(&mock.base);
        reader_on("t0");
        on_event(&named("trash_thread", "trash"));
        assert_eq!(view_index(), IDX_CONFIRM);
        let scope = state_scope();
        assert_eq!((scope.text("confirm_title"), scope.text("confirm_message")), (Some("Supprimer la conversation ?"), Some("Elle sera placée dans la corbeille.")));
        on_event(&tap("confirm_no"));
        assert_eq!(screen(), Screen::Thread, "cancelled: back on the reader, nothing sent");
        assert_eq!(ids(), ["t0", "t1"]);
        assert!(writes(&mock).is_empty());
        on_event(&named("trash_thread", "trash"));
        on_event(&tap("confirm_yes"));
        assert_eq!(screen(), Screen::Inbox, "the reader is left for the list");
        assert_eq!(ids(), ["t1"]);
        testing::wait_until(|| flash() == "Conversation placée dans la corbeille.");
        assert_eq!(writes(&mock), ["DELETE /threads/t0"]);
        // Several at once name their count.
        actions::ask_trash(vec!["a".into(), "b".into(), "c".into()]);
        assert_eq!(state_scope().text("confirm_title"), Some("Supprimer 3 conversations ?"));
    }

    #[test]
    fn archive_unread_and_the_sheets_act_on_the_open_conversation() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        inbox_on(&mock.base);
        reader_on("t0");
        on_event(&named("unread_thread", "unread"));
        assert_eq!(screen(), Screen::Inbox);
        assert_eq!(STATE.with(|s| s.borrow().threads[0].unread_count), 1, "marked unread at once");
        testing::wait_until(|| flash() == "Conversation marquée comme non lue.");
        assert_eq!(mock.seen().last().map(|r| (r.target.as_str(), r.json())), Some(("/api/v1/mail/threads/t0/read", serde_json::json!({ "is_read": false }))));

        reader_on("t1");
        on_event(&named("thread_menu", "more"));
        assert_eq!(view_index(), IDX_THREAD_MENU);
        assert_eq!(state_scope().text("sheet_star_label"), Some("Suivre"));
        on_event(&named("sheet_move", "act_move"));
        assert_eq!(view_index(), IDX_MOVE);
        assert_eq!(state_scope().text("move_has_inbox"), Some(""), "the place the list shows is not offered");
        assert_eq!(state_scope().text("move_has_spam"), Some("1"));
        on_event(&named("move_to", "to_spam"));
        assert_eq!(screen(), Screen::Inbox);
        assert_eq!(ids(), ["t0"]);
        testing::wait_until(|| flash() == "Conversation signalée comme spam.");
        assert_eq!(writes(&mock).last().map(String::as_str), Some("POST /threads/t1/move"));
        on_event(&tap("close_sheet"));
        assert_eq!(screen(), Screen::Inbox);
    }

    #[test]
    fn labels_are_added_and_removed_from_the_label_sheet() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        inbox_on(&mock.base);
        STATE.with(|s| s.borrow_mut().labels = vec![Label { id: "l1".into(), name: "Factures".into(), is_system: false }, Label { id: "l2".into(), name: "Voyages".into(), is_system: false }]);
        reader_on("t0");
        on_event(&tap("thread_menu"));
        on_event(&named("sheet_labels", "act_labels"));
        assert_eq!(view_index(), IDX_LABELS);
        let checked = || state_scope().items("sheet_labels").expect("labels").iter().map(|l| l.text("label_checked").unwrap_or("?").to_string()).collect::<Vec<_>>();
        assert_eq!(checked(), ["", ""]);
        let mut row = tap("toggle_label");
        row.item = Some(1);
        on_event(&row);
        assert_eq!(checked(), ["", "1"], "the sheet stays open and the check shows at once");
        assert_eq!(view_index(), IDX_LABELS);
        testing::wait_until(|| writes(&mock).len() == 1);
        assert_eq!(writes(&mock), ["POST /threads/t0/labels/l2"]);
        on_event(&row);
        testing::wait_until(|| writes(&mock).len() == 2);
        assert_eq!(writes(&mock)[1], "DELETE /threads/t0/labels/l2");
        assert_eq!(checked(), ["", ""]);
        // In a label's list, taking the label off removes the row.
        go_folder(Folder::Label { id: "l1".into(), name: "Factures".into() });
        STATE.with(|s| s.borrow_mut().threads = vec![ThreadSummary { labels: vec![Label { id: "l1".into(), name: "Factures".into(), is_system: false }], ..thread("f1", "x", "A", "") }]);
        actions::apply(actions::Action::Label { id: "l1".into(), add: false }, vec!["f1".into()]);
        assert!(ids().is_empty());
    }

    #[test]
    fn what_leaves_the_list_and_what_has_nothing_to_do_is_decided_before_any_call() {
        use actions::Dest;
        assert!(actions::leaves_list_for_tests(&Folder::Inbox, Dest::Archive));
        assert!(!actions::leaves_list_for_tests(&Folder::Archive, Dest::Archive));
        assert!(actions::leaves_list_for_tests(&Folder::Spam, Dest::Inbox));
        assert!(!actions::leaves_list_for_tests(&Folder::All, Dest::Trash));
        assert!(!actions::leaves_list_for_tests(&Folder::Starred, Dest::Archive));
        assert!(!actions::leaves_list_for_tests(&Folder::Label { id: "l".into(), name: "x".into() }, Dest::Spam));
        // Nothing is asked of the server for an action without effect.
        let _ui = testing::ui_lock();
        let mock = mail_server();
        inbox_on(&mock.base);
        actions::apply(actions::Action::SetRead(true), vec!["t0".into(), "t1".into()]);
        actions::apply(actions::Action::Label { id: "l1".into(), add: false }, vec!["t0".into()]);
        assert!(writes(&mock).is_empty());
    }

    // ── Selecting several conversations ───────────────────────────────────────────────────────────────────────────────

    fn tap_row(handler: &str, item: usize) {
        let mut ev = tap(handler);
        ev.item = Some(item);
        on_event(&ev);
    }

    fn selected_ids() -> Vec<String> {
        STATE.with(|s| s.borrow().selection.clone())
    }

    /// An inbox of `n` conversations, `unread` of the first ones unread, in selection mode.
    fn selecting_on(base: &str, n: usize, unread: usize) {
        inbox(n);
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.session = Some(testing::test_session(base));
            for t in s.threads.iter_mut().take(unread) {
                t.unread_count = 1;
            }
        });
        on_event(&tap("select_mode"));
    }

    #[test]
    fn the_select_button_turns_taps_into_ticks_and_the_bar_counts_them() {
        let _ui = testing::ui_lock();
        inbox(4);
        let scope = state_scope();
        assert_eq!((scope.text("bar_normal"), scope.text("bar_select"), scope.text("fab")), (Some("1"), Some(""), Some("1")));
        on_event(&tap("select_mode"));
        let scope = state_scope();
        assert_eq!((scope.text("bar_normal"), scope.text("bar_select"), scope.text("fab")), (Some(""), Some("1"), Some("")));
        assert_eq!(scope.text("select_count"), Some("Sélectionnez des conversations"));
        tap_row("open_thread", 1);
        assert_eq!(screen(), Screen::Inbox, "a tap ticks, it does not open");
        tap_row("open_thread", 3);
        assert_eq!(selected_ids(), ["t1", "t3"]);
        let scope = state_scope();
        assert_eq!(scope.text("select_count"), Some("2 sélectionnées"));
        let rows = scope.items("threads").expect("rows");
        assert_eq!((rows[1].text("selected"), rows[1].text("unselected"), rows[1].text("row_bg")), (Some("1"), Some(""), Some(selection::ROW_SELECTED)));
        assert_eq!((rows[0].text("selected"), rows[0].text("unselected")), (Some(""), Some("1")));
        tap_row("open_thread", 1);
        assert_eq!(selected_ids(), ["t3"], "a second tap unticks");
        assert_eq!(state_scope().text("select_count"), Some("1 sélectionnée"));
        on_event(&tap("select_all"));
        assert_eq!(selected_ids().len(), 4);
        on_event(&tap("select_all"));
        assert!(selected_ids().is_empty(), "all ticked: the same button clears");
        tap_row("open_thread", 0);
        on_event(&tap("cancel_select"));
        assert!(selected_ids().is_empty() && !STATE.with(|s| s.borrow().selecting), "closing the bar forgets the ticks");
        tap_row("open_thread", 2);
        assert_eq!(screen(), Screen::Thread, "outside the mode a tap opens");
    }

    #[test]
    fn a_long_press_on_a_row_starts_the_selection_with_it_ticked() {
        let _ui = testing::ui_lock();
        inbox(4);
        tap_row("select_row", 2);
        assert_eq!(screen(), Screen::Inbox, "a long press selects, it does not open");
        assert_eq!(selected_ids(), ["t2"]);
        assert_eq!(state_scope().text("bar_select"), Some("1"));
        tap_row("select_row", 0);
        assert_eq!(selected_ids(), ["t2", "t0"], "in the mode a long press ticks like a tap");
        on_event(&tap("cancel_select"));
        assert!(selected_ids().is_empty());
    }

    #[test]
    fn the_app_ticks_on_a_touch_only_once_a_minute() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        inbox_on(&mock.base);
        let ticks = || mock.seen().iter().filter(|r| r.target.contains("/threads?folder=inbox")).count();
        STATE.with(|s| s.borrow_mut().last_tick = None);
        sync::tick_if_due();
        let started = ticks();
        assert!(STATE.with(|s| s.borrow().last_tick.is_some()), "the first touch starts the clock");
        sync::tick_if_due();
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert_eq!(ticks(), started, "not due: no request");
        STATE.with(|s| s.borrow_mut().last_tick = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(61)));
        sync::tick_if_due();
        testing::wait_until(|| ticks() > started);
    }

    #[test]
    fn a_bulk_archive_acts_on_every_ticked_conversation_and_leaves_the_mode() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        selecting_on(&mock.base, 4, 0);
        tap_row("open_thread", 0);
        tap_row("open_thread", 2);
        on_event(&tap("bulk_archive"));
        assert_eq!(ids(), ["t1", "t3"]);
        assert!(!STATE.with(|s| s.borrow().selecting) && selected_ids().is_empty());
        testing::wait_until(|| flash() == "2 conversations archivées.");
        assert_eq!(writes(&mock), ["POST /threads/t0/move", "POST /threads/t2/move"]);
        // With nothing ticked a bulk button does nothing.
        on_event(&tap("select_mode"));
        on_event(&tap("bulk_archive"));
        on_event(&tap("bulk_trash"));
        assert_eq!(view_index(), IDX_INBOX);
        assert_eq!(writes(&mock).len(), 2);
    }

    #[test]
    fn a_bulk_delete_asks_with_the_count_and_a_bulk_read_follows_what_is_unread() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        selecting_on(&mock.base, 3, 1);
        tap_row("open_thread", 0);
        tap_row("open_thread", 1);
        let scope = state_scope();
        assert_eq!((scope.text("select_has_unread"), scope.text("select_all_read")), (Some("1"), Some("")));
        on_event(&tap("bulk_trash"));
        assert_eq!(view_index(), IDX_CONFIRM);
        assert_eq!(state_scope().text("confirm_title"), Some("Supprimer 2 conversations ?"));
        on_event(&tap("confirm_no"));
        assert_eq!(screen(), Screen::Inbox);
        assert_eq!(selected_ids(), ["t0", "t1"], "cancelled: the ticks stay");
        on_event(&tap("bulk_read"));
        assert_eq!(STATE.with(|s| s.borrow().threads.iter().map(|t| t.unread_count).collect::<Vec<_>>()), [0, 0, 0], "something unread: the bar marks read");
        testing::wait_until(|| writes(&mock).len() == 1 && !flash().is_empty());
        assert_eq!(writes(&mock), ["POST /threads/t0/read"], "t1 was read already: no call for it");
        // Everything ticked is read now: the same button marks unread.
        on_event(&tap("select_mode"));
        tap_row("open_thread", 1);
        assert_eq!((state_scope().text("select_has_unread"), state_scope().text("select_all_read")), (Some(""), Some("1")));
        on_event(&tap("bulk_read"));
        assert_eq!(STATE.with(|s| s.borrow().threads[1].unread_count), 1);
        // The delete, confirmed.
        on_event(&tap("select_mode"));
        tap_row("open_thread", 0);
        tap_row("open_thread", 2);
        on_event(&tap("bulk_trash"));
        on_event(&tap("confirm_yes"));
        assert_eq!(ids(), ["t1"]);
        assert!(!STATE.with(|s| s.borrow().selecting));
        testing::wait_until(|| writes(&mock).iter().filter(|w| w.starts_with("DELETE")).count() == 2);
    }

    #[test]
    fn the_sheet_of_the_bar_acts_on_the_selection() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        selecting_on(&mock.base, 3, 0);
        on_event(&tap("bulk_more"));
        assert_eq!(view_index(), IDX_INBOX, "nothing ticked: no sheet");
        tap_row("open_thread", 0);
        tap_row("open_thread", 1);
        on_event(&tap("bulk_more"));
        assert_eq!(view_index(), IDX_THREAD_MENU);
        assert_eq!(state_scope().text("sheet_count"), Some("2 conversations"));
        on_event(&tap("sheet_star"));
        assert_eq!(screen(), Screen::Inbox);
        assert_eq!(STATE.with(|s| s.borrow().threads.iter().filter(|t| t.is_starred).count()), 2);
        testing::wait_until(|| writes(&mock).len() == 2);
        assert!(!STATE.with(|s| s.borrow().selecting));
        // Another place: the ticks do not follow.
        selecting_on(&mock.base, 3, 0);
        tap_row("open_thread", 0);
        go_folder(Folder::Sent);
        assert!(selected_ids().is_empty() && !STATE.with(|s| s.borrow().selecting));
        // The drafts are selectable (to delete them), without the actions that are for conversations.
        go_folder(Folder::Drafts);
        on_event(&tap("select_mode"));
        assert!(STATE.with(|s| s.borrow().selecting));
        assert_eq!((state_scope().text("can_select"), state_scope().text("select_mail_actions")), (Some("1"), Some("")));
    }

    // ── Replying, forwarding, Cc and the sender ───────────────────────────────────────────────────────────────────────

    /// The reader on a conversation whose last message is from Alice to the user, with the user's account known.
    fn reading_a_message(base: &str) {
        inbox_on(base);
        let mut m = message("m7", "Alice Nguyen", "alice@kubuno.test", "On se voit lundi ?");
        m.to = vec![Address { name: "Zoé".into(), email: "zoe@kubuno.test".into() }, Address { name: String::new(), email: "bob@x.org".into() }];
        m.cc = vec![Address { name: "Carl".into(), email: "carl@y.net".into() }];
        m.subject = "Plan".into();
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.thread_msgs = vec![m];
            s.accounts = vec![MailAccount { id: "acc-1".into(), email_address: "zoe@kubuno.test".into(), is_active: true, ..MailAccount::default() }];
            s.sender = Some(Sender { id: "acc-1".into(), email: "zoe@kubuno.test".into() });
            s.sender_checked = true;
        });
        reader_on("t0");
    }

    #[test]
    fn a_reply_opens_the_compose_screen_filled_and_closing_goes_back_to_the_reader() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        reading_a_message(&mock.base);
        on_event(&named("reply_thread", "reply_button"));
        assert_eq!(view_index(), IDX_COMPOSE);
        assert_eq!(input_value(FIELD_TO).as_deref(), Some("Alice Nguyen <alice@kubuno.test>"));
        assert_eq!(input_value(FIELD_SUBJECT).as_deref(), Some("Re: Plan"));
        assert_eq!(input_value(FIELD_BODY).as_deref(), Some(""));
        assert_eq!(input_focused().as_deref(), Some(FIELD_BODY), "the keyboard goes to the message: the recipient is there");
        let scope = state_scope();
        assert_eq!(scope.text("compose_title"), Some("Répondre"));
        assert_eq!((scope.text("compose_has_quote"), scope.text("compose_has_cc")), (Some("1"), Some("")));
        assert!(scope.text("compose_quote").is_some_and(|q| q.contains("> On se voit lundi ?")));
        on_event(&tap("close_compose"));
        assert_eq!(screen(), Screen::Thread, "back to the conversation it was opened from");
        assert!(STATE.with(|s| s.borrow().open.is_some()));
    }

    #[test]
    fn a_reply_to_all_fills_cc_and_the_message_is_sent_with_its_quote_and_the_answered_id() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        reading_a_message(&mock.base);
        on_event(&named("replyall_thread", "replyall_button"));
        assert_eq!(input_value(FIELD_TO).as_deref(), Some("Alice Nguyen <alice@kubuno.test>, bob@x.org"), "the user is left out");
        assert_eq!(input_value(FIELD_CC).as_deref(), Some("Carl <carl@y.net>"));
        assert_eq!(state_scope().text("compose_has_cc"), Some("1"));
        input_set_value(FIELD_BODY, "Lundi, oui.");
        on_event(&tap("send_mail"));
        testing::wait_until(|| screen() == Screen::Inbox);
        let sent = sends(&mock);
        assert_eq!(sent.len(), 1);
        let body = sent[0].json();
        assert_eq!(body["reply_to_id"], "m7");
        assert_eq!(body["subject"], "Re: Plan");
        assert_eq!(body["to_addresses"][1], serde_json::json!({ "name": null, "email": "bob@x.org" }));
        assert_eq!(body["cc_addresses"][0], serde_json::json!({ "name": "Carl", "email": "carl@y.net" }));
        assert!(body.get("bcc_addresses").is_none(), "an empty Bcc is not sent");
        let html = body["body_html"].as_str().unwrap_or_default();
        assert!(html.starts_with("<p>Lundi, oui.</p><br><div>Le "), "{html}");
        assert!(html.contains("a écrit :</div><blockquote><p>On se voit lundi ?</p></blockquote>"), "{html}");
        assert!(STATE.with(|s| s.borrow().open.is_none() && s.borrow().compose.quote_html.is_empty()), "the reader is left and the compose state is fresh");
    }

    #[test]
    fn a_forward_needs_no_text_of_its_own_and_a_dropped_quote_is_not_sent() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        reading_a_message(&mock.base);
        on_event(&named("forward_thread", "forward_button"));
        assert_eq!(state_scope().text("compose_title"), Some("Transférer"));
        assert_eq!(input_value(FIELD_SUBJECT).as_deref(), Some("Fwd: Plan"));
        assert_eq!(input_focused().as_deref(), Some(FIELD_TO), "a forward starts with the recipient");
        input_set_value(FIELD_TO, "lea@x.org");
        on_event(&tap("send_mail"));
        testing::wait_until(|| screen() == Screen::Inbox);
        let body = sends(&mock)[0].json();
        assert!(body.get("reply_to_id").is_none(), "a forward answers nothing");
        let html = body["body_html"].as_str().unwrap_or_default();
        assert!(html.contains("Message transféré") && html.contains("On se voit lundi ?"), "{html}");

        // A reply without its quote, and without text, is refused; with text it is sent bare.
        reading_a_message(&mock.base);
        on_event(&named("reply_thread", "reply_button"));
        on_event(&named("drop_quote", "drop_quote_button"));
        assert_eq!(state_scope().text("compose_has_quote"), Some(""));
        on_event(&tap("send_mail"));
        assert_eq!(notice(), "Écrivez votre message.");
        input_set_value(FIELD_BODY, "Merci");
        on_event(&tap("send_mail"));
        testing::wait_until(|| sends(&mock).len() == 2);
        assert_eq!(sends(&mock)[1].json()["body_html"], "<p>Merci</p>");
    }

    #[test]
    fn cc_and_bcc_are_typed_behind_the_toggle_and_the_sender_can_be_switched() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        composing(&mock.base);
        assert_eq!((state_scope().text("compose_has_cc"), state_scope().text("compose_cc_label")), (Some(""), Some("Cc/Cci")));
        on_event(&tap("toggle_cc"));
        assert_eq!((state_scope().text("compose_has_cc"), state_scope().text("compose_cc_label")), (Some("1"), Some("Masquer Cc/Cci")));
        type_message("zoe@kubuno.test", "Sujet", "Corps");
        input_set_value(FIELD_CC, "lea@x.org");
        input_set_value(FIELD_BCC, "bob@y.org");
        // Two active accounts: the From line offers to change, and a tap picks the next.
        STATE.with(|s| {
            s.borrow_mut().accounts = vec![
                MailAccount { id: "acc-1".into(), email_address: "zoe@kubuno.test".into(), is_active: true, ..MailAccount::default() },
                MailAccount { id: "acc-2".into(), email_address: "zoe@autre.org".into(), is_active: true, ..MailAccount::default() },
                MailAccount { id: "acc-3".into(), email_address: "old@x.org".into(), is_active: false, ..MailAccount::default() },
            ];
        });
        assert_eq!(state_scope().text("compose_from"), Some("De : zoe@kubuno.test (changer)"));
        on_event(&named("cycle_sender", "compose_from_row"));
        assert_eq!(state_scope().text("compose_from"), Some("De : zoe@autre.org (changer)"));
        on_event(&tap("send_mail"));
        testing::wait_until(|| screen() == Screen::Inbox);
        let body = sends(&mock)[0].json();
        assert_eq!(body["account_id"], "acc-2", "the chosen account sends");
        assert_eq!(body["cc_addresses"][0]["email"], "lea@x.org");
        assert_eq!(body["bcc_addresses"][0]["email"], "bob@y.org");
        assert_eq!(input_value(FIELD_CC).as_deref(), Some(""), "the fields are emptied after the send");
    }

    #[test]
    fn the_settings_list_the_mail_accounts() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        inbox_on(&mock.base);
        on_event(&tap("open_account"));
        testing::wait_until(|| !STATE.with(|s| s.borrow().accounts.is_empty()));
        let scope = state_scope();
        assert_eq!(scope.text("has_mail_accounts"), Some("1"));
        let rows = scope.items("mail_accounts").expect("rows");
        let zoe = rows.iter().find(|r| r.text("mail_email") == Some("zoe@kubuno.test")).expect("the hosted mailbox");
        assert_eq!(zoe.text("mail_kind"), Some("Boîte hébergée"));
        let old = rows.iter().find(|r| r.text("mail_email") == Some("old@kubuno.test")).expect("the old one");
        assert_eq!(old.text("mail_kind"), Some("Compte externe - désactivée"));
        assert!(STATE.with(|s| s.borrow().sender.is_some()), "the sender is known once the accounts are");
    }

    // ── Offline cache, sync tick, notification hook ──────────────────────────────────────────────────────────────────

    static NOTIFIED: std::sync::Mutex<Vec<Notification>> = std::sync::Mutex::new(Vec::new());

    fn fake_notify(n: &Notification) {
        if let Ok(mut v) = NOTIFIED.lock() {
            v.push(n.clone());
        }
    }

    #[test]
    fn a_tick_learns_the_unread_first_then_announces_only_what_is_new() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        inbox_on(&mock.base);
        NOTIFIED.lock().map(|mut v| v.clear()).ok();
        set_notify_hook(fake_notify);
        sync_tick();
        testing::wait_until(|| STATE.with(|s| s.borrow().synced_unread.is_some()));
        assert!(NOTIFIED.lock().map(|v| v.is_empty()).unwrap_or(false), "the first tick only learns what is there");
        // One of the two unread conversations was already known: the other is the new mail.
        STATE.with(|s| s.borrow_mut().synced_unread = Some(vec!["t1".into()]));
        sync_tick();
        testing::wait_until(|| NOTIFIED.lock().map(|v| !v.is_empty()).unwrap_or(false));
        let got = NOTIFIED.lock().map(|v| v.clone()).unwrap_or_default();
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].thread_id.as_str(), got[0].title.as_str(), got[0].body.as_str(), got[0].new_count), ("t2", "Alice Nguyen", "Sujet t2", 1));
    }

    #[test]
    fn a_notification_opens_its_conversation_and_back_goes_to_the_inbox() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        inbox_on(&mock.base);
        deep_link_thread("../etc");
        assert_eq!(screen(), Screen::Inbox, "an unsafe id is ignored");
        deep_link_thread("t2");
        assert_eq!(screen(), Screen::Thread);
        assert_eq!(STATE.with(|s| s.borrow().open.as_ref().map(|t| t.id.clone())).as_deref(), Some("t2"));
        on_event(&tap("close_thread"));
        assert_eq!(screen(), Screen::Inbox);
        // A conversation that is not in the list opens too (the reader asks the server for it).
        deep_link_thread("t9");
        assert_eq!(STATE.with(|s| s.borrow().open.as_ref().map(|t| t.id.clone())).as_deref(), Some("t9"));
    }

    #[test]
    fn the_cached_inbox_shows_at_once_and_a_cached_conversation_survives_a_failed_fetch() {
        let _ui = testing::ui_lock();
        cache::TEST_ON.store(true, std::sync::atomic::Ordering::SeqCst);
        let mock = mail_server();
        inbox(0);
        STATE.with(|s| s.borrow_mut().session = Some(testing::test_session(&mock.base)));
        let account = STATE.with(|s| cache::account_of_session(s.borrow().session.as_ref().expect("session")));
        // The cache lives in the app's cache directory: point it at a temporary folder for this test.
        let root = std::env::temp_dir().join(format!("kubuno-mail-lib-test-{}", std::process::id()));
        kubuno_mobile_platform::storage::install(std::sync::Arc::new(kubuno_mobile_platform::storage::FixedStorage { files: root.join("files"), cache: root.join("cache") }));
        let dir = kubuno_mobile_platform::storage::AppDir::cache();
        cache::save_list(&dir, &account, &[ThreadSummary { id: "c1".into(), subject: "En cache".into(), unread_count: 1, ..ThreadSummary::default() }]);
        cache::restore_inbox();
        assert_eq!(ids(), ["c1"], "the list kept last time shows before the network answers");
        let mut kept = message("mc", "Alice", "alice@kubuno.test", "Texte gardé");
        kept.subject = "En cache".into();
        cache::save_thread(&dir, &account, "cached-404", &[kept]);
        STATE.with(|s| s.borrow_mut().threads = vec![ThreadSummary { id: "cached-404".into(), ..ThreadSummary::default() }]);
        open_thread(Some(0));
        testing::wait_until(|| mock.seen().iter().any(|r| r.target.ends_with("/threads/cached-404")));
        // Let the failed answer (a 404) be handled.
        let waited = std::time::Instant::now();
        testing::wait_until(|| waited.elapsed() > std::time::Duration::from_millis(400));
        assert_eq!(STATE.with(|s| s.borrow().thread_msgs.len()), 1, "the cached copy stays when the server cannot be reached");
        assert_eq!(state_scope().items("messages").map(<[_]>::len), Some(1));
        cache::clear(&dir, kubuno_mobile_account::platform_store().as_ref(), &account);
        cache::TEST_ON.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(cache::load_list(&dir, &account).is_none());
        std::fs::remove_dir_all(&root).ok();
    }

    // ── Search ────────────────────────────────────────────────────────────────────────────────────────────────────────

    #[test]
    fn a_search_asks_every_folder_lists_the_results_and_the_reader_comes_back_to_them() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        inbox_on(&mock.base);
        on_event(&tap("open_search"));
        assert_eq!(view_index(), IDX_SEARCH);
        assert_eq!(input_focused().as_deref(), Some(search::FIELD));
        on_event(&tap("search_submit"));
        assert!(mock.seen().iter().all(|r| !r.target.contains("search=")), "an empty query asks nothing");
        input_set_value(search::FIELD, "  from:alice rapport ");
        on_event(&tap("search_submit"));
        testing::wait_until(|| STATE.with(|s| s.borrow().search.rows.len() == 2));
        let asked: Vec<String> = mock.seen().iter().map(|r| r.target.clone()).filter(|t| t.contains("search=")).collect();
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert!(asked[0].contains("folder=all") && asked[0].contains("from") && asked[0].contains("rapport") && !asked[0].contains("%20%20"), "{}", asked[0]);
        let rows = state_scope().items("results").map(<[_]>::len);
        assert_eq!(rows, Some(2));
        let mut ev = named("open_result", "result_row");
        ev.item = Some(1);
        on_event(&ev);
        assert_eq!(screen(), Screen::Thread);
        assert_eq!(STATE.with(|s| s.borrow().open.as_ref().map(|t| t.id.clone())).as_deref(), Some("t2"));
        on_event(&tap("close_thread"));
        assert_eq!(screen(), Screen::Search, "back to the results, not the inbox");
        on_event(&tap("close_search"));
        assert_eq!(screen(), Screen::Inbox);
        assert!(STATE.with(|s| s.borrow().search.rows.is_empty()));
        assert_eq!(input_value(search::FIELD).as_deref(), Some(""));
    }

    #[test]
    fn a_search_without_results_or_with_a_late_answer_says_so() {
        let _ui = testing::ui_lock();
        inbox(1);
        STATE.with(|s| s.borrow_mut().screen = Screen::Search);
        let gen = STATE.with(|s| s.borrow().search.gen);
        STATE.with(|s| s.borrow_mut().search.query = "zzz".into());
        search_finish_for_tests(gen, Ok(ThreadPage::default()));
        assert_eq!(state_scope().text("search_status"), Some("Aucun résultat pour « zzz »."));
        STATE.with(|s| s.borrow_mut().search.rows = vec![ThreadSummary::default()]);
        search_finish_for_tests(gen.wrapping_sub(1), Ok(ThreadPage::default()));
        assert_eq!(STATE.with(|s| s.borrow().search.rows.len()), 1, "an older search's answer is dropped");
    }

    fn search_finish_for_tests(gen: u64, result: Result<ThreadPage, ApiError>) {
        search::finish_for_tests(gen, result);
    }

    // ── Drafts ────────────────────────────────────────────────────────────────────────────────────────────────────────

    #[test]
    fn leaving_the_compose_screen_saves_a_draft_then_updates_it_and_a_send_names_it() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        composing(&mock.base);
        on_event(&tap("close_compose"));
        assert!(writes(&mock).is_empty(), "a blank message is not saved");
        on_event(&tap("open_compose"));
        type_message("zoe@kubuno.test, bob@", "Plan", "Premier jet");
        on_event(&tap("close_compose"));
        testing::wait_until(|| flash() == "Brouillon enregistré.");
        assert_eq!(writes(&mock), ["POST /drafts"]);
        let first = mock.seen().into_iter().find(|r| r.method == "POST").map(|r| r.json());
        let first = first.expect("a save");
        assert_eq!(first["account_id"], "acc-1");
        assert_eq!(first["to_addresses"].as_array().map(Vec::len), Some(1), "the unfinished address is left out of the draft");
        assert_eq!((first["subject"].as_str(), first["body_html"].as_str()), (Some("Plan"), Some("<p>Premier jet</p>")));
        assert_eq!(STATE.with(|s| s.borrow().compose.draft_id.clone()).as_deref(), Some("d-new"));
        // Coming back and leaving again updates the same draft; sending names it so the server drops it.
        on_event(&tap("open_compose"));
        input_set_value(FIELD_BODY, "Second jet");
        on_event(&tap("close_compose"));
        testing::wait_until(|| writes(&mock).len() == 2);
        assert_eq!(writes(&mock)[1], "PATCH /drafts/d-new");
        on_event(&tap("open_compose"));
        input_set_value(FIELD_TO, "zoe@kubuno.test");
        on_event(&tap("send_mail"));
        testing::wait_until(|| !sends(&mock).is_empty());
        assert_eq!(sends(&mock)[0].json()["draft_id"], "d-new");
    }

    #[test]
    fn a_reply_nothing_was_written_in_is_not_kept_as_a_draft() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        reading_a_message(&mock.base);
        on_event(&tap("reply_thread"));
        on_event(&tap("close_compose"));
        assert!(writes(&mock).is_empty());
        on_event(&tap("reply_thread"));
        input_set_value(FIELD_BODY, "Ok pour lundi");
        on_event(&tap("close_compose"));
        testing::wait_until(|| writes(&mock) == ["POST /drafts"]);
        let body = mock.seen().into_iter().find(|r| r.method == "POST").map(|r| r.json()).expect("a save");
        assert_eq!(body["reply_to_id"], "m7");
        assert!(body["body_html"].as_str().is_some_and(|h| h.starts_with("<p>Ok pour lundi</p><br><div>Le ") && h.contains("<blockquote>")), "{body}");
    }

    #[test]
    fn a_draft_of_the_list_is_resumed_in_the_compose_screen() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        inbox_on(&mock.base);
        STATE.with(|s| s.borrow_mut().sender = Some(Sender { id: "acc-1".into(), email: "zoe@kubuno.test".into() }));
        on_event(&named("go_folder", "folder_drafts"));
        testing::wait_until(|| STATE.with(|s| s.borrow().threads.len() == 2));
        tap_row("open_thread", 0);
        assert_eq!(screen(), Screen::Compose);
        assert_eq!(input_value(FIELD_TO).as_deref(), Some("Alice Nguyen <alice@kubuno.test>"));
        assert_eq!((input_value(FIELD_SUBJECT).as_deref(), input_value(FIELD_BODY).as_deref()), (Some("Planning"), Some("Bonjour Alice")));
        assert_eq!(STATE.with(|s| s.borrow().compose.draft_id.clone()).as_deref(), Some("d1"));
        on_event(&tap("close_compose"));
        testing::wait_until(|| writes(&mock) == ["PATCH /drafts/d1"]);
    }

    #[test]
    fn drafts_are_deleted_for_good_after_a_confirmation() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        inbox_on(&mock.base);
        on_event(&named("go_folder", "folder_drafts"));
        testing::wait_until(|| STATE.with(|s| s.borrow().threads.len() == 2));
        on_event(&tap("select_mode"));
        tap_row("open_thread", 0);
        assert_eq!(screen(), Screen::Inbox, "in select mode a tap ticks the draft instead of opening it");
        actions::apply(actions::Action::Move(actions::Dest::Archive), vec!["d1".into()]);
        assert!(writes(&mock).is_empty(), "nothing but a delete is done to a draft");
        on_event(&tap("bulk_trash"));
        assert_eq!(screen(), Screen::Confirm);
        assert_eq!(state_scope().text("confirm_title"), Some("Supprimer le brouillon ?"));
        on_event(&tap("confirm_yes"));
        testing::wait_until(|| flash() == "Brouillon supprimé.");
        assert_eq!(writes(&mock), ["DELETE /drafts/d1"]);
        assert_eq!(ids(), ["d2"]);
    }

    // ── Attachments ───────────────────────────────────────────────────────────────────────────────────────────────────

    static SAVED: std::sync::Mutex<Vec<(String, String, Vec<u8>)>> = std::sync::Mutex::new(Vec::new());

    fn fake_save(name: &str, mime: &str, bytes: &[u8]) -> Result<String, String> {
        SAVED.lock().map_err(|e| e.to_string())?.push((name.into(), mime.into(), bytes.to_vec()));
        Ok("Téléchargements".into())
    }

    fn picked(name: &str, data: &'static [u8]) -> PickedFile {
        PickedFile {
            name: name.into(),
            mime: "text/plain".into(),
            size: data.len() as u64,
            read: std::sync::Arc::new(move |off, len| Ok(data.get(off as usize..).map(|r| r[..r.len().min(len)].to_vec()).unwrap_or_default())),
        }
    }

    #[test]
    fn a_tapped_attachment_is_downloaded_and_handed_to_the_saver() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        reading_a_message(&mock.base);
        STATE.with(|s| s.borrow_mut().thread_msgs[0].attachments = vec![Attachment { name: "plan.pdf".into(), mime: "application/pdf".into(), size: 2_516_582 }]);
        publish();
        let scope = state_scope();
        let rows = scope.items("attachments").expect("attachments");
        assert_eq!((rows[0].text("att_name"), rows[0].text("att_info")), (Some("plan.pdf"), Some("2,4 Mo · application/pdf")));
        assert_eq!(scope.text("has_attachments_list"), Some("1"));
        SAVED.lock().map(|mut v| v.clear()).ok();
        set_save_hook(fake_save);
        let mut ev = named("open_attachment", "attachment_row");
        ev.item = Some(0);
        on_event(&ev);
        testing::wait_until(|| state_scope().text("att_status") == Some("Enregistré : Téléchargements"));
        assert!(mock.seen().iter().any(|r| r.target.contains("/messages/m7/attachments/0")), "{:?}", mock.seen().iter().map(|r| r.target.clone()).collect::<Vec<_>>());
        assert_eq!(SAVED.lock().map(|v| v.len()).unwrap_or(0), 1);
    }

    #[test]
    fn attached_files_are_listed_removed_limited_and_sent_as_base64() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        composing(&mock.base);
        type_message("zoe@kubuno.test", "Sujet", "Corps");
        add_attachments(vec![picked("a.txt", b"foobar"), picked("b.txt", b"fo")]);
        let scope = state_scope();
        assert_eq!(scope.text("compose_has_files"), Some("1"));
        assert_eq!(scope.items("compose_files").map(<[_]>::len), Some(2));
        let mut ev = named("remove_file", "remove_file_button");
        ev.item = Some(1);
        on_event(&ev);
        assert_eq!(state_scope().items("compose_files").map(<[_]>::len), Some(1));
        // Too many files, then too heavy a one: refused with a line.
        for i in 0..attach::MAX_FILES {
            add_attachments(vec![picked(&format!("f{i}"), b"x")]);
        }
        assert_eq!(notice(), format!("Pas plus de {} fichiers par message.", attach::MAX_FILES));
        STATE.with(|s| s.borrow_mut().compose.files.truncate(1));
        let mut big = picked("gros.bin", b"x");
        big.size = attach::MAX_TOTAL_BYTES;
        add_attachments(vec![big]);
        assert!(notice().contains("taille maximale"), "{}", notice());
        on_event(&tap("send_mail"));
        testing::wait_until(|| screen() == Screen::Inbox);
        let body = sends(&mock)[0].json();
        assert_eq!(body["attachments"][0], serde_json::json!({ "filename": "a.txt", "mime": "text/plain", "content": "Zm9vYmFy" }));
        assert!(STATE.with(|s| s.borrow().compose.files.is_empty()), "the files leave with the message");
    }

    #[test]
    fn picking_without_a_shell_picker_says_so() {
        let _ui = testing::ui_lock();
        let mock = mail_server();
        composing(&mock.base);
        on_event(&tap("pick_file"));
        assert!(notice().contains("pas encore disponible"));
    }

    /// An ISO-8601 UTC timestamp for an epoch second (for the sample data of the PNG test).
    fn epoch_iso(epoch: i64) -> String {
        let days = epoch.div_euclid(86_400);
        let secs = epoch.rem_euclid(86_400);
        // Walk the calendar from 1970: slow but obviously right, and only used by the ignored PNG test.
        let (mut y, mut left) = (1970, days);
        loop {
            let len = if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 366 } else { 365 };
            if left < len {
                break;
            }
            left -= len;
            y += 1;
        }
        let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
        let months = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        let mut m = 0;
        while left >= months[m] {
            left -= months[m];
            m += 1;
        }
        format!("{y:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", m + 1, left + 1, secs / 3600, (secs % 3600) / 60, secs % 60)
    }
}
