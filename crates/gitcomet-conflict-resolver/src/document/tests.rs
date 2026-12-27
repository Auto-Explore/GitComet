use super::*;
use gitcomet_core::merge::{
    ConflictStyle, MergeOptions, build_merge_plan_with_optional_base, render_merge_plan,
};
use gitcomet_core::text_utils::common_affix_len;

mod adopting;
mod aligning;
mod deciding;
mod folding;
mod inputs;
mod marked;
mod marker_lines;
mod opening;
mod random;
mod regrouping;
mod simple;
mod typing;

const LOCAL: MergeSide = MergeSide::Local;
const REMOTE: MergeSide = MergeSide::Remote;

/// Markers with the base between the sides.
fn with_base() -> MarkerStyle {
    MarkerStyle {
        base: Some("base".to_string()),
        ..MarkerStyle::default()
    }
}

/// The places in a file that are not within a conflict it marks.
fn places_outside_of_marks(file: &str) -> Vec<usize> {
    let mut places = Vec::new();
    let mut is_marked = false;
    let mut start = 0;
    for line in file.split_inclusive('\n') {
        is_marked |= line.starts_with("<<<<<<<");
        if !is_marked {
            places.push(start);
        }
        is_marked &= !line.starts_with(">>>>>>>");
        start += line.len();
    }
    if file.ends_with('\n') {
        places.push(start);
    }
    places
}

/// A document together with the text of its result.
#[derive(Clone)]
struct Editing {
    document: MergeDocument,
    result: Rope,
    /// Follow every edit.
    lines: ResultLines,
    /// As it was before any decision.
    fresh: (MergeDocument, String),
}

impl Editing {
    fn new(base: &str, local: &str, remote: &str) -> Self {
        Self::with_base(Some(base), local, remote)
    }

    fn with_base(base: Option<&str>, local: &str, remote: &str) -> Self {
        let options = MergeOptions::default();
        let plan = build_merge_plan_with_optional_base(base, local, remote, &options);
        Self::from(MergeDocument::from_plan(&plan, plan.line_ending))
    }

    /// The merge of a file whose sides nobody has read.
    fn from_markers(text: &str) -> Self {
        Self::from(MergeDocument::from_markers(text, MarkerSize::default()))
    }

    /// The same merge without any decision.
    fn restart(&self) -> Self {
        Self::from(self.fresh.clone())
    }

    fn text(&self) -> String {
        self.result.text_for_range(0..self.result.len())
    }

    fn change_text(&self, index: usize) -> String {
        let range = self.document.result_range(index).unwrap();
        self.result.text_for_range(range)
    }

    /// The text when some changes are decided for a side.
    fn text_for(&self, side: MergeSide, changes: impl IntoIterator<Item = usize>) -> String {
        let mut decided = self.clone();
        for index in changes {
            decided.act(index, MergeAction::TakeOnly(side));
        }
        decided.text()
    }

    fn origins(&self) -> Vec<ChangeOrigin> {
        let changes = self.document.changes().iter();
        changes.map(|change| change.origin).collect()
    }

    fn sides(&self, index: usize) -> (SideState, SideState) {
        let decision = self.document.decision(index).unwrap();
        (decision.local, decision.remote)
    }

    fn act(&mut self, index: usize, action: MergeAction) -> &mut Self {
        if let Some(edit) = self.document.decide(index, action, &self.result) {
            self.put(edit);
        }
        self.check();
        self
    }

    /// Go back to an earlier state, which read `text`.
    fn restore(&mut self, state: MergeState, text: String) {
        self.document.restore(state);
        self.put(MergeEdit::between(&self.result, text));
        self.check();
    }

    /// Put an edit of the document into its text.
    fn put(&mut self, edit: MergeEdit) {
        self.result.replace(edit.range.clone(), &edit.text);
        let (replaced, inserted) = (edit.range, edit.text.len());
        self.lines
            .note_edit(replaced, inserted, &self.document, &self.result);
    }

