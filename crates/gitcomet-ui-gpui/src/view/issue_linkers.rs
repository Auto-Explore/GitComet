//! What finds each open repository's issue references.
use gitcomet_core::issue_links::IssueLinker;
use gitcomet_core::permalink;
use gitcomet_state::model::{RepoId, RepoState};
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Debug)]
struct Cached {
    lifetime: u64,
    remotes_rev: u64,
    linker: Arc<IssueLinker>,
}

/// Shared by the views of one window that show commit messages, which look
/// for references whenever they are drawn.
#[derive(Clone, Debug, Default)]
pub(in crate::view) struct IssueLinkers(Rc<RefCell<FxHashMap<RepoId, Cached>>>);

impl IssueLinkers {
    pub(in crate::view) fn retain_open(&self, open: &FxHashSet<RepoId>) {
        self.0.borrow_mut().retain(|id, _| open.contains(id));
    }

    /// The same linker until what it is made from changes.
    pub(in crate::view) fn get(&self, repo: &RepoState) -> Arc<IssueLinker> {
        let mut by_repo = self.0.borrow_mut();
        if let Some(cached) = by_repo.get(&repo.id)
            && cached.lifetime == repo.lifetime()
            && cached.remotes_rev == repo.remotes_rev
        {
            return cached.linker.clone();
        }
        let links = repo
            .remotes
            .ready()
            .map(|remotes| permalink::issue_links(remotes, &repo.ssh_config))
            .unwrap_or_default();
        let linker = Arc::new(IssueLinker::new(links));
        by_repo.insert(
            repo.id,
            Cached {
                lifetime: repo.lifetime(),
                remotes_rev: repo.remotes_rev,
                linker: linker.clone(),
            },
        );
        linker
    }
}
