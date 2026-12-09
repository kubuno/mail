//! Acting on conversations: archive, delete, spam, move, star, read / unread and labels - one at a time (from the reader
//! or an action sheet) or on a selection (see [`crate::selection`]).
//!
//! Every action is **optimistic**: the rows change at once (a moved conversation leaves the list, the star flips, the
//! unread mark appears), the calls run one by one on a worker, and the answer puts back exactly the rows whose call
//! failed. A deleted conversation is only ever moved to the trash by the server (it keeps no permanent delete), and
//! asks for a confirmation first ([`ask_trash`]).

use kubuno_mobile_account::{spawn, ApiClient, ApiError};
use kubuno_mobile_render::post_ui;

use crate::folders::Folder;
use crate::net::{self, Label, ThreadSummary};
use crate::{api, begin_sign_in, publish, session_expired, Screen, State, STATE};

/// Where a conversation can be moved to (the server's `POST /threads/{id}/move` folders).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dest {
    Inbox,
    Archive,
    Spam,
    /// The trash: the server's soft delete (`DELETE /threads/{id}`).
    Trash,
}

impl Dest {
    /// The folder name the server's move call takes.
    pub fn server(self) -> &'static str {
        match self {
            Dest::Inbox => "inbox",
            Dest::Archive => "archive",
            Dest::Spam => "spam",
            Dest::Trash => "trash",
        }
    }

    /// The place of the list this destination is.
    fn folder(self) -> Folder {
        match self {
            Dest::Inbox => Folder::Inbox,
            Dest::Archive => Folder::Archive,
            Dest::Spam => Folder::Spam,
            Dest::Trash => Folder::Trash,
        }
    }
}

/// What is done to the conversations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Move(Dest),
    /// Star (`true`) or unstar (`false`): the server only toggles, so a conversation already in that state is left alone.
    SetStar(bool),
    /// Mark read (`true`) or unread (`false`).
    SetRead(bool),
    /// Add (`true`) or remove (`false`) one of the user's labels.
    Label { id: String, add: bool },
    /// Delete saved drafts (in the Drafts list: the server has no trash for them).
    DeleteDraft,
}

/// Whether moving a conversation to `dest` takes it out of the list of `folder`: the lists that are one folder lose it;
/// the lists that follow a mark (starred, a label) and "all messages" keep it.
fn leaves_list(folder: &Folder, dest: Dest) -> bool {
    match folder {
        Folder::Inbox | Folder::Sent | Folder::Archive | Folder::Spam | Folder::Trash => *folder != dest.folder(),
        Folder::Starred | Folder::All | Folder::Label { .. } | Folder::Drafts => false,
    }
}

#[cfg(test)]
pub(crate) fn leaves_list_for_tests(folder: &Folder, dest: Dest) -> bool {
    leaves_list(folder, dest)
}

/// The conversation lists the state keeps (the folder's rows).
fn each_list(s: &mut State, mut f: impl FnMut(&mut Vec<ThreadSummary>)) {
    f(&mut s.threads);
}

/// The row of conversation `id` where the state shows it first.
fn find_row<'a>(s: &'a State, id: &str) -> Option<&'a ThreadSummary> {
    s.threads.iter().find(|t| t.id == id).or_else(|| s.open.as_ref().filter(|t| t.id == id))
}

/// What the rows were before an action, to put them back for the calls that failed.
struct Snapshot {
    /// The rows of the list that were changed or removed, with their position.
    rows: Vec<(usize, ThreadSummary)>,
    /// The open conversation as it was, when it is one of the ids.
    open: Option<ThreadSummary>,
}

/// The ids among `ids` an action has something to do for (a star already set, a conversation already read: nothing).
fn needed(s: &State, action: &Action, ids: &[String]) -> Vec<String> {
    ids.iter()
        .filter(|id| match (action, find_row(s, id)) {
            (Action::SetStar(v), Some(t)) => t.is_starred != *v,
            (Action::SetRead(true), Some(t)) => t.unread_count > 0,
            (Action::SetRead(false), Some(t)) => t.unread_count == 0,
            (Action::Label { id: l, add }, Some(t)) => t.labels.iter().any(|x| x.id == *l) != *add,
            _ => true,
        })
        .cloned()
        .collect()
}

