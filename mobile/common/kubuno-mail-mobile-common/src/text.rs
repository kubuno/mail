//! Turning what the server stores into the plain text the screens show: names and initials, one-line previews, sizes,
//! and a message body (plain text, or the text of an HTML body). Rich HTML rendering is a known hard part of the
//! Mail app and not attempted here: the reader shows the readable text of the message, nothing is fetched or run.

/// How many characters of one message body the reader shows (a phone screen shows far fewer; this bounds the layout
/// work for a very long message). Longer bodies end with a notice.
pub const BODY_MAX_CHARS: usize = 5000;

/// The longest run of characters without a space that is left as it is: anything longer (a very long link) is broken
/// so the line wrapper, which only breaks at spaces, cannot push it off the screen.
const MAX_WORD: usize = 30;

/// The one or two letters an avatar shows for a name: `"Alice Nguyen"` gives `"AN"`, `"Service"` gives `"S"`, and an
/// address gives the letters of its local part (`"alice.nguyen@kubuno.com"` gives `"AN"`).
pub fn initials(name: &str) -> String {
    let name = name.trim();
    let words: Vec<&str> = if !name.contains(char::is_whitespace) && name.contains('@') {
        let local = name.split('@').next().unwrap_or("");
        local.split(['.', '_', '-', '+']).filter(|w| !w.is_empty()).collect()
    } else {
        name.split_whitespace().collect()
    };
    let letters: String = words.iter().filter_map(|w| w.chars().find(|c| c.is_alphanumeric())).take(2).collect();
    if letters.is_empty() {
        "?".to_string()
    } else {
        letters.to_uppercase()
    }
}

/// The name a correspondent is shown under: their display name, else their address, else a placeholder.
pub fn display_name(name: &str, email: &str) -> String {
    let (name, email) = (one_line(name), one_line(email));
    if !name.is_empty() {
        name
    } else if !email.is_empty() {
        email
    } else {
        "(inconnu)".to_string()
    }
}

/// `text` on one line: every run of whitespace (line breaks included) becomes one space, and the ends are trimmed.
/// Invisible formatting characters mail is padded with are dropped.
pub fn one_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for c in text.chars() {
        if is_invisible(c) {
            continue;
        }
        if c.is_whitespace() {
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(c);
        }
    }
    out
}

/// Zero-width and soft-hyphen characters (marketing mail pads its preview with them).
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{00AD}' | '\u{2060}' | '\u{FEFF}' | '\u{034F}')
}

/// The first `max` characters of `text`, and an ellipsis when something was cut.
pub fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max).collect();
    format!("{}…", cut.trim_end())
}

/// The last `max` characters of `text`, with an ellipsis before them when something was cut (what is being typed is at
/// the end).
pub fn tail_chars(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let kept: String = text.chars().skip(count - max).collect();
    format!("…{}", kept.trim_start())
}

/// A byte count the French way (`o`, `Ko`, `Mo`, `Go`, base 1024, a decimal comma): `"812 o"`, `"2,4 Mo"`.
pub fn fmt_size(bytes: i64) -> String {
    let b = bytes.max(0) as f64;
    let one = |v: f64| format!("{v:.1}").replace('.', ",");
    if b < 1024.0 {
        format!("{} o", bytes.max(0))
    } else if b < 1_048_576.0 {
        format!("{} Ko", one(b / 1024.0))
    } else if b < 1_073_741_824.0 {
        format!("{} Mo", one(b / 1_048_576.0))
    } else {
        format!("{} Go", format!("{:.2}", b / 1_073_741_824.0).replace('.', ","))
    }
}

/// Break every run of more than [`MAX_WORD`] characters without a space into pieces (a space is inserted), so a long
/// link wraps instead of overflowing the line.
pub fn break_long_words(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / MAX_WORD);
    let mut run = 0usize;
    for c in text.chars() {
        if c.is_whitespace() {
            run = 0;
        } else {
            if run == MAX_WORD {
                out.push(' ');
                run = 0;
            }
            run += 1;
        }
        out.push(c);
    }
    out
}

// ── HTML → text ───────────────────────────────────────────────────────────────────────────────────────────────────

