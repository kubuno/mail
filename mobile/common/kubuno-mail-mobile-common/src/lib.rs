//! Kubuno Mail for mobile - the app, portable (no OS, no window system).
//!
//! The app is a set of `.kbview` screens (`views/`, edited in Visual Studio like every Kubuno view) rendered by the
//! shared Kubuno mobile renderer (`kubuno-mobile-render`, core repository). The account comes from the core: the
//! shared sign-in screens (`kubuno-mobile-signin`) and the session (`kubuno-mobile-account`). The Android and iOS
//! entry points (`../android`, `../ios`) hand [`APP`] to the shared shell of their OS.
//!
//! This module is the view-model: it holds the app state on the UI thread, runs the real Mail server calls off it
//! ([`net`]), and publishes the state to the data-bound screens. This first functional pass is READ-ONLY: sign in (or
//! restore the session), list the inbox's conversations (newest first, older ones on demand), and open one to read
//! its messages (sender, date, recipients and the text of the body; rich HTML rendering is a known hard part and not
//! attempted). Everything that writes - compose, reply, send, archive, delete, star, mark read or unread - and the
//! other folders, labels, search, settings and attachment download are still to be ported.

mod net;
mod text;
#[cfg(test)]
mod testing;
mod time;

use std::cell::RefCell;

use kubuno_mobile_account::{platform_store, spawn, ApiClient, ApiError, ErrorClass, Session};
use kubuno_mobile_render::{post_ui, set_data, App, Scope, TapEvent};

use net::{Address, MailMessage, ThreadDetail, ThreadPage, ThreadSummary};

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

/// Where each wired screen sits in [`VIEWS`].
const IDX_INBOX: usize = 0;
const IDX_SETTINGS: usize = 3;
const IDX_THREAD: usize = 4;
/// Where the shared sign-in screens start in [`VIEWS`].
const SIGNIN_FIRST: usize = 5;

/// Every screen: the app's own (the inbox first; the screens not wired yet stay for the next passes), then the shared
/// sign-in screens of the core.
pub const VIEWS: &[&str] = &[
    INBOX,
    COMPOSE,
    SEARCH,
    SETTINGS,
    THREAD,
    kubuno_mobile_signin::SERVER,
    kubuno_mobile_signin::LOGIN,
    kubuno_mobile_signin::TOTP,
];

/// The title of the list (the only folder wired).
const INBOX_TITLE: &str = "Boîte de réception";

/// The most conversations the list keeps (older ones are not offered): the list holds what is on screen, no more.
const MAX_THREADS: usize = 300;

/// The most messages of one conversation the reader lays out (the newest ones); older ones are announced, not shown.
const MAX_MESSAGES: usize = 30;

/// The most correspondents one recipient line names before it says how many more there are.
const MAX_RECIPIENTS_SHOWN: usize = 4;

/// Which full-screen view is shown; the whole-screen navigation is the app's state machine (data bindings fill each
/// screen's dynamic text and lists).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Screen {
    SignIn,
    /// The conversation list.
    Inbox,
    /// An opened conversation.
    Thread,
    /// The account (and the sign-out).
    Account,
}

/// A message as the reader shows it: everything but the date is prepared once, when the conversation arrives, so a
/// repaint never parses a body again and the raw HTML is not kept.
#[derive(Clone, Debug, PartialEq)]
struct MessageView {
    sender: String,
    /// The sender's address, shown under a name; empty when the sender has no name (the address is then the name).
    address: String,
    initials: String,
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

/// The app state, on the UI thread (the shell runs `setup`, the events and the rendering on one thread). Every change
/// is published to the renderer's data context with [`publish`]; background calls post their results back here.
struct State {
    screen: Screen,
    session: Option<Session>,
    account_label: String,
    account_email: String,
    account_username: String,
    account_server: String,

