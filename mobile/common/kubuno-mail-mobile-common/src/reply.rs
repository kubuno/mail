//! Replying and forwarding: what the compose screen is filled with when it is opened from a message - the recipients,
//! the subject (`Re: ` / `Fwd: ` once), and the quoted message that follows what the user types. Pure text work, no UI
//! and no network, unit-tested off-device.
//!
//! The quote is kept apart from the text field (the screen's field is one line): it is shown under the fields as the
//! "message quoted", can be dropped, and is appended to the body when the message is sent - as an HTML `blockquote` for a
//! reply, as a "forwarded message" block for a forward.

use crate::net::{plain_to_html, Address, MailMessage};
use crate::text;

/// How the compose screen was opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    New,
    Reply,
    ReplyAll,
    Forward,
}

impl Kind {
    /// The title of the compose screen.
    pub fn title(self) -> &'static str {
        match self {
            Kind::New => "Nouveau message",
            Kind::Reply => "Répondre",
            Kind::ReplyAll => "Répondre à tous",
            Kind::Forward => "Transférer",
        }
    }
}

/// What the compose screen starts with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prefill {
    /// The recipient lines, as the fields take them (`Name <address>, address`).
    pub to: String,
    pub cc: String,
    pub subject: String,
    /// The quoted message: shown under the fields, and appended to the body as `quote_html` when sent.
    pub quote_text: String,
    pub quote_html: String,
    /// The message answered (a forward answers nothing).
    pub reply_to_id: Option<String>,
}

/// `subject` with `prefix` (`Re: `) unless it already starts with it (any case, `Re :` too) or one of `known`.
fn with_prefix(subject: &str, prefix: &str, known: &[&str]) -> String {
    let subject = text::one_line(subject);
    let lower = subject.to_lowercase();
    if known.iter().any(|k| lower.starts_with(k)) {
        subject
    } else if subject.is_empty() {
        prefix.trim_end().to_string()
    } else {
        format!("{prefix}{subject}")
    }
}

/// The subject of a reply: `Re: ` once.
pub fn reply_subject(subject: &str) -> String {
    with_prefix(subject, "Re: ", &["re:", "re :"])
}

/// The subject of a forward: `Fwd: ` once (`Tr:` and `Fw:` of other mail programs count as already forwarded).
pub fn forward_subject(subject: &str) -> String {
    with_prefix(subject, "Fwd: ", &["fwd:", "fwd :", "fw:", "tr:", "tr :"])
}

/// An address as a recipient line writes it: `Name <address>`, or the bare address.
pub fn line_of(a: &Address) -> String {
    let name = text::one_line(&a.name);
    if name.is_empty() || name.contains(['<', '>', ',', ';', '"']) {
        a.email.clone()
    } else {
        format!("{name} <{}>", a.email)
    }
}

fn is_me(email: &str, me: &[String]) -> bool {
    me.iter().any(|m| m.eq_ignore_ascii_case(email))
}

/// The sender of a message as an address.
fn sender(m: &MailMessage) -> Address {
    Address { name: m.from_name.clone(), email: m.from_email.clone() }
}

/// The recipients of a reply to `m`: its sender (or, when it was written by the user, whom it was written to), and for
/// a reply to all, the other people it was addressed to - never the user. Returns `(to, cc)`, repeated addresses once.
pub fn reply_recipients(m: &MailMessage, me: &[String], all: bool) -> (Vec<Address>, Vec<Address>) {
    let mut to: Vec<Address> = Vec::new();
    let mut cc: Vec<Address> = Vec::new();
    let push = |list: &mut Vec<Address>, a: &Address, other: &[Address]| {
        if !a.email.is_empty() && !is_me(&a.email, me) && !list.iter().chain(other).any(|x| x.email.eq_ignore_ascii_case(&a.email)) {
            list.push(a.clone());
        }
    };
    if is_me(&m.from_email, me) {
        for a in &m.to {
            push(&mut to, a, &[]);
        }
    } else {
        push(&mut to, &sender(m), &[]);
        if all {
            for a in &m.to {
                push(&mut to, a, &[]);
            }
        }
    }
    if all {
        for a in &m.cc {
            let seen = to.clone();
            push(&mut cc, a, &seen);
        }
    }
    (to, cc)
}

/// The line that introduces a quoted reply: `Le 9 déc., 08:52, Alice Nguyen <alice@x.org> a écrit :`.
fn quote_header(m: &MailMessage, date: &str) -> String {
    let who = line_of(&sender(m));
    if date.is_empty() {
        format!("{who} a écrit :")
    } else {
        format!("Le {date}, {who} a écrit :")
    }
}