/// The elements that stand apart as a paragraph: a blank line before and after, like the browser's margins.
const PARAGRAPH_TAGS: [&str; 14] =
    ["p", "ul", "ol", "table", "blockquote", "pre", "hr", "h1", "h2", "h3", "h4", "h5", "h6", "form"];

/// The elements that only start a new line.
const LINE_TAGS: [&str; 6] = ["div", "tr", "section", "article", "header", "footer"];

/// The elements whose whole content is not text (dropped with their content).
const HIDDEN_TAGS: [&str; 4] = ["script", "style", "head", "template"];

/// The named character references mail uses most (the rest of the named ones are left as written).
fn named_entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "hellip" => '…',
        "ndash" => '\u{2013}',
        "mdash" => '\u{2014}',
        "lsquo" | "rsquo" => '\'',
        "ldquo" | "rdquo" => '"',
        "laquo" => '«',
        "raquo" => '»',
        "euro" => '€',
        "copy" => '©',
        "reg" => '®',
        "middot" => '·',
        "bull" => '•',
        "deg" => '°',
        "agrave" => 'à',
        "acirc" => 'â',
        "eacute" => 'é',
        "egrave" => 'è',
        "ecirc" => 'ê',
        "euml" => 'ë',
        "icirc" => 'î',
        "iuml" => 'ï',
        "ocirc" => 'ô',
        "ugrave" => 'ù',
        "ucirc" => 'û',
        "ccedil" => 'ç',
        "Eacute" => 'É',
        "Egrave" => 'È',
        "Agrave" => 'À',
        "Ccedil" => 'Ç',
        _ => return None,
    })
}

/// The character a reference body (`amp`, `#233`, `#xE9`, between the `&` and the `;`) stands for.
fn decode_reference(body: &str) -> Option<char> {
    match body.strip_prefix('#') {
        Some(num) => {
            let code = match num.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => num.parse().ok()?,
            };
            char::from_u32(code).filter(|c| *c != '\0')
        }
        None => named_entity(body),
    }
}

/// Make the text end at a line start (nothing is added at the very start, and a line that is already finished is left
/// as it is). Trailing spaces of the finished line are dropped.
fn end_line(out: &mut String) {
    let kept = out.trim_end_matches(' ').len();
    out.truncate(kept);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

/// Make the text end after a blank line (a paragraph break), nothing at the very start.
fn end_paragraph(out: &mut String) {
    end_line(out);
    if !out.is_empty() && !out.ends_with("\n\n") {
        out.push('\n');
    }
}

/// The readable text of an HTML body: scripts, styles and comments dropped, block elements turned into line breaks,
/// list items into `- ` lines, tags removed, character references decoded, whitespace tidied. It reads text; it
/// renders nothing and loads nothing.
pub fn html_to_text(html: &str) -> String {
    let lower = html.to_ascii_lowercase(); // same byte offsets as `html`
    let b = html.as_bytes();
    let mut out = String::with_capacity(html.len() / 2);
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'<' if html[i..].starts_with("<!--") => {
                i = html[i + 4..].find("-->").map_or(b.len(), |p| i + 4 + p + 3);
            }
            b'<' if b.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'/' || *c == b'!' || *c == b'?') => {
                let Some(close) = html[i..].find('>') else { break };
                let inner = &lower[i + 1..i + close];
                let closing = inner.starts_with('/');
                let name: &str = inner
                    .trim_start_matches('/')
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .next()
                    .unwrap_or("");
                i += close + 1;
                if !closing && HIDDEN_TAGS.contains(&name) {
                    // Skip to the matching end tag (or the end of the document).
                    let end_tag = format!("</{name}");
                    i = lower[i..].find(&end_tag).map_or(b.len(), |p| {
                        let from = i + p;
                        lower[from..].find('>').map_or(b.len(), |q| from + q + 1)
                    });
                } else if name == "br" {
                    out.push('\n');
                } else if name == "li" {
                    if !closing {
                        end_line(&mut out);
                        out.push_str("- ");
                    }
                } else if PARAGRAPH_TAGS.contains(&name) {
                    end_paragraph(&mut out);
                } else if LINE_TAGS.contains(&name) {
                    end_line(&mut out);
                } else if !closing && (name == "td" || name == "th") {
                    // The cells of a row stay on one line, told apart by a bar: `Juillet | 12 400`.
                    if !out.is_empty() && !out.ends_with('\n') {
                        out.push_str(" | ");
                    }
                }
            }
            b'&' => {
                let decoded = html[i + 1..]
                    .char_indices()
                    .take(12)
                    .find(|(_, c)| *c == ';')
                    .and_then(|(end, _)| decode_reference(&html[i + 1..i + 1 + end]).map(|c| (c, end)));
                match decoded {
                    Some((c, end)) => {
                        out.push(c);
                        i += end + 2;
                    }
                    None => {
                        out.push('&');
                        i += 1;
                    }
                }
            }
            _ => {
                // Copy one whole character (the document is UTF-8, so step by its length).
                let c = html[i..].chars().next().unwrap_or(' ');
                out.push(if c == '\r' || c == '\n' || c == '\t' { ' ' } else { c });
                i += c.len_utf8();
            }
        }
    }
    tidy(&out)
}

