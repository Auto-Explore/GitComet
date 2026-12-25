//! Marks the words that make a change, in the changes that are in view.

use super::Pane;
use super::difftastic::StructuralChanges;
use super::tones::Tone;
use super::unmarked::Unmarked;
use crate::kit::rope::Rope;
use crate::theme::AppTheme;
use crate::view::conflict_resolver::document::{
    ChangeOrigin, MergeChange, MergeDocument, MergeInput, MergeSide,
};
use gitcomet_core::merge::differing_word_ranges;
use gpui::HighlightStyle;
use palette::IntoColor as _;
use rustc_hash::FxHashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

type Highlights = Vec<(Range<usize>, HighlightStyle)>;

/// The changed words of one pane. They are looked for when a change comes into
/// view, and kept for as long as the text and the decisions stay the same.
pub(super) struct WordTints {
    pub(super) document: MergeDocument,
    pub(super) unmarked: Unmarked,
    /// What Difftastic said, if it was asked.
    pub(super) structural: StructuralChanges,
    pub(super) pane: Pane,
    /// The text of the pane.
    pub(super) text: Rope,
    pub(super) theme: AppTheme,
    pub(super) found: Mutex<FxHashMap<usize, Arc<[Range<usize>]>>>,
}

impl WordTints {
    /// Put the tints in `bytes` over `highlights`.
    pub(super) fn paint(&self, mut highlights: Highlights, bytes: Range<usize>) -> Highlights {
        let mut tints: FxHashMap<Tone, Vec<Range<usize>>> = FxHashMap::default();
        for index in self.changes_in(&bytes) {
            let Some(tone) = Tone::of(&self.document, index)
                .filter(|_| !self.unmarked.contains(&self.document, index))
            else {
                continue;
            };
            let words = self.words(index);
            let shown = words
                .iter()
                .map(|word| word.start.max(bytes.start)..word.end.min(bytes.end))
                .filter(|word| !word.is_empty());
            tints.entry(tone).or_default().extend(shown);
        }
        for (tone, words) in tints {
            let style = HighlightStyle {
                background_color: Some(tone.word(self.theme).into_color()),
                ..Default::default()
            };
            highlights = crate::kit::text_runs::overlay_highlights(highlights, &words, style);
        }
        highlights
    }

    fn changes_in(&self, bytes: &Range<usize>) -> Range<usize> {
        let Some(input) = self.pane.input() else {
            return self.document.changes_in_result(bytes.clone());
        };
        let Some(text) = self.document.inputs().text(input) else {
            return 0..0;
        };
        let lines = text.line_at(bytes.start)..text.line_at(bytes.end.saturating_sub(1)) + 1;
        self.document.changes_in_lines(input, &lines)
    }

    /// The changed words of one change, in the bytes of the pane.
    fn words(&self, index: usize) -> Arc<[Range<usize>]> {
        let mut found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(
            found
                .entry(index)
                .or_insert_with(|| self.find_words(index).unwrap_or_default().into()),
        )
    }

    fn find_words(&self, index: usize) -> Option<Vec<Range<usize>>> {
        let change = self.document.change(index)?;
        let (start, text) = match self.pane.input() {
            Some(input) => {
                let input_text = self.document.inputs().text(input)?;
                let bytes = input_text.bytes(change.lines(input));
                (bytes.start, input_text.text()[bytes].to_string())
            }
            None => {
                let bytes = self.document.result_range(index)?;
                (bytes.start, self.text.text_for_range(bytes))
            }
        };
        let mut words = Vec::new();
        for other in self.compared_with(index, change) {
            let own = self
                .structural_words(index, change, &text, other)
                .or_else(|| self.differing_words(change, &text, other));
            words.extend(own.unwrap_or_default());
        }
        words.sort_by_key(|word| word.start);
        Some(joined(words, start))
    }

    /// The words that the text of a change has and `other` has not.
    fn differing_words(
        &self,
        change: &MergeChange,
        text: &str,
        other: MergeInput,
    ) -> Option<Vec<Range<usize>>> {
        let inputs = self.document.inputs();
        let other = inputs.lines_text(other, change.lines(other));
        let (own, _) = differing_word_ranges(text, &other, self.unmarked.ignored)?;
        Some(
            own.into_iter()
                .flat_map(|range| printed(text, range))
                .collect(),
        )
    }

