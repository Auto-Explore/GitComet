//! Compares a change block's two sides atom by atom (#883): text that was only
//! laid out again (lines split or joined between tokens, blank lines, moved
//! indentation) reads as unchanged, and only real edits are marked. A line
//! break that may change meaning marks the text it moved instead. Display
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
/// Bound the per-line and per-atom tables even for a pure rewrap, where
/// millions of punctuation tokens could match at edit depth zero.
pub const MAX_BLOCK_ITEMS_PER_SIDE: usize = 128 * 1024;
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
    pub line_breaks: LineBreaks,
}

/// What a line break between two tokens means in a language.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LineBreaks {
    /// Only whitespace: C, Rust, SQL and the other free-form languages.
    Whitespace,
    /// Ends a statement, except inside one of the joining brackets or after
    /// the continuation marker (Python, JavaScript, Go, shells).
    EndStatement {
        joining: &'static [(char, char)],
        continuation: Option<char>,
    },
    /// Prose: a break inside a paragraph is layout. One that starts a
    /// paragraph or a block (a heading, list item, quote, table row or fence),
    /// ends a heading or a table row, or follows a hard break, is not. A
    /// fenced code block is like a string.
    Prose,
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

/// Each line's marks, per side, in line order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ComparedBlock {
    pub old: Vec<Vec<WordSpan>>,
    pub new: Vec<Vec<WordSpan>>,
    /// Text was split or joined, or blank lines changed. Other edits can
    /// still be handled line by line.
    pub rewrapped: bool,
}