/// Trim every line, collapse runs of spaces, keep at most one blank line in a row, drop the invisible characters, and
/// trim the whole text. Works on plain text too.
pub fn tidy(text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut after_blank = true; // the start of the text counts as a blank line: no leading blank lines
    for raw in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let line = one_line(raw);
        if line.is_empty() && after_blank {
            continue;
        }
        after_blank = line.is_empty();
        lines.push(line);
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.join("\n")
}

// ── The plain-text part the server makes from the HTML ────────────────────────────────────────────────────────────────

/// The width the Mail module wraps the plain-text part it derives from an HTML body at (`html2text` at 80 columns).
const GENERATED_WIDTH: usize = 80;

/// Whether `line` carries one of the Markdown marks `html2text` writes for HTML formatting: a `#` heading, `**bold**`,
/// `*italic*`, a `[text][1]` link with its `[1]: url` definition line, or the box-drawing lines of a table.
fn has_markdown_mark(line: &str) -> bool {
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix('[') {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 && rest[digits..].starts_with("]:") {
            return true;
        }
    }
    if line.matches("**").count() >= 2 || (line.contains("][") && line.matches(']').count() >= 2) {
        return true;
    }
    if line.chars().any(|c| ('\u{2500}'..='\u{257F}').contains(&c)) {
        return true;
    }
    has_emphasis(line)
}

