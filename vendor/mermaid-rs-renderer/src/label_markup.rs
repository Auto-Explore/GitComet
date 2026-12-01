//! The HTML subset Mermaid labels use with its default `htmlLabels: true`.
//!
//! Labels are decoded to plain text: line breaks and block boundaries become
//! `\n`, entities become characters, and non-breaking spaces survive as
//! U+00A0. Text styling (bold, italic, alignment) is not represented yet.
//!
//! Only known element names count as markup. Anything else stays literal, so
//! class annotations such as `<<interface>>`, generics such as `Vec<T>` and
//! comparisons such as `a < b` keep rendering as written.

use std::borrow::Cow;

const INLINE_TAGS: &[&str] = &[
    "a", "b", "big", "code", "del", "em", "font", "i", "ins", "kbd", "mark", "s", "small", "span",
    "strike", "strong", "sub", "sup", "tt", "u",
];
const BLOCK_TAGS: &[&str] = &[
    "blockquote",
    "center",
    "div",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "li",
    "ol",
    "p",
    "pre",
    "ul",
];
const VOID_TAGS: &[&str] = &["br", "hr", "img", "wbr"];
/// Lists nested deeper than this keep bullets but stop tracking numbering.
const MAX_LIST_DEPTH: usize = 32;

/// Whitespace that HTML collapses and line trimming removes. Explicit
/// non-breaking and typographic spaces from entities are content.
pub(crate) fn is_collapsible_space(c: char) -> bool {
    c.is_whitespace() && !matches!(c, '\u{a0}' | '\u{2002}'..='\u{200a}' | '\u{202f}')
}

/// Decode label markup and entities into plain text with `\n` line breaks.
pub(crate) fn decode(text: &str) -> Cow<'_, str> {
    if !text.contains(['<', '&', '#']) {
        return Cow::Borrowed(text);
    }
    let has_markup = text
        .match_indices('<')
        .any(|(index, _)| parse_tag(&text[index..]).is_some());
    let mut decoder = Decoder {
        out: String::with_capacity(text.len()),
        collapse: has_markup,
        pending_break: false,
        lists: Vec::new(),
    };
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let consumed = match c {
            '<' => parse_tag(rest).map(|(tag, len)| {
                decoder.tag(&tag);
                len
            }),
            '&' | '#' => parse_entity(rest).map(|(ch, len)| {
                decoder.content(ch);
                len
            }),
            _ => None,
        };
        let len = consumed.unwrap_or_else(|| {
            decoder.source_char(c);
            c.len_utf8()
        });
        rest = &rest[len..];
    }
    Cow::Owned(decoder.out)
}

struct Tag {
    name: String,
    closing: bool,
}

enum List {
    Bulleted,
    Numbered(u32),
}

struct Decoder {
    out: String,
    collapse: bool,
    /// A block boundary, emitted lazily so a label never gains empty leading
    /// or trailing lines from its wrapping elements.
    pending_break: bool,
    lists: Vec<List>,
}

impl Decoder {
    fn current_line_has_content(&self) -> bool {
        let line = self.out.rsplit('\n').next().unwrap_or("");
        line.chars().any(|c| !is_collapsible_space(c))
    }

    fn flush_break(&mut self) {
        if std::mem::take(&mut self.pending_break) && self.current_line_has_content() {
            self.out.push('\n');
        }
    }

    fn content(&mut self, c: char) {
        self.flush_break();
        self.out.push(c);
    }

    fn source_char(&mut self, c: char) {
        if c == '\n' {
            self.flush_break();
            self.out.push('\n');
        } else if self.collapse && is_collapsible_space(c) {
            if !self.out.is_empty() && !self.out.ends_with([' ', '\n']) && !self.pending_break {
                self.out.push(' ');
            }
        } else {
            self.content(c);
        }
    }

    fn tag(&mut self, tag: &Tag) {
        match tag.name.as_str() {
            "br" => {
                self.flush_break();
                self.out.push('\n');
            }
            "hr" => self.pending_break = true,
            "ul" | "ol" => {
                self.pending_break = true;
                if tag.closing {
                    self.lists.pop();
                } else if self.lists.len() < MAX_LIST_DEPTH {
                    self.lists.push(if tag.name == "ol" {
                        List::Numbered(0)
                    } else {
                        List::Bulleted
                    });
                }
            }
            "li" => {
                self.pending_break = true;
                if !tag.closing {
                    let marker = match self.lists.last_mut() {
                        Some(List::Numbered(n)) => {
                            *n += 1;
                            format!("{n}. ")
                        }
                        _ => "• ".to_string(),
                    };
                    for c in marker.chars() {
                        self.content(c);
                    }
                }
            }
            name if BLOCK_TAGS.contains(&name) => self.pending_break = true,
            _ => {}
        }
    }
}

/// A known start, end or self-closing tag at the start of `input`.
fn parse_tag(input: &str) -> Option<(Tag, usize)> {
    let bytes = input.as_bytes();
    let mut i = 1;
    let closing = bytes.get(i) == Some(&b'/');
    if closing {
        i += 1;
    }
    let name_start = i;
    while bytes.get(i).is_some_and(u8::is_ascii_alphanumeric) {
        i += 1;
    }
    if i == name_start || !bytes[name_start].is_ascii_alphabetic() {
        return None;
    }
    let name = input[name_start..i].to_ascii_lowercase();
    let known = |list: &[&str]| list.contains(&name.as_str());
    if !(known(INLINE_TAGS) || known(BLOCK_TAGS) || known(VOID_TAGS)) {
        return None;
    }
    // The name ends the tag or is followed by attributes or `/>`.
    if !bytes
        .get(i)
        .is_some_and(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'/'))
    {
        return None;
    }
    // Attributes: anything up to `>`, skipping quoted values.
    let mut quote = None;
    loop {
        let byte = *bytes.get(i)?;
        match (quote, byte) {
            (Some(q), b) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(byte),
            (None, b'>') => return Some((Tag { name, closing }, i + 1)),
            (None, b'<') => return None,
            (None, _) => {}
        }
        i += 1;
    }
}