/// Change the rows as the action will once the server agrees; return what they were.
fn apply_local(s: &mut State, action: &Action, ids: &[String]) -> Snapshot {
    let mut snap = Snapshot { rows: Vec::new(), open: s.open.clone().filter(|t| ids.contains(&t.id)) };
    let folder = s.folder.clone();
    let labels: Vec<Label> = s.labels.clone();
    let change = |t: &mut ThreadSummary| match action {
        Action::Move(_) => {}
        Action::SetStar(v) => t.is_starred = *v,
        Action::SetRead(true) => t.unread_count = 0,
        Action::SetRead(false) => t.unread_count = t.unread_count.max(1),
        Action::Label { id, add: true } => {
            if !t.labels.iter().any(|l| l.id == *id) {
                if let Some(l) = labels.iter().find(|l| l.id == *id) {
                    t.labels.push(l.clone());
                }
            }
        }
        Action::Label { id, add: false } => t.labels.retain(|l| l.id != *id),
        Action::DeleteDraft => {}
    };
    let removes = |t: &ThreadSummary| -> bool {
        let leaves = match action {
            Action::Move(dest) => leaves_list(&folder, *dest),
            Action::SetStar(false) => folder == Folder::Starred,
            Action::Label { id, add: false } => matches!(&folder, Folder::Label { id: f, .. } if f == id),
            Action::DeleteDraft => true,
            _ => false,
        };
        leaves && ids.contains(&t.id)
    };
    each_list(s, |list| {
        let mut i = 0;
        let mut pos = 0;
        while i < list.len() {
            if ids.contains(&list[i].id) {
                snap.rows.push((pos, list[i].clone()));
                if removes(&list[i]) {
                    list.remove(i);
                    pos += 1;
                    continue;
                }
                change(&mut list[i]);
            }
            i += 1;
            pos += 1;
        }
    });
    if let Some(open) = s.open.as_mut().filter(|t| ids.contains(&t.id)) {
        change(open);
    }
    snap
}

/// Put back the rows of the conversations whose call failed.
fn rollback(s: &mut State, snap: &Snapshot, failed: &[String]) {
    each_list(s, |list| {
        for (pos, row) in snap.rows.iter().filter(|(_, r)| failed.contains(&r.id)) {
            match list.iter_mut().find(|t| t.id == row.id) {
                Some(existing) => *existing = row.clone(),
                None => list.insert((*pos).min(list.len()), row.clone()),
            }
        }
    });
    if let Some(open) = snap.open.as_ref().filter(|t| failed.contains(&t.id)) {
        if let Some(cur) = s.open.as_mut().filter(|t| t.id == open.id) {
            *cur = open.clone();
        }
    }
}

/// The line that says an action was done.
fn done_text(action: &Action, count: usize) -> String {
    let many = count > 1;
    let what = if many { format!("{count} conversations") } else { "Conversation".to_string() };
    let pl = if many { "s" } else { "" };
    match action {
        Action::Move(Dest::Archive) => format!("{what} archivée{pl}."),
        Action::Move(Dest::Trash) => format!("{what} placée{pl} dans la corbeille."),
        Action::Move(Dest::Spam) => format!("{what} signalée{pl} comme spam."),
        Action::Move(Dest::Inbox) => format!("{what} replacée{pl} dans la boîte de réception."),
        Action::SetStar(true) => format!("{what} suivie{pl}."),
        Action::SetStar(false) => format!("{what} non suivie{pl}."),
        Action::SetRead(true) => format!("{what} marquée{pl} comme lue{pl}."),
        Action::SetRead(false) => format!("{what} marquée{pl} comme non lue{pl}."),
        Action::DeleteDraft => if many { format!("{count} brouillons supprimés.") } else { "Brouillon supprimé.".to_string() },
        Action::Label { add: true, .. } => format!("Étiquette ajoutée ({count})."),
        Action::Label { add: false, .. } => format!("Étiquette retirée ({count})."),
    }
}

/// What came back from the calls of an action.
struct Outcome {
    /// The ids the server refused or could not be reached for.
    failed: Vec<String>,
    /// The star the server settled on, per id (it toggles: the truth is its answer).
    stars: Vec<(String, bool)>,
    /// The unread count the server settled on, per id.
    unread: Vec<(String, i64)>,
    /// The session is over.
    expired: bool,
}

