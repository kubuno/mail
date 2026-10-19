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
                } else if closing && (name == "td" || name == "th") {
                    out.push(' ');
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

/// The text of a message body: the plain-text part when the message has one, else the text of the HTML part; tidied,
/// long links broken, and cut to [`BODY_MAX_CHARS`]. Empty when the message has no content.
pub fn body_text(plain: Option<&str>, html: Option<&str>) -> String {
    let plain = plain.map(tidy).filter(|t| !t.is_empty());
    let text = plain.or_else(|| html.map(html_to_text).filter(|t| !t.is_empty())).unwrap_or_default();
    let text = break_long_words(&text);
    if text.chars().count() > BODY_MAX_CHARS {
        let cut: String = text.chars().take(BODY_MAX_CHARS).collect();
        format!("{}…\n\n(Message tronqué)", cut.trim_end())
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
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
        assert_eq!(html_to_text("<table><tr><td>a</td><td>b</td></tr><tr><td>c</td><td>d</td></tr></table>"), "a b\nc d");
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
    fn the_body_prefers_the_plain_text_part() {
        assert_eq!(body_text(Some("Salut\r\n\r\n\r\n\r\nà tous  "), Some("<p>autre</p>")), "Salut\n\nà tous");
        assert_eq!(body_text(None, Some("<p>Seul le HTML</p>")), "Seul le HTML");
        assert_eq!(body_text(Some("   \n "), Some("<p>le HTML</p>")), "le HTML", "a blank plain part falls back to HTML");
        assert_eq!(body_text(None, None), "");
        assert_eq!(body_text(Some(""), Some("<img src=x>")), "", "a body without text is empty");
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
