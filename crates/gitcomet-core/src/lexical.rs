//! Lexical facts the syntax highlighter and layout comparison share, for
//! scanners that have no grammar to ask.

/// What a `'` means in a language.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SingleQuoteRole {
    /// Opens a string anywhere. The C-family default.
    String,
    /// Opens a character literal, `'c'` or `'\n'` (also `b'x'`), and nothing
    /// else: Rust's lifetimes and labels (`&'static str`, `'outer:`) start
    /// with a `'` that no quote closes.
    CharOrLifetime,
    /// Opens a string only where a value can start.
    ///
    /// Markup is mostly prose, and prose is full of apostrophes: an
    /// unconditional rule painted the rest of the line from the first `It's`,
    /// and on the streamed path the state then bled across lines. The
    /// preceding byte separates the two uses -- a contraction follows what a
    /// value *ends* with, a word byte (`It's`) or a closing delimiter
    /// (`{{ user.name }}'s`), while a quote follows an operator, an opening
    /// delimiter or whitespace (`class='x'`, `{{ x|default('n/a') }}`).
    ValuePositionOnly,
    /// Never a string; part of an identifier instead.
    ///
    /// Nix: `'` is a legal identifier character, so `lib.foldl'` and
    /// `mapAttrs'` are one token each. Nix has no single-quoted string --
    /// only `"..."` and the indented `''...''` -- so nothing is lost. The
    /// `''...''` form is not represented here and renders unhighlighted
    /// rather than mis-highlighted.
    Identifier,
}

impl SingleQuoteRole {
    /// Whether the `'` at byte `index` of `line` opens a string.
    pub fn opens_string(self, line: &[u8], index: usize) -> bool {
        match self {
            Self::String => true,
            Self::Identifier => false,
            Self::CharOrLifetime => match line.get(index + 1) {
                Some(b'\\') => true,
                Some(&first) => line.get(index + 1 + utf8_char_width(first)) == Some(&b'\''),
                None => false,
            },
            Self::ValuePositionOnly => index
                .checked_sub(1)
                .and_then(|prev| line.get(prev))
                .is_none_or(|prev| {
                    !prev.is_ascii_alphanumeric()
                        && !matches!(prev, b'_' | b'}' | b')' | b']' | b'>' | b'"' | b'\'')
                }),
        }
    }
}

/// How many bytes the UTF-8 character starting with `first` takes.
fn utf8_char_width(first: u8) -> usize {
    match first.leading_ones() {
        2 => 2,
        3 => 3,
        4 => 4,
        _ => 1,
    }
}
