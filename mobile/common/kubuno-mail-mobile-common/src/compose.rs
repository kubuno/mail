//! Writing a message: what the compose screen's fields (To, Cc, Bcc, Subject, Message) turn into before a send. Pure text
//! work, no UI and no network, so it is unit-tested off-device: the recipient line is split into addresses and
//! checked, the subject and the body are checked, and the result is the [`OutgoingMail`] the send call posts.

use crate::net::{Address, OutgoingMail};
use crate::text;

/// The most recipients one message names (the server has its own daily quota; this only keeps a typo from becoming a
/// mass mailing).
pub const MAX_RECIPIENTS: usize = 50;

/// The caps the compose fields declare with `MaxLength` (characters): the engine stops typing there, and the checks
/// below refuse anything longer that reaches them another way.
pub const MAX_TO_CHARS: usize = 2000;
pub const MAX_SUBJECT_CHARS: usize = 300;
pub const MAX_BODY_CHARS: usize = 20_000;

/// What the user typed in the fields, as typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
}

/// What surrounds the typed text: the message answered, the quoted message, and whether it is a forward (a forward may
/// have no text of its own).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub reply_to_id: Option<String>,
    pub quote_html: String,
    pub forward: bool,
    pub draft_id: Option<String>,
    /// The name and size of each attached file: a different set is a different message (a send's idempotency key).
    pub files: Vec<(String, u64)>,
}


/// Why a draft cannot be sent yet. Each one has a line the screen shows ([`DraftError::message`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DraftError {
    NoRecipient,
    /// A recipient that is not an address (the text as typed).
    BadAddress(String),
    TooManyRecipients,
    NoSubject,
    NoBody,
    BodyTooLong,
}

impl DraftError {
    /// The line the compose screen shows, in the app's language.
    pub fn message(&self) -> String {
        match self {
            DraftError::NoRecipient => "Indiquez au moins un destinataire.".to_string(),
            DraftError::BadAddress(a) => format!("« {} » n'est pas une adresse valide.", text::truncate_chars(a, 60)),
            DraftError::TooManyRecipients => format!("Trop de destinataires (au plus {MAX_RECIPIENTS})."),
            DraftError::NoSubject => "Indiquez l'objet du message.".to_string(),
            DraftError::NoBody => "Écrivez votre message.".to_string(),
            DraftError::BodyTooLong => "Le message est trop long.".to_string(),
        }
    }
}

/// Whether `s` is a plausible address: one `@`, something before it, a dotted domain after it, no spaces, brackets or
/// separators. A deliberately plain test (the server has the final say): it catches the typos a phone keyboard makes
/// (`bob@gmail`, `bob gmail.com`, a stray comma).
pub fn is_address(s: &str) -> bool {
    let Some((local, domain)) = s.split_once('@') else { return false };
    s.chars().count() <= 254
        && !local.is_empty()
        && !domain.contains('@')
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains("..")
        && !s.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '(' | ')' | ',' | ';' | ':' | '\\' | '"' | '[' | ']'))
}

/// The recipients of a line like `zoe@kubuno.test, Léa <lea@x.org>; bob@y.org`: separated by commas or semicolons (and,
/// as a convenience, by spaces when no name is given), each a bare address or `Name <address>`. Repeated addresses
/// (any case) are kept once.
pub fn parse_recipients(line: &str) -> Result<Vec<Address>, DraftError> {
    // The field stops typing at this length; a longer line can only be many addresses.
    if line.chars().count() > MAX_TO_CHARS {
        return Err(DraftError::TooManyRecipients);
    }
    let mut out: Vec<Address> = Vec::new();
    let mut add = |name: String, email: &str| -> Result<(), DraftError> {
        if !is_address(email) {
            return Err(DraftError::BadAddress(email.to_string()));
        }
        if !out.iter().any(|a| a.email.eq_ignore_ascii_case(email)) {
            out.push(Address { name, email: email.to_string() });
        }
        Ok(())
    };
    for part in line.split([',', ';']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        match (part.rfind('<'), part.ends_with('>')) {
            (Some(open), true) => {
                let name = part[..open].trim().trim_matches('"').trim();
                add(text::one_line(name), part[open + 1..part.len() - 1].trim())?;
            }
            _ => {
                for email in part.split_whitespace() {
                    add(String::new(), email)?;
                }
            }
        }
    }
    if out.is_empty() {
        return Err(DraftError::NoRecipient);
    }
    if out.len() > MAX_RECIPIENTS {
        return Err(DraftError::TooManyRecipients);
    }
    Ok(out)
}

