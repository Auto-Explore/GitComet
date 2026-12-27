//! Conflicts that can be resolved without choosing between the sides, once
//! somebody asks for it.

use super::{MergeAction, MergeChange, MergeDocument, MergeInput, MergeInputs, MergeSide};
use gitcomet_core::conflict_session::AutosolveRule;
use gitcomet_core::merge::merge_words;
use rustc_hash::FxHashMap;
use std::sync::Arc;

/// Why a conflict is a simple one. Only whitespace is without the base: nothing
/// tells a line that one side added from one that the other side removed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SimpleRule {
    /// Each side changed other words, or other lines beside each other.
    Words,
    /// The sides only differ in whitespace, so the local one will do.
    Whitespace,
    /// Both sides added entries to a list, such as a changelog.
    List,
}

impl SimpleRule {
    pub const ALL: [Self; 3] = [Self::Words, Self::Whitespace, Self::List];

    /// What this rule makes of a conflict.
    fn resolve(self, change: &MergeChange, inputs: &MergeInputs) -> Option<MergeAction> {
        let text = |input| inputs.lines_text(input, change.lines(input));
        let merged = |merge: fn(&str, &str, &str) -> Option<String>, rule| {
            inputs.text(MergeInput::Base)?;
            let (base, local, remote) = (
                text(MergeInput::Base),
                text(MergeInput::Local),
                text(MergeInput::Remote),
            );
            Some(MergeAction::Write {
                text: merge(&base, &local, &remote)?,
                rule: Some(rule),
            })
        };
        match self {
            Self::Words => merged(merge_words, AutosolveRule::WordsMerged),
            Self::Whitespace => change.whitespace_only.then_some(MergeAction::TakeByRule(
                MergeSide::Local,
                AutosolveRule::WhitespaceOnly,
            )),
            Self::List => merged(merge_lists, AutosolveRule::ListsMerged),
        }
    }
}

/// The simple conflicts of a merge, and how each rule resolves them. Comparing
/// every word takes a while in a file with many conflicts, so this is found
/// once and stays true whatever is decided.
#[derive(Clone, Debug)]
pub struct SimpleMerges {
    changes: Arc<[MergeChange]>,
    /// By rule and in the order of the changes.
    found: [Vec<(usize, MergeAction)>; SimpleRule::ALL.len()],
}

impl SimpleMerges {
    pub fn find(document: &MergeDocument) -> Self {
        let conflicts = || {
            let changes = document.changes().iter().enumerate();
            changes.filter(|(_, change)| change.is_conflict())
        };
        Self {
            changes: Arc::clone(document.changes()),
            found: SimpleRule::ALL.map(|rule| {
                conflicts()
                    .filter_map(|(index, change)| {
                        Some((index, rule.resolve(change, document.inputs())?))
                    })
                    .collect()
            }),
        }
    }

    /// Whether this is about the changes that `document` has now.
    pub fn is_about(&self, document: &MergeDocument) -> bool {
        Arc::ptr_eq(&self.changes, document.changes())
    }

    /// How `rule` resolves the conflicts of `document` that nobody has decided
    /// anything about.
    pub fn actions<'a>(
        &'a self,
        rule: SimpleRule,
        document: &'a MergeDocument,
    ) -> impl Iterator<Item = (usize, &'a MergeAction)> {
        let mut undecided = document.undecided().peekable();
        self.found[rule as usize]
            .iter()
            .filter(move |(index, _)| {
                while undecided.next_if(|undecided| undecided < index).is_some() {}
                undecided.peek() == Some(index)
            })
            .map(|(index, action)| (*index, action))
    }

    /// How `rule` resolves one conflict, whatever was decided about it.
    pub fn action(&self, rule: SimpleRule, index: usize) -> Option<&MergeAction> {
        let found = &self.found[rule as usize];
        let position = found.binary_search_by_key(&index, |(index, _)| *index);
        position.ok().map(|position| &found[position].1)
    }
}

/// How far the first character of a line is from its start, in bytes.
fn indentation(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// The entries of a list with a dash, a star or a plus before each of them.
/// The lines below an entry that are further in belong to it, as do blank
/// ones. `None` for any other text.
fn list_entries(text: &str) -> Option<Vec<&str>> {
    let mut starts = Vec::new();
    let mut level = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let own = indentation(line);
        let level = *level.get_or_insert(own);
        if own <= level && !line.trim().is_empty() {
            let marked = line[own..].strip_prefix(['-', '*', '+']);
            let is_entry = marked.is_some_and(|rest| rest.starts_with(char::is_whitespace));
            if own < level || !is_entry {
                return None;
            }
            starts.push(offset);
        }
        offset += line.len();
    }
    if text.is_empty() {
        return Some(Vec::new());
    }
    (starts.first() == Some(&0)).then(|| {
        let ends = starts.iter().skip(1).copied().chain([text.len()]);
        starts
            .iter()
            .zip(ends)
            .map(|(&start, end)| &text[start..end])
            .collect()
    })
}

