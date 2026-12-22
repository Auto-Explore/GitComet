use super::*;
use crate::view::caches::HistoryListRow;

/// The source and row mapping used by the previous list layout. Keeping these
/// together lets a new status result or graph build move rows without changing
/// what a scroll offset meant before that result arrived.
pub(super) struct PresentedHistory {
    request: HistoryBaseCacheRequest,
    page: Arc<LogPage>,
    visible_indices: HistoryVisibleIndices,
    plan: HistoryListPlan,
    worktree_paths: Vec<PathBuf>,
    worktree_dirty_rev: u64,
    load_epoch: gitcomet_state::model::RepoLoadEpoch,
    ready: bool,
    height: Pixels,
}

/// What a scroll offset rests on: a commit, or a worktree row some rows above
/// its commit.
pub(super) struct ViewportAnchor<'a> {
    pub visible_ix: usize,
    pub commit: CommitId,
    worktree_path: Option<&'a std::path::Path>,
    rows_to_commit: usize,
}

impl ViewportAnchor<'_> {
    /// The top row that keeps this anchor in place in `plan`. If its worktree
    /// row is gone, the commit, now at `commit_ix`, stays where it was.
    pub(super) fn list_ix(
        &self,
        plan: &HistoryListPlan,
        repo: &RepoState,
        commit_ix: Option<usize>,
    ) -> Option<usize> {
        self.worktree_path
            .and_then(|path| worktree_row_list_ix(plan, Some(repo), path))
            .or_else(|| {
                let commit = plan.list_ix_for_visible(commit_ix?);
                Some(commit.saturating_sub(self.rows_to_commit))
            })
    }
}

/// An append preserves the drawn edge, even if its projection is still building.
pub(super) fn extends_history_page(shown: &LogPage, live: &LogPage) -> bool {
    let len = shown.commits.len();
    (live.commits.len() > len
        || (live.commits.len() == len && live.next_cursor != shown.next_cursor))
        && shown
            .commits
            .last()
            .is_none_or(|edge| live.commits[len - 1].id == edge.id)
}