/// Check a draft and turn it into the message to send from account `account_id`: the recipients parsed, the subject on
/// one line, the body trimmed. The subject and the body must not be empty (the server refuses an empty subject, and
/// the app does not send a blank message by a stray tap).
pub fn build(draft: &Draft, account_id: &str, ctx: &Context) -> Result<OutgoingMail, DraftError> {
    let to = parse_recipients(&draft.to)?;
    let cc = parse_optional(&draft.cc)?;
    let bcc = parse_optional(&draft.bcc)?;
    if to.len() + cc.len() + bcc.len() > MAX_RECIPIENTS {
        return Err(DraftError::TooManyRecipients);
    }
    let subject = text::one_line(&draft.subject);
    if subject.is_empty() {
        return Err(DraftError::NoSubject);
    }
    let body = draft.body.trim().to_string();
    // A forward may carry nothing but the forwarded message.
    let forwards_something = ctx.forward && !ctx.quote_html.is_empty();
    if body.is_empty() && !forwards_something {
        return Err(DraftError::NoBody);
    }
    if body.chars().count() > MAX_BODY_CHARS {
        return Err(DraftError::BodyTooLong);
    }
    Ok(OutgoingMail {
        account_id: account_id.to_string(),
        to,
        cc,
        bcc,
        subject: text::truncate_chars(&subject, MAX_SUBJECT_CHARS),
        body,
        quote_html: ctx.quote_html.clone(),
        reply_to_id: ctx.reply_to_id.clone(),
        draft_id: ctx.draft_id.clone(),
        attachments: Vec::new(),
    })
}

/// The addresses of a line that may be unfinished (a draft being saved): the parts that are not addresses are left out
/// instead of refusing the line.
pub fn loose_recipients(line: &str) -> Vec<Address> {
    if let Ok(list) = parse_optional(line) {
        return list;
    }
    line.split([',', ';']).filter_map(|part| parse_recipients(part).ok()).flatten().take(MAX_RECIPIENTS).collect()
}

