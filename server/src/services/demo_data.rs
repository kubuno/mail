//! Fictional mailbox content for the public demo.
//!
//! Everything here is invented: senders live on `example.com`, `example.org` or
//! `demo.example.org` (reserved domains, they never resolve to a real person),
//! names are made up, and no real brand appears. Times are expressed as an age
//! so the mailbox always looks fresh whenever it is created.
//!
//! The user's own address is the placeholder [`ME`]; it is replaced by the
//! demo account's address when the data is stored.

/// Placeholder for the demo user's own address.
pub const ME: &str = "{me}";

/// A small attachment shipped with the sample data.
pub struct SeedAttachment {
    pub name:    &'static str,
    pub mime:    &'static str,
    pub content: &'static [u8],
}

/// One message of a seeded thread.
pub struct SeedMessage {
    /// `inbox`, `sent`, `spam` or `trash`.
    pub folder:      &'static str,
    /// Display name of the sender; ignored for the user's own messages.
    pub from_name:   &'static str,
    /// Sender address, or [`ME`] for a message the user wrote.
    pub from_email:  &'static str,
    /// Recipients as `(name, address)`; [`ME`] stands for the demo user.
    pub to:          &'static [(&'static str, &'static str)],
    pub minutes_ago: i64,
    pub read:        bool,
    /// Paragraphs, rendered as both the plain-text and the HTML body.
    pub paragraphs:  &'static [&'static str],
    pub attachments: &'static [SeedAttachment],
}

/// A conversation, with the flags the thread list shows.
pub struct SeedThread {
    pub subject:   &'static str,
    pub starred:   bool,
    pub important: bool,
    /// `main`, `social`, `notifications` or `promotions`.
    pub category:  &'static str,
    /// Names of custom labels (see [`LABELS`]).
    pub labels:    &'static [&'static str],
    pub messages:  &'static [SeedMessage],
}

/// A draft the user "started".
pub struct SeedDraft {
    pub to:         &'static [(&'static str, &'static str)],
    pub subject:    &'static str,
    pub paragraphs: &'static [&'static str],
}

/// Custom labels: `(name, color)`.
pub const LABELS: &[(&str, &str)] = &[
    ("Projects", "#3b82f6"),
    ("Invoices", "#10b981"),
    ("Personal", "#f59e0b"),
];

const TEAM: (&str, &str) = ("Kubuno Demo Team", "team@demo.example.org");
const LEA: (&str, &str) = ("Léa Exemple", "lea@example.com");
const ALEX: (&str, &str) = ("Alex Sample", "alex.sample@example.org");
const ME_TO: (&str, &str) = ("Me", ME);

const INVOICE_CSV: &[u8] = b"item,quantity,unit_price\nHosting (demo),1,12.00\nSupport (demo),2,30.00\nTotal,,72.00\n";
const NOTES_TXT: &[u8] = b"Meeting notes (fictional)\n- Agree on the demo scope\n- Prepare sample data\n- Review next week\n";
const AGENDA_TXT: &[u8] = b"Agenda (fictional)\n09:00 Welcome\n09:30 Roadmap\n10:30 Questions\n";