/// An HTML entity (`&name;`, `&#NNN;`, `&#xHH;`) or Mermaid's own entity form
/// (`#name;`, `#NNN;`) at the start of `input`.
fn parse_entity(input: &str) -> Option<(char, usize)> {
    let mermaid = input.starts_with('#');
    let body = &input[1..];
    let end = body.char_indices().take(10).find(|(_, c)| *c == ';')?.0;
    let entity = &body[..end];
    let ch = if let Some(number) = entity.strip_prefix('#').filter(|_| !mermaid) {
        numeric(number)?
    } else if entity.bytes().all(|b| b.is_ascii_digit()) {
        if !mermaid {
            return None;
        }
        numeric(entity)?
    } else {
        named_entity(entity)?
    };
    Some((ch, 1 + end + 1))
}

fn numeric(number: &str) -> Option<char> {
    let value = match number.strip_prefix(['x', 'X']) {
        Some(hex) if !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) => {
            u32::from_str_radix(hex, 16).ok()?
        }
        None if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => {
            number.parse().ok()?
        }
        _ => return None,
    };
    char::from_u32(value).filter(|c| !c.is_control())
}

fn named_entity(name: &str) -> Option<char> {
    Some(match name {
        "nbsp" => '\u{a0}',
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "ensp" => '\u{2002}',
        "emsp" => '\u{2003}',
        "thinsp" => '\u{2009}',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "bull" => '•',
        "middot" => '·',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "deg" => '°',
        "plusmn" => '±',
        "times" => '×',
        "divide" => '÷',
        "ne" => '≠',
        "le" => '≤',
        "ge" => '≥',
        "laquo" => '«',
        "raquo" => '»',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "larr" => '←',
        "rarr" => '→',
        "uarr" => '↑',
        "darr" => '↓',
        "harr" => '↔',
        "lArr" => '⇐',
        "rArr" => '⇒',
        "hArr" => '⇔',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::decode;

    #[test]
    fn plain_text_is_borrowed() {
        assert!(matches!(
            decode("plain label"),
            std::borrow::Cow::Borrowed(_)
        ));
    }

    #[test]
    fn issue_label_decodes_to_lines() {
        let label = "<div style='text-align:left'><b>createOrg:</b><br/>&nbsp;&nbsp;• sync<br/>&nbsp;&nbsp;• lookup</div><div style='text-align:right'>out</div>";
        assert_eq!(
            decode(label),
            "createOrg:\n\u{a0}\u{a0}• sync\n\u{a0}\u{a0}• lookup\nout"
        );
    }

    #[test]
    fn inline_tags_are_removed() {
        assert_eq!(
            decode("<b>bold</b> and <I>it</I><span class=\"x\">!</span>"),
            "bold and it!"
        );
        assert_eq!(decode("<strong>a</strong><em>b</em><code>c</code>"), "abc");
    }

    #[test]
    fn line_breaks() {
        assert_eq!(decode("a<br>b<br/>c<BR />d"), "a\nb\nc\nd");
        assert_eq!(decode("a<br>"), "a\n");
        assert_eq!(decode("<p>one</p><p>two</p>"), "one\ntwo");
        assert_eq!(decode("<div>x</div>"), "x");
        assert_eq!(decode("<div><div>x</div></div>tail"), "x\ntail");
        assert_eq!(decode("a<hr>b"), "a\nb");
    }

    #[test]
    fn lists() {
        assert_eq!(decode("<ul><li>a</li><li>b</li></ul>"), "• a\n• b");
        assert_eq!(decode("<ol><li>a</li><li>b</li></ol>"), "1. a\n2. b");
    }

    #[test]
    fn entities() {
        assert_eq!(
            decode("a &amp; b &lt;c&gt; &quot;d&quot;"),
            "a & b <c> \"d\""
        );
        assert_eq!(decode("&#65;&#x42;&#X43;"), "ABC");
        assert_eq!(decode("#quot;q#quot; #9829;"), "\"q\" ♥");
        assert_eq!(decode("&rarr; &unknown; &#0; &"), "→ &unknown; &#0; &");
    }

    #[test]
    fn entity_text_is_not_reparsed() {
        assert_eq!(decode("&lt;b&gt;x&lt;/b&gt;"), "<b>x</b>");
    }

    #[test]
    fn non_markup_angle_brackets_stay_literal() {
        for text in [
            "a < b",
            "a<b",
            "<<interface>>",
            "Vec<T>",
            "List<String> items",
            "x -> y",
            "<-->",
            "C# code",
            "Issue #12",
            "<b",
            "<b onclick=\"x>",
        ] {
            assert_eq!(decode(text), text);
        }
    }

    #[test]
    fn whitespace_collapses_only_around_markup() {
        assert_eq!(decode("a   <b>b</b>   c"), "a b c");
        assert_eq!(decode("a   &amp;   b"), "a   &   b");
        assert_eq!(decode("<div>  a  </div>  <div>  b</div>"), "a \nb");
    }

    #[test]
    fn attributes_may_contain_angle_brackets_in_quotes() {
        assert_eq!(decode("<span title='a>b'>x</span>"), "x");
    }

    #[test]
    fn deep_nesting_is_bounded() {
        let label = "<ul>".repeat(100) + "<li>x</li>" + &"</ul>".repeat(100) + "y";
        assert_eq!(decode(&label), "• x\ny");
    }
}
