//! Sample data for tools that render the screens off-device (the `render_views` example): each scene fills the app state
//! with a plausible mailbox and says which screen shows it. Nothing here talks to a server or touches the real state of
//! a running app; the scenes only rebuild the thread-local state and publish it to the renderer's data context.

use kubuno_mobile_render::{input_clear, input_focus, input_set_value, set_data};

use crate::folders::Folder;
use crate::net::{Address, Attachment, Counts, Label, MailMessage, ThreadSummary};
use crate::actions::Confirm;
use crate::{
    build_scope, reader_from, text, time, Clock, Screen, Sender, State, FIELD_BODY, FIELD_SUBJECT, FIELD_TO, IDX_COMPOSE, IDX_CONFIRM, IDX_INBOX,
    IDX_LABELS, IDX_MENU, IDX_MOVE, IDX_SETTINGS, IDX_THREAD, IDX_THREAD_MENU, STATE,
};

/// The scenes, in the order the PNG files are numbered.
pub const SCENES: &[&str] = &["inbox", "inbox-selected", "thread", "menu", "thread-menu", "move", "labels", "confirm", "compose", "drafts", "search", "settings"];

/// An ISO-8601 UTC timestamp for an epoch second.
fn iso(epoch: i64) -> String {
    let epoch = epoch.max(0);
    let (days, secs) = (epoch.div_euclid(86_400), epoch.rem_euclid(86_400));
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

/// One conversation row of the sample inbox: who wrote, what, how long ago, and its marks (unread, starred, with a file,
/// how many messages).
fn row(id: &str, from: (&str, &str), subject: &str, snippet: &str, ago: i64, marks: (bool, bool, bool, i64)) -> ThreadSummary {
    ThreadSummary {
        id: id.into(),
        subject: subject.into(),
        snippet: snippet.into(),
        last_sender_name: from.0.into(),
        last_sender_email: from.1.into(),
        last_message_at: iso(time::now_epoch() - ago),
        message_count: marks.3,
        unread_count: i64::from(marks.0),
        is_starred: marks.1,
        has_attachments: marks.2,
        ..ThreadSummary::default()
    }
}

/// The sample conversations of the inbox.
fn sample_threads() -> Vec<ThreadSummary> {
    vec![
        row("t1", ("Alice Nguyen", "alice.nguyen@kubuno.com"), "Rapport trimestriel à valider avant la réunion de direction", "Bonjour Camille, peux-tu relire le rapport trimestriel avant lundi ?", 3600, (true, true, true, 4)),
        row("t2", ("Marc Dupont", "marc.dupont@exemple.fr"), "Re: Planning de la semaine", "Parfait, je bloque le jeudi matin pour la revue.", 20 * 3600, (false, false, false, 2)),
        row("t3", ("Service Comptabilité et Paie du groupe", "compta@exemple.fr"), "Votre note de frais a été approuvée", "Le remboursement de 148,20 EUR sera versé sous 5 jours ouvrés.", 5 * 86_400, (false, false, false, 1)),
        row("t4", ("", "lea.rousseau@exemple.fr"), "Photos de l'événement", "Voici les photos prises vendredi soir lors de la soirée d'équipe.", 400 * 86_400, (true, false, true, 1)),
        row("t5", ("Kubuno", "no-reply@kubuno.com"), "Bienvenue sur Kubuno Mail", "Votre boîte est prête. Voici comment importer vos anciens messages.", 410 * 86_400, (false, false, false, 1)),
    ]
}

/// The labels and counters the menu shows.
fn sample_labels() -> (Vec<Label>, Counts) {
    let labels = ["Clients", "Factures", "Voyages"].iter().enumerate().map(|(i, n)| Label { id: format!("l{i}"), name: (*n).to_string(), is_system: false }).collect();
    let unread = [("inbox".to_string(), 2), ("spam".to_string(), 7), ("drafts".to_string(), 0)].into_iter().collect();
    (labels, Counts { unread })
}

/// A message of the sample conversation.
fn sample_message(id: &str, name: &str, email: &str, body: &str, ago: i64) -> MailMessage {
    MailMessage {
        id: id.into(),
        from_name: name.into(),
        from_email: email.into(),
        to: vec![Address { name: "Camille Martin".into(), email: "camille@kubuno.com".into() }],
        body_text: Some(body.into()),
        received_at: iso(time::now_epoch() - ago),
        is_read: true,
        ..MailMessage::default()
    }
}

/// The app state every scene starts from: a signed-in user looking at the inbox.
fn base_state() -> State {
    let mut s = State::new();
    s.screen = Screen::Inbox;
    s.account_label = "Camille Martin".into();
    s.account_email = "camille@kubuno.com".into();
    s.account_username = "camille".into();
    s.account_server = "dev.kubuno.com".into();
    s.threads = sample_threads();
    s.has_more = true;
    s.cursor = Some("2026-01-01T00:00:00Z".into());
    let (labels, counts) = sample_labels();
    s.labels = labels;
    s.counts = Some(counts);
    s.sender = Some(Sender { id: "acc-1".into(), email: "camille@kubuno.com".into() });
    s.sender_checked = true;
    s
}

/// Fill the state for scene `index` of [`SCENES`], publish it, and return the index into [`crate::VIEWS`] of the screen
/// that shows it (`None` for an index past the last scene).
#[doc(hidden)]
pub fn preview_scene(index: usize) -> Option<usize> {
    let name = *SCENES.get(index)?;
    input_clear();
    let mut s = base_state();
    let view = match name {
        "inbox" => IDX_INBOX,
        "inbox-selected" => {
            s.selecting = true;
            s.selection = vec!["t1".into(), "t3".into()];
            IDX_INBOX
        }
        "thread" | "thread-menu" | "move" | "labels" | "confirm" => {
            s.screen = Screen::Thread;
            s.open = s.threads.first().cloned();
            let mut first = sample_message(
                "m1",
                "Alice Nguyen",
                "alice.nguyen@kubuno.com",
                "Bonjour Camille,\n\nPeux-tu relire le rapport trimestriel avant la réunion de lundi ? J'ai mis à jour les chiffres du T3 et ajouté une section sur les perspectives.\n\nMerci d'avance !",
                3 * 3600,
            );
            first.attachments = vec![Attachment { name: "Rapport_T3_2026.pdf".into(), mime: "application/pdf".into(), size: 2_516_582 }];
            let second = sample_message("m2", "Camille Martin", "camille@kubuno.com", "Merci Alice ! Je regarde ça cet après-midi.", 3600);
            s.reader = reader_from(&[first.clone(), second.clone()]);
            s.thread_msgs = vec![first, second];
            s.sheet_back = Screen::Thread;
            match name {
                "thread-menu" => {
                    s.screen = Screen::ThreadMenu;
                    IDX_THREAD_MENU
                }
                "move" => {
                    s.screen = Screen::MoveSheet;
                    IDX_MOVE
                }
                "labels" => {
                    s.screen = Screen::LabelSheet;
                    if let Some(open) = s.open.as_mut() {
                        open.labels = s.labels.iter().take(1).cloned().collect();
                    }
                    s.threads[0].labels = s.labels.iter().take(1).cloned().collect();
                    IDX_LABELS
                }
                "confirm" => {
                    s.screen = Screen::Confirm;
                    s.confirm = Some(Confirm { ids: vec!["t1".into()], back: Screen::Thread });
                    IDX_CONFIRM
                }
                _ => IDX_THREAD,
            }
        }
        "drafts" => {
            let addr = |name: &str, email: &str| crate::net::Address { name: name.into(), email: email.into() };
            let drafts = vec![
                crate::net::DraftRecord {
                    id: "d1".into(),
                    to: vec![addr("Alice Nguyen", "alice.nguyen@kubuno.com")],
                    subject: "Planning de la semaine".into(),
                    body_html: "<p>Bonjour Alice, voici le planning à valider avant jeudi.</p>".into(),
                    updated_at: iso(Clock::current().now - 1800),
                    ..crate::net::DraftRecord::default()
                },
                crate::net::DraftRecord {
                    id: "d2".into(),
                    subject: "Idées pour le séminaire".into(),
                    body_html: "<p>À compléter</p>".into(),
                    updated_at: iso(Clock::current().now - 86_400),
                    ..crate::net::DraftRecord::default()
                },
            ];
            s.threads = drafts.iter().map(crate::net::DraftRecord::as_row).collect();
            s.drafts = drafts;
            s.folder = Folder::Drafts;
            s.has_more = false;
            s.cursor = None;
            IDX_INBOX
        }
        "search" => {
            s.screen = Screen::Search;
            s.search.query = "rapport".to_string();
            s.search.rows = s.threads.iter().take(3).cloned().collect();
            input_set_value(crate::search::FIELD, "rapport");
            crate::IDX_SEARCH
        }
        "menu" => {
            s.screen = Screen::Menu;
            IDX_MENU
        }
        "compose" => {
            s.screen = Screen::Compose;
            s.compose.files = vec![crate::PickedFile {
                name: "Commentaires_rapport.docx".into(),
                mime: String::new(),
                size: 48_200,
                read: std::sync::Arc::new(|_, _| Ok(Vec::new())),
            }];
            s.compose.kind = crate::reply::Kind::Reply;
            s.compose.quote_text = "Le 9 déc., 08:52, Alice Nguyen <alice.nguyen@kubuno.com> a écrit :
> Bonjour, pouvez-vous relire le rapport avant jeudi ?".to_string();
            input_set_value(FIELD_TO, "alice.nguyen@kubuno.com");
            input_set_value(FIELD_SUBJECT, "Re: Rapport trimestriel");
            input_set_value(FIELD_BODY, "Bonjour Alice, voici mes remarques sur le rapport : c'est très clair, j'ai juste quelques suggestions.");
            s.compose.body_preview = text::tail_chars("Bonjour Alice, voici mes remarques sur le rapport : c'est très clair, j'ai juste quelques suggestions.", 600);
            input_focus(FIELD_BODY);
            IDX_COMPOSE
        }
        "settings" => {
            s.screen = Screen::Account;
            s.accounts = vec![
                crate::net::MailAccount { id: "a1".into(), name: "Camille Martin".into(), email_address: "camille@kubuno.com".into(), kind: "local".into(), is_default: true, is_active: true },
                crate::net::MailAccount { id: "a2".into(), name: "Perso".into(), email_address: "camille.martin@exemple.fr".into(), kind: "external".into(), is_default: false, is_active: true },
            ];
            IDX_SETTINGS
        }
        _ => return None,
    };
    if name != "drafts" {
        s.folder = Folder::Inbox;
    }
    let scope = build_scope(&s, Clock::current());
    STATE.with(|st| *st.borrow_mut() = s);
    set_data(scope);
    Some(view)
}