    /// The inbox's conversations loaded so far, newest first.
    threads: Vec<ThreadSummary>,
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
            threads: Vec::new(),
            has_more: false,
            cursor: None,
            status: String::new(),
            list_gen: 0,
            loading_more: false,
            more_failed: false,
            open: None,
            reader: Reader::Loading,
            reader_gen: 0,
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

/// One row of the conversation list.
fn thread_row(t: &ThreadSummary, clock: Clock) -> Scope {
    let subject = text::one_line(&t.subject);
    let mut flags = Vec::new();
    if t.is_starred {
        flags.push("Suivi");
    }
    if t.has_attachments {
        flags.push("PJ");
    }
    let initials_of = if t.last_sender_name.trim().is_empty() { &t.last_sender_email } else { &t.last_sender_name };
    Scope::new()
        .set("initials", text::initials(initials_of))
        .set("sender", row_sender(t))
        .set("subject", if subject.is_empty() { "(sans objet)".to_string() } else { subject })
        .set("snippet", text::truncate_chars(&text::one_line(&t.snippet), 140))
        .set("date", time::fmt_row_date(&t.last_message_at, clock.now, clock.offset))
        // The renderer binds text only, so an unread conversation is marked by a dot before the sender.
        .set("unread_mark", if t.is_unread() { "\u{2022} " } else { "" })
        .set("flags", flags.join(" \u{b7} "))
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
        if !m.attachments.is_empty() {
            if !body.is_empty() {
                body.push_str("\n\n");
            }
            let lines: Vec<String> = m
                .attachments
                .iter()
                .map(|a| {
                    let name = text::one_line(&a.name);
                    format!("Pièce jointe : {} ({})", if name.is_empty() { "sans nom" } else { &name }, text::fmt_size(a.size))
                })
                .collect();
            body.push_str(&lines.join("\n"));
        }
        MessageView {
            sender: text::display_name(&m.from_name, &m.from_email),
            address: if has_name { text::one_line(&m.from_email) } else { String::new() },
            initials: text::initials(if has_name { &m.from_name } else { &m.from_email }),
            recipients: recipients_line(m),
            date: m.date().to_string(),
            body,
        }
    }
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

/// The data the screens bind to, built from the state (pure, so it is unit-tested).
fn build_scope(s: &State, clock: Clock) -> Scope {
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

    Scope::new()
        .set("title", INBOX_TITLE)
        .set("initials", text::initials(&s.account_label))
        .set("status", s.status.clone())
        .set("footer", footer_text(s))
        .list("threads", s.threads.iter().map(|t| thread_row(t, clock)).collect())
        .set("thread_subject", if subject.is_empty() && s.open.is_some() { "(sans objet)".to_string() } else { subject })
        .set("thread_status", thread_status)
        .list("messages", messages)
        // Account.
        .set("account_name", s.account_label.clone())
        .set("account_email", s.account_email.clone())
        .set("account_username", s.account_username.clone())
        .set("account_server", s.account_server.clone())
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
        Screen::Account => IDX_SETTINGS,
    })
}

/// Handle an event of the view on screen. While signing in, the shared sign-in handles it; otherwise this is the
/// app's whole interaction: opening a conversation by the row tapped (`ev.item` is the row of the list's repeater),
/// going back, reloading, loading older conversations, the account and signing out.
fn on_event(ev: &TapEvent) {
    if screen() == Screen::SignIn {
        kubuno_mobile_signin::handle(ev);
        return;
    }
    match ev.handler.as_str() {
        "open_thread" => open_thread(ev.item),
        "close_thread" => close_thread(),
        "retry_thread" => retry_thread(),
        "refresh" => load_inbox(),
        "load_more" => load_more(),
        "open_account" => open_account(),
        "close_account" => close_account(),
        "sign_out" => sign_out(),
        _ => {}
    }
}

// ── The conversation list ─────────────────────────────────────────────────────────────────────────────────────────

/// Load the inbox's newest conversations (`GET /threads?folder=inbox`): the loading line shows now (the rows already
/// on screen stay while a reload runs); the real call runs on a worker and posts the page back, which replaces the
/// list. Called on entering the app, and by the refresh button and a tap on the status line.
fn load_inbox() {
    let Some(api) = api() else { return };
    let gen = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.list_gen = s.list_gen.wrapping_add(1);
        s.loading_more = false;
        s.more_failed = false;
        s.status = String::from(if s.threads.is_empty() { "Chargement…" } else { "Actualisation…" });
        s.list_gen
    });
    publish();
    spawn(async move {
        let result = net::list_threads(&api, net::INBOX_FOLDER, None).await;
        post_ui(move || finish_load(gen, result));
    });
}