    /// The words of a change that Difftastic sees as new, read against `other`.
    /// `None` where it did not compare the two, or somebody typed the text.
    fn structural_words(
        &self,
        index: usize,
        change: &MergeChange,
        text: &str,
        other: MergeInput,
    ) -> Option<Vec<Range<usize>>> {
        let sources = match self.pane.input() {
            Some(input) => vec![input],
            None => self.document.sources(index)?,
        };
        let mut lines = text.split_inclusive('\n').scan(0, |end, line| {
            let start = *end;
            *end += line.len();
            Some(start)
        });
        let mut words: Vec<Range<usize>> = Vec::new();
        for source in sources {
            let changed = self.structural.of(source, other)?;
            for line in change.lines(source).clone() {
                let start = lines.next()?;
                let own = changed.get(&line).into_iter().flatten();
                let own = own.map(|bytes| start + bytes.start..start + bytes.end);
                for word in own.flat_map(|range| printed(text, range)) {
                    match words.last_mut() {
                        Some(last) if is_blank(text, last.end..word.start) => last.end = word.end,
                        _ => words.push(word),
                    }
                }
            }
        }
        Some(words)
    }

    /// The texts a change of this pane is read against.
    fn compared_with(&self, index: usize, change: &MergeChange) -> Vec<MergeInput> {
        let has_text = |input| !change.lines(input).is_empty();
        let has_base =
            self.document.inputs().text(MergeInput::Base).is_some() && has_text(MergeInput::Base);
        let base = || has_base.then_some(MergeInput::Base).into_iter().collect();
        match self.pane {
            Pane::Local | Pane::Remote => {
                let (side, other) = if self.pane == Pane::Local {
                    (MergeSide::Local, MergeSide::Remote)
                } else {
                    (MergeSide::Remote, MergeSide::Local)
                };
                if !change.origin.includes(side) {
                    Vec::new()
                } else if has_base {
                    base()
                } else if change.is_conflict() && has_text(other.into()) {
                    vec![other.into()]
                } else {
                    Vec::new()
                }
            }
            // The text of an undecided conflict is the base itself.
            Pane::Result if self.document.is_open_conflict(index) => Vec::new(),
            Pane::Result => base(),
            Pane::Base => MergeSide::ALL
                .into_iter()
                .filter(|side| change.origin.includes(*side) && has_text((*side).into()))
                // Both sides made the same change.
                .take(if change.origin == ChangeOrigin::Both {
                    1
                } else {
                    2
                })
                .map(MergeInput::from)
                .collect(),
        }
    }
}

/// Whether nothing but blanks is in `range`: one mark over all of it is easier
/// to read than one before it and one after it.
fn is_blank(text: &str, range: Range<usize>) -> bool {
    text.get(range).is_some_and(|between| {
        between
            .chars()
            .all(|character| matches!(character, ' ' | '\t'))
    })
}

/// The parts of `range` with something to see, one for every line: without the
/// indentation before new words and the line ends after them.
fn printed(text: &str, range: Range<usize>) -> impl Iterator<Item = Range<usize>> {
    let mut start = range.start;
    let lines: Vec<Range<usize>> = text[range]
        .split_inclusive('\n')
        .map(|line| {
            let line_start = start;
            start += line.len();
            let words = line.trim();
            if words.is_empty() {
                // Spaces are the change itself when they are all of it.
                let spaces = line.trim_end_matches(['\n', '\r']);
                return line_start..line_start + spaces.len();
            }
            let indent = line.len() - line.trim_start().len();
            line_start + indent..line_start + indent + words.len()
        })
        .collect();
    let has_words = lines
        .iter()
        .any(|line| !text[line.clone()].trim().is_empty());
    lines
        .into_iter()
        .filter(move |line| {
            !line.is_empty() && (!has_words || !text[line.clone()].trim().is_empty())
        })
        .collect::<Vec<_>>()
        .into_iter()
}

/// Sorted ranges without overlaps, moved by `offset`.
fn joined(words: Vec<Range<usize>>, offset: usize) -> Vec<Range<usize>> {
    let mut joined: Vec<Range<usize>> = Vec::with_capacity(words.len());
    for word in words {
        let word = word.start + offset..word.end + offset;
        match joined.last_mut() {
            Some(last) if word.start <= last.end => last.end = last.end.max(word.end),
            _ => joined.push(word),
        }
    }
    joined
}
