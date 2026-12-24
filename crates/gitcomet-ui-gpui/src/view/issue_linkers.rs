//! What finds each open repository's issue references.
use gitcomet_core::issue_links::{IssueLink, IssueLinker};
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
    preferences_rev: Option<u64>,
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
        let preferences = repo.shared_preferences.as_ref();
        let preferences_rev = preferences.map(|snapshot| snapshot.revision);
        let mut by_repo = self.0.borrow_mut();
        if let Some(cached) = by_repo.get(&repo.id)
            && cached.lifetime == repo.lifetime()
            && cached.remotes_rev == repo.remotes_rev
            && cached.preferences_rev == preferences_rev
        {
            return cached.linker.clone();
        }
        // The user's come first, so that they win over the forge's.
        let mut links = preferences
            .into_iter()
            .flat_map(|snapshot| &snapshot.preferences.issue_links)
            .filter_map(|(prefix, address)| IssueLink::parse(prefix, address).ok())
            .collect::<Vec<_>>();
        if let Some(remotes) = repo.remotes.ready() {
            links.extend(permalink::issue_links(remotes, &repo.ssh_config));
        }
        let linker = Arc::new(IssueLinker::new(links));
        by_repo.insert(
            repo.id,
            Cached {
                lifetime: repo.lifetime(),
                remotes_rev: repo.remotes_rev,
                preferences_rev,
                linker: linker.clone(),
            },
        );
        linker
    }
}