/// Run one call per id, in order, stopping at an expired session.
async fn run(api: ApiClient, action: Action, ids: Vec<String>) -> Outcome {
    let mut out = Outcome { failed: Vec::new(), stars: Vec::new(), unread: Vec::new(), expired: false };
    for id in ids {
        let result: Result<(), ApiError> = match &action {
            Action::DeleteDraft => net::delete_draft(&api, &id).await,
            Action::Move(Dest::Trash) => net::trash_thread(&api, &id).await,
            Action::Move(dest) => net::move_thread(&api, &id, dest.server()).await,
            Action::SetStar(_) => net::toggle_star(&api, &id).await.map(|star| out.stars.push((id.clone(), star))),
            Action::SetRead(read) => net::set_thread_read(&api, &id, *read).await.map(|unread| out.unread.push((id.clone(), unread))),
            Action::Label { id: label, add } => net::set_label(&api, &id, label, *add).await,
        };
        if let Err(e) = result {
            log::warn!("KUBUNO: {action:?} failed for a conversation: {e}");
            out.expired |= session_expired(&e);
            out.failed.push(id);
            if out.expired {
                break;
            }
        }
    }
    out
}

/// Do `action` on the conversations `ids`: the rows change at once, the calls run on a worker, a failure puts its rows back
/// and says so.
pub(crate) fn apply(action: Action, ids: Vec<String>) {
    // The Drafts list holds drafts, not conversations: the only thing to do with them is delete them.
    let in_drafts = STATE.with(|s| s.borrow().folder.is_drafts());
    if in_drafts != (action == Action::DeleteDraft) {
        return;
    }
    let Some(api) = api() else { return };
    let (ids, snap) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let ids = needed(&s, &action, &ids);
        let snap = apply_local(&mut s, &action, &ids);
        (ids, snap)
    });
    if ids.is_empty() {
        return;
    }
    publish();
    let a = action.clone();
    spawn(async move {
        let outcome = run(api, a, ids.clone()).await;
        post_ui(move || finish(action, ids, snap, outcome));
    });
}

fn finish(action: Action, ids: Vec<String>, snap: Snapshot, out: Outcome) {
    if out.expired {
        return begin_sign_in();
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        rollback(&mut s, &snap, &out.failed);
        for (id, star) in &out.stars {
            each_list(&mut s, |list| list.iter_mut().filter(|t| t.id == *id).for_each(|t| t.is_starred = *star));
            if let Some(open) = s.open.as_mut().filter(|t| t.id == *id) {
                open.is_starred = *star;
            }
        }
        for (id, unread) in &out.unread {
            each_list(&mut s, |list| list.iter_mut().filter(|t| t.id == *id).for_each(|t| t.unread_count = *unread));
            if let Some(open) = s.open.as_mut().filter(|t| t.id == *id) {
                open.unread_count = *unread;
            }
        }
        let done = ids.len() - out.failed.len();
        s.flash = if out.failed.is_empty() {
            done_text(&action, done)
        } else if done == 0 {
            "L'action a échoué. Vérifiez la connexion et réessayez.".to_string()
        } else {
            format!("{} sur {} conversations modifiées ; les autres ont échoué.", done, ids.len())
        };
    });
    publish();
    crate::load_counts();
}

// ── Single conversations: the reader's buttons and sheets ─────────────────────────────────────────────────────────

/// The conversation the reader shows.
fn open_id() -> Option<String> {
    STATE.with(|s| s.borrow().open.as_ref().map(|t| t.id.clone()))
}

/// Leave the reader for the list it was opened from.
fn leave_reader() {
    crate::close_thread();
}

/// The reader's archive button.
pub(crate) fn archive_open() {
    if let Some(id) = open_id() {
        apply(Action::Move(Dest::Archive), vec![id]);
        leave_reader();
    }
}

/// The reader's delete button: asks first.
pub(crate) fn trash_open() {
    if let Some(id) = open_id() {
        ask_trash(vec![id]);
    }
}

/// The reader's "mark unread" button.
pub(crate) fn unread_open() {
    if let Some(id) = open_id() {
        apply(Action::SetRead(false), vec![id]);
        leave_reader();
    }
}