/// The original message's text, as the reader shows it (cut when very long, and it says so).
fn original_text(m: &MailMessage) -> String {
    text::body_text(m.body_text.as_deref(), m.body_html.as_deref())
}

/// The names of the files attached to a message, one line (a forward does not carry them: it says which there were).
fn attachment_line(m: &MailMessage) -> String {
    let names: Vec<String> = m.attachments.iter().map(|a| text::one_line(&a.name)).filter(|n| !n.is_empty()).collect();
    names.join(", ")
}

/// Escape one line of text for HTML (the body of a quote is plain text; nothing in it can be read as markup).
fn escape(line: &str) -> String {
    plain_to_html(line).trim_start_matches("<p>").trim_end_matches("</p>").to_string()
}

/// What to open the compose screen with for `kind` on message `m` (`date` is the message's date as the reader shows it;
/// `me` are the user's own addresses).
pub fn prefill(m: &MailMessage, kind: Kind, me: &[String], date: &str) -> Prefill {
    let body = original_text(m);
    match kind {
        Kind::Forward => {
            let mut head = vec![
                "---------- Message transféré ----------".to_string(),
                format!("De : {}", line_of(&sender(m))),
                format!("Date : {date}"),
                format!("Objet : {}", text::one_line(&m.subject)),
                format!("À : {}", m.to.iter().map(line_of).collect::<Vec<_>>().join(", ")),
            ];
            let files = attachment_line(m);
            if !files.is_empty() {
                head.push(format!("Pièces jointes (non transférées) : {files}"));
            }
            let html_head: String = head.iter().map(|l| format!("<div>{}</div>", escape(l))).collect();
            Prefill {
                subject: forward_subject(&m.subject),
                quote_text: format!("{}\n\n{body}", head.join("\n")),
                quote_html: format!("<br>{html_head}<br>{}", plain_to_html(&body)),
                ..Prefill::default()
            }
        }
        _ => {
            let all = kind == Kind::ReplyAll;
            let (to, cc) = reply_recipients(m, me, all);
            let header = quote_header(m, date);
            let quoted: Vec<String> = body.lines().map(|l| format!("> {l}")).collect();
            Prefill {
                to: to.iter().map(line_of).collect::<Vec<_>>().join(", "),
                cc: cc.iter().map(line_of).collect::<Vec<_>>().join(", "),
                subject: reply_subject(&m.subject),
                quote_text: format!("{header}\n{}", quoted.join("\n")),
                quote_html: format!("<br><div>{}</div><blockquote>{}</blockquote>", escape(&header), plain_to_html(&body)),
                reply_to_id: Some(m.id.clone()).filter(|id| !id.is_empty()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Attachment;

    fn addr(name: &str, email: &str) -> Address {
        Address { name: name.into(), email: email.into() }
    }

    fn mail() -> MailMessage {
        MailMessage {
            id: "m1".into(),
            from_name: "Alice Nguyen".into(),
            from_email: "alice@kubuno.test".into(),
            to: vec![addr("Zoé", "zoe@kubuno.test"), addr("", "bob@x.org")],
            cc: vec![addr("Carl", "carl@y.net"), addr("", "BOB@x.org")],
            subject: "Plan".into(),
            body_text: Some("Bonjour,\nOn se voit lundi <b>?</b>".into()),
            ..MailMessage::default()
        }
    }

    fn me() -> Vec<String> {
        vec!["zoe@kubuno.test".to_string()]
    }

    #[test]
    fn the_subject_gets_its_prefix_once() {
        assert_eq!(reply_subject("Plan"), "Re: Plan");
        assert_eq!(reply_subject("re: Plan"), "re: Plan");
        assert_eq!(reply_subject("RE : Plan"), "RE : Plan");
        assert_eq!(reply_subject("  Plan \n du jour"), "Re: Plan du jour");
        assert_eq!(reply_subject(""), "Re:");
        assert_eq!(forward_subject("Plan"), "Fwd: Plan");
        assert_eq!(forward_subject("Fwd: Plan"), "Fwd: Plan");
        assert_eq!(forward_subject("TR: Plan"), "TR: Plan");
        assert_eq!(forward_subject("Re: Plan"), "Fwd: Re: Plan", "a reply is forwarded as such");
    }

    #[test]
    fn a_reply_goes_to_the_sender_and_a_reply_to_all_to_everyone_but_the_user() {
        let (to, cc) = reply_recipients(&mail(), &me(), false);
        assert_eq!((to.iter().map(|a| a.email.as_str()).collect::<Vec<_>>(), cc.len()), (vec!["alice@kubuno.test"], 0));
        let (to, cc) = reply_recipients(&mail(), &me(), true);
        assert_eq!(to.iter().map(|a| a.email.as_str()).collect::<Vec<_>>(), ["alice@kubuno.test", "bob@x.org"], "the user is not written to");
        assert_eq!(cc.iter().map(|a| a.email.as_str()).collect::<Vec<_>>(), ["carl@y.net"], "bob is in To already, whatever the case");
    }

    #[test]
    fn answering_a_message_of_the_user_goes_to_whom_it_was_written_to() {
        let mut m = mail();
        m.from_email = "ZOE@kubuno.test".into();
        let (to, _) = reply_recipients(&m, &me(), false);
        assert_eq!(to.iter().map(|a| a.email.as_str()).collect::<Vec<_>>(), ["bob@x.org"], "the user is never a recipient of a reply");
        // With nobody but the user, there is no one to write to (the screen then says so).
        let mut alone = mail();
        alone.from_email = "zoe@kubuno.test".into();
        alone.to = vec![addr("", "zoe@kubuno.test")];
        assert!(reply_recipients(&alone, &me(), false).0.is_empty());
    }

    #[test]
    fn a_reply_quotes_the_message_as_text_and_as_escaped_html() {
        let p = prefill(&mail(), Kind::Reply, &me(), "9 déc., 08:52");
        assert_eq!(p.to, "Alice Nguyen <alice@kubuno.test>");
        assert_eq!(p.cc, "");
        assert_eq!(p.subject, "Re: Plan");
        assert_eq!(p.reply_to_id.as_deref(), Some("m1"));
        assert_eq!(p.quote_text, "Le 9 déc., 08:52, Alice Nguyen <alice@kubuno.test> a écrit :\n> Bonjour,\n> On se voit lundi <b>?</b>");
        assert!(p.quote_html.starts_with("<br><div>Le 9 déc., 08:52, Alice Nguyen &lt;alice@kubuno.test&gt; a écrit :</div><blockquote>"), "{}", p.quote_html);
        assert!(p.quote_html.contains("On se voit lundi &lt;b&gt;?&lt;/b&gt;"), "typed markup is text: {}", p.quote_html);
        assert!(!p.quote_html.contains("<b>"));
        let all = prefill(&mail(), Kind::ReplyAll, &me(), "");
        assert_eq!(all.to, "Alice Nguyen <alice@kubuno.test>, bob@x.org");
        assert_eq!(all.cc, "Carl <carl@y.net>");
        assert!(all.quote_text.starts_with("Alice Nguyen <alice@kubuno.test> a écrit :"), "no date: no \"Le\"");
    }

    #[test]
    fn a_forward_carries_the_headers_the_text_and_the_names_of_the_attachments() {
        let mut m = mail();
        m.attachments = vec![Attachment { name: "plan.pdf".into(), mime: "application/pdf".into(), size: 10 }];
        let p = prefill(&m, Kind::Forward, &me(), "9 déc., 08:52");
        assert_eq!((p.to.as_str(), p.cc.as_str(), p.reply_to_id.as_deref()), ("", "", None), "a forward answers nobody");
        assert_eq!(p.subject, "Fwd: Plan");
        let lines: Vec<&str> = p.quote_text.lines().collect();
        assert_eq!(lines[0], "---------- Message transféré ----------");
        assert_eq!(lines[1], "De : Alice Nguyen <alice@kubuno.test>");
        assert_eq!(lines[2], "Date : 9 déc., 08:52");
        assert_eq!(lines[3], "Objet : Plan");
        assert_eq!(lines[4], "À : Zoé <zoe@kubuno.test>, bob@x.org");
        assert_eq!(lines[5], "Pièces jointes (non transférées) : plan.pdf");
        assert!(p.quote_html.contains("<div>De : Alice Nguyen &lt;alice@kubuno.test&gt;</div>"), "{}", p.quote_html);
        assert!(p.quote_html.contains("On se voit lundi &lt;b&gt;?&lt;/b&gt;"));
    }

    #[test]
    fn a_very_long_original_is_cut_and_says_so() {
        let mut m = mail();
        m.body_text = Some("mot ".repeat(5000));
        let p = prefill(&m, Kind::Reply, &me(), "");
        assert!(p.quote_text.contains("(Message tronqué)"), "the quote says it was cut");
        assert!(p.quote_text.chars().count() < text::BODY_MAX_CHARS + 400);
    }

    #[test]
    fn every_kind_has_a_title() {
        assert_eq!(Kind::New.title(), "Nouveau message");
        assert_eq!(Kind::Reply.title(), "Répondre");
        assert_eq!(Kind::ReplyAll.title(), "Répondre à tous");
        assert_eq!(Kind::Forward.title(), "Transférer");
    }
}
