//! The places the conversation list can show: the system folders of the mailbox, the starred conversations, the drafts
//! and one of the user's labels. Pure data, no UI and no network: the list state ([`crate::State`]) holds the current
//! [`Folder`], the bottom bar and the folder menu are built from the tables here, and [`Folder::query`] says what the
//! server is asked for.

use crate::net::{Label, ListQuery};

/// Where the conversation list is looking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Folder {
    Inbox,
    Starred,
    Sent,
    Drafts,
    Archive,
    Spam,
    Trash,
    /// Every conversation (the server's `all`).
    All,
    /// One of the user's labels.
    Label { id: String, name: String },
}

/// The system places the folder menu lists, in order (the labels follow).
pub const MENU: [Folder; 8] =
    [Folder::Inbox, Folder::Starred, Folder::Sent, Folder::Drafts, Folder::Archive, Folder::Spam, Folder::Trash, Folder::All];

impl Folder {
    /// The title of the list and the name in the menu.
    pub fn title(&self) -> String {
        match self {
            Folder::Inbox => "Boîte de réception".to_string(),
            Folder::Starred => "Suivis".to_string(),
            Folder::Sent => "Envoyés".to_string(),
            Folder::Drafts => "Brouillons".to_string(),
            Folder::Archive => "Archives".to_string(),
            Folder::Spam => "Spam".to_string(),
            Folder::Trash => "Corbeille".to_string(),
            Folder::All => "Tous les messages".to_string(),
            Folder::Label { name, .. } => name.clone(),
        }
    }

    /// The server's name of the system folder (also the key of its unread counter); `None` for the places that are not
    /// one folder of the mailbox.
    pub fn server_folder(&self) -> Option<&'static str> {
        match self {
            Folder::Inbox => Some("inbox"),
            Folder::Sent => Some("sent"),
            Folder::Archive => Some("archive"),
            Folder::Spam => Some("spam"),
            Folder::Trash => Some("trash"),
            Folder::All => Some("all"),
            Folder::Starred | Folder::Drafts | Folder::Label { .. } => None,
        }
    }

    /// What the server is asked for to fill the list (drafts have their own endpoint: [`Folder::is_drafts`]).
    pub fn query(&self) -> ListQuery {
        match self {
            Folder::Starred => ListQuery { starred: true, ..ListQuery::default() },
            Folder::Label { id, .. } => ListQuery { label_id: Some(id.clone()), ..ListQuery::default() },
            other => ListQuery::folder(other.server_folder().unwrap_or("inbox")),
        }
    }

    pub fn is_drafts(&self) -> bool {
        *self == Folder::Drafts
    }

    /// The text of the line shown when the list is empty.
    pub fn empty_text(&self) -> String {
        match self {
            Folder::Inbox => "Aucun message dans la boîte de réception.".to_string(),
            Folder::Starred => "Aucune conversation suivie.".to_string(),
            Folder::Sent => "Aucun message envoyé.".to_string(),
            Folder::Drafts => "Aucun brouillon.".to_string(),
            Folder::Archive => "Aucun message archivé.".to_string(),
            Folder::Spam => "Aucun spam.".to_string(),
            Folder::Trash => "La corbeille est vide.".to_string(),
            Folder::All => "Aucun message.".to_string(),
            Folder::Label { .. } => "Aucune conversation avec cette étiquette.".to_string(),
        }
    }

    /// The place of a label.
    pub fn of_label(label: &Label) -> Folder {
        Folder::Label { id: label.id.clone(), name: label.name.clone() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_place_asks_the_server_for_its_own_list() {
        assert_eq!(Folder::Inbox.query(), ListQuery::folder("inbox"));
        assert_eq!(Folder::Sent.query(), ListQuery::folder("sent"));
        assert_eq!(Folder::All.query(), ListQuery::folder("all"));
        assert!(Folder::Starred.query().starred);
        let label = Folder::Label { id: "l1".into(), name: "Factures".into() };
        assert_eq!(label.query().label_id.as_deref(), Some("l1"));
        assert_eq!(label.title(), "Factures");
        assert!(Folder::Drafts.is_drafts() && !Folder::Inbox.is_drafts());
    }

    #[test]
    fn every_place_has_a_title_and_an_empty_line() {
        for f in MENU.iter().chain([&Folder::Label { id: "l".into(), name: "x".into() }]) {
            assert!(!f.title().is_empty() && !f.empty_text().is_empty());
        }
    }
}