/// The reader's star: flips it.
pub(crate) fn toggle_star_open() {
    let starred = STATE.with(|s| s.borrow().open.as_ref().map(|t| t.is_starred));
    if let (Some(id), Some(starred)) = (open_id(), starred) {
        apply(Action::SetStar(!starred), vec![id]);
    }
}

// ── The confirmation of a delete ─────────────────────────────────────────────────────────────────────────────────

/// What waits for the user's yes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirm {
    pub ids: Vec<String>,
    /// The screen the dialog came from (and goes back to).
    pub back: Screen,
}

/// Ask whether to put `ids` in the trash.
pub(crate) fn ask_trash(ids: Vec<String>) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let back = if s.screen == Screen::Confirm { s.confirm.as_ref().map_or(Screen::Inbox, |c| c.back) } else { s.screen };
        s.confirm = Some(Confirm { ids, back });
        s.screen = Screen::Confirm;
    });
    publish();
}

/// The dialog's cancel (and the tap outside it).
pub(crate) fn cancel_confirm() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let back = s.confirm.take().map_or(Screen::Inbox, |c| c.back);
        s.screen = back;
    });
    publish();
}

/// The dialog's yes: the conversations go to the trash.
pub(crate) fn confirm_trash() {
    let Some(confirm) = STATE.with(|s| s.borrow_mut().confirm.take()) else { return };
    STATE.with(|s| s.borrow_mut().screen = confirm.back);
    let from_reader = confirm.back == Screen::Thread;
    let in_drafts = STATE.with(|s| s.borrow().folder.is_drafts());
    apply(if in_drafts { Action::DeleteDraft } else { Action::Move(Dest::Trash) }, confirm.ids);
    if from_reader {
        leave_reader();
    }
    crate::selection::clear();
    publish();
}

/// The title and the text of the confirmation, for the dialog.
pub(crate) fn confirm_text(c: &Confirm, drafts: bool) -> (String, String) {
    if drafts {
        let many = c.ids.len() > 1;
        (
            if many { format!("Supprimer {} brouillons ?", c.ids.len()) } else { "Supprimer le brouillon ?".to_string() },
            "Définitivement : les brouillons ne vont pas dans la corbeille.".to_string(),
        )
    } else if c.ids.len() > 1 {
        (format!("Supprimer {} conversations ?", c.ids.len()), "Elles seront placées dans la corbeille.".to_string())
    } else {
        ("Supprimer la conversation ?".to_string(), "Elle sera placée dans la corbeille.".to_string())
    }
}

// ── The sheets: more actions, move to, labels ───────────────────────────────────────────────────────────────────

/// The conversations a sheet acts on: the open one, or the selection.
fn targets(s: &State) -> Vec<String> {
    if s.screen == Screen::Thread || s.sheet_back == Screen::Thread {
        s.open.iter().map(|t| t.id.clone()).collect()
    } else {
        s.selection.clone()
    }
}

/// Show a sheet over the screen it was opened from.
fn open_sheet(sheet: Screen) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !matches!(s.screen, Screen::ThreadMenu | Screen::MoveSheet | Screen::LabelSheet) {
            s.sheet_back = s.screen;
        }
        s.screen = sheet;
    });
    publish();
}

/// The reader's "more" button (the sheet of the less frequent actions).
pub(crate) fn open_thread_menu() {
    open_sheet(Screen::ThreadMenu);
}

/// "Move to…" of a sheet or of the selection bar.
pub(crate) fn open_move_sheet() {
    open_sheet(Screen::MoveSheet);
}

/// "Labels…" of a sheet or of the selection bar.
pub(crate) fn open_label_sheet() {
    open_sheet(Screen::LabelSheet);
}

/// A tap outside a sheet: back to the screen below.
pub(crate) fn close_sheet() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if matches!(s.screen, Screen::ThreadMenu | Screen::MoveSheet | Screen::LabelSheet) {
            s.screen = s.sheet_back;
        }
    });
    publish();
}

/// Leave a sheet after an action; the reader and the selection go back to the list.
fn finish_sheet(leave_the_reader: bool) {
    let back = STATE.with(|s| s.borrow().sheet_back);
    STATE.with(|s| s.borrow_mut().screen = back);
    if leave_the_reader && back == Screen::Thread {
        leave_reader();
    }
    publish();
}

