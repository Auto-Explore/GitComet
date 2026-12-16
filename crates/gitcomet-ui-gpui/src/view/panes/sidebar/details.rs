//! Item details in the sidebar: a click on an item row opens its details
//! under it, a click on the row again folds them, and their buttons run the
//! row's menu actions.

use super::*;
use crate::view::panels::ContextMenuAction;
use crate::view::sidebar_details::DetailsOwner;

pub(super) enum ItemSelection {
    Tag {
        name: SharedString,
        target: CommitId,
    },
    Submodule(PathBuf),
}

impl ItemSelection {
    pub(super) fn retains_selection(&self, before: &RepoState, after: &RepoState) -> bool {
        let graph_changed = before.history_state.selected_commit
            != after.history_state.selected_commit
            || before.history_state.worktree_selection_rev
                != after.history_state.worktree_selection_rev;
        match self {
            Self::Tag { name, target } => {
                (!graph_changed || after.history_state.selected_commit.as_ref() == Some(target))
                    && (before.tags_rev == after.tags_rev
                        || after.tags.ready().is_none_or(|tags| {
                            tags.iter()
                                .any(|tag| tag.name == name.as_ref() && tag.target == *target)
                        }))
            }
            Self::Submodule(path) => {
                !graph_changed
                    && (before.submodules_rev == after.submodules_rev
                        || after.submodules.ready().is_none_or(|modules| {
                            modules.iter().any(|module| module.path == *path)
                        }))
            }
        }
    }
}

/// What a click on one item row does to its details.
#[derive(Clone)]
pub(in crate::view) struct DetailsToggle {
    pub(in crate::view) ix: usize,
    pub(in crate::view) key: SharedString,
    pub(in crate::view) owner: DetailsOwner,
}

impl DetailsToggle {
    pub(in crate::view) fn for_row(
        ix: usize,
        key: &SharedString,
        row: &BranchSidebarRow,
    ) -> Option<Self> {
        let owner = match row {
            BranchSidebarRow::Branch { target, .. } => DetailsOwner::Branch(target.clone()),
            BranchSidebarRow::WorktreeItem { path, .. } => DetailsOwner::Worktree(path.clone()),
            BranchSidebarRow::SubmoduleItem { path, .. } => DetailsOwner::Submodule(path.clone()),
            BranchSidebarRow::StashItem { key, .. } => DetailsOwner::Stash(key.clone()),
            BranchSidebarRow::TagItem { name, .. } => DetailsOwner::Tag(name.clone()),
            _ => return None,
        };
        Some(Self {
            ix,
            key: key.clone(),
            owner,
        })
    }
}

impl SidebarPaneView {
    pub(in crate::view) fn explicit_item_selection(&self, row: &BranchSidebarRow) -> Option<bool> {
        Some(match (self.item_selection.as_ref()?, row) {
            (
                ItemSelection::Tag { name, target },
                BranchSidebarRow::TagItem {
                    name: tag,
                    target: tip,
                    ..
                },
            ) => name == tag && target == tip,
            (
                ItemSelection::Submodule(path),
                BranchSidebarRow::SubmoduleItem { path: other, .. },
            ) => path == other,
            _ => false,
        })
    }

    pub(in crate::view) fn select_submodule(
        &mut self,
        path: &std::path::Path,
        cx: &mut gpui::Context<Self>,
    ) {
        self.item_selection = Some(ItemSelection::Submodule(path.to_path_buf()));
        cx.notify();
    }

    /// A single click on an item row: folds its open details and returns
    /// true, so the click does nothing else; or opens them and returns false.
    /// Either way the row stays where it is drawn.
    pub(in crate::view) fn click_row_details(
        &mut self,
        toggle: &DetailsToggle,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(workdir) = self.active_repo().map(|repo| repo.spec.workdir.clone()) else {
            return false;
        };
        let open = self.open_details.is_open(&workdir, &toggle.key);
        self.keep_sidebar_row_in_place(toggle.ix);
        self.open_details
            .set(&workdir, toggle.key.clone(), toggle.owner.clone(), !open);
        cx.notify();
        open
    }

    /// What a single click on item `row` shows elsewhere: the commit or
    /// worktree it reveals in the history. A click in its details repeats it.
    pub(in crate::view) fn reveal_sidebar_item(
        &mut self,
        row: &BranchSidebarRow,
        pin_key: Option<SharedString>,
        cx: &mut gpui::Context<Self>,
    ) -> review_navigation::ReviewNavigation {
        use review_navigation::ReviewNavigation;
        let Some(repo) = self.active_repo() else {
            return ReviewNavigation::Graph { close_diff: false };
        };
        let repo_id = repo.id;
        let close_diff = match row {
            BranchSidebarRow::Branch {
                target, is_head, ..
            } => !self.reveal_branch(target, *is_head, pin_key, cx),
            BranchSidebarRow::WorktreeItem {
                path, is_active, ..
            } => {
                let selects_summary = *is_active && repo.shows_uncommitted_changes_row();
                self.reveal_worktree_in_history(repo_id, path.clone(), *is_active, cx);
                cx.notify();
                !selects_summary
            }
            BranchSidebarRow::StashItem { key, .. } => {
                self.reveal_ref_commit(repo_id, key.id.clone(), cx);
                false
            }
            BranchSidebarRow::TagItem { name, target, .. } => {
                self.reveal_tag_commit(repo_id, name.clone(), target.clone(), cx);
                false
            }
            BranchSidebarRow::SubmoduleItem { path, .. } => {
                self.select_submodule(path, cx);
                true
            }
            _ => true,
        };
        ReviewNavigation::Graph { close_diff }
    }

    /// A branch row's single click: selects the branch and reveals its tip.
    /// Returns false when the branch has no tip to reveal.
    pub(in crate::view) fn reveal_branch(
        &mut self,
        target: &BranchMenuTarget,
        is_head: bool,
        pin_key: Option<SharedString>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(repo_id) = self.active_repo_id() else {
            return false;
        };
        let Some(reveal) = self.active_repo().and_then(|repo| {
            crate::view::rows::sidebar::branch_click_history_reveal_target(repo, target, is_head)
        }) else {
            return false;
        };
        self.select_branch_and_reveal_tip(
            repo_id,
            target.clone(),
            reveal.commit_id,
            reveal.fallback_scope,
            pin_key,
            cx,
        );
        true
    }

    /// Runs a details button's action through the menus' own runner, once
    /// this click's update is over: the runner may update the root and this
    /// pane.
    pub(in crate::view) fn run_details_action(
        &mut self,
        action: ContextMenuAction,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let root = self.root_view.clone();
        window.defer(cx, move |window, cx| {
            let Some(host) = root
                .upgrade()
                .map(|root| root.read(cx).popover_host.clone())
            else {
                return;
            };
            host.update(cx, |host, cx| {
                host.run_menu_action_at(action, at, window, cx)
            });
        });
    }
}