impl HistoryView {
    /// At the very top, follow new rows. Otherwise, resolve the offset against
    /// the rows it was drawn with, whatever has loaded since. Rows drawn for
    /// another scope still name the right commit, or one not listed.
    pub(super) fn viewport_anchor(&self, top: usize, within: f64) -> Option<ViewportAnchor<'_>> {
        if top == 0 && within == 0.0 {
            return None;
        }
        let row_in = |plan: &HistoryListPlan| {
            let (visible_ix, worktree_ix) = match plan.row_at(top)? {
                HistoryListRow::WorkingTreeSummary => return None,
                HistoryListRow::Commit { visible_ix } => (visible_ix, None),
                HistoryListRow::WorktreeUncommitted {
                    visible_ix,
                    worktree_ix,
                } => (visible_ix, Some(worktree_ix)),
            };
            let rows_to_commit = plan.list_ix_for_visible(visible_ix) - top;
            Some((visible_ix, worktree_ix, rows_to_commit))
        };
        if let Some(shown) = &self.indexed.presentation {
            let (visible_ix, worktree_ix, rows_to_commit) = row_in(&self.indexed.plan)?;
            return Some(ViewportAnchor {
                visible_ix,
                commit: shown.graph.projection.commit_id(visible_ix)?,
                worktree_path: worktree_ix
                    .and_then(|ix| self.indexed.worktrees.get(ix))
                    .map(|worktree| worktree.path.as_path()),
                rows_to_commit,
            });
        }
        let shown = self.presented_history.as_ref()?;
        let (visible_ix, worktree_ix, rows_to_commit) = row_in(&shown.plan)?;
        let raw = shown.visible_indices.get(visible_ix)?;
        Some(ViewportAnchor {
            visible_ix,
            commit: shown.page.commits.get(raw)?.id.clone(),
            worktree_path: worktree_ix
                .and_then(|ix| shown.worktree_paths.get(ix))
                .map(PathBuf::as_path),
            rows_to_commit,
        })
    }

    /// Every tab scrolls the same paged list. Take it to the top as a tab
    /// opens, since a diff can keep the list from being drawn.
    pub(in crate::view) fn reset_paged_list(&mut self) {
        self.presented_history = None;
        let mut scroll = self.history_scroll.0.borrow_mut();
        scroll.deferred_scroll_to_item = None;
        scroll.base_handle.set_offset(point(px(0.0), px(0.0)));
    }

    pub(super) fn opening_tip_pending(&self) -> bool {
        self.pending_history_reveal
            .as_ref()
            .is_some_and(|reveal| reveal.target == HistoryRevealTarget::OpeningTip)
    }

    pub(super) fn reveal_opening_worktree(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(opening) = self.opening_tab.take() else {
            return;
        };
        let Some(repo) = self.active_repo() else {
            return;
        };
        if repo.is_bare()
            || repo.history_state.selected_commit.is_some()
            || repo.history_state.worktree_selection.is_some()
            || !self.pending_history_selections.is_empty()
            || self.pending_history_reveal.is_some()
            || repo.browsing_commit().is_some()
        {
            return;
        }
        if !matches!(opening, OpeningTab::Worktree) {
            match &repo.open {
                Loadable::Loading | Loadable::NotLoaded => {
                    self.opening_tab = Some(match opening {
                        OpeningTab::New => OpeningTab::Loading(window.focused(cx)),
                        waiting => waiting,
                    });
                    return;
                }
                Loadable::Error(_) => return,
                Loadable::Ready(()) => {}
            }
            if !self.state.repos.iter().any(|other| {
                other.id != repo.id
                    && ((repo.common_dir.is_some() && other.common_dir == repo.common_dir)
                        || other.worktrees.ready().is_some_and(|trees| {
                            trees.iter().any(|tree| tree.path == repo.spec.workdir)
                        }))
            }) {
                return;
            }
            if !matches!(&opening, OpeningTab::Loading(previous) if window.focused(cx) != *previous)
            {
                window.focus(&self.history_panel_focus_handle, cx);
            }
        }
        if repo.shows_uncommitted_changes_row() {
            if let Some(logical) = &mut self.scroll_interaction.borrow_mut().logical {
                logical.set_position(0.0);
            } else {
                self.history_scroll
                    .scroll_to_item_strict(0, gpui::ScrollStrategy::Top);
            }
            return;
        }
        let status_known = (repo.worktree_status_entries().is_some()
            && repo.staged_status_entries().is_some())
            || matches!(repo.status, Loadable::Error(_));
        if status_known && let Some(commit_id) = history_head(repo) {
            self.pending_history_reveal = Some(PendingHistoryReveal {
                repo_id: repo.id,
                commit_id,
                fallback_scope: Some(LogScope::FullReachable),
                hidden_by: None,
                target: HistoryRevealTarget::OpeningTip,
                store_request: None,
            });
        } else if !matches!(&repo.history_state.log, Loadable::Error(_))
            && (!status_known || waiting_for_history_head(repo))
        {
            self.opening_tab = Some(OpeningTab::Worktree);
        }
    }

    pub(super) fn next_history_page(&self) -> Option<(RepoId, &Arc<LogPage>)> {
        let (repo, page) = self.current_paged_log()?;
        let history = &repo.history_state;
        if page.next_cursor.is_none()
            || history.log_loading_more
            || repo.loads_in_flight.log_in_flight()
            || history.indexed.loading
            || history
                .indexed
                .index
                .as_ref()
                .is_some_and(|index| history.log_snapshot.as_ref() == Some(&index.snapshot))
        {
            return None;
        }
        Some((repo.id, page))
    }

    pub(super) fn paged_log_for_commit_steps(&self) -> Option<(&RepoState, &Arc<LogPage>)> {
        let (repo, shown, live) = self.paged_log_sources()?;
        (Arc::ptr_eq(shown, live) || extends_history_page(shown, live)).then_some((repo, shown))
    }

    pub(super) fn current_paged_log(&self) -> Option<(&RepoState, &Arc<LogPage>)> {
        let (repo, shown, live) = self.paged_log_sources()?;
        Arc::ptr_eq(shown, live).then_some((repo, live))
    }

    fn paged_log_sources(&self) -> Option<(&RepoState, &Arc<LogPage>, &Arc<LogPage>)> {
        let repo = self.active_repo()?;
        let Loadable::Ready(page) = &repo.history_state.log else {
            return None;
        };
        let cache = self.history_cache.as_ref()?;
        let request = &cache.base.request;
        (request.repo_id == repo.id
            && request.history_scope == repo.history_state.history_scope
            && request.history_author_filter == repo.history_state.history_author_filter
            && request.history_focus == repo.history_state.history_focus)
            .then_some((repo, &cache.page, page))
    }

    pub(super) fn load_next_history_page(&mut self, repo_id: RepoId, page: &Arc<LogPage>) {
        if !self
            .next_history_page()
            .is_some_and(|(id, current)| id == repo_id && Arc::ptr_eq(current, page))
        {
            return;
        }
        let snapshot = Arc::downgrade(&self.state);
        if !self.last_page_request.ptr_eq(&snapshot) {
            self.last_page_request = snapshot;
            self.store.dispatch(Msg::LoadMoreHistory { repo_id });
        }
    }

    pub(super) fn sync_history_viewport(
        &mut self,
        plan: &HistoryListPlan,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo) = self.active_repo() else {
            self.update_history_row_hover(None, None, cx);
            self.presented_history = None;
            return;
        };
        let Some(cache) = self
            .history_cache
            .as_ref()
            .filter(|cache| cache.base.request.repo_id == repo.id)
        else {
            self.update_history_row_hover(None, None, cx);
            self.presented_history = None;
            return;
        };
        let height = crate::view::rows::history_row_height(self.ui_scale());
        let ready = matches!(repo.history_state.log, Loadable::Ready(_));
        if self.presented_history.as_ref().is_some_and(|old| {
            old.request == cache.base.request
                && old.plan.fingerprint() == plan.fingerprint()
                && old.worktree_dirty_rev == repo.worktree_dirty_rev
                && old.load_epoch == repo.load_epoch
                && old.height == height
                && old.ready == ready
        }) {
            return;
        }
        let paths = match &repo.worktree_dirty {
            Loadable::Ready(dirty) => dirty.iter().map(|summary| summary.path.clone()).collect(),
            _ => Vec::new(),
        };
        let next = PresentedHistory {
            request: cache.base.request.clone(),
            page: Arc::clone(&cache.page),
            visible_indices: cache.base.visible_indices.clone(),
            plan: plan.clone(),
            worktree_paths: paths,
            worktree_dirty_rev: repo.worktree_dirty_rev,
            load_epoch: repo.load_epoch,
            ready,
            height,
        };
        let scroll = self.history_scroll.0.borrow();
        let offset = scroll.base_handle.offset();
        let restored = self.presented_history.as_ref().and_then(|old| {
            if !old.ready
                || !next.ready
                || old.load_epoch != next.load_epoch
                || old.request.repo_id != next.request.repo_id
                || old.request.history_scope != next.request.history_scope
                || old.request.history_author_filter != next.request.history_author_filter
                || self.pending_history_reveal.is_some()
                || scroll.deferred_scroll_to_item.is_some()
                || offset.y >= px(0.0)
                || old.height <= px(0.0)
                || height <= px(0.0)
            {
                return None;
            }
            let len = old.plan.list_len(old.visible_indices.len());
            if len == 0 {
                return None;
            }
            let top = ((-offset.y / old.height).floor() as usize).min(len - 1);
            let relocate = |ix| {
                let next_ix = match old.plan.row_at(ix)? {
                    HistoryListRow::WorkingTreeSummary => {
                        next.plan.show_working_tree_summary_row().then_some(0)?
                    }
                    HistoryListRow::WorktreeUncommitted { worktree_ix, .. } => {
                        let path = old.worktree_paths.get(worktree_ix)?;
                        let next_worktree = next
                            .worktree_paths
                            .iter()
                            .position(|candidate| candidate == path)?;
                        next.plan.list_ix_for_worktree(next_worktree)?
                    }
                    HistoryListRow::Commit { visible_ix } => {
                        let commit = old.page.commits.get(old.visible_indices.get(visible_ix)?)?;
                        next.plan
                            .list_ix_for_visible(*cache.base.visible_ix_by_commit.get(&commit.id)?)
                    }
                };
                let relative_y = offset.y + old.height * ix as f32;
                Some(point(
                    offset.x,
                    (relative_y - height * next_ix as f32).min(px(0.0)),
                ))
            };
            // Normally just one lookup. If that row was removed, find the
            // nearest survivor in the old order, preferring the following row.
            for distance in 0..len {
                if top + distance < len
                    && let Some(offset) = relocate(top + distance)
                {
                    return Some(offset);
                }
                if distance > 0
                    && let Some(ix) = top.checked_sub(distance)
                    && let Some(offset) = relocate(ix)
                {
                    return Some(offset);
                }
            }
            None
        });
        if let Some(offset) = restored {
            // Set this before uniform_list prepaint clamps against the new size.
            scroll.base_handle.set_offset(offset);
        }
        drop(scroll);
        self.presented_history = Some(next);
        // Row indices can now name different commits even at the same offset.
        self.update_history_row_hover(None, None, cx);
    }
}
