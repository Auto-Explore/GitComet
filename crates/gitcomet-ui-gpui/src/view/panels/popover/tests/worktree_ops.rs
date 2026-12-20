//! The worktree menu's update, compare and lock entries, and the update
//! dialog's strategy choice.

use crate::view::panels::tests::{app_state_with_repo, opening_repo_state};
use crate::view::panels::{ContextMenuItem, ContextMenuModel};
use crate::view::test_support::{TestBackend, push_test_state, redraw};
use crate::view::{GitCometView, PopoverKind, WorktreePopoverKind};
use gitcomet_core::domain::{CommitId, Worktree};
use gitcomet_core::worktree_update::{WorktreeUpdatePreview, WorktreeUpdateStrategy};
use gitcomet_state::model::{Loadable, RepoId, RepoState};
use gitcomet_state::store::AppStore;
use gitcomet_state::worktree_ops::UpdatePreviewState;
use gpui::px;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const REPO: RepoId = RepoId(4713);
const MAIN: &str = "/tmp/ops/main";
const FEATURE: &str = "/tmp/ops/feature";

fn worktree(path: &str, branch: &str) -> Worktree {
    Worktree {
        bare: false,
        path: PathBuf::from(path),
        head: Some(CommitId("a".repeat(40).into())),
        branch: Some(branch.to_owned()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }
}

fn repo(edit: impl FnOnce(&mut Vec<Worktree>)) -> RepoState {
    let mut repo = opening_repo_state(REPO, Path::new(MAIN));
    repo.head_branch = Loadable::Ready("main".to_owned());
    let mut worktrees = vec![worktree(MAIN, "main"), worktree(FEATURE, "feature")];
    edit(&mut worktrees);
    repo.worktrees = Loadable::Ready(Arc::new(worktrees));
    repo
}

fn open_view(
    cx: &mut gpui::TestAppContext,
    repo: RepoState,
) -> (gpui::Entity<GitCometView>, &mut gpui::VisualTestContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        GitCometView::new(store, events, None, window, cx)
    });
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(repo, REPO), cx);
        });
        let _ = window.draw(app);
    });
    (view, cx)
}

fn menu(cx: &mut gpui::TestAppContext, repo: RepoState, path: &str) -> ContextMenuModel {
    let (view, cx) = open_view(cx, repo);
    let kind = PopoverKind::worktree(
        REPO,
        WorktreePopoverKind::Menu {
            path: PathBuf::from(path),
            branch: None,
        },
    );
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host
                .update(cx, |host, cx| host.context_menu_model(&kind, cx))
        })
        .expect("a worktree menu")
    })
}

fn reason(model: &ContextMenuModel, label: &str) -> Option<Option<String>> {
    model.items.iter().find_map(|item| match item {
        ContextMenuItem::Entry {
            label: entry,
            disabled_reason,
            ..
        } if entry.as_ref() == label => Some(disabled_reason.as_ref().map(ToString::to_string)),
        _ => None,
    })
}

#[gpui::test]
fn a_linked_worktree_menu_offers_update_compare_and_lock(cx: &mut gpui::TestAppContext) {
    let model = menu(cx, repo(|_| {}), FEATURE);
    for label in [
        "Update from main worktree",
        "Compare with main worktree",
        "Lock worktree",
        "Remove worktree",
    ] {
        assert_eq!(reason(&model, label), Some(None), "{label}");
    }
    assert_eq!(reason(&model, "Unlock worktree"), None);
}

#[gpui::test]
fn a_locked_worktree_offers_unlock_and_refuses_removal(cx: &mut gpui::TestAppContext) {
    let model = menu(
        cx,
        repo(|worktrees| worktrees[1].locked = Some("on a USB drive".into())),
        FEATURE,
    );
    assert_eq!(reason(&model, "Unlock worktree"), Some(None));
    assert_eq!(reason(&model, "Lock worktree"), None);
    assert_eq!(
        reason(&model, "Remove worktree"),
        Some(Some(super::super::worktree_ops::UNLOCK_FIRST.to_owned()))
    );
}

#[gpui::test]
fn update_says_why_it_cannot_run(cx: &mut gpui::TestAppContext) {
    let main = menu(cx, repo(|_| {}), MAIN);
    assert_eq!(
        reason(&main, "Update from main worktree"),
        None,
        "not on the main worktree"
    );
    assert_eq!(reason(&main, "Lock worktree"), None);

    let detached_main = menu(cx, repo(|worktrees| worktrees[0].branch = None), FEATURE);
    assert_eq!(
        reason(&detached_main, "Update from main worktree"),
        Some(Some(
            "The main worktree has no branch checked out.".to_owned()
        ))
    );
    assert_eq!(reason(&detached_main, "Lock worktree"), Some(None));
}

fn preview(ahead: usize, has_upstream: bool) -> WorktreeUpdatePreview {
    WorktreeUpdatePreview {
        path: PathBuf::from(FEATURE),
        head: CommitId("a".repeat(40).into()),
        branch: Some("feature".into()),
        base: CommitId("b".repeat(40).into()),
        base_branch: "main".into(),
        ahead,
        behind: 3,
        incoming: Vec::new(),
        dirty_files: 1,
        has_upstream,
        blocker: None,
    }
}

#[gpui::test]
fn the_update_dialog_preselects_the_recommended_strategy(cx: &mut gpui::TestAppContext) {
    for (ahead, has_upstream, expected) in [
        (0, false, WorktreeUpdateStrategy::FastForward),
        (2, false, WorktreeUpdateStrategy::Rebase),
        (2, true, WorktreeUpdateStrategy::Merge),
    ] {
        let (view, cx) = open_view(cx, repo(|_| {}));
        let kind = PopoverKind::worktree(
            REPO,
            WorktreePopoverKind::Update {
                path: PathBuf::from(FEATURE),
            },
        );
        cx.update(|window, app| {
            view.update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.open_popover_at(kind, gpui::point(px(120.0), px(72.0)), window, cx);
                });
                let mut repo = repo(|_| {});
                repo.worktree_ops.preview =
                    Some(UpdatePreviewState::ready(preview(ahead, has_upstream)));
                push_test_state(this, app_state_with_repo(repo, REPO), cx);
            });
        });
        redraw(cx);
        assert!(cx.debug_bounds("worktree_update_dialog").is_some());
        assert!(cx.debug_bounds("worktree_update_autostash").is_some());
        let (strategy, autostash) = cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .worktree_ops
                .strategy
                .zip(Some(
                    view.read(app).popover_host.read(app).worktree_ops.autostash,
                ))
                .unwrap()
        });
        assert_eq!(strategy, expected, "ahead {ahead}, upstream {has_upstream}");
        assert!(autostash, "stashing starts checked");
    }
}
