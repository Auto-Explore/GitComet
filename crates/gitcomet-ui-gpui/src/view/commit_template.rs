//! The project's commit template as a repository's message boxes show it.

use gitcomet_state::model::{Loadable, RepoState};
use gpui::SharedString;

/// Kept apart from "no template": while the branch is being read, as during a
/// reload, a message box is left as it is.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) enum CommitTemplate {
    Unknown,
    Known(Option<SharedString>),
}

impl CommitTemplate {
    pub(in crate::view) fn of(repo: &RepoState) -> Self {
        let Some(template) = &repo.commit_template else {
            return Self::Known(None);
        };
        let Loadable::Ready(branch) = &repo.head_branch else {
            return Self::Unknown;
        };
        let branch = (branch != "HEAD").then_some(branch.as_str());
        let text = gitcomet_core::commit_message::expand_template(template, branch);
        Self::Known((!text.trim().is_empty()).then(|| text.into()))
    }

    pub(in crate::view) fn text(self) -> Option<SharedString> {
        match self {
            Self::Unknown => None,
            Self::Known(text) => text,
        }
    }
}