pub const THREADS: &[SeedThread] = &[
    SeedThread {
        subject: "Welcome to your demo mailbox",
        starred: true,
        important: true,
        category: "main",
        labels: &[],
        messages: &[SeedMessage {
            folder: "inbox",
            from_name: TEAM.0,
            from_email: TEAM.1,
            to: &[ME_TO],
            minutes_ago: 12,
            read: false,
            paragraphs: &[
                "Hello and welcome!",
                "This mailbox is fictional. Every message here was generated for the demo, and nothing you do in it reaches a real mail server.",
                "You can read, reply, label and search. Messages you send are delivered inside the demo only: they land in your Sent folder, and in the inbox of another demo user if you write to their demo address.",
                "Accounts and data are deleted after 24 hours.",
            ],
            attachments: &[],
        }],
    },
    SeedThread {
        subject: "Bienvenue dans votre boîte de démonstration",
        starred: false,
        important: false,
        category: "main",
        labels: &[],
        messages: &[SeedMessage {
            folder: "inbox",
            from_name: TEAM.0,
            from_email: TEAM.1,
            to: &[ME_TO],
            minutes_ago: 35,
            read: false,
            paragraphs: &[
                "Bonjour et bienvenue !",
                "Cette boîte est fictive : tous les messages ont été générés pour la démonstration et rien de ce que vous faites ici n'atteint un vrai serveur de messagerie.",
                "Vous pouvez lire, répondre, classer avec des libellés et rechercher. Les messages envoyés restent dans la démo.",
                "Les comptes et les données sont supprimés au bout de 24 heures.",
            ],
            attachments: &[],
        }],
    },
    SeedThread {
        subject: "Planning de la semaine",
        starred: false,
        important: true,
        category: "main",
        labels: &["Projects"],
        messages: &[
            SeedMessage {
                folder: "inbox",
                from_name: LEA.0,
                from_email: LEA.1,
                to: &[ME_TO],
                minutes_ago: 60 * 26,
                read: true,
                paragraphs: &[
                    "Bonjour,",
                    "Voici le planning proposé pour la semaine : point d'équipe lundi à 10 h, revue des maquettes mercredi, démonstration vendredi après-midi.",
                    "Dites-moi si un créneau ne vous convient pas.",
                    "Léa",
                ],
                attachments: &[SeedAttachment { name: "agenda.txt", mime: "text/plain", content: AGENDA_TXT }],
            },
            SeedMessage {
                folder: "sent",
                from_name: "",
                from_email: ME,
                to: &[LEA],
                minutes_ago: 60 * 24,
                read: true,
                paragraphs: &[
                    "Bonjour Léa,",
                    "Le planning me convient. Je préparerai la démonstration de vendredi.",
                    "À bientôt",
                ],
                attachments: &[],
            },
            SeedMessage {
                folder: "inbox",
                from_name: LEA.0,
                from_email: LEA.1,
                to: &[ME_TO],
                minutes_ago: 95,
                read: false,
                paragraphs: &[
                    "Parfait, merci !",
                    "Pouvez-vous aussi relire le support de présentation avant jeudi ?",
                    "Léa",
                ],
                attachments: &[],
            },
        ],
    },
    SeedThread {
        subject: "Invoice INV-2026-0042",
        starred: false,
        important: false,
        category: "notifications",
        labels: &["Invoices"],
        messages: &[SeedMessage {
            folder: "inbox",
            from_name: "Example Billing",
            from_email: "billing@shop.example.com",
            to: &[ME_TO],
            minutes_ago: 60 * 50,
            read: true,
            paragraphs: &[
                "Hello,",
                "Please find attached the invoice INV-2026-0042 for your demo subscription. The amount is fictional.",
                "Thank you for your trust.",
            ],
            attachments: &[SeedAttachment { name: "invoice-2026-0042.csv", mime: "text/csv", content: INVOICE_CSV }],
        }],
    },
    SeedThread {
        subject: "Compte rendu de la réunion du 12",
        starred: true,
        important: false,
        category: "main",
        labels: &["Projects"],
        messages: &[SeedMessage {
            folder: "inbox",
            from_name: ALEX.0,
            from_email: ALEX.1,
            to: &[ME_TO, LEA],
            minutes_ago: 60 * 72,
            read: true,
            paragraphs: &[
                "Bonjour à tous,",
                "Voici le compte rendu de la réunion (document fictif en pièce jointe). Les points d'action sont listés en fin de document.",
                "Alex",
            ],
            attachments: &[SeedAttachment { name: "compte-rendu.txt", mime: "text/plain", content: NOTES_TXT }],
        }],
    },
    SeedThread {
        subject: "Lunch on Thursday?",
        starred: false,
        important: false,
        category: "main",
        labels: &["Personal"],
        messages: &[
            SeedMessage {
                folder: "inbox",
                from_name: ALEX.0,
                from_email: ALEX.1,
                to: &[ME_TO],
                minutes_ago: 60 * 30,
                read: true,
                paragraphs: &["Hi!", "Are you free for lunch on Thursday? There is a new place near the office.", "Alex"],
                attachments: &[],
            },
            SeedMessage {
                folder: "sent",
                from_name: "",
                from_email: ME,
                to: &[ALEX],
                minutes_ago: 60 * 29,
                read: true,
                paragraphs: &["Sounds great, see you at noon!"],
                attachments: &[],
            },
        ],
    },
    SeedThread {
        subject: "Your weekly digest",
        starred: false,
        important: false,
        category: "promotions",
        labels: &[],
        messages: &[SeedMessage {
            folder: "inbox",
            from_name: "Example Weekly",
            from_email: "digest@newsletter.example.com",
            to: &[ME_TO],
            minutes_ago: 60 * 9,
            read: false,
            paragraphs: &[
                "This week in the demo: three tips to organise your inbox.",
                "1. Use labels. 2. Star what matters. 3. Search with operators such as from: and has:attachment.",
            ],
            attachments: &[],
        }],
    },
    SeedThread {
        subject: "Security notice: new sign-in to the demo",
        starred: false,
        important: false,
        category: "notifications",
        labels: &[],
        messages: &[SeedMessage {
            folder: "inbox",
            from_name: "Demo Security",
            from_email: "security@demo.example.org",
            to: &[ME_TO],
            minutes_ago: 60 * 3,
            read: false,
            paragraphs: &[
                "A new sign-in to your demo account was detected.",
                "If this was you, there is nothing to do. This notice is fictional.",
            ],
            attachments: &[],
        }],
    },
    SeedThread {
        subject: "Question about the demo",
        starred: false,
        important: false,
        category: "main",
        labels: &[],
        messages: &[SeedMessage {
            folder: "sent",
            from_name: "",
            from_email: ME,
            to: &[("Demo Support", "support@demo.example.org")],
            minutes_ago: 60 * 6,
            read: true,
            paragraphs: &["Hello,", "How long is my demo data kept?", "Thanks"],
            attachments: &[],
        }],
    },
    SeedThread {
        subject: "Rendez-vous de jeudi",
        starred: false,
        important: false,
        category: "main",
        labels: &[],
        messages: &[SeedMessage {
            folder: "sent",
            from_name: "",
            from_email: ME,
            to: &[LEA],
            minutes_ago: 60 * 40,
            read: true,
            paragraphs: &["Bonjour Léa,", "Je confirme notre rendez-vous de jeudi à 14 h.", "Cordialement"],
            attachments: &[],
        }],
    },
    SeedThread {
        subject: "You have been selected for a free prize",
        starred: false,
        important: false,
        category: "promotions",
        labels: &[],
        messages: &[SeedMessage {
            folder: "spam",
            from_name: "Prize Desk",
            from_email: "prizes@spam.example.org",
            to: &[ME_TO],
            minutes_ago: 60 * 18,
            read: false,
            paragraphs: &["Congratulations! Click here to claim your fictional prize."],
            attachments: &[],
        }],
    },
    SeedThread {
        subject: "Old idea: reorganise the shared folders",
        starred: false,
        important: false,
        category: "main",
        labels: &[],
        messages: &[SeedMessage {
            folder: "trash",
            from_name: ALEX.0,
            from_email: ALEX.1,
            to: &[ME_TO],
            minutes_ago: 60 * 24 * 6,
            read: true,
            paragraphs: &["Just a thought: we could reorganise the shared folders by project.", "Alex"],
            attachments: &[],
        }],
    },
];

