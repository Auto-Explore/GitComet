use gitcomet_text::tab_width::char_columns;
use std::ops::Range;

/// Where a typed line break goes, as byte ranges into the line before the caret.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct TypedLineBreak {
    /// The blanks the line break replaces.
    pub(super) blank: Range<usize>,
    /// The line's leading whitespace, repeated on the new line.
    pub(super) indent: Range<usize>,
}

fn is_blank(ch: char) -> bool {
    ch == ' ' || ch == '\t'
}

/// Typing `typed` after `line_before` breaks the line, as an editor's text
/// width does, when the line then runs past `column` and its last character
/// is not a blank: at the last blank run before the caret, so text already
/// on the line is never reflowed. Indentation is never a break point.
pub(super) fn typed_line_break(
    line_before: &str,
    typed: &str,
    column: usize,
    tab_size: usize,
) -> Option<TypedLineBreak> {
    if typed.contains('\n') || typed.chars().next_back().is_none_or(is_blank) {
        return None;
    }
    let mut columns = 0;
    for ch in line_before.chars().chain(typed.chars()) {
        columns += char_columns(tab_size, ch, columns);
    }
    if columns <= column {
        return None;
    }
    let indent_end = line_before
        .find(|ch: char| !is_blank(ch))
        .unwrap_or(line_before.len());
    let blank_end = line_before[indent_end..].rfind(is_blank)? + indent_end + 1;
    let blank_start = line_before[..blank_end]
        .char_indices()
        .rfind(|(_, ch)| !is_blank(*ch))
        .map_or(indent_end, |(offset, ch)| offset + ch.len_utf8());
    Some(TypedLineBreak {
        blank: blank_start..blank_end,
        indent: 0..indent_end,
    })
}

#[cfg(test)]
mod tests;
