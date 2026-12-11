//! Compares a change block's two sides atom by atom (#883): text that was only
//! laid out again (lines split or joined between tokens, blank lines, moved
//! indentation) reads as unchanged, and only real edits are marked. Display
//! only: callers take row kinds and word marks from it, never patches.

use std::borrow::Cow;
use std::ops::Range;

use rustc_hash::FxHashMap;

use crate::lexical::SingleQuoteRole;
use crate::myers;
use crate::services::{CancellationToken, Result};
use crate::word_diff::fold_case;

/// Atoms × edit depth one block's matching may spend before it gives up.
const MAX_MATCH_WORK: usize = 4_000_000;
/// The deepest edit one block's matching follows, whatever its size; it also
/// bounds the matching's memory, which grows with its square.
const MAX_EDIT_DEPTH: usize = 1024;
/// Brackets and separators, each an atom of its own, so `foo().bar()` split
/// before `.bar()` keeps the same atoms.
const SOLO_PUNCTUATION: [char; 8] = ['(', ')', '[', ']', '{', '}', ',', ';'];
/// A C++ raw string's delimiter is at most 16 characters long.
const MAX_CPP_RAW_DELIMITER: usize = 16;

/// The lexical facts about one language that layout comparison needs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LayoutRules {
    pub line_comment: Option<&'static str>,
    /// `#` starts a comment, besides `line_comment`.
    pub hash_comment: bool,
    pub block_comment: Option<(&'static str, &'static str)>,
    /// Rust's block comments nest.
    pub nested_block_comments: bool,
    /// String forms, tried in order at each position; `'` follows
    /// `single_quote` and `` ` `` follows `backtick_strings` instead.
    pub strings: &'static [StringRule],
    pub single_quote: SingleQuoteRole,
    /// `` `…` `` is a string, with backslash escapes.
    pub backtick_strings: bool,
    /// A marker that makes its line a directive, which ends at the line's end
    /// unless the line ends in `\` (C's `#`).
    pub line_directive: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StringRule {
    /// `"…"`, with backslash escapes.
    Quoted { quote: char },
    /// `"""…"""`, Java's text blocks, with backslash escapes.
    Triple { quote: char },
    /// Rust's `r"…"` and `r#"…"#`, also prefixed `b` or `c`.
    RustRaw,
    /// C++'s `R"delim(…)delim"`, also prefixed `u8`, `u`, `U` or `L`.
    CppRaw,
    /// C#'s `@"…"`, where `""` is a quote.
    Verbatim,
}

#[derive(Clone, Copy, Debug)]
pub struct LayoutOptions<'a> {
    pub rules: &'a LayoutRules,
    pub ignore_case: bool,
    pub ignore_whitespace: bool,
}

/// Each line's changed byte ranges, per side, in line order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ComparedBlock {
    pub old: Vec<Vec<Range<usize>>>,
    pub new: Vec<Vec<Range<usize>>>,
}

/// Where the lexer stands at a line's start.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LexState {
    open: Open,
    /// The previous line was a directive ending in `\`.
    directive_continues: bool,
    /// The previous line ended inside a line comment, so a marker starting
    /// this one continues that comment.
    line_comment_continues: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Open {
    #[default]
    Code,
    BlockComment {
        opening: &'static str,
        closing: &'static str,
        depth: u16,
    },
    String(OpenString),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OpenString {
    Quoted { quote: char },
    Triple { quote: char },
    RustRaw { hashes: u8 },
    CppRaw { delimiter: CppDelimiter },
    Verbatim,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CppDelimiter {
    bytes: [u8; MAX_CPP_RAW_DELIMITER],
    len: u8,
}

impl CppDelimiter {
    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or_default()
    }
}

/// Streams one side's lines, to know the state each change block starts in.
pub struct LayoutLexer<'a> {
    rules: &'a LayoutRules,
    state: LexState,
}

impl<'a> LayoutLexer<'a> {
    pub fn new(rules: &'a LayoutRules) -> Self {
        Self {
            rules,
            state: LexState::default(),
        }
    }

    pub fn state(&self) -> LexState {
        self.state
    }

    pub fn advance_line(&mut self, line: &str) {
        lex_line(self.rules, line, &mut self.state, |_, _| {});
    }
}

