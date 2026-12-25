//! Marks the words that make a change, in the changes that are in view.

use super::Pane;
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
    document: MergeDocument,
    unmarked: Unmarked,
    pane: Pane,
    /// The text of the pane.
    text: Rope,
    theme: AppTheme,
    found: Mutex<FxHashMap<usize, Arc<[Range<usize>]>>>,
}

impl WordTints {
    pub(super) fn new(
        document: MergeDocument,
        unmarked: Unmarked,
        pane: Pane,
        text: Rope,
        theme: AppTheme,
    ) -> Self {
        Self {
            document,
            unmarked,
            pane,
            text,
            theme,
            found: Mutex::default(),
        }
    }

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
            let other = self
                .document
                .inputs()
                .lines_text(other, change.lines(other));
            if let Some((own, _)) = differing_word_ranges(&text, &other, self.unmarked.ignored) {
                words.extend(own.into_iter().flat_map(|range| printed(&text, range)));
            }
        }
        words.sort_by_key(|word| word.start);
        Some(joined(words, start))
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
