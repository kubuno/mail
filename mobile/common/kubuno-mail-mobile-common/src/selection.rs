//! The selection of conversations in the list: a "select" button puts the list in selection mode, a tap on a row then
//! ticks it instead of opening it, and the bar offers the actions that apply to every ticked conversation (archive,
//! delete behind a confirmation, read / unread, and the sheet with star, move, labels and spam - the same sheets as a
//! single conversation, acting on the selection).

use crate::actions::{self, Action, Dest};
use crate::{publish, State, STATE};

/// The row colour of a ticked conversation.
pub(crate) const ROW_SELECTED: &str = "#D2E3FC";

/// The most conversations one selection holds (a bulk action is one call per conversation).
const MAX_SELECTED: usize = 100;

/// Whether the list is in selection mode.
pub(crate) fn active(s: &State) -> bool {
    s.selecting
}

/// Whether row `id` is ticked.
pub(crate) fn is_selected(s: &State, id: &str) -> bool {
    s.selection.iter().any(|x| x == id)
}

/// Leave the selection mode and forget the ticks (an action was taken on them, or the list changed under them).
pub(crate) fn clear() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.selection.clear();
        s.selecting = false;
    });
}

/// Drop the ticks of conversations that are no longer in the list (a reload, an action).
pub(crate) fn prune(s: &mut State) {
    let State { selection, threads, .. } = s;
    selection.retain(|id| threads.iter().any(|t| t.id == *id));
}

/// The "select" button: the list enters selection mode.
pub(crate) fn enter() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.selecting = true;
        s.flash.clear();
    });
    publish();
}

/// A long press on a row of the list: selection mode starts with that conversation ticked (in selection mode it ticks or
/// unticks the row like a tap; elsewhere than the list it does nothing).
pub(crate) fn long_press(item: Option<usize>) {
    if crate::screen() != crate::Screen::Inbox {
        return;
    }
    if !STATE.with(|s| active(&s.borrow())) {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.selecting = true;
            s.flash.clear();
        });
    }
    toggle(item);
}

/// The close button of the selection bar.
pub(crate) fn exit() {
    clear();
    publish();
}

/// A tap on row `item` in selection mode: ticks or unticks it.
pub(crate) fn toggle(item: Option<usize>) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(id) = item.and_then(|i| s.threads.get(i)).map(|t| t.id.clone()) else { return };
        if let Some(pos) = s.selection.iter().position(|x| *x == id) {
            s.selection.remove(pos);
        } else if s.selection.len() < MAX_SELECTED {
            s.selection.push(id);
        }
    });
    publish();
}

/// "Select all": every conversation of the list (up to the cap), or none when all were ticked already.
pub(crate) fn toggle_all() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let all: Vec<String> = s.threads.iter().take(MAX_SELECTED).map(|t| t.id.clone()).collect();
        if s.selection.len() == all.len() {
            s.selection.clear();
        } else {
            s.selection = all;
        }
    });
    publish();
}

/// The ticked conversations (none: nothing happens).
fn ticked() -> Vec<String> {
    STATE.with(|s| s.borrow().selection.clone())
}

/// The bar's archive button.
pub(crate) fn archive() {
    let ids = ticked();
    if !ids.is_empty() {
        actions::apply(Action::Move(Dest::Archive), ids);
        exit();
    }
}

/// The bar's delete button: asks first.
pub(crate) fn trash() {
    let ids = ticked();
    if !ids.is_empty() {
        actions::ask_trash(ids);
    }
}

/// The bar's read button: marks the selection read when any of it is unread, else unread.
pub(crate) fn read_toggle() {
    let (ids, any_unread) = STATE.with(|s| {
        let s = s.borrow();
        let any = s.selection.iter().any(|id| s.threads.iter().any(|t| t.id == *id && t.unread_count > 0));
        (s.selection.clone(), any)
    });
    if !ids.is_empty() {
        actions::apply(Action::SetRead(any_unread), ids);
        exit();
    }
}

/// The bar's "more" button: the sheet of the other actions, over the selection.
pub(crate) fn more() {
    if !ticked().is_empty() {
        actions::open_thread_menu();
    }
}

/// The text of the selection bar.
pub(crate) fn count_text(n: usize) -> String {
    match n {
        0 => "Sélectionnez des conversations".to_string(),
        1 => "1 sélectionnée".to_string(),
        n => format!("{n} sélectionnées"),
    }
}
