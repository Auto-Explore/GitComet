//! What a change is called where one line has to say it, and the list of the
//! conflicts.

use super::{MergeView, Pane};
use crate::kit::rope::Rope;
use crate::view::conflict_resolver::document::{MergeDocument, MergeInput};
use gpui::{App, SharedString};
use std::ops::Range;

/// How much is read of a line. A minified file has all of its text on one.
const LINE_BYTES: usize = 240;
/// How many lines are read to find one that says something.
const LINES: usize = 40;

/// A conflict in the list of them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct ListedConflict {
    pub(in crate::view) change: usize,
    /// Its first line in the result, counted from one.
    pub(in crate::view) line: usize,
    /// What it is about: the first of its lines with text on it, which the
    /// result has or else a side. `None` when all of them are blank.
    pub(in crate::view) text: Option<SharedString>,
    pub(in crate::view) is_open: bool,
}

/// What a change is called: "Conflict 3 of 5", or "Change 2 of 14" when nobody
/// has to decide it.
pub(in crate::view) fn change_name(document: &MergeDocument, index: usize) -> Option<String> {
    let change = document.change(index)?;
    Some(if change.is_conflict() {
        let position = document.conflicts_before(index) + 1;
        format!("Conflict {position} of {}", document.conflict_count())
    } else {
        format!("Change {} of {}", index + 1, document.changes().len())
    })
}

/// A line without its indentation, on one line of a list. `None` when nothing
/// is left of it.
fn excerpt(line: &str) -> Option<SharedString> {
    let line = line.trim();
    (!line.is_empty()).then(|| line.replace(char::is_control, " ").into())
}

/// The start of a text, at most as long as a list shows it.
fn start_of(line: &str) -> &str {
    let mut end = line.len().min(LINE_BYTES);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    &line[..end]
}

/// What a change is about, whose text stands on `lines` of the result.
fn subject(
    document: &MergeDocument,
    index: usize,
    lines: Range<usize>,
    result: &Rope,
) -> Option<SharedString> {
    let in_result = lines.take(LINES).find_map(|line| {
        let bytes = result.line_range(line as u32);
        let end = bytes.end.min(bytes.start + LINE_BYTES);
        excerpt(&result.text_for_range(bytes.start..end))
    });
    in_result.or_else(|| {
        let change = document.change(index)?;
        [MergeInput::Local, MergeInput::Remote]
            .into_iter()
            .find_map(|input| {
                let text = document.inputs().text(input)?;
                let mut lines = text.slice(change.lines(input)).lines().take(LINES);
                lines.find_map(|line| excerpt(start_of(line)))
            })
    })
}

impl MergeView {
    /// Goes up with everything that a list of the changes depends on.
    pub(in crate::view) fn revision(&self) -> u64 {
        self.revision
    }

    /// The conflicts that are left in the order of the file, and with them the
    /// decided ones if asked for.
    pub(in crate::view) fn list_conflicts(
        &self,
        with_decided: bool,
        cx: &App,
    ) -> Vec<ListedConflict> {
        let Some(document) = &self.document else {
            return Vec::new();
        };
        let result = self.input(Pane::Result).read(cx).text_snapshot().rope();
        let changes = document.changes().iter().enumerate();
        changes
            .zip(document.all_result_lines(&result))
            .filter(|((_, change), _)| change.is_conflict())
            .filter_map(|((index, _), lines)| {
                let is_open = document.is_open_conflict(index);
                (is_open || with_decided).then(|| ListedConflict {
                    change: index,
                    line: lines.start + 1,
                    text: subject(document, index, lines, &result),
                    is_open,
                })
            })
            .collect()
    }

    /// The name of a change and the line it starts at in the result.
    pub(super) fn change_label(&self, index: usize, cx: &App) -> Option<SharedString> {
        let document = self.document.as_ref()?;
        let result = self.input(Pane::Result).read(cx).text_snapshot().rope();
        let line = document.result_lines(index, &result)?.start + 1;
        let name = change_name(document, index)?;
        Some(format!("{name}, line {line}").into())
    }
}
