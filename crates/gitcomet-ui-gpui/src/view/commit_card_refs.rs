//! The refs a commit card lists, as the rows its badges are built from.

use super::branch_sidebar::BranchMenuTarget;
use gitcomet_core::domain::{CommitId, Tag};
use gitcomet_state::containing_refs::ContainingRefs;
use gitcomet_state::model::{RepoId, RepoState, StashTarget};
use gpui::{SharedString, UniformListScrollHandle};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum CardRef {
    Branch(BranchMenuTarget),
    Tag(String),
    Stash {
        target: StashTarget,
        show_index: bool,
    },
}

/// A ref badge. In the list of refs that contain the commit, `tip` is where
/// the ref points, and its name goes there.
#[derive(Clone)]
pub(super) struct CardRefRow {
    pub(super) item: CardRef,
    pub(super) tip: Option<CommitId>,
}

impl CardRefRow {
    /// A ref on the commit is in both lists, so each has its own ids.
    pub(super) fn id_prefix(&self) -> &'static str {
        if self.tip.is_some() {
            "commit_containing"
        } else {
            "commit_card"
        }
    }
}

impl From<CardRef> for CardRefRow {
    fn from(item: CardRef) -> Self {
        Self { item, tip: None }
    }
}

/// The open "Contained in" row. A different commit or repository folds it.
pub(super) struct ContainingRefsRow {
    pub(super) repo_id: RepoId,
    pub(super) commit_id: CommitId,
    pub(super) scroll: UniformListScrollHandle,
    pub(super) rows: Option<(ContainingRowsKey, ContainingRows)>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct ContainingRowsKey {
    pub(super) answer: u64,
    pub(super) head: u64,
    pub(super) annex_refs_hidden: bool,
}

#[derive(Clone)]
pub(super) struct ContainingRows {
    pub(super) refs: Rc<[CardRefRow]>,
    pub(super) summary: SharedString,
}

impl ContainingRows {
    /// The current branch, the other branches and remote branches in the order
    /// of their lists, then the tags from the oldest: the first is the first
    /// release with the commit.
    pub(super) fn new(repo: &RepoState, found: &ContainingRefs) -> Self {
        let head = repo.head_branch.ready().map(String::as_str);
        let row = |item, tip: &CommitId| CardRefRow {
            item,
            tip: Some(tip.clone()),
        };
        let holds = |tip: &CommitId| found.tips.contains(tip);

        let mut branches: Vec<_> = found
            .branches
            .iter()
            .filter(|branch| holds(&branch.target))
            .filter(|branch| {
                head == Some(branch.name.as_str()) || !repo.hides_annex_ref(&branch.name)
            })
            .collect();
        branches.sort_by_key(|branch| head != Some(branch.name.as_str()));
        let remotes: Vec<_> = found
            .remote_branches
            .iter()
            .filter(|branch| holds(&branch.target) && !repo.hides_annex_ref(&branch.name))
            .collect();
        let mut tags: Vec<&Tag> = found.tags.iter().filter(|tag| holds(&tag.target)).collect();
        tags.sort_by_key(|tag| (tag.created.is_none(), tag.created));

        let counts = [
            (branches.len(), "branch", "branches"),
            (remotes.len(), "remote branch", "remote branches"),
            (tags.len(), "tag", "tags"),
        ]
        .into_iter()
        .filter(|(count, ..)| *count > 0)
        .map(|(count, one, many)| format!("{count} {}", if count == 1 { one } else { many }))
        .collect::<Vec<_>>();
        let summary = if counts.is_empty() {
            "No branch or tag contains this commit.".into()
        } else {
            counts.join(", ").into()
        };

        let branches = branches.into_iter().map(|branch| {
            let target = BranchMenuTarget::local(&branch.name);
            row(CardRef::Branch(target), &branch.target)
        });
        let remotes = remotes.into_iter().map(|branch| {
            let target = BranchMenuTarget::remote(&branch.remote, &branch.name);
            row(CardRef::Branch(target), &branch.target)
        });
        let tags = tags
            .into_iter()
            .map(|tag| row(CardRef::Tag(tag.name.clone()), &tag.target));
        Self {
            refs: branches.chain(remotes).chain(tags).collect(),
            summary,
        }
    }
}
