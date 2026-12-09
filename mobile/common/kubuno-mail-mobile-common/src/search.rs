//! Search: a screen with a search field and the conversations that match (the server searches every folder, with its
//! operators: `from:`, `to:`, `has:attachment`...). One page of results; a tap opens a conversation, and closing it
//! comes back to the results.

use kubuno_mobile_account::spawn;
use kubuno_mobile_render::{input_blur, input_focus, input_set_value, input_value, post_ui, Scope};

use crate::net::{self, ListQuery, ThreadSummary};
use crate::{api, publish, session_expired, thread_row, Clock, Screen, State, STATE};

/// The field of the search screen.
pub(crate) const FIELD: &str = "search_query";

/// What the search screen shows.
#[derive(Clone, Debug, Default)]
pub(crate) struct Search {
    /// The query the results are for (empty: nothing was searched yet).
    pub query: String,
    pub rows: Vec<ThreadSummary>,
    pub status: String,
    /// Bumped by each search, so the answer of an older one is dropped.
    pub gen: u64,
    /// The search screen is the one the reader of a conversation goes back to.
    pub open: bool,
}

impl Search {
    /// Nothing searched (const, for the state's initial value).
    pub(crate) const fn new() -> Self {
        Search { query: String::new(), rows: Vec::new(), status: String::new(), gen: 0, open: false }
    }
}

/// The inbox's magnifier: the search screen opens, the keyboard up.
pub(crate) fn open() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.search.open = true;
        s.flash.clear();
        s.screen = Screen::Search;
    });
    input_focus(FIELD);
    publish();
}

/// The back arrow: the list again (the query is forgotten).
pub(crate) fn close() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.search = Search::default();
        s.screen = Screen::Inbox;
    });
    input_set_value(FIELD, "");
    input_blur();
    publish();
}

/// Enter on the field: ask the server for the conversations matching what is typed.
pub(crate) fn submit() {
    let query = input_value(FIELD).unwrap_or_default().trim().to_string();
    if query.is_empty() {
        return;
    }
    let Some(api) = api() else { return };
    let gen = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.search.gen = s.search.gen.wrapping_add(1);
        s.search.query = query.clone();
        s.search.status = "Recherche…".to_string();
        s.search.rows.clear();
        s.search.gen
    });
    publish();
    let q = ListQuery { search: Some(query), ..ListQuery::default() };
    spawn(async move {
        let result = net::list_threads(&api, &q, None).await;
        post_ui(move || finish(gen, result));
    });
}

fn finish(gen: u64, result: Result<net::ThreadPage, kubuno_mobile_account::ApiError>) {
    if STATE.with(|s| s.borrow().search.gen) != gen {
        return;
    }
    match result {
        Ok(page) => STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.search.status = if page.threads.is_empty() { format!("Aucun résultat pour « {} ».", s.search.query) } else { String::new() };
            s.search.rows = page.threads;
        }),
        Err(e) if session_expired(&e) => return crate::begin_sign_in(),
        Err(e) => {
            log::warn!("KUBUNO: search failed: {e}");
            STATE.with(|s| s.borrow_mut().search.status = "La recherche a échoué. Vérifiez la connexion et réessayez.".to_string());
        }
    }
    publish();
}

#[cfg(test)]
pub(crate) fn finish_for_tests(gen: u64, result: Result<net::ThreadPage, kubuno_mobile_account::ApiError>) {
    finish(gen, result);
}

/// A tap on a result: the reader opens on it.
pub(crate) fn open_result(item: Option<usize>) {
    let thread = STATE.with(|s| item.and_then(|i| s.borrow().search.rows.get(i).cloned()));
    let Some(thread) = thread else { return };
    STATE.with(|s| s.borrow_mut().search.open = true);
    crate::open_summary(thread);
}

/// The search screen's data.
pub(crate) fn scope(s: &State, clock: Clock, scope: Scope) -> Scope {
    scope
        .set("search_has_status", crate::flag(!s.search.status.is_empty()))
        .set("search_status", s.search.status.clone())
        .list("results", s.search.rows.iter().map(|t| thread_row(t, clock, false)).collect::<Vec<_>>())
}