/// Whether `line` holds `*word*`: a `*` followed by a non-space, closed by a later `*` that follows a non-space (a
/// bullet `* item` or an arithmetic `3 * 4 * 5` is not emphasis).
fn has_emphasis(line: &str) -> bool {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '*' && chars.get(i + 1).is_some_and(|c| !c.is_whitespace() && *c != '*') {
            if let Some(close) = (i + 2..chars.len()).find(|&j| chars[j] == '*' && !chars[j - 1].is_whitespace()) {
                if chars[i + 1..close].iter().all(|c| *c != '*') {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

/// Whether consecutive lines of one paragraph were cut where a greedy wrap at [`GENERATED_WIDTH`] columns cuts them: a
/// line that is full (it could not take the next word without passing the width) at least once, and no line that is
/// long yet could have taken the next word (that would be a wrap at another width, or a hand-made line break).
fn is_wrapped_at_generated_width(plain: &str) -> bool {
    let (mut forced, mut other) = (0, 0);
    let mut previous: Option<&str> = None;
    for line in plain.lines() {
        if let (Some(prev), Some(word)) = (previous, line.split_whitespace().next()) {
            let width = prev.chars().count();
            let joined = width + 1 + word.chars().count();
            if width <= GENERATED_WIDTH && joined > GENERATED_WIDTH {
                forced += 1;
            } else if width >= GENERATED_WIDTH * 3 / 4 {
                other += 1;
            }
        }
        previous = if line.trim().is_empty() { None } else { Some(line) };
    }
    forced > 0 && other == 0
}

/// Whether a plain-text part reads like the Mail module's own conversion of the HTML part (what it stores as
/// `body_text` for a message written in the web composer or sent from the app): Markdown marks the HTML formatting
/// leaked into it, or paragraphs wrapped at 80 columns. A text part a person (or a mailing tool) wrote does not,
/// and is shown as it is.
pub fn looks_auto_generated(plain: &str) -> bool {
    plain.lines().any(has_markdown_mark) || is_wrapped_at_generated_width(plain)
}

/// The one-line preview of a conversation in the list. The server makes it from the start of the message's plain-text
/// part, so for a message written in the web composer or sent from the app it carries the Markdown marks of a generated
/// text part (`# Title`, `**bold**`, `*italic*`, `* item`, `> quote`): those marks are taken out, the words kept. A
/// preview with no such mark is only put on one line.
pub fn clean_preview(snippet: &str) -> String {
    let flat = one_line(snippet);
    if !snippet.lines().any(has_markdown_mark) {
        return flat;
    }
    let words: Vec<String> = flat
        .split(' ')
        // A word that is only marks (`#`, `##`, `*`, `>`) is a heading, bullet or quote marker: dropped.
        .filter(|w| !w.chars().all(|c| matches!(c, '#' | '*' | '>')))
        // Emphasis marks stick to the words they surround (`**résumé**`, `*texte`, `italique*,`).
        .map(|w| w.replace('*', ""))
        .collect();
    words.join(" ")
}

/// The text of a message body. Normally the plain-text part when the message has one, else the text of the HTML part;
/// but when the plain-text part looks generated from the HTML ([`looks_auto_generated`]), the text of the HTML part
/// is read instead: it has none of the Markdown marks, forced line breaks or flattened tables of the generated
/// part. Tidied, long links broken, and cut to [`BODY_MAX_CHARS`]. Empty when the message has no content.
pub fn body_text(plain: Option<&str>, html: Option<&str>) -> String {
    let plain = plain.map(tidy).filter(|t| !t.is_empty());
    let from_html = || html.map(html_to_text).filter(|t| !t.is_empty());
    let text = match plain {
        Some(p) if !looks_auto_generated(&p) => p,
        Some(p) => from_html().unwrap_or(p),
        None => from_html().unwrap_or_default(),
    };
    let text = break_long_words(&text);
    if text.chars().count() > BODY_MAX_CHARS {
        let cut: String = text.chars().take(BODY_MAX_CHARS).collect();
        format!("{}…\n\n(Message tronqué)", cut.trim_end())
    } else {
        text
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn initials_come_from_names_and_addresses() {
        assert_eq!(initials("Alice Nguyen"), "AN");
        assert_eq!(initials("Service Comptabilité Paie"), "SC");
        assert_eq!(initials("Service"), "S");
        assert_eq!(initials("élodie martin"), "ÉM");
        assert_eq!(initials("alice.nguyen@kubuno.com"), "AN");
        assert_eq!(initials("no-reply@github.com"), "NR");
        assert_eq!(initials("zzandroid2@kubuno.local"), "Z");
        assert_eq!(initials("  "), "?");
        assert_eq!(initials("@@"), "?");
    }

    #[test]
    fn a_sender_is_shown_by_name_else_address() {
        assert_eq!(display_name("Alice Nguyen", "alice@x.com"), "Alice Nguyen");
        assert_eq!(display_name("  ", "alice@x.com"), "alice@x.com");
        assert_eq!(display_name("", ""), "(inconnu)");
        assert_eq!(display_name("Alice\nNguyen", ""), "Alice Nguyen", "a name never breaks a line");
    }

    #[test]
    fn one_line_collapses_whitespace_and_drops_invisible_padding() {
        assert_eq!(one_line("  Bonjour \n\t le   monde  "), "Bonjour le monde");
        assert_eq!(one_line("a\u{200B}\u{200C} b\u{FEFF}"), "a b", "zero-width padding is dropped");
        assert_eq!(one_line(" \n "), "");
    }

    #[test]
    fn text_is_truncated_on_characters_not_bytes() {
        assert_eq!(truncate_chars("court", 10), "court");
        assert_eq!(truncate_chars("éééééé", 3), "ééé…");
        assert_eq!(truncate_chars("abc def", 4), "abc…", "the space before the cut is trimmed");
    }

    #[test]
    fn the_tail_of_a_text_is_what_was_typed_last() {
        assert_eq!(tail_chars("court", 10), "court");
        assert_eq!(tail_chars("abcdef", 3), "…def");
        assert_eq!(tail_chars("ééééé è", 3), "…é è", "the cut counts characters, not bytes");
        assert_eq!(tail_chars("abc def", 4), "…def", "a space left at the cut is dropped");
        assert_eq!(tail_chars("", 3), "");
    }

    #[test]
    fn sizes_are_written_the_french_way() {
        assert_eq!(fmt_size(0), "0 o");
        assert_eq!(fmt_size(812), "812 o");
        assert_eq!(fmt_size(2_516_582), "2,4 Mo");
        assert_eq!(fmt_size(188_416), "184,0 Ko");
        assert_eq!(fmt_size(3 * 1_073_741_824), "3,00 Go");
        assert_eq!(fmt_size(-5), "0 o");
    }

    #[test]
    fn long_words_are_broken_and_short_ones_left_alone() {
        let url = format!("https://exemple.com/{}", "a".repeat(70));
        let broken = break_long_words(&url);
        assert!(broken.split(' ').all(|w| w.chars().count() <= MAX_WORD), "{broken}");
        assert_eq!(broken.replace(' ', ""), url, "nothing but spaces was added");
        assert_eq!(break_long_words("un texte normal\navec des lignes"), "un texte normal\navec des lignes");
    }

    #[test]
    fn html_becomes_readable_text() {
        let html = "<html><head><title>x</title><style>p{color:red}</style></head><body>\
            <p>Bonjour <b>Camille</b>,</p><p>Le rapport&nbsp;: <a href=\"https://k.com/a?b=1&amp;c=2\">ici</a>.</p>\
            <ul><li>un</li><li>deux</li></ul><script>alert('x')</script><br>Cordialement</body></html>";
        assert_eq!(html_to_text(html), "Bonjour Camille,\n\nLe rapport : ici.\n\n- un\n- deux\n\nCordialement");
    }

    #[test]
    fn html_whitespace_in_the_source_is_not_significant() {
        assert_eq!(html_to_text("<div>un\n   deux\t\ttrois</div>\n\n<div>quatre</div>"), "un deux trois\nquatre");
        assert_eq!(html_to_text("<table><tr><td>a</td><td>b</td></tr><tr><td>c</td><td>d</td></tr></table>"), "a | b\nc | d", "a row stays on one line");
        assert_eq!(
            html_to_text("<table><tbody><tr><th>Mois</th><th>Ventes</th></tr>\n<tr><td> Juillet </td> <td>12&nbsp;400</td></tr></tbody></table><p>après</p>"),
            "Mois | Ventes\nJuillet | 12 400\n\naprès"
        );
    }

    #[test]
    fn comments_scripts_and_styles_vanish_with_their_content() {
        assert_eq!(html_to_text("a<!-- <b>caché</b> -->b"), "ab");
        assert_eq!(html_to_text("a<SCRIPT type=text/javascript>if (1 < 2) { x() }</SCRIPT>b"), "ab");
        assert_eq!(html_to_text("a<style>.x > .y { color: red }</style>b"), "ab");
        assert_eq!(html_to_text("a<script>never closed"), "a", "an unclosed script swallows the rest");
    }

    #[test]
    fn references_are_decoded_and_unknown_ones_kept() {
        assert_eq!(html_to_text("caf&eacute; &amp; cr&egrave;me &lt;3 &#233;t&#xE9; &hellip;"), "café & crème <3 été …");
        assert_eq!(html_to_text("AT&T &unknownthing; &"), "AT&T &unknownthing; &");
        assert_eq!(html_to_text("&#0; &#xD800; &#99999999999;"), "&#0; &#xD800; &#99999999999;", "invalid code points stay as written");
    }

    #[test]
    fn a_stray_angle_bracket_is_text_not_a_tag() {
        assert_eq!(html_to_text("si a < b et b > c"), "si a < b et b > c");
        assert_eq!(html_to_text("fin <"), "fin <");
        assert_eq!(html_to_text("<b>gras"), "gras", "an unclosed tag at the end is not a crash");
        assert_eq!(html_to_text("texte <unclosed"), "texte", "an open tag without its > ends the text");
    }

    #[test]
    fn non_ascii_html_keeps_its_characters() {
        assert_eq!(html_to_text("<p>Élève : « garçon » - 日本語 😀</p>"), "Élève : « garçon » - 日本語 😀");
    }

    #[test]
    fn the_list_preview_loses_the_markdown_marks_of_a_generated_text_part() {
        // The snippet the live server returns for the rich message (the first 200 characters of its text part).
        let live = "# Rapport du troisième trimestre\r\n\r\nBonjour Zoe,\r\n\r\nVoici le **résumé** des chiffres, avec du *texte en italique*, des entités : Tom\r\n& Jerry";
        assert_eq!(
            clean_preview(live),
            "Rapport du troisième trimestre Bonjour Zoe, Voici le résumé des chiffres, avec du texte en italique, des entités : Tom & Jerry"
        );
        assert_eq!(clean_preview("## Points clés\r\n\r\n* Chiffre d'affaires\r\n* Clients"), "Points clés Chiffre d'affaires Clients");
        // Text without marks is only put on one line, whatever it holds.
        assert_eq!(clean_preview("Zoe,\r\n\r\nPetit complément : ceci\r\nest la réponse"), "Zoe, Petit complément : ceci est la réponse");
        assert_eq!(clean_preview("3 * 4 * 5 = 60 et #kubuno"), "3 * 4 * 5 = 60 et #kubuno");
        assert_eq!(clean_preview(""), "");
    }

    #[test]
    fn the_body_prefers_the_plain_text_part() {
        assert_eq!(body_text(Some("Salut\r\n\r\n\r\n\r\nà tous  "), Some("<p>autre</p>")), "Salut\n\nà tous");
        assert_eq!(body_text(None, Some("<p>Seul le HTML</p>")), "Seul le HTML");
        assert_eq!(body_text(Some("   \n "), Some("<p>le HTML</p>")), "le HTML", "a blank plain part falls back to HTML");
        assert_eq!(body_text(None, None), "");
        assert_eq!(body_text(Some(""), Some("<img src=x>")), "", "a body without text is empty");
    }

    // The two bodies the Mail module stored for the messages of the live test mailbox (a plain paragraphs message, and a
    // rich one): its plain-text part is `html2text` at 80 columns of the HTML part.
    pub(crate) const SIMPLE_PLAIN: &str = "Bonjour Zoe,\r\n\r\nCeci est un premier message de test pour valider la lecture d'un fil sur\r\nl'application mobile. Accents : élève, œuvre, ça, très, garçon, Noël.\r\n\r\nLe message est volontairement court et simple, avec deux paragraphes et une\r\nsignature.\r\n\r\nCordialement,\r\nL'équipe Support Kubuno\r\n";
    pub(crate) const SIMPLE_HTML: &str = "<p>Bonjour Zoe,</p><p>Ceci est un premier message de test pour valider la lecture d'un fil sur l'application mobile. Accents : élève, œuvre, ça, très, garçon, Noël.</p><p>Le message est volontairement court et simple, avec deux paragraphes et une signature.</p><p>Cordialement,<br>L'équipe Support Kubuno</p>";
    pub(crate) const RICH_PLAIN: &str = "# Rapport du troisième trimestre\r\n\r\nBonjour Zoe,\r\n\r\nVoici le **résumé** des chiffres, avec du *texte en italique*, des entités : Tom\r\n& Jerry, 5 < 7, « guillemets », 12 500 €.\r\n\r\n## Points clés\r\n\r\n* Chiffre d'affaires en hausse de 12 %\r\n* Nouveaux clients : 38\r\n* Satisfaction : 4,6 / 5\r\n\r\n## Détail\r\n\r\n─────────┬──────\r\nMois     │Ventes\r\n─────────┼──────\r\nJuillet  │12 400\r\n─────────┼──────\r\nAoût     │9 800 \r\n─────────┼──────\r\nSeptembre│14 300\r\n─────────┴──────\r\n\r\n> « La qualité n'est jamais un accident ; elle est toujours le résultat d'un\r\n> effort intelligent. »\r\n\r\nLe document complet est ici :\r\n[https://dev.kubuno.com/api/v1/mail/threads/00000000-0000-0000-0000-000000000000\r\n/attachments/rapport-trimestriel-avec-un-nom-de-fichier-vraiment-tres-long-sans-\r\nespaces-pour-tester-le-retour-a-la-ligne-des-liens.pdf?utm_source=newsletter&utm\r\n_medium=email&utm_campaign=test-mobile-lecture-du-fil][1]\r\n\r\nUn lien court : [le site Kubuno][2].\r\n\r\nBien à vous,\r\nSupport Kubuno\r\n\r\n[1]: https://dev.kubuno.com/api/v1/mail/threads/00000000-0000-0000-0000-00000000\r\n0000/attachments/rapport-trimestriel-avec-un-nom-de-fichier-vraiment-tres-long-s\r\nans-espaces-pour-tester-le-retour-a-la-ligne-des-liens.pdf?utm_source=newsletter\r\n&utm_medium=email&utm_campaign=test-mobile-lecture-du-fil\r\n[2]: https://kubuno.com\r\n";
    pub(crate) const RICH_HTML: &str = "<h1>Rapport du troisième trimestre</h1><p>Bonjour Zoe,</p><p>Voici le <strong>résumé</strong> des chiffres, avec du <em>texte en italique</em>, des entités&nbsp;: Tom &amp; Jerry, 5 &lt; 7, « guillemets », 12&nbsp;500&nbsp;€.</p><h2>Points clés</h2><ul><li>Chiffre d'affaires en hausse de 12 %</li><li>Nouveaux clients : <b>38</b></li><li>Satisfaction : 4,6 / 5</li></ul><h2>Détail</h2><table border=\"1\" cellpadding=\"4\"><tbody><tr><th>Mois</th><th>Ventes</th></tr><tr><td>Juillet</td><td>12 400</td></tr><tr><td>Août</td><td>9 800</td></tr><tr><td>Septembre</td><td>14 300</td></tr></tbody></table><blockquote>« La qualité n'est jamais un accident ; elle est toujours le résultat d'un effort intelligent. »</blockquote><p>Le document complet est ici : <a href=\"https://dev.kubuno.com/api/v1/mail/threads/00000000-0000-0000-0000-000000000000/attachments/rapport-trimestriel.pdf?utm_source=newsletter&amp;utm_medium=email\" rel=\"noopener noreferrer\">https://dev.kubuno.com/api/v1/mail/threads/00000000-0000-0000-0000-000000000000/attachments/rapport-trimestriel.pdf?utm_source=newsletter&amp;utm_medium=email</a></p><p>Un lien court : <a href=\"https://kubuno.com\" rel=\"noopener noreferrer\">le site Kubuno</a>.</p><p>Bien à vous,<br>Support Kubuno</p>";

    /// A greedy wrap of `text` at `width` columns, the way a mail client (or `html2text`) cuts lines.
    fn wrap(text: &str, width: usize) -> String {
        let (mut lines, mut cur) = (Vec::new(), String::new());
        for word in text.split_whitespace() {
            if !cur.is_empty() && cur.chars().count() + 1 + word.chars().count() > width {
                lines.push(std::mem::take(&mut cur));
            }
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(word);
        }
        lines.push(cur);
        lines.join("\n")
    }

    const PROSE: &str = "Voici un texte écrit à la main dans un client de messagerie qui retourne à la ligne après un certain nombre de colonnes, avec des mots plus ou moins longs, de l'ordinaire et de l'extraordinaire, pour voir où les lignes se coupent vraiment quand on les mesure une à une.";

    #[test]
    fn the_server_made_plain_part_is_recognised_by_its_marks_and_its_wrap() {
        // The Markdown marks the HTML formatting leaks into it.
        for generated in [
            "# Titre\n\nTexte",
            "### Un sous-titre",
            "Voici le **résumé** du jour",
            "avec du *texte en italique*, ici",
            "voir [le site][2].",
            "[1]: https://kubuno.com",
            "Mois     │Ventes",
            "─────────┬──────",
        ] {
            assert!(looks_auto_generated(generated), "{generated:?}");
        }
        // Text a person wrote: bullets, arithmetic, a hashtag, short lines, a quoted reply.
        for human in [
            "Bonjour,\n\nOk merci\n\n-- \nZoé",
            "* un\n* deux",
            "3 * 4 * 5 = 60",
            "#kubuno est génial",
            "#1 priorité",
            "> Le message d'origine\n\nMerci !",
            "Une ligne courte\nune autre ligne courte",
            "",
        ] {
            assert!(!looks_auto_generated(human), "{human:?}");
        }
    }

    #[test]
    fn a_paragraph_wrapped_at_80_columns_is_generated_but_at_72_it_was_written() {
        assert!(looks_auto_generated(&wrap(PROSE, 80)), "{}", wrap(PROSE, 80));
        assert!(!looks_auto_generated(&wrap(PROSE, 72)), "{}", wrap(PROSE, 72));
        assert!(!looks_auto_generated(&wrap(PROSE, 60)));
        assert!(!looks_auto_generated(PROSE), "one long line is not wrapped at all");
        // The live samples.
        assert!(looks_auto_generated(&tidy(SIMPLE_PLAIN)), "no marks, but cut at 80 columns");
        assert!(looks_auto_generated(&tidy(RICH_PLAIN)));
    }

    #[test]
    fn a_generated_plain_part_gives_way_to_the_text_of_the_html() {
        // Before: the cut lines are shown as they are. After: the paragraphs run on, as in the HTML.
        let body = body_text(Some(SIMPLE_PLAIN), Some(SIMPLE_HTML));
        assert_eq!(
            body,
            "Bonjour Zoe,\n\nCeci est un premier message de test pour valider la lecture d'un fil sur l'application mobile. Accents : élève, œuvre, ça, très, garçon, Noël.\n\nLe message est volontairement court et simple, avec deux paragraphes et une signature.\n\nCordialement,\nL'équipe Support Kubuno"
        );
        assert!(tidy(SIMPLE_PLAIN).contains("sur\nl'application"), "the generated text really had a forced break there");
    }

    #[test]
    fn the_rich_message_reads_without_markdown_marks_forced_breaks_or_a_flattened_table() {
        let body = body_text(Some(RICH_PLAIN), Some(RICH_HTML));
        for leaked in ["#", "**", "*texte", "[1]", "[2]", "─", "│", "> "] {
            assert!(!body.contains(leaked), "{leaked:?} leaked into:\n{body}");
        }
        for line in [
            "Rapport du troisième trimestre",
            "Voici le résumé des chiffres, avec du texte en italique, des entités : Tom & Jerry, 5 < 7, « guillemets », 12 500 €.",
            "Points clés",
            "- Chiffre d'affaires en hausse de 12 %",
            "- Nouveaux clients : 38",
            "Mois | Ventes",
            "Juillet | 12 400",
            "Août | 9 800",
            "Septembre | 14 300",
            "« La qualité n'est jamais un accident ; elle est toujours le résultat d'un effort intelligent. »",
            "Un lien court : le site Kubuno.",
            "Bien à vous,\nSupport Kubuno",
        ] {
            assert!(body.contains(line), "{line:?} missing from:\n{body}");
        }
        // The long link still wraps: no run of characters without a space is longer than the limit.
        assert!(body.split_whitespace().all(|w| w.chars().count() <= MAX_WORD), "{body}");
    }

    #[test]
    fn a_plain_part_a_person_wrote_is_kept_even_when_there_is_an_html_part() {
        let written = wrap(PROSE, 72);
        let html = format!("<div>{PROSE}</div>");
        assert_eq!(body_text(Some(&written), Some(&html)), written);
        assert_eq!(body_text(Some("Bonjour,\n\nOk merci"), Some("<p>Bonjour,</p><p>Ok <b>merci</b></p>")), "Bonjour,\n\nOk merci");
    }

    #[test]
    fn a_generated_plain_part_stays_when_the_html_part_has_no_text() {
        let wrapped = wrap(PROSE, 80);
        assert_eq!(body_text(Some(&wrapped), Some("<img src=x>")), wrapped, "nothing better to read: the generated text is shown");
        assert_eq!(body_text(Some("# Titre"), None), "# Titre", "no HTML part: the plain part is all there is");
    }

    #[test]
    fn a_very_long_body_is_cut_with_a_notice() {
        let long = "mot ".repeat(BODY_MAX_CHARS);
        let shown = body_text(Some(&long), None);
        assert!(shown.ends_with("(Message tronqué)"));
        assert!(shown.chars().count() < BODY_MAX_CHARS + 40);
        let exact = "x ".repeat(BODY_MAX_CHARS / 2 - 1);
        assert!(!body_text(Some(&exact), None).contains("tronqué"));
    }
}
