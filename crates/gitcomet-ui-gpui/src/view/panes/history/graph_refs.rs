//! Inputs shared by the paged and indexed graph. Retain the same style
//! allocation as a warm tab, so equality on every frame is a pointer check.

use super::{HistoryBaseCacheRequest, HistoryGraphStyle, HistoryRemoteBranchesKey};
use crate::view::lane_colors::{self, BranchLaneColors, BranchLaneColorsCache};
use gitcomet_core::domain::CommitId;
use gitcomet_state::model::{RepoId, RepoState};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::sync::Arc;

pub(in crate::view) struct GraphRefs {
    head_branch: Option<String>,
    head_target: Option<CommitId>,
    remotes: HistoryRemoteBranchesKey,
    pub(in crate::view) colors: Arc<BranchLaneColors>,
    pub(super) style: Arc<HistoryGraphStyle>,
}

impl GraphRefs {
    pub(super) fn base_request(
        &self,
        repo: &RepoState,
        log_source: usize,
        include_refs: bool,
    ) -> HistoryBaseCacheRequest {
        HistoryBaseCacheRequest {
            repo_id: repo.id,
            history_scope: repo.history_state.history_scope,
            log_source,
            history_author_filter: repo.history_state.history_author_filter.clone(),
            history_focus: repo.history_state.history_focus.clone(),
            head_branch_rev: repo.head_branch_rev,
            detached_head_commit: lane_colors::detached_head(repo).cloned(),
            head_branch_target: self.head_target.clone(),
            branches_rev: if include_refs { repo.branches_rev } else { 0 },
            remote_branches: if include_refs {
                self.remotes.clone()
            } else {
                HistoryRemoteBranchesKey::default()
            },
            stashes_rev: repo.stashes_rev,
            graph_style: self.style.clone(),
        }
    }
}

pub(in crate::view) struct GraphRefsCache {
    colors: BranchLaneColorsCache,
    by_repo: RefCell<FxHashMap<RepoId, Arc<GraphRefs>>>,
}

impl GraphRefsCache {
    pub(super) fn new(colors: BranchLaneColorsCache) -> Self {
        Self {
            colors,
            by_repo: Default::default(),
        }
    }

    pub(super) fn retain(&mut self, keep: impl Fn(RepoId) -> bool) {
        self.by_repo.get_mut().retain(|id, _| keep(*id));
    }

    pub(in crate::view) fn get(&self, repo: &RepoState) -> Arc<GraphRefs> {
        let colors = self.colors.get(repo);
        let head = repo.head_branch.ready();
        let mut cache = self.by_repo.borrow_mut();
        if let Some(cached) = cache.get(&repo.id)
            && Arc::ptr_eq(&cached.colors, &colors)
            && cached.head_branch.as_ref() == head
            && &cached.remotes.hidden == repo.history_hidden_remotes()
            && cached.style.tip_colors.worktree == colors.current_worktree(repo)
        {
            return cached.clone();
        }
        let head_target = head.filter(|name| *name != "HEAD").and_then(|name| {
            repo.branches
                .ready()?
                .iter()
                .find(|branch| &branch.name == name)
                .map(|branch| branch.target.clone())
        });
        let style = HistoryGraphStyle::for_repo(repo, &colors);
        // An alias-only change can leave every lane in place. Keep the
        // geometry key shared with a graph that is still being displayed.
        let style = match cache.get(&repo.id) {
            Some(old) if *old.style == style => old.style.clone(),
            _ => Arc::new(style),
        };
        let refs = Arc::new(GraphRefs {
            head_branch: head.cloned(),
            head_target,
            remotes: HistoryRemoteBranchesKey::of(repo),
            colors,
            style,
        });
        cache.insert(repo.id, refs.clone());
        refs
    }
}
