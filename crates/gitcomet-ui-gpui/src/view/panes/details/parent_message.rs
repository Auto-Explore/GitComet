//! The parent message of a submodule tab's commit form: the commit its
//! parent records the submodule's commit with.

use super::DetailsPaneView;
use crate::view::{AppState, RepoId, SharedString, components};
use gpui::Entity;
use gpui::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

/// The parent message of the submodule tabs' commit forms, and the tabs that
/// keep their commits out of their parent.
pub(in crate::view) struct ParentMessage {
    /// The parent commit's message in the active tab. Left empty it is the
    /// default the placeholder shows.
    pub(in crate::view) input: Entity<components::TextInput>,
    /// Parent messages typed in the other submodule tabs.
    drafts: FxHashMap<RepoId, SharedString>,
    /// Submodule tabs whose commits stay out of their parent.
    pub(in crate::view) off: FxHashSet<RepoId>,
}

impl ParentMessage {
    pub(in crate::view) fn new(cx: &mut gpui::Context<DetailsPaneView>) -> Self {
        let input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    chrome: components::TextInputChrome::None,
                    ..Default::default()
                },
                cx,
            )
        });
        Self {
            input,
            drafts: FxHashMap::default(),
            off: FxHashSet::default(),
        }
    }

    /// Forgets the tabs that closed.
    pub(in crate::view) fn retain_open(&mut self, state: &AppState) {
        let open = |repo_id: &RepoId| state.repos.iter().any(|repo| repo.id == *repo_id);
        self.drafts.retain(|repo_id, _| open(repo_id));
        self.off.retain(open);
    }

    /// Keeps the message typed in `leaving` and shows the one of `entering`.
    pub(in crate::view) fn switch_tab(
        &mut self,
        leaving: Option<RepoId>,
        entering: Option<RepoId>,
        cx: &mut gpui::App,
    ) {
        if let Some(leaving) = leaving {
            let text: SharedString = self.input.read(cx).text().to_string().into();
            if text.is_empty() {
                self.drafts.remove(&leaving);
            } else {
                self.drafts.insert(leaving, text);
            }
        }
        let draft = entering
            .and_then(|repo_id| self.drafts.get(&repo_id).cloned())
            .unwrap_or_default();
        self.input.update(cx, |input, cx| input.set_text(draft, cx));
    }

    /// After the commit in `repo_id` that sent `sent` succeeded: drops the
    /// message if it is still the one sent. It is kept until then, so a
    /// failed commit can be tried again with it. True when the input changed.
    pub(in crate::view) fn clear_sent(
        &mut self,
        repo_id: RepoId,
        active: bool,
        sent: &str,
        cx: &mut gpui::App,
    ) -> bool {
        if !active {
            if self
                .drafts
                .get(&repo_id)
                .is_some_and(|draft| draft.trim() == sent)
            {
                self.drafts.remove(&repo_id);
            }
            return false;
        }
        if self.input.read(cx).text().trim() != sent {
            return false;
        }
        self.input.update(cx, |input, cx| input.set_text("", cx));
        true
    }
}