/// A marked byte range of one line.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct WordSpan {
    pub range: Range<usize>,
    pub kind: SpanKind,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum SpanKind {
    /// Text one side has and the other does not.
    Changed,
    /// The same text on both sides, moved by a line break that may change
    /// what it means.
    Moved,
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
    Quoted {
        quote: char,
    },
    Triple {
        quote: char,
    },
    RustRaw {
        hashes: u8,
    },
    CppRaw {
        delimiter: CppDelimiter,
    },
    Verbatim,
    /// A prose code block, closed by a line starting with the same fence.
    Fence {
        fence: char,
        len: usize,
    },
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
/// starting in `start`. `Ok(None)` is a block we can't compare (a string
/// or fenced code broken across lines, a prose paragraph break added or
/// removed at the block's edge, too many edits); it keeps the ordinary
/// comparison.
pub fn compare_block(
    old: &[&str],
    new: &[&str],
    start: [LexState; 2],
    options: LayoutOptions<'_>,
    cancel: &CancellationToken,
) -> Result<Option<ComparedBlock>> {
    cancel.check_cancelled()?;
    // A blank line at a prose block's edge parts or joins its paragraphs and
    // the unchanged ones around it, which the block cannot show.
    if options.rules.line_breaks == LineBreaks::Prose && blank_edges(old) != blank_edges(new) {
        return Ok(None);
    }
    let Some(old_side) = Side::lex(old, start[0], options.rules) else {
        return Ok(None);
    };
    cancel.check_cancelled()?;
    let Some(new_side) = Side::lex(new, start[1], options.rules) else {
        return Ok(None);
    };
    cancel.check_cancelled()?;
    let mut interner = Interner::default();
    let old_keys = old_side.keys(&mut interner, options.ignore_case);
    let new_keys = new_side.keys(&mut interner, options.ignore_case);
    let Some(pairs) = matched_pairs(&old_keys, &new_keys, cancel)? else {
        return Ok(None);
    };

    let (moved, rewrapped) = compare_breaks(&old_side, &new_side, &pairs, options.rules);
    let changed = changed_atoms(&old_side, &new_side, &pairs, &moved);
    let mut marks = Marks::new(old.len(), new.len());
    let one_sided = one_sided_atoms(&old_side, &new_side, &pairs);
    let (old_marks, new_marks) = (&mut marks.old, &mut marks.new);
    mark_runs(
        &old_side,
        &changed.old,
        Some(&one_sided.old),
        SpanKind::Changed,
        old_marks,
    );
    mark_runs(
        &new_side,
        &changed.new,
        Some(&one_sided.new),
        SpanKind::Changed,
        new_marks,
    );
    mark_runs(&old_side, &moved.old, None, SpanKind::Moved, old_marks);
    mark_runs(&new_side, &moved.new, None, SpanKind::Moved, new_marks);
    if !options.ignore_whitespace {
        mark_whitespace(&old_side, &new_side, &pairs, &changed, &moved, &mut marks);
    }
    Ok(Some(marks.finish(rewrapped)))
}

/// Whether a side starts, and whether it ends, with a blank line.
fn blank_edges(lines: &[&str]) -> (bool, bool) {
    let blank = |line: &&str| line.trim().is_empty();
    (
        lines.first().is_some_and(blank),
        lines.last().is_some_and(blank),
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Context {
    Code,
    Directive,
    LineComment,
    BlockComment,
    String,
}

impl Context {
    /// Whether text means the same in both contexts: a line comment's words
    /// and a block comment's do.
    fn means_same(self, other: Self) -> bool {
        self == other || (self.is_comment() && other.is_comment())
    }

    fn is_comment(self) -> bool {
        matches!(self, Self::LineComment | Self::BlockComment)
    }
}

struct Atom {
    line: usize,
    range: Range<usize>,
    context: Context,
    /// Joining brackets open before it, counted from the block's start, or
    /// from the innermost `{}` body that does not join lines. Counting from
    /// the block's start, not the file's, keeps a bracket the lexer misreads
    /// above the block (one in a regex) from hiding a break.
    depth: u32,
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
    /// Skip oversized sides and breaks inside strings.
    fn lex(lines: &'a [&'a str], start: LexState, rules: &LayoutRules) -> Option<Self> {
        if matches!(start.open, Open::String(_)) {
            return None;
        }
        let atom_limit = MAX_BLOCK_ITEMS_PER_SIDE.checked_sub(lines.len())?;
        let mut state = start;
        let mut atoms = Vec::new();
        let mut depth = JoiningDepth::default();
        for (line, text) in lines.iter().enumerate() {
            let open_string = lex_line(rules, text, &mut state, |range, context| {
                if atoms.len() == atom_limit {
                    return;
                }
                let depth = if context == Context::Code {
                    depth.step(rules, &text[range.clone()])
                } else {
                    depth.current
                };
                atoms.push(Atom {
                    line,
                    range,
                    context,
                    depth,
                })
            });
            if open_string || atoms.len() == atom_limit {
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

    /// Whether a blank line lies between atom `ix` and the next.
    fn blank_line_after(&self, ix: usize) -> bool {
        self.atoms[ix + 1].line > self.atoms[ix].line + 1
    }

    /// Whether the continuation marker stands alone after atom `ix`, the last
    /// on its line.
    fn continued_after(&self, ix: usize, marker: char) -> bool {
        let atom = &self.atoms[ix];
        is_continuation(self.lines[atom.line][atom.range.end..].trim_start(), marker)
    }

    /// Each atom from `from` up to `to` that a line break follows.
    fn breaks_between(&self, from: usize, to: usize) -> impl Iterator<Item = usize> + '_ {
        (from..to).filter(|&ix| self.atoms[ix].line != self.atoms[ix + 1].line)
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
    old: Vec<Vec<WordSpan>>,
    new: Vec<Vec<WordSpan>>,
}

impl Marks {
    fn new(old_lines: usize, new_lines: usize) -> Self {
        Self {
            old: vec![Vec::new(); old_lines],
            new: vec![Vec::new(); new_lines],
        }
    }

    fn finish(mut self, rewrapped: bool) -> ComparedBlock {
        for line in self.old.iter_mut().chain(self.new.iter_mut()) {
            line.sort_by_key(|span| span.range.start);
            debug_assert!(
                line.windows(2)
                    .all(|pair| pair[0].range.end <= pair[1].range.start),
                "a line's marks overlap: {line:?}"
            );
        }
        ComparedBlock {
            old: self.old,
            new: self.new,
            rewrapped,
        }
    }
}

fn mark(lines: &mut [Vec<WordSpan>], span: &Span, kind: SpanKind) {
    if !span.range.is_empty() {
        lines[span.line].push(WordSpan {
            range: span.range.clone(),
            kind,
        });
    }
}

/// Each side's atoms that one mark kind takes.
struct Chosen {
    old: Vec<bool>,
    new: Vec<bool>,
}

impl Chosen {
    fn none(old: &Side<'_>, new: &Side<'_>) -> Self {
        Self {
            old: vec![false; old.atoms.len()],
            new: vec![false; new.atoms.len()],
        }
    }
}

/// The changed atoms: those no pair matched, and those a pair matched whose
/// meaning changed with no break that moved them (code commented out or in).
fn changed_atoms(
    old: &Side<'_>,
    new: &Side<'_>,
    pairs: &[(usize, usize)],
    moved: &Chosen,
) -> Chosen {
    let mut changed = Chosen {
        old: vec![true; old.atoms.len()],
        new: vec![true; new.atoms.len()],
    };
    for &(i, j) in pairs {
        let meaning_changed = !old.atoms[i].context.means_same(new.atoms[j].context)
            && !moved.old[i]
            && !moved.new[j];
        changed.old[i] = meaning_changed;
        changed.new[j] = meaning_changed;
    }
    changed
}

/// The atoms of text one side alone has, where the other side has no
/// comment in its place: a comment removed or added whole, not reworded.
/// Atoms a pair matched are never among them.
fn one_sided_atoms(old: &Side<'_>, new: &Side<'_>, pairs: &[(usize, usize)]) -> Chosen {
    let mut one_sided = Chosen::none(old, new);
    let is_comment = |atom: &Atom| atom.context.is_comment();
    let ends = (old.atoms.len(), new.atoms.len());
    let (mut old_from, mut new_from) = (0, 0);
    for &(old_to, new_to) in pairs.iter().chain(std::iter::once(&ends)) {
        let (old_gap, new_gap) = (old_from..old_to, new_from..new_to);
        if !new.atoms[new_gap.clone()].iter().any(is_comment) {
            one_sided.old[old_gap.clone()].fill(true);
        }
        if !old.atoms[old_gap].iter().any(is_comment) {
            one_sided.new[new_gap].fill(true);
        }
        (old_from, new_from) = (old_to + 1, new_to + 1);
    }
    one_sided
}

/// Marks each run of `chosen` atoms on one line as one span, so `very new`
/// is one mark. A run that is its whole line, of `with_marker` atoms alone,
/// takes the comment continuation marker before it too: the marker is layout
/// only while the comment goes on.
fn mark_runs(
    side: &Side<'_>,
    chosen: &[bool],
    with_marker: Option<&[bool]>,
    kind: SpanKind,
    lines: &mut [Vec<WordSpan>],
) {
    let atoms = &side.atoms;
    let mut first = 0;
    while first < atoms.len() {
        if !chosen[first] {
            first += 1;
            continue;
        }
        let line = atoms[first].line;
        let mut last = first;
        while atoms.get(last + 1).is_some_and(|next| next.line == line) && chosen[last + 1] {
            last += 1;
        }
        let starts_line = first.checked_sub(1).is_none_or(|ix| atoms[ix].line != line);
        let ends_line = atoms.get(last + 1).is_none_or(|next| next.line != line);
        let whole_line = starts_line && ends_line;
        let takes_marker = with_marker.is_some_and(|atoms| atoms[first..=last].iter().all(|&a| a));
        let start = if whole_line && takes_marker {
            let text = side.lines[line];
            text.len() - text.trim_start().len()
        } else {
            atoms[first].range.start
        };
        let span = Span {
            line,
            range: start..atoms[last].range.end,
        };
        mark(lines, &span, kind);
        first = last + 1;
    }
}

/// Finds text moved by a risky break and whether the block was rewrapped.
/// Check the gaps between matched atoms, including any edits at either end.
fn compare_breaks(
    old: &Side<'_>,
    new: &Side<'_>,
    pairs: &[(usize, usize)],
    rules: &LayoutRules,
) -> (Chosen, bool) {
    let mut moved = Chosen::none(old, new);
    let mut rewrapped = blank_edges(old.lines) != blank_edges(new.lines);
    let (Some(&first), Some(&last)) = (pairs.first(), pairs.last()) else {
        return (moved, rewrapped);
    };
    let mut partner_of_old = vec![None; old.atoms.len()];
    let mut partner_of_new = vec![None; new.atoms.len()];
    for &(i, j) in pairs {
        partner_of_old[i] = Some(j);
        partner_of_new[j] = Some(i);
    }
    let ends = (old.atoms.len() - 1, new.atoms.len() - 1);
    let gaps = std::iter::once(((0, 0), first))
        .chain(pairs.windows(2).map(|window| (window[0], window[1])))
        .chain(std::iter::once((last, ends)));
    for ((old_from, new_from), (old_to, new_to)) in gaps {
        let old_breaks = || old.breaks_between(old_from, old_to);
        let new_breaks = || new.breaks_between(new_from, new_to);
        // A break splits text only if the other side has two tokens to
        // split. A whole line inserted before or after an edit just shifts it.
        match (old_breaks().next().is_some(), new_breaks().next().is_some()) {
            (true, false) => {
                rewrapped |= new_from != new_to;
                for ix in old_breaks() {
                    let partner = partner_of_old[ix + 1].map(|j| new.atoms[j].context);
                    if break_is_risky(old, ix, partner, rules) {
                        take_rest_of_line(
                            old,
                            ix + 1,
                            &partner_of_old,
                            &mut moved.old,
                            &mut moved.new,
                        );
                    }
                }
            }
            (false, true) => {
                rewrapped |= old_from != old_to;
                for ix in new_breaks() {
                    let partner = partner_of_new[ix + 1].map(|i| old.atoms[i].context);
                    if break_is_risky(new, ix, partner, rules) {
                        take_rest_of_line(
                            new,
                            ix + 1,
                            &partner_of_new,
                            &mut moved.new,
                            &mut moved.old,
                        );
                    }
                }
            }
            (true, true) => {
                let old_blank = old_breaks().find(|&ix| old.blank_line_after(ix));
                let new_blank = new_breaks().find(|&ix| new.blank_line_after(ix));
                rewrapped |= old_blank.is_some() != new_blank.is_some();
                if rules.line_breaks != LineBreaks::Prose {
                    continue;
                }
                match (old_blank, new_blank) {
                    (Some(ix), None) => take_rest_of_line(
                        old,
                        ix + 1,
                        &partner_of_old,
                        &mut moved.old,
                        &mut moved.new,
                    ),
                    (None, Some(ix)) => take_rest_of_line(
                        new,
                        ix + 1,
                        &partner_of_new,
                        &mut moved.new,
                        &mut moved.old,
                    ),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    (moved, rewrapped)
}

/// Takes atom `from` and the rest of its line on one side, and their
/// partners on the other, as moved.
fn take_rest_of_line(
    side: &Side<'_>,
    from: usize,
    partner_of: &[Option<usize>],
    moved: &mut [bool],
    partners_moved: &mut [bool],
) {
    let line = side.atoms[from].line;
    for ix in (from..side.atoms.len()).take_while(|&ix| side.atoms[ix].line == line) {
        if let Some(partner) = partner_of[ix] {
            moved[ix] = true;
            partners_moved[partner] = true;
        }
    }
}

/// Whether the break after atom `ix` on one side, where the other side has
/// none, may change meaning. `partner` is the context of the next atom's
/// partner on the other side, when it has one.
fn break_is_risky(
    side: &Side<'_>,
    ix: usize,
    partner: Option<Context>,
    rules: &LayoutRules,
) -> bool {
    let (before, after) = (&side.atoms[ix], &side.atoms[ix + 1]);
    // Text moved into or out of a comment, or out of a directive.
    if partner.is_some_and(|context| !after.context.means_same(context)) {
        return true;
    }
    // A comment's words rewrap freely, whatever the language, and a line
    // comment, which runs to its line's end, may take a line of its own.
    if after.context == Context::LineComment
        || (after.context.is_comment() && before.context.is_comment())
    {
        return false;
    }
    let before_line = side.lines[before.line].trim_end_matches('\r');
    match rules.line_breaks {
        LineBreaks::Whitespace => false,
        LineBreaks::EndStatement { continuation, .. } => {
            after.depth == 0 && !continuation.is_some_and(|marker| side.continued_after(ix, marker))
        }
        LineBreaks::Prose => {
            side.blank_line_after(ix)
                || starts_prose_block(side.lines[after.line])
                || ends_at_line_end(before_line)
                || before_line.ends_with("  ")
                || before_line.trim_end().ends_with('\\')
        }
    }
}

/// Whether a prose line is a block that its line's end closes: a `#` heading
/// or a table row.
fn ends_at_line_end(line: &str) -> bool {
    matches!(line.trim_start().chars().next(), Some('#' | '|'))
}

/// Whether a prose line starts a block of its own: a heading, a list item, a
/// quote, a table row, a heading underline or a code fence.
fn starts_prose_block(line: &str) -> bool {
    let line = line.trim_start();
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    matches!(
        line.chars().next(),
        Some('#' | '-' | '*' | '+' | '>' | '|' | '=' | '`' | '~')
    ) || (digits > 0 && matches!(line[digits..].chars().next(), Some('.' | ')')))
}

/// Marks whitespace that differs where both sides keep the same layout: on
/// one line on both sides, or broken on both. A break on one side only is
/// layout, and whitespace inside a changed or moved run is already marked.
fn mark_whitespace(
    old: &Side<'_>,
    new: &Side<'_>,
    pairs: &[(usize, usize)],
    changed: &Chosen,
    moved: &Chosen,
    marks: &mut Marks,
) {
    let mut differing = |old_span: Span, new_span: Span| {
        if old.text(&old_span) != new.text(&new_span) {
            mark(&mut marks.old, &old_span, SpanKind::Changed);
            mark(&mut marks.new, &new_span, SpanKind::Changed);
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
        // A pair's changed flag is the same on both sides, so one side says
        // whether the separator lies inside a changed run.
        let inside_changed = changed.old[i] && changed.old[next_i];
        if inside_changed || moved.old[next_i] || moved.new[next_j] {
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
    if rules.line_breaks == LineBreaks::Prose {
        return lex_prose_line(rules, line, state, emit);
    }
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
                    emit(start..start + len, Context::LineComment);
                    scanner.pos = start + len;
                    in_line_comment = true;
                } else if let Some((opening, closing)) = scanner.block_comment_at(start) {
                    emit(start..start + opening.len(), Context::BlockComment);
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
                } else if scanner.at_continuation(start) {
                    // A statement's continuation marker is part of its break.
                    scanner.pos = line.len();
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

/// Joining brackets open at each atom of a block, counted from its start. A
/// `{}` body that does not join lines (JavaScript's, R's) starts a count of
/// its own, so a statement in one nested in a call still ends at a break.
#[derive(Default)]
struct JoiningDepth {
    current: u32,
    /// The counts outside each open `{}` body.
    outer: Vec<u32>,
}

impl JoiningDepth {
    /// The depth before `atom`, a code atom, then the count moved past it.
    fn step(&mut self, rules: &LayoutRules, atom: &str) -> u32 {
        let before = self.current;
        let LineBreaks::EndStatement { joining, .. } = rules.line_breaks else {
            return before;
        };
        let mut chars = atom.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return before;
        };
        if joining.iter().any(|&(open, _)| open == c) {
            self.current = self.current.saturating_add(1);
        } else if joining.iter().any(|&(_, close)| close == c) {
            self.current = self.current.saturating_sub(1);
        } else if c == '{' {
            self.outer.push(self.current);
            self.current = 0;
        } else if c == '}' {
            self.current = self.outer.pop().unwrap_or(0);
        }
        before
    }
}

/// Lexes a line of prose: words and punctuation, a line comment where the
/// rules have one, and fenced code, which reads like a string so a block
/// touching it is not judged.
fn lex_prose_line(
    rules: &LayoutRules,
    line: &str,
    state: &mut LexState,
    mut emit: impl FnMut(Range<usize>, Context),
) -> bool {
    let in_fence = matches!(state.open, Open::String(OpenString::Fence { .. }));
    let text = if in_fence {
        Context::String
    } else {
        Context::Code
    };
    let mut scanner = Scanner {
        rules,
        line,
        pos: 0,
    };
    scanner.skip_whitespace();
    let continues = !in_fence && scanner.skip_continuation_marker(state);
    let comment_at = if continues {
        Some(scanner.pos)
    } else if in_fence {
        None
    } else {
        rules
            .line_comment
            .and_then(|marker| unescaped_marker(&line[scanner.pos..], marker))
            .map(|at| scanner.pos + at)
    };
    let mut pos = scanner.pos;
    while let Some(c) = line[pos..].chars().next() {
        if c.is_whitespace() {
            pos += c.len_utf8();
            continue;
        }
        let mut end = scanner.atom_end(pos, Stop::None);
        let context = match comment_at {
            Some(at) if pos >= at => Context::LineComment,
            Some(at) => {
                end = end.min(at);
                text
            }
            None => text,
        };
        emit(pos..end, context);
        pos = end;
    }
    state.line_comment_continues = comment_at.is_some();
    if let Some((fence, len, rest)) = prose_fence(line) {
        if let Open::String(OpenString::Fence {
            fence: open,
            len: min_len,
        }) = state.open
        {
            if open == fence && len >= min_len && rest.trim().is_empty() {
                state.open = Open::Code;
            }
        } else {
            state.open = Open::String(OpenString::Fence { fence, len });
        }
    }
    matches!(state.open, Open::String(_))
}

/// Where `marker` first appears in `text` with no backslash escaping it.
fn unescaped_marker(text: &str, marker: &str) -> Option<usize> {
    text.match_indices(marker)
        .map(|(at, _)| at)
        .find(|&at| text[..at].bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 0)
}

/// A closing fence must be at least as long as the opening fence and
/// followed only by whitespace. Shorter examples can occur inside it.
fn prose_fence(line: &str) -> Option<(char, usize, &str)> {
    let line = line.trim_start();
    let fence @ ('`' | '~') = line.chars().next()? else {
        return None;
    };
    let len = line.bytes().take_while(|&b| b == fence as u8).count();
    (len >= 3).then(|| (fence, len, &line[len..]))
}

/// Prose: no comments or strings, apostrophes inside words, and the break
/// rules of `LineBreaks::Prose`.
pub const PROSE: LayoutRules = LayoutRules {
    line_comment: None,
    hash_comment: false,
    block_comment: None,
    nested_block_comments: false,
    strings: &[],
    single_quote: SingleQuoteRole::Identifier,
    backtick_strings: false,
    line_directive: None,
    line_breaks: LineBreaks::Prose,
};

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

/// Backslashes and PowerShell backticks escape the next character, so a
/// trailing space would be escaped instead of the newline. Visual Basic's
/// underscore can be followed by whitespace.
fn is_continuation(rest: &str, marker: char) -> bool {
    // Test the marker first to avoid rescanning trailing spaces at every token.
    rest.strip_prefix(marker).is_some_and(|tail| {
        matches!(tail, "" | "\r") || (marker == '_' && tail.trim_start().is_empty())
    })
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

    /// Whether the line ends at `at` with the statement continuation marker.
    fn at_continuation(&self, at: usize) -> bool {
        let LineBreaks::EndStatement {
            continuation: Some(marker),
            ..
        } = self.rules.line_breaks
        else {
            return false;
        };
        is_continuation(&self.line[at..], marker)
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
            OpenString::Fence { .. } => None,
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
            OpenString::RustRaw { .. } | OpenString::CppRaw { .. } | OpenString::Fence { .. } => {
                None
            }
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
                    || self.at_continuation(at)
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
    let len = after
        .bytes()
        .take(MAX_CPP_RAW_DELIMITER + 1)
        .position(|byte| byte == b'(')?;
    let delimiter = &after[..len];
    if delimiter
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, ')' | '\\'))
    {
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