fn finish_load(gen: u64, result: Result<ThreadPage, ApiError>) {
    if STATE.with(|s| s.borrow().list_gen) != gen {
        return; // the list was reloaded, or the account changed, meanwhile
    }
    match result {
        Ok(page) => STATE.with(|s| {
            let mut s = s.borrow_mut();
            log::info!("KUBUNO: inbox loaded: {} conversations (more: {})", page.threads.len(), page.has_more);
            s.status = if page.threads.is_empty() { "Aucun message dans la boîte de réception.".into() } else { String::new() };
            s.has_more = page.has_more && page.cursor.is_some();
            s.cursor = page.cursor;
            s.threads = page.threads;
        }),
        Err(e) if session_expired(&e) => return begin_sign_in(),
        Err(e) => {
            log::warn!("KUBUNO: inbox listing failed: {e}");
            STATE.with(|s| s.borrow_mut().status = "Impossible de charger la boîte de réception. Touchez pour réessayer.".into());
        }
    }
    publish();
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
        Some((s.cursor.clone().unwrap_or_default(), s.list_gen))
    });
    let Some((cursor, gen)) = started else { return };
    publish();
    spawn(async move {
        let result = net::list_threads(&api, net::INBOX_FOLDER, Some(&cursor)).await;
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

// ── Reading a conversation ────────────────────────────────────────────────────────────────────────────────────────

/// A row of the list was tapped: show that conversation and fetch its messages (`GET /threads/{id}`).
fn open_thread(item: Option<usize>) {
    let thread: Option<ThreadSummary> = STATE.with(|s| item.and_then(|i| s.borrow().threads.get(i).cloned()));
    let Some(thread) = thread else { return };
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
        s.reader_gen = s.reader_gen.wrapping_add(1);
        s.reader_gen
    });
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
        }),
        Err(e) if session_expired(&e) => return begin_sign_in(),
        Err(e) => {
            log::warn!("KUBUNO: conversation failed: {e}");
            STATE.with(|s| s.borrow_mut().reader = Reader::Failed);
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
        s.reader = Reader::Loading;
        s.screen = Screen::Inbox;
    });
    publish();
}

// ── Account ─────────────────────────────────────────────────────────────────────────────────────────────────────