/// Compares one change block, its sides' lines without their line breaks,
/// starting in `start`. `Ok(None)` is a block this mode can't judge (a string
/// broken across lines, text moved into or out of a comment, a directive
/// split, too many edits); it keeps the ordinary comparison.
pub fn compare_block(
    old: &[&str],
    new: &[&str],
    start: [LexState; 2],
    options: LayoutOptions<'_>,
    cancel: &CancellationToken,
) -> Result<Option<ComparedBlock>> {
    cancel.check_cancelled()?;
    let (Some(old_side), Some(new_side)) = (
        Side::lex(old, start[0], options.rules),
        Side::lex(new, start[1], options.rules),
    ) else {
        return Ok(None);
    };
    let mut interner = Interner::default();
    let old_keys = old_side.keys(&mut interner, options.ignore_case);
    let new_keys = new_side.keys(&mut interner, options.ignore_case);
    let Some(pairs) = matched_pairs(&old_keys, &new_keys, cancel)? else {
        return Ok(None);
    };
    if pairs
        .iter()
        .any(|&(i, j)| old_side.atoms[i].context != new_side.atoms[j].context)
    {
        return Ok(None);
    }

    let mut marks = Marks::new(old.len(), new.len());
    mark_unmatched(&old_side, pairs.iter().map(|pair| pair.0), &mut marks.old);
    mark_unmatched(&new_side, pairs.iter().map(|pair| pair.1), &mut marks.new);
    if !options.ignore_whitespace {
        mark_whitespace(&old_side, &new_side, &pairs, &mut marks);
    }
    Ok(Some(marks.finish()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Context {
    Code,
    Directive,
    LineComment,
    BlockComment,
    String,
}

struct Atom {
    line: usize,
    range: Range<usize>,
    context: Context,
}

/// Whitespace between two atoms.
enum Separator {
    Inline(Span),
    /// The whitespace ending the first atom's line and the indentation, with
    /// any comment continuation marker, starting the second's.
    Break {
        before: Span,
        indent: Span,
    },
}

#[derive(Clone)]
struct Span {
    line: usize,
    range: Range<usize>,
}

struct Side<'a> {
    lines: &'a [&'a str],
    atoms: Vec<Atom>,
}

impl<'a> Side<'a> {
    /// `None` when the side starts inside a string or leaves one open at a
    /// line's end: a break there changes the string.
    fn lex(lines: &'a [&'a str], start: LexState, rules: &LayoutRules) -> Option<Self> {
        if matches!(start.open, Open::String(_)) {
            return None;
        }
        let mut state = start;
        let mut atoms = Vec::new();
        for (line, text) in lines.iter().enumerate() {
            let open_string = lex_line(rules, text, &mut state, |range, context| {
                atoms.push(Atom {
                    line,
                    range,
                    context,
                })
            });
            if open_string {
                return None;
            }
        }
        Some(Self { lines, atoms })
    }

    fn text(&self, span: &Span) -> &'a str {
        &self.lines[span.line][span.range.clone()]
    }

    fn atom_text(&self, atom: &Atom) -> &'a str {
        &self.lines[atom.line][atom.range.clone()]
    }

    fn keys(&self, interner: &mut Interner<'a>, ignore_case: bool) -> Vec<u32> {
        self.atoms
            .iter()
            .map(|atom| interner.intern(self.atom_text(atom), ignore_case))
            .collect()
    }

    fn separator_after(&self, ix: usize) -> Separator {
        let (left, right) = (&self.atoms[ix], &self.atoms[ix + 1]);
        if left.line == right.line {
            return Separator::Inline(Span {
                line: left.line,
                range: left.range.end..right.range.start,
            });
        }
        Separator::Break {
            before: self.trailing(left),
            indent: Self::leading(right),
        }
    }

    fn leading(atom: &Atom) -> Span {
        Span {
            line: atom.line,
            range: 0..atom.range.start,
        }
    }

    fn trailing(&self, atom: &Atom) -> Span {
        Span {
            line: atom.line,
            range: atom.range.end..self.lines[atom.line].len(),
        }
    }
}

#[derive(Default)]
struct Interner<'a> {
    ids: FxHashMap<Cow<'a, str>, u32>,
}

impl<'a> Interner<'a> {
    fn intern(&mut self, text: &'a str, ignore_case: bool) -> u32 {
        let key = if ignore_case {
            fold_case(text)
        } else {
            Cow::Borrowed(text)
        };
        let next = u32::try_from(self.ids.len()).unwrap_or(u32::MAX);
        *self.ids.entry(key).or_insert(next)
    }
}