/// The entries of a side that come before `kept`, or all of them without one.
/// `None` when it is not there.
fn entries_above<'a>(
    side: &mut impl Iterator<Item = &'a str>,
    kept: Option<&str>,
) -> Option<Vec<&'a str>> {
    let mut above = Vec::new();
    loop {
        match (side.next(), kept) {
            (Some(entry), Some(kept)) if entry.trim_end() == kept.trim_end() => return Some(above),
            (Some(entry), _) => above.push(entry),
            (None, Some(_)) => return None,
            (None, None) => return Some(above),
        }
    }
}

/// A list with the entries that both sides added to `base`, the local ones
/// first where both added some. `None` when a side changed or removed an entry.
fn merge_lists(base: &str, local: &str, remote: &str) -> Option<String> {
    let base = list_entries(base)?;
    let mut local = list_entries(local)?.into_iter();
    let mut remote = list_entries(remote)?.into_iter();
    let mut merged = String::new();
    for kept in base.into_iter().map(Some).chain([None]) {
        let mut both = FxHashMap::<&str, usize>::default();
        for entry in entries_above(&mut local, kept)? {
            merged.push_str(entry);
            *both.entry(entry.trim_end()).or_default() += 1;
        }
        for entry in entries_above(&mut remote, kept)? {
            match both.get_mut(entry.trim_end()) {
                // One that both sides added is there already.
                Some(count @ 1..) => *count -= 1,
                _ => merged.push_str(entry),
            }
        }
        merged.extend(kept);
    }
    Some(merged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_split_into_its_entries() {
        assert_eq!(list_entries(""), Some(vec![]));
        assert_eq!(list_entries("- a\n- b\n"), Some(vec!["- a\n", "- b\n"]));
        assert_eq!(
            list_entries("  * a\n    more\n\n    - nested\n  * b\n\n"),
            Some(vec!["  * a\n    more\n\n    - nested\n", "  * b\n\n"])
        );
        for other in [
            "a\n",
            "- a\nb\n",
            "  - a\n- b\n",
            "-a\n",
            "\n- a\n",
            "   \n    - a\n",
            "--- a\n",
            "- a\n## Fixed\n- b\n",
        ] {
            assert_eq!(list_entries(other), None, "{other:?}");
        }
    }

    #[test]
    fn entries_that_both_sides_added_are_put_together() {
        assert_eq!(
            merge_lists("", "- a\n", "- b\n").as_deref(),
            Some("- a\n- b\n")
        );
        // Around an entry that was there before, each stays on its side of it.
        assert_eq!(
            merge_lists("- old\n", "- a\n- old\n- z\n", "- b\n- old\n- y\n").as_deref(),
            Some("- a\n- b\n- old\n- z\n- y\n")
        );
        // Both sides added the same one.
        assert_eq!(
            merge_lists("", "- same\n- a\n", "- same\n- b\n").as_deref(),
            Some("- same\n- a\n- b\n")
        );
    }

    #[test]
    fn an_entry_that_a_side_added_twice_stays_twice() {
        for (local, remote, merged) in [
            ("- a\n- a\n", "- b\n", "- a\n- a\n- b\n"),
            ("- b\n", "- a\n- a\n", "- b\n- a\n- a\n"),
            // Both sides added it, one of them more often.
            ("- a\n- a\n", "- a\n- b\n", "- a\n- a\n- b\n"),
            ("- a\n- b\n", "- a\n- a\n", "- a\n- b\n- a\n"),
            ("- a\n- a\n", "- a\n- a\n", "- a\n- a\n"),
        ] {
            assert_eq!(merge_lists("", local, remote).as_deref(), Some(merged));
        }
        // What is added above an entry says nothing about what is below it.
        assert_eq!(
            merge_lists("- old\n", "- a\n- old\n", "- old\n- a\n").as_deref(),
            Some("- a\n- old\n- a\n")
        );
    }

    #[test]
    fn a_list_with_a_changed_or_removed_entry_is_not_merged() {
        assert_eq!(merge_lists("- old\n", "- new\n", "- old\n- b\n"), None);
        assert_eq!(merge_lists("- old\n", "", "- old\n- b\n"), None);
        assert_eq!(
            merge_lists("- a\n- b\n", "- b\n- a\n", "- a\n- b\n- c\n"),
            None
        );
        assert_eq!(merge_lists("text\n", "- a\n", "- b\n"), None);
    }
}