pub const DRAFTS: &[SeedDraft] = &[
    SeedDraft {
        to: &[ALEX],
        subject: "Notes for the next meeting",
        paragraphs: &["Hi Alex,", "Here are a few topics I would like to discuss:"],
    },
    SeedDraft {
        to: &[LEA],
        subject: "Relecture du support",
        paragraphs: &["Bonjour Léa,", "J'ai relu le support de présentation, voici mes remarques :"],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Only reserved example domains may appear: the demo must never name a
    /// real person, company or mail server.
    #[test]
    fn every_address_is_on_a_reserved_domain() {
        let ok = |addr: &str| {
            addr == ME
                || addr.ends_with("@example.com")
                || addr.ends_with("@example.org")
                || addr.ends_with(".example.com")
                || addr.ends_with(".example.org")
        };
        for t in THREADS {
            for m in t.messages {
                assert!(ok(m.from_email), "{}", m.from_email);
                for (_, a) in m.to {
                    assert!(ok(a), "{a}");
                }
            }
        }
        for d in DRAFTS {
            for (_, a) in d.to {
                assert!(ok(a), "{a}");
            }
        }
    }

    #[test]
    fn labels_used_by_threads_exist() {
        for t in THREADS {
            for l in t.labels {
                assert!(LABELS.iter().any(|(n, _)| n == l), "unknown label {l}");
            }
        }
    }

    #[test]
    fn folders_and_categories_are_valid() {
        for t in THREADS {
            assert!(matches!(t.category, "main" | "social" | "notifications" | "promotions"));
            for m in t.messages {
                assert!(matches!(m.folder, "inbox" | "sent" | "spam" | "trash"));
            }
        }
    }
}