struct Marks {
    old: Vec<Vec<Range<usize>>>,
    new: Vec<Vec<Range<usize>>>,
}

impl Marks {
    fn new(old_lines: usize, new_lines: usize) -> Self {
        Self {
            old: vec![Vec::new(); old_lines],
            new: vec![Vec::new(); new_lines],
        }
    }

    fn finish(mut self) -> ComparedBlock {
        for line in self.old.iter_mut().chain(self.new.iter_mut()) {
            line.sort_by_key(|range| range.start);
        }
        ComparedBlock {
            old: self.old,
            new: self.new,
        }
    }
}

fn mark(lines: &mut [Vec<Range<usize>>], span: &Span) {
    if !span.range.is_empty() {
        lines[span.line].push(span.range.clone());
    }
}

/// Marks the atoms no pair matched, joining neighbours on one line, so
/// `very new` is one mark.
fn mark_unmatched(
    side: &Side<'_>,
    matched: impl Iterator<Item = usize>,
    lines: &mut [Vec<Range<usize>>],
) {
    let mut is_matched = vec![false; side.atoms.len()];
    for ix in matched {
        is_matched[ix] = true;
    }
    let mut run: Option<Span> = None;
    for (atom, matched) in side.atoms.iter().zip(is_matched) {
        if matched {
            if let Some(span) = run.take() {
                mark(lines, &span);
            }
            continue;
        }
        match &mut run {
            Some(span) if span.line == atom.line => span.range.end = atom.range.end,
            _ => {
                if let Some(span) = run.replace(Span {
                    line: atom.line,
                    range: atom.range.clone(),
                }) {
                    mark(lines, &span);
                }
            }
        }
    }
    if let Some(span) = run {
        mark(lines, &span);
    }
}

/// Marks whitespace that differs where both sides keep the same layout: on
/// one line on both sides, or broken on both. A break on one side only is
/// layout.
fn mark_whitespace(old: &Side<'_>, new: &Side<'_>, pairs: &[(usize, usize)], marks: &mut Marks) {
    let mut differing = |old_span: Span, new_span: Span| {
        if old.text(&old_span) != new.text(&new_span) {
            mark(&mut marks.old, &old_span);
            mark(&mut marks.new, &new_span);
        }
    };
    if let (Some(&(0, 0)), Some(old_first), Some(new_first)) =
        (pairs.first(), old.atoms.first(), new.atoms.first())
    {
        differing(Side::leading(old_first), Side::leading(new_first));
    }
    for window in pairs.windows(2) {
        let ((i, j), (next_i, next_j)) = (window[0], window[1]);
        if next_i != i + 1 || next_j != j + 1 {
            continue;
        }
        match (old.separator_after(i), new.separator_after(j)) {
            (Separator::Inline(old_span), Separator::Inline(new_span)) => {
                differing(old_span, new_span)
            }
            (
                Separator::Break {
                    before: old_before,
                    indent: old_indent,
                },
                Separator::Break {
                    before: new_before,
                    indent: new_indent,
                },
            ) => {
                differing(old_before, new_before);
                differing(old_indent, new_indent);
            }
            _ => {}
        }
    }
    let last = (
        old.atoms.len().wrapping_sub(1),
        new.atoms.len().wrapping_sub(1),
    );
    if let (Some(&pair), Some(old_last), Some(new_last)) =
        (pairs.last(), old.atoms.last(), new.atoms.last())
        && pair == last
    {
        differing(old.trailing(old_last), new.trailing(new_last));
    }
}

/// The matched atom pairs of a longest common subsequence, after trimming the
/// shared ends, or `None` past the work bound.
fn matched_pairs(
    old: &[u32],
    new: &[u32],
    cancel: &CancellationToken,
) -> Result<Option<Vec<(usize, usize)>>> {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (old_middle, new_middle) = (
        &old[prefix..old.len() - suffix],
        &new[prefix..new.len() - suffix],
    );
    let size = (old_middle.len() + new_middle.len()).max(1);
    let max_depth = (MAX_MATCH_WORK / size).min(MAX_EDIT_DEPTH);
    let middle = match myers::shortest_edit_script(old_middle, new_middle, max_depth, Some(cancel))
    {
        myers::Outcome::Script(steps) => steps,
        myers::Outcome::TooDeep => return Ok(None),
        myers::Outcome::Cancelled => {
            cancel.check_cancelled()?;
            return Ok(None);
        }
    };
    let mut pairs = Vec::with_capacity(prefix + middle.len() + suffix);
    pairs.extend((0..prefix).map(|ix| (ix, ix)));
    pairs.extend(middle.into_iter().filter_map(|step| match step {
        myers::Step::Equal { old, new } => Some((old + prefix, new + prefix)),
        myers::Step::Delete { .. } | myers::Step::Insert { .. } => None,
    }));
    pairs.extend((0..suffix).map(|ix| (old.len() - suffix + ix, new.len() - suffix + ix)));
    Ok(Some(pairs))
}