/// The recipients of an optional line (Cc, Bcc): none when it is blank.
pub fn parse_optional(line: &str) -> Result<Vec<Address>, DraftError> {
    match parse_recipients(line) {
        Err(DraftError::NoRecipient) => Ok(Vec::new()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emails(list: &[Address]) -> Vec<&str> {
        list.iter().map(|a| a.email.as_str()).collect()
    }

    #[test]
    fn addresses_are_checked_plainly() {
        for good in ["zzandroid2@kubuno.local", "test001@kubuno.com", "a.b+tag@sub.example.org", "élodie@exemple.fr"] {
            assert!(is_address(good), "{good}");
        }
        for bad in ["", "bob", "bob@", "@x.org", "bob@gmail", "bob@@x.org", "a@b@c.org", "bob @x.org", "bob@x..org", "bob@.org", "bob@x.org.", "<bob@x.org>", "bob@x.org,", "a(b)@x.org"] {
            assert!(!is_address(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_recipient_line_is_split_on_commas_semicolons_and_spaces() {
        let list = parse_recipients("zoe@kubuno.test, lea@x.org;bob@y.org  carl@z.net").unwrap();
        assert_eq!(emails(&list), ["zoe@kubuno.test", "lea@x.org", "bob@y.org", "carl@z.net"]);
        assert!(list.iter().all(|a| a.name.is_empty()));
        assert_eq!(emails(&parse_recipients(" , zoe@kubuno.test ,, ").unwrap()), ["zoe@kubuno.test"], "empty parts are skipped");
    }

    #[test]
    fn a_name_in_angle_brackets_is_kept_and_repeats_are_dropped() {
        let list = parse_recipients("Léa Rousseau <lea@x.org>, \"Bob\" <bob@y.org>, LEA@X.ORG, <carl@z.net>").unwrap();
        assert_eq!(emails(&list), ["lea@x.org", "bob@y.org", "carl@z.net"], "the second Léa (any case) is dropped");
        assert_eq!((list[0].name.as_str(), list[1].name.as_str(), list[2].name.as_str()), ("Léa Rousseau", "Bob", ""));
        // A comma inside quotes splits the part in two: the quoted name is not worth a parser here, and the half that is
        // left is not an address, so the line is refused instead of mis-sent.
        assert!(parse_recipients("\"Bob, Jr\" <bob@y.org>").is_err());
    }

    #[test]
    fn a_bad_line_is_refused_with_the_part_that_is_wrong() {
        assert_eq!(parse_recipients(""), Err(DraftError::NoRecipient));
        assert_eq!(parse_recipients("  ; , "), Err(DraftError::NoRecipient));
        assert_eq!(parse_recipients("zoe@kubuno.test, bob@gmail"), Err(DraftError::BadAddress("bob@gmail".into())));
        assert_eq!(parse_recipients("Léa <lea@x>"), Err(DraftError::BadAddress("lea@x".into())));
        let many = (0..=MAX_RECIPIENTS).map(|i| format!("u{i}@x.org")).collect::<Vec<_>>().join(", ");
        assert_eq!(parse_recipients(&many), Err(DraftError::TooManyRecipients));
        let max = (0..MAX_RECIPIENTS).map(|i| format!("u{i}@x.org")).collect::<Vec<_>>().join(", ");
        assert_eq!(parse_recipients(&max).map(|l| l.len()), Ok(MAX_RECIPIENTS));
        assert_eq!(parse_recipients(&format!("a@x.org, {}", "b".repeat(MAX_TO_CHARS))), Err(DraftError::TooManyRecipients), "a line longer than the field allows");
    }

    #[test]
    fn a_draft_becomes_the_message_to_send() {
        let draft = Draft { to: "zoe@kubuno.test".into(), subject: "  Rapport\n du  jour ".into(), body: "\n Bonjour,\n\nÀ demain.  \n".into(), ..Draft::default() };
        let mail = build(&draft, "acc-1", &Context::default()).unwrap();
        assert_eq!(mail.account_id, "acc-1");
        assert_eq!(emails(&mail.to), ["zoe@kubuno.test"]);
        assert_eq!(mail.subject, "Rapport du jour", "the subject is one line");
        assert_eq!(mail.body, "Bonjour,\n\nÀ demain.", "the body is trimmed, its paragraphs kept");
    }

    #[test]
    fn an_incomplete_draft_says_what_is_missing_in_the_order_the_fields_are() {
        let ok = Draft { to: "zoe@kubuno.test".into(), subject: "Sujet".into(), body: "Texte".into(), ..Draft::default() };
        let c = Context::default();
        assert_eq!(build(&Draft { to: String::new(), ..ok.clone() }, "a", &c), Err(DraftError::NoRecipient));
        assert_eq!(build(&Draft { subject: " \n ".into(), ..ok.clone() }, "a", &c), Err(DraftError::NoSubject));
        assert_eq!(build(&Draft { body: "  ".into(), ..ok.clone() }, "a", &c), Err(DraftError::NoBody));
        assert_eq!(build(&Draft { body: "x".repeat(MAX_BODY_CHARS + 1), ..ok.clone() }, "a", &c), Err(DraftError::BodyTooLong));
        assert!(build(&Draft { body: "x".repeat(MAX_BODY_CHARS), ..ok.clone() }, "a", &c).is_ok());
        // Several things wrong: the recipient line comes first, like the screen.
        assert_eq!(build(&Draft::default(), "a", &c), Err(DraftError::NoRecipient));
        assert_eq!(build(&Draft { to: "bob@gmail".into(), ..ok }, "a", &c), Err(DraftError::BadAddress("bob@gmail".into())));
    }

    #[test]
    fn an_unfinished_line_keeps_the_good_addresses() {
        let list = loose_recipients("zoe@kubuno.test, bob@, Léa <lea@x.org>");
        assert_eq!(emails(&list), ["zoe@kubuno.test", "lea@x.org"]);
        assert!(loose_recipients("  ").is_empty());
        assert!(loose_recipients("n'importe quoi").is_empty());
    }

    #[test]
    fn cc_bcc_the_quote_and_the_answered_message_ride_along() {
        let draft = Draft { to: "zoe@kubuno.test".into(), cc: "lea@x.org; Bob <bob@y.org>".into(), bcc: "  ".into(), subject: "Re: Plan".into(), body: "Ok".into() };
        let ctx = Context { reply_to_id: Some("m9".into()), quote_html: "<blockquote>x</blockquote>".into(), forward: false, draft_id: Some("d1".into()), files: Vec::new() };
        let mail = build(&draft, "acc", &ctx).unwrap();
        assert_eq!(emails(&mail.cc), ["lea@x.org", "bob@y.org"]);
        assert!(mail.bcc.is_empty(), "a blank Bcc is no Bcc");
        assert_eq!((mail.quote_html.as_str(), mail.reply_to_id.as_deref(), mail.draft_id.as_deref()), ("<blockquote>x</blockquote>", Some("m9"), Some("d1")));
        assert_eq!(build(&Draft { cc: "bob@gmail".into(), ..draft.clone() }, "a", &ctx), Err(DraftError::BadAddress("bob@gmail".into())));
        let many = (0..MAX_RECIPIENTS).map(|i| format!("u{i}@x.org")).collect::<Vec<_>>().join(", ");
        assert_eq!(build(&Draft { to: many, ..draft.clone() }, "a", &ctx), Err(DraftError::TooManyRecipients), "To, Cc and Bcc count together");
        // A forward may have nothing to add; a reply may not.
        let bare = Draft { body: String::new(), ..draft };
        assert_eq!(build(&bare, "a", &ctx), Err(DraftError::NoBody));
        assert!(build(&bare, "a", &Context { forward: true, ..ctx.clone() }).is_ok());
        assert_eq!(build(&bare, "a", &Context { forward: true, quote_html: String::new(), ..ctx }), Err(DraftError::NoBody));
    }

    #[test]
    fn every_error_has_a_line_to_show() {
        assert_eq!(DraftError::NoRecipient.message(), "Indiquez au moins un destinataire.");
        assert_eq!(DraftError::BadAddress("bob@gmail".into()).message(), "« bob@gmail » n'est pas une adresse valide.");
        assert_eq!(DraftError::NoSubject.message(), "Indiquez l'objet du message.");
        assert_eq!(DraftError::NoBody.message(), "Écrivez votre message.");
        assert!(DraftError::TooManyRecipients.message().contains("50"));
        assert!(DraftError::BodyTooLong.message().contains("trop long"));
        assert!(DraftError::BadAddress("x".repeat(500)).message().chars().count() < 100, "a long typo does not flood the screen");
    }
}