    /// Give lines of an input a change of their own, and say which one it is.
    fn split(&mut self, index: usize, input: MergeInput, lines: Range<usize>) -> Option<usize> {
        let split = self.document.split(index, input, &lines, &self.result);
        let index = split.map(|(index, edit)| {
            self.put(edit);
            index
        });
        self.check();
        index
    }

    fn join(&mut self, changes: Range<usize>) -> &mut Self {
        if let Some(edit) = self.document.join(changes, &self.result) {
            self.put(edit);
        }
        self.check();
        self
    }

    /// Turn the first `old` in the result into `new` by typing the difference.
    fn replace(&mut self, old: &str, new: &str) -> &mut Self {
        let start = self.text().find(old).unwrap();
        let (prefix, suffix) = common_affix_len(old.as_bytes(), new.as_bytes());
        let old = start + prefix..start + old.len() - suffix;
        self.type_at(old, &new[prefix..new.len() - suffix])
    }

    fn type_after(&mut self, text: &str, typed: &str) -> &mut Self {
        let end = self.text().find(text).unwrap() + text.len();
        self.type_at(end..end, typed)
    }

    fn type_at(&mut self, range: Range<usize>, text: &str) -> &mut Self {
        self.result.replace(range.clone(), text);
        self.document
            .note_edit(range.clone(), text.len(), &self.result);
        self.lines
            .note_edit(range, text.len(), &self.document, &self.result);
        self.check();
        self
    }

    fn with_markers(&self) -> String {
        self.document.text_with_markers(&self.result, &with_base())
    }

    fn adopt(&self, text: &str) -> Self {
        let (document, fresh) = &self.fresh;
        Self::from(document.adopt(fresh, text))
    }

    /// The model and the text agree: every change that was not typed over has
    /// the text its decision says, at its place.
    fn check(&self) {
        let document = &self.document;
        assert_eq!(document.result_len(), self.result.len());
        assert_eq!(self.lines, ResultLines::of(document, &self.result));
        assert_eq!(self.lines.len(), document.changes().len());
        for (index, (change, is_open)) in document.changes_with_open().enumerate() {
            assert_eq!(Some(change), document.change(index));
            assert_eq!(is_open, document.is_open_conflict(index));
        }
        let mut end = 0;
        for (index, lines) in self.lines.iter().enumerate() {
            let range = document.result_range(index).unwrap();
            assert!(range.start >= end && range.end <= self.result.len());
            assert_eq!(
                document.result_lines(index, &self.result).as_ref(),
                Some(lines)
            );
            end = range.end;
            let decision = document.decision(index).unwrap();
            if decision.edited {
                continue;
            }
            let mut expected = String::new();
            document.changes()[index].push_text(&decision, document.inputs(), &mut expected);
            let actual = self.result.text_for_range(range.clone());
            assert!(
                actual == expected
                    || (range.end == self.result.len()
                        && actual == expected.trim_end_matches(['\r', '\n'])),
                "change {index} has {actual:?} and not {expected:?} in {:?}",
                self.text(),
            );
        }
        let mut open: Vec<_> = (0..document.changes().len())
            .filter(|&index| document.is_open_conflict(index))
            .collect();
        assert_eq!(open.len(), document.open_conflict_count());
        let needed: Vec<_> = document.open_changes().collect();
        assert!(needed.iter().all(|&index| document.needs_decision(index)));
        assert!(
            document
                .undecided()
                .eq((0..document.changes().len()).filter(|&index| document.is_undecided(index)))
        );
        assert!(open.iter().all(|index| needed.contains(index)));
        open.retain(|&index| document.result_range(index).unwrap().is_empty());
        assert!(open.into_iter().eq(document.open_conflicts_without_text()));
    }
}

impl From<(MergeDocument, String, MarkedConflicts)> for Editing {
    fn from((document, fresh, _): (MergeDocument, String, MarkedConflicts)) -> Self {
        Self::from((document, fresh))
    }
}

impl From<(MergeDocument, String)> for Editing {
    fn from((document, fresh): (MergeDocument, String)) -> Self {
        let result = Rope::from_text(&fresh);
        let editing = Self {
            lines: ResultLines::of(&document, &result),
            result,
            fresh: (document.clone(), fresh),
            document,
        };
        editing.check();
        editing
    }
}