fn open_account() {
    STATE.with(|s| s.borrow_mut().screen = Screen::Account);
    publish();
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
    load_inbox();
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
    let Some(session) = STATE.with(|s| s.borrow_mut().session.take()) else { return begin_sign_in() };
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
    use kubuno_mobile_render::render_view;

    /// 2026-10-19 14:00:00 UTC, the "now" of the scope tests; the zone is UTC.
    const CLOCK: Clock = Clock { now: 1_792_418_400, offset: 0 };

    /// Reset the state between tests (they share the one thread-local).
    fn reset() {
        STATE.with(|s| *s.borrow_mut() = State::new());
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
        for src in VIEWS {
            assert!(render_view(src, 1080, 2340, None, None).is_some());
        }
    }

    #[test]
    fn the_screen_indexes_point_at_their_views() {
        assert_eq!(VIEWS[IDX_INBOX], INBOX);
        assert_eq!(VIEWS[IDX_SETTINGS], SETTINGS);
        assert_eq!(VIEWS[IDX_THREAD], THREAD);
        assert_eq!(VIEWS[SIGNIN_FIRST], kubuno_mobile_signin::SERVER);
        assert_eq!(VIEWS.len(), SIGNIN_FIRST + 3);
    }

    #[test]
    fn a_launch_without_an_account_opens_the_sign_in() {
        reset();
        assert_eq!(screen(), Screen::SignIn);
        assert_eq!(view_index(), SIGNIN_FIRST, "the server screen of the shared sign-in");
    }

    #[test]
    fn a_row_shows_the_sender_subject_snippet_and_date() {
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
        assert_eq!(row.text("unread_mark"), Some("\u{2022} "));
        assert_eq!(row.text("flags"), Some("Suivi \u{b7} PJ"));
        assert_eq!(scope.text("title"), Some("Boîte de réception"));
        assert_eq!(scope.text("initials"), Some("ZT"));
    }

    #[test]
    fn a_read_plain_row_has_no_marks_and_falls_back_on_the_address() {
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
        assert_eq!(row.text("unread_mark"), Some(""));
        assert_eq!(row.text("flags"), Some(""));
    }

    #[test]
    fn the_footer_follows_the_paging_state() {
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
        inbox(2);
        open_thread(None);
        open_thread(Some(9));
        assert_eq!(screen(), Screen::Inbox);
        assert!(STATE.with(|s| s.borrow().open.is_none()));
    }

    #[test]
    fn the_reader_shows_each_message_with_sender_date_recipients_and_body() {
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
            Some("Bonjour Camille,\n\nPeux-tu relire le rapport ?\n\nPièce jointe : Rapport_T3.pdf (2,4 Mo)")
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
        assert_eq!(MessageView::from_message(&m).body, "Texte\n\nPièce jointe : sans nom (0 o)");
    }

    #[test]
    fn a_long_conversation_shows_its_newest_messages_and_says_so() {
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
        inbox(0);
        finish_load(0, Ok(page(&["a"], true, None)));
        assert!(!STATE.with(|s| s.borrow().has_more), "no cursor, no way to ask for the next page");
    }

    #[test]
    fn older_conversations_are_appended_without_duplicates() {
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
        inbox(0);
        finish_load(0, Ok(page(&["a"], true, Some("c1"))));
        finish_more(0, "c1".into(), Ok(page(&["b"], true, Some("c1"))));
        assert!(!STATE.with(|s| s.borrow().has_more));
    }

    #[test]
    fn a_late_or_failed_older_page_is_handled() {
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

    /// The Mail module as the core proxies it: two pages of conversations, and a conversation with two messages.
    fn mail_server() -> testing::Mock {
        testing::serve(|path, query| match path {
            "/api/v1/mail/threads" if query.contains("before=") => (200, threads_json(&["t3", "t4"], false, "2026-10-17T00:00:00Z")),
            "/api/v1/mail/threads" => (200, threads_json(&["t1", "t2"], true, "2026-10-18T10:00:00.5Z")),
            "/api/v1/mail/threads/t1" => (200, detail_json("t1")),
            "/api/v1/me" => (200, r#"{"user":{"id":"u-test","email":"zoe@kubuno.test","display_name":"Zoé Test","username":"zoe"}}"#.to_string()),
            _ => (404, r#"{"error":"NOT_FOUND","message":"no such route"}"#.to_string()),
        })
    }

    #[test]
    fn the_client_sends_the_right_requests_and_parses_the_answers() {
        let mock = mail_server();
        let session = testing::test_session(&mock.base);
        let api = session.api.clone();

        let first = testing::block_on({
            let api = api.clone();
            async move { net::list_threads(&api, "inbox", None).await }
        })
        .expect("first page");
        assert_eq!(first.threads.len(), 2);
        assert!(first.has_more);
        assert_eq!(first.threads[0].subject, "Sujet t1");
        assert_eq!(first.threads[0].unread_count, 1);

        let second = testing::block_on({
            let (api, cursor) = (api.clone(), first.cursor.clone().expect("cursor"));
            async move { net::list_threads(&api, "inbox", Some(&cursor)).await }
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
        assert_eq!(rows[0].text("unread_mark"), Some("\u{2022} "));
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

        close_thread();
        assert_eq!(view_index(), IDX_INBOX);
        let seen = mock.seen();
        // The whole flow is reads: nothing but GET calls, and no call changes a conversation.
        assert!(seen.iter().all(|r| r.target.starts_with("/api/v1/mail/threads") || r.target == "/api/v1/me"), "{seen:?}");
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
        load_inbox();
        testing::wait_until(|| screen() == Screen::SignIn);
        assert!(STATE.with(|s| s.borrow().threads.is_empty() && s.borrow().session.is_none()));
        assert_eq!(view_index(), SIGNIN_FIRST);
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