/// Lexes one line from `state`, emitting each atom with its context, and
/// leaves `state` where the next line starts. Returns whether the line ended
/// inside a string.
fn lex_line(
    rules: &LayoutRules,
    line: &str,
    state: &mut LexState,
    mut emit: impl FnMut(Range<usize>, Context),
) -> bool {
    let mut scanner = Scanner {
        rules,
        line,
        pos: 0,
    };
    let directive = state.directive_continues
        || (state.open == Open::Code
            && rules
                .line_directive
                .is_some_and(|marker| line.trim_start().starts_with(marker)));
    let code = if directive {
        Context::Directive
    } else {
        Context::Code
    };
    scanner.skip_whitespace();
    let mut in_line_comment = scanner.skip_continuation_marker(state);
    while let Some(c) = scanner.peek() {
        if c.is_whitespace() {
            scanner.pos += c.len_utf8();
            continue;
        }
        let start = scanner.pos;
        if in_line_comment {
            let end = scanner.atom_end(start, Stop::None);
            emit(start..end, Context::LineComment);
            scanner.pos = end;
            continue;
        }
        match state.open {
            Open::Code => {
                if let Some(len) = scanner.line_comment_marker_len(start) {
                    emit(start..start + len, code);
                    scanner.pos = start + len;
                    in_line_comment = true;
                } else if let Some((opening, closing)) = scanner.block_comment_at(start) {
                    emit(start..start + opening.len(), code);
                    scanner.pos = start + opening.len();
                    state.open = Open::BlockComment {
                        opening,
                        closing,
                        depth: 1,
                    };
                } else if let Some((string, len)) = scanner.string_opener(start) {
                    emit(start..start + len, code);
                    scanner.pos = start + len;
                    state.open = Open::String(string);
                } else {
                    let end = scanner.atom_end(start, Stop::Code);
                    emit(start..end, code);
                    scanner.pos = end;
                }
            }
            Open::BlockComment {
                opening,
                closing,
                depth,
            } => {
                if scanner.rest().starts_with(closing) {
                    emit(start..start + closing.len(), Context::BlockComment);
                    scanner.pos = start + closing.len();
                    state.open = match depth {
                        1 => Open::Code,
                        _ => Open::BlockComment {
                            opening,
                            closing,
                            depth: depth - 1,
                        },
                    };
                } else if rules.nested_block_comments && scanner.rest().starts_with(opening) {
                    emit(start..start + opening.len(), Context::BlockComment);
                    scanner.pos = start + opening.len();
                    state.open = Open::BlockComment {
                        opening,
                        closing,
                        depth: depth.saturating_add(1),
                    };
                } else {
                    let end = scanner.atom_end(start, Stop::BlockComment { opening, closing });
                    emit(start..end, Context::BlockComment);
                    scanner.pos = end;
                }
            }
            Open::String(string) => {
                if let Some(len) = scanner.string_closer(start, string) {
                    emit(start..start + len, code);
                    scanner.pos = start + len;
                    state.open = Open::Code;
                } else if let Some(len) = scanner.escape_len(start, string) {
                    emit(start..start + len, Context::String);
                    scanner.pos = start + len;
                } else {
                    let end = scanner.atom_end(start, Stop::String(string));
                    emit(start..end, Context::String);
                    scanner.pos = end;
                }
            }
        }
    }
    state.line_comment_continues = in_line_comment;
    state.directive_continues =
        directive && state.open == Open::Code && line.trim_end().ends_with('\\');
    matches!(state.open, Open::String(_))
}

/// What ends a run of punctuation besides whitespace, words and brackets.
#[derive(Clone, Copy)]
enum Stop {
    None,
    Code,
    BlockComment {
        opening: &'static str,
        closing: &'static str,
    },
    String(OpenString),
}

