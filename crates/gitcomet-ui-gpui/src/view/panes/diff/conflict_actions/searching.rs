//! The search in the merge on screen. The search of this pane finds the
//! matches and says which one it is at; the merge marks them and goes there.

use super::super::DiffRenderer;
use super::super::merge::{MergeMatch, MergeTexts};
use gpui::{Context, Window};

/// What a search reads and finds in one merge.
#[derive(Default)]
pub(super) struct MergeSearch {
    /// The texts as they are, taken over with every change.
    texts: Option<MergeTexts>,
    matches: Vec<MergeMatch>,
    /// The merge still has to go to the match the search is at.
    is_moving: bool,
}

impl DiffRenderer {
    /// Search what the merge says now.
    pub(super) fn note_merge_texts(&mut self, cx: &mut Context<Self>) {
        let Some(merge) = &mut self.merge else {
            return;
        };
        merge.search.texts = merge.view.read(cx).texts(cx);
        if self.diff_search_has_query() {
            self.diff_search_schedule_preserving_current(cx);
        }
    }

    pub(in crate::view::panes::diff) fn merge_texts(&self) -> Option<&MergeTexts> {
        self.merge.as_ref()?.search.texts.as_ref()
    }

    pub(in crate::view) fn set_merge_matches(&mut self, matches: Vec<MergeMatch>) {
        if let Some(merge) = &mut self.merge {
            merge.search.matches = matches;
        }
    }

    /// Go to the match the search is at, with the next frame.
    pub(in crate::view::panes::diff) fn reveal_merge_match(&mut self) {
        if let Some(merge) = &mut self.merge {
            merge.search.is_moving = true;
        }
    }

    /// Mark the matches in the merge, and follow the search to another one.
    pub(super) fn show_merge_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let matcher = self
            .diff_search_query_matcher_shared()
            .filter(|matcher| !matcher.is_empty() && matcher.regex_error().is_none());
        let at = self.diff_search_match_ix.filter(|_| matcher.is_some());
        let Some(merge) = &mut self.merge else {
            return;
        };
        let current = at.and_then(|at| merge.search.matches.get(at)).cloned();
        let is_moving = std::mem::take(&mut merge.search.is_moving);
        merge.view.clone().update(cx, |view, cx| {
            if let Some(current) = current.as_ref().filter(|_| is_moving) {
                view.go_to_match(current, window, cx);
            }
            view.show_search(matcher, current, cx);
        });
    }

    #[cfg(test)]
    pub(in crate::view) fn merge_matches(&self) -> &[MergeMatch] {
        self.merge
            .as_ref()
            .map_or(&[], |merge| &merge.search.matches)
    }
}