/// A row of the move sheet.
pub(crate) fn move_to(name: Option<&str>) {
    let dest = match name {
        Some("to_inbox") => Dest::Inbox,
        Some("to_archive") => Dest::Archive,
        Some("to_spam") => Dest::Spam,
        _ => return,
    };
    let ids = STATE.with(|s| targets(&s.borrow()));
    apply(Action::Move(dest), ids);
    crate::selection::clear();
    finish_sheet(true);
}

/// The sheet's "star / unstar".
pub(crate) fn sheet_star() {
    let (ids, all_starred) = STATE.with(|s| {
        let s = s.borrow();
        let ids = targets(&s);
        let all = !ids.is_empty() && ids.iter().all(|id| find_row(&s, id).is_some_and(|t| t.is_starred));
        (ids, all)
    });
    apply(Action::SetStar(!all_starred), ids);
    crate::selection::clear();
    finish_sheet(false);
}

/// The sheet's "mark unread".
pub(crate) fn sheet_unread() {
    let ids = STATE.with(|s| targets(&s.borrow()));
    apply(Action::SetRead(false), ids);
    crate::selection::clear();
    finish_sheet(true);
}

/// The sheet's "spam": moves to the spam folder.
pub(crate) fn sheet_spam() {
    let ids = STATE.with(|s| targets(&s.borrow()));
    let dest = if STATE.with(|s| s.borrow().folder == Folder::Spam) { Dest::Inbox } else { Dest::Spam };
    apply(Action::Move(dest), ids);
    crate::selection::clear();
    finish_sheet(true);
}

/// A label row of the label sheet (`item` is its index in the user's labels): adds the label to every target, or removes
/// it when every target already carries it.
pub(crate) fn toggle_label(item: Option<usize>) {
    let (label, ids, all_have) = STATE.with(|s| {
        let s = s.borrow();
        let label = item.and_then(|i| s.labels.get(i).cloned());
        let ids = targets(&s);
        let all = label.as_ref().is_some_and(|l| !ids.is_empty() && ids.iter().all(|id| find_row(&s, id).is_some_and(|t| t.labels.iter().any(|x| x.id == l.id))));
        (label, ids, all)
    });
    let Some(label) = label else { return };
    apply(Action::Label { id: label.id, add: !all_have }, ids);
}

/// The data of the three sheets: the star and spam wording, the destinations that make sense, the labels with their
/// check marks.
pub(crate) fn sheet_scope(s: &State, scope: kubuno_mobile_render::Scope) -> kubuno_mobile_render::Scope {
    let ids = targets(s);
    let rows: Vec<&ThreadSummary> = ids.iter().filter_map(|id| find_row(s, id)).collect();
    let all_starred = !rows.is_empty() && rows.iter().all(|t| t.is_starred);
    let flag = |on: bool| if on { "1" } else { "" };
    let (title, message) = s.confirm.as_ref().map(|c| confirm_text(c, s.folder.is_drafts())).unwrap_or_default();
    let labels = s
        .labels
        .iter()
        .map(|l| {
            let all = !rows.is_empty() && rows.iter().all(|t| t.labels.iter().any(|x| x.id == l.id));
            kubuno_mobile_render::Scope::new().set("label_name", crate::text::truncate_chars(&crate::text::one_line(&l.name), 60)).set("label_checked", flag(all))
        })
        .collect();
    scope
        .set("sheet_star_label", if all_starred { "Ne plus suivre" } else { "Suivre" })
        .set("sheet_spam_label", if s.folder == Folder::Spam { "Ce n'est pas du spam" } else { "Signaler comme spam" })
        .set("sheet_count", if ids.len() > 1 { format!("{} conversations", ids.len()) } else { String::new() })
        .set("move_has_inbox", flag(s.folder != Folder::Inbox))
        .set("move_has_archive", flag(s.folder != Folder::Archive))
        .set("move_has_spam", flag(s.folder != Folder::Spam))
        .set("confirm_title", title)
        .set("confirm_message", message)
        .set("sheet_has_labels", flag(!s.labels.is_empty()))
        .set("sheet_no_labels", flag(s.labels.is_empty()))
        .list("sheet_labels", labels)
}