struct Scanner<'a> {
    rules: &'a LayoutRules,
    line: &'a str,
    pos: usize,
}

impl Scanner<'_> {
    fn rest(&self) -> &str {
        &self.line[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn skip_whitespace(&mut self) {
        let rest = self.rest();
        self.pos += rest.len() - rest.trim_start().len();
    }

    fn is_word(&self, c: char) -> bool {
        c.is_alphanumeric()
            || c == '_'
            || (c == '\'' && self.rules.single_quote == SingleQuoteRole::Identifier)
    }

    fn preceded_by_word(&self, at: usize) -> bool {
        self.line[..at]
            .chars()
            .next_back()
            .is_some_and(|c| self.is_word(c))
    }

    /// A comment's continuation marker starting the line is layout: a block
    /// comment's leading `*`, or a line comment's marker under one above.
    /// Returns whether the rest of the line is a line comment.
    fn skip_continuation_marker(&mut self, state: &LexState) -> bool {
        match state.open {
            Open::BlockComment { closing, .. } => {
                while self.rest().starts_with('*') && !self.rest().starts_with(closing) {
                    self.pos += 1;
                }
                false
            }
            Open::Code if state.line_comment_continues => {
                match self.line_comment_marker_len(self.pos) {
                    Some(len) => {
                        self.pos += len;
                        true
                    }
                    None => false,
                }
            }
            _ => false,
        }
    }

    /// A line comment marker with the punctuation run it starts (`///`, `//!`).
    fn line_comment_marker_len(&self, at: usize) -> Option<usize> {
        let rest = &self.line[at..];
        let marker = self
            .rules
            .line_comment
            .filter(|marker| rest.starts_with(marker))
            .or_else(|| (self.rules.hash_comment && rest.starts_with('#')).then_some("#"))?;
        let run = rest[marker.len()..]
            .chars()
            .take_while(|&c| self.is_punctuation(c))
            .map(char::len_utf8)
            .sum::<usize>();
        Some(marker.len() + run)
    }

    fn block_comment_at(&self, at: usize) -> Option<(&'static str, &'static str)> {
        self.rules
            .block_comment
            .filter(|(opening, _)| self.line[at..].starts_with(opening))
    }

    fn string_opener(&self, at: usize) -> Option<(OpenString, usize)> {
        let rest = &self.line[at..];
        for rule in self.rules.strings {
            let opener = match *rule {
                StringRule::RustRaw if !self.preceded_by_word(at) => rust_raw_opener(rest),
                StringRule::CppRaw if !self.preceded_by_word(at) => cpp_raw_opener(rest),
                StringRule::Verbatim => ["@\"", "$@\"", "@$\""]
                    .into_iter()
                    .find(|opener| rest.starts_with(opener))
                    .map(|opener| (OpenString::Verbatim, opener.len())),
                StringRule::Triple { quote } => starts_with_triple(rest, quote)
                    .then(|| (OpenString::Triple { quote }, 3 * quote.len_utf8())),
                StringRule::Quoted { quote } => rest
                    .starts_with(quote)
                    .then(|| (OpenString::Quoted { quote }, quote.len_utf8())),
                StringRule::RustRaw | StringRule::CppRaw => None,
            };
            if opener.is_some() {
                return opener;
            }
        }
        let quote = match rest.chars().next()? {
            '`' if self.rules.backtick_strings => '`',
            '\'' if self
                .rules
                .single_quote
                .opens_string(self.line.as_bytes(), at) =>
            {
                '\''
            }
            _ => return None,
        };
        Some((OpenString::Quoted { quote }, 1))
    }

    fn string_closer(&self, at: usize, string: OpenString) -> Option<usize> {
        let rest = &self.line[at..];
        match string {
            OpenString::Quoted { quote } => rest.starts_with(quote).then(|| quote.len_utf8()),
            OpenString::Triple { quote } => {
                starts_with_triple(rest, quote).then(|| 3 * quote.len_utf8())
            }
            OpenString::RustRaw { hashes } => {
                let hashes = usize::from(hashes);
                let closes = rest.starts_with('"')
                    && rest[1..]
                        .bytes()
                        .take(hashes)
                        .filter(|&b| b == b'#')
                        .count()
                        == hashes;
                closes.then_some(1 + hashes)
            }
            OpenString::CppRaw { delimiter } => {
                let delimiter = delimiter.as_str();
                let closes = rest.starts_with(')')
                    && rest[1..].starts_with(delimiter)
                    && rest[1 + delimiter.len()..].starts_with('"');
                closes.then_some(2 + delimiter.len())
            }
            OpenString::Verbatim => {
                (rest.starts_with('"') && !rest.starts_with("\"\"")).then_some(1)
            }
        }
    }

    /// An escape inside a string: a backslash and the character it escapes,
    /// or a verbatim string's doubled quote.
    fn escape_len(&self, at: usize, string: OpenString) -> Option<usize> {
        let rest = &self.line[at..];
        match string {
            OpenString::Quoted { .. } | OpenString::Triple { .. } => {
                let mut chars = rest.chars();
                (chars.next() == Some('\\')).then(|| 1 + chars.next().map_or(0, char::len_utf8))
            }
            OpenString::Verbatim => rest.starts_with("\"\"").then_some(2),
            OpenString::RustRaw { .. } | OpenString::CppRaw { .. } => None,
        }
    }

    fn is_punctuation(&self, c: char) -> bool {
        !c.is_whitespace() && !self.is_word(c) && !SOLO_PUNCTUATION.contains(&c)
    }

    /// Where the atom starting at `at` ends: a word, a bracket or separator,
    /// or a run of other punctuation up to whatever `stop` names.
    fn atom_end(&self, at: usize, stop: Stop) -> usize {
        let rest = &self.line[at..];
        let Some(first) = rest.chars().next() else {
            return at;
        };
        if self.is_word(first) {
            let len: usize = rest
                .chars()
                .take_while(|&c| self.is_word(c))
                .map(char::len_utf8)
                .sum();
            return at + len;
        }
        if SOLO_PUNCTUATION.contains(&first) {
            return at + first.len_utf8();
        }
        let mut end = at + first.len_utf8();
        while let Some(c) = self.line[end..].chars().next() {
            if !self.is_punctuation(c) || self.stops_at(end, stop) {
                break;
            }
            end += c.len_utf8();
        }
        end
    }

    fn stops_at(&self, at: usize, stop: Stop) -> bool {
        let rest = &self.line[at..];
        match stop {
            Stop::None => false,
            Stop::Code => {
                self.line_comment_marker_len(at).is_some()
                    || self.block_comment_at(at).is_some()
                    || self.string_opener(at).is_some()
            }
            Stop::BlockComment { opening, closing } => {
                rest.starts_with(closing)
                    || (self.rules.nested_block_comments && rest.starts_with(opening))
            }
            Stop::String(string) => {
                self.string_closer(at, string).is_some() || self.escape_len(at, string).is_some()
            }
        }
    }
}

fn starts_with_triple(rest: &str, quote: char) -> bool {
    let mut chars = rest.chars();
    (0..3).all(|_| chars.next() == Some(quote))
}

fn rust_raw_opener(rest: &str) -> Option<(OpenString, usize)> {
    let prefix = ["br", "cr", "r"]
        .into_iter()
        .find(|prefix| rest.starts_with(prefix))?;
    let hashes = rest[prefix.len()..]
        .bytes()
        .take_while(|&b| b == b'#')
        .count();
    rest[prefix.len() + hashes..].starts_with('"').then(|| {
        (
            OpenString::RustRaw {
                hashes: u8::try_from(hashes).unwrap_or(u8::MAX),
            },
            prefix.len() + hashes + 1,
        )
    })
}

fn cpp_raw_opener(rest: &str) -> Option<(OpenString, usize)> {
    let prefix = ["u8R\"", "uR\"", "UR\"", "LR\"", "R\""]
        .into_iter()
        .find(|prefix| rest.starts_with(prefix))?;
    let after = &rest[prefix.len()..];
    let len = after.find('(')?;
    let delimiter = &after[..len];
    let valid = len <= MAX_CPP_RAW_DELIMITER
        && !delimiter
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, ')' | '\\'));
    if !valid {
        return None;
    }
    let mut bytes = [0; MAX_CPP_RAW_DELIMITER];
    bytes[..len].copy_from_slice(delimiter.as_bytes());
    Some((
        OpenString::CppRaw {
            delimiter: CppDelimiter {
                bytes,
                len: len as u8,
            },
        },
        prefix.len() + len + 1,
    ))
}

#[cfg(test)]
mod tests;
