//! A sidebar row's details buttons run what the row's menu runs.

use super::*;
use crate::view::branch_sidebar::{BranchMenuTarget, BranchSidebarRow};
use crate::view::sidebar_details::{DetailLine, item_details};
use gitcomet_core::domain::{
    Branch, RemoteBranch, RepoSpec, StashEntry, Submodule, SubmoduleStatus, Upstream, Worktree,
};

const WORKDIR: &str = "/tmp/details-menu-repo";

/// A row, its menu, and each details button (or `copy`) beside the label of
/// the menu entry that runs the same command.
type Case = (
    BranchSidebarRow,
    PopoverKind,
    Vec<(&'static str, &'static str)>,
);

fn state() -> Arc<AppState> {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: WORKDIR.into(),
        },
    );
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.head_branch = Loadable::Ready("main".into());
    let branch = |name: &str| Branch {
        name: name.into(),
        target: CommitId("a".into()),
        upstream: Some(Upstream {
            remote: "origin".into(),
            branch: name.into(),
        }),
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    };
    repo.branches = Loadable::Ready(Arc::new(vec![
        branch("main"),
        branch("feat"),
        branch("lone"),
    ]));
    repo.remote_branches = Loadable::Ready(Arc::new(vec![RemoteBranch {
        remote: "origin".into(),
        name: "feat".into(),
        target: CommitId("a".into()),
    }]));
    let worktree = |path: &str, branch: Option<&str>, missing| Worktree {
        bare: false,
        path: path.into(),
        head: None,
        branch: branch.map(Into::into),
        detached: branch.is_none(),
        last_activity: None,
        missing,
    };
    repo.worktrees = Loadable::Ready(Arc::new(vec![
        worktree(WORKDIR, Some("main"), false),
        worktree("/tmp/wt-feat", Some("feat"), false),
        worktree("/tmp/wt-gone", None, true),
    ]));
    repo.stashes = Loadable::Ready(Arc::new(vec![StashEntry {
        index: 0,
        id: CommitId("5a5".into()),
        message: "On main: wip".into(),
        created_at: None,
    }]));
    let submodule = |path: &str, status, checked_out: Option<&str>| Submodule {
        path: path.into(),
        recorded_head: CommitId("1111".into()),
        checked_out_head: checked_out.map(|id| CommitId(id.into())),
        status,
        branch: None,
        url: None,
    };
    repo.submodules = Loadable::Ready(Arc::new(vec![
        submodule("vendor/unloaded", SubmoduleStatus::NotInitialized, None),
        submodule("vendor/moved", SubmoduleStatus::HeadMismatch, Some("2222")),
    ]));
    Arc::new(AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    })
}

fn branch_row(target: BranchMenuTarget, is_head: bool) -> BranchSidebarRow {
    BranchSidebarRow::Branch {
        name: target.display_name().into(),
        section: target.section(),
        target,
        depth: 0,
        muted: false,
        divergence_ahead: None,
        divergence_behind: None,
        upstream: Default::default(),
        is_head,
        is_upstream: false,
        committed_at: None,
    }
}

fn submodule_row(
    path: &str,
    status: SubmoduleStatus,
    checked_out: Option<&str>,
) -> BranchSidebarRow {
    BranchSidebarRow::SubmoduleItem {
        path: path.into(),
        status,
        recorded_head: CommitId("1111".into()),
        checked_out_head: checked_out.map(|id| CommitId(id.into())),
        branch: None,
    }
}

#[gpui::test]
fn worktree_menu_includes_the_attached_branch_actions(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo_id = RepoId(1);
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            crate::view::test_support::push_test_state(view, state(), cx);
            view.popover_host.update(cx, |host, cx| {
                for branch in [Some("feat"), Some("main"), None] {
                    let kind = PopoverKind::worktree(
                        repo_id,
                        WorktreePopoverKind::Menu {
                            path: "/tmp/wt-feat".into(),
                            branch: branch.map(str::to_owned),
                        },
                    );
                    let combined = host.context_menu_model(&kind, cx).unwrap();
                    let labels = combined.entry_labels();
                    assert!(labels.contains(&"Open in new tab"));
                    assert!(labels.contains(&"Remove worktree"));
                    let Some(name) = branch else {
                        assert!(!labels.contains(&"Checkout"));
                        assert!(!labels.contains(&"Copy branch name"));
                        continue;
                    };
                    let local = host
                        .context_menu_model(
                            &PopoverKind::BranchMenu {
                                repo_id,
                                target: BranchMenuTarget::local(name),
                            },
                            cx,
                        )
                        .unwrap();
                    for entry in &local.items {
                        if let ContextMenuItem::Entry { label, .. } = entry {
                            assert!(combined.items.contains(entry), "{name}: {label}");
                        }
                    }
                }
            });
        })
    });
}

#[gpui::test]
fn every_details_button_runs_the_action_its_rows_menu_entry_runs(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let state = state();
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            crate::view::test_support::push_test_state(view, state.clone(), cx)
        })
    });
    let repo_id = RepoId(1);
    let repo = &state.repos[0];
    let worktree_menu = |path: &str, branch: Option<&str>| {
        PopoverKind::worktree(
            repo_id,
            WorktreePopoverKind::Menu {
                path: path.into(),
                branch: branch.map(Into::into),
            },
        )
    };
    let submodule_menu = |path: &str| {
        PopoverKind::submodule(repo_id, SubmodulePopoverKind::Menu { path: path.into() })
    };
    // Each row, its menu, and each details button or copy beside the entry
    // that menu runs the same command from.
    let cases: Vec<Case> = vec![
        (
            BranchSidebarRow::WorktreeItem {
                path: "/tmp/wt-feat".into(),
                branch: Some("feat".into()),
                detached: false,
                is_active: false,
            },
            worktree_menu("/tmp/wt-feat", Some("feat")),
            vec![("Open in new tab", "Open in new tab")],
        ),
        (
            BranchSidebarRow::WorktreeItem {
                path: "/tmp/wt-gone".into(),
                branch: None,
                detached: true,
                is_active: false,
            },
            worktree_menu("/tmp/wt-gone", None),
            vec![("Remove worktree…", "Remove worktree")],
        ),
        (
            branch_row(BranchMenuTarget::local("lone"), false),
            PopoverKind::BranchMenu {
                repo_id,
                target: BranchMenuTarget::local("lone"),
            },
            vec![("Checkout", "Checkout")],
        ),
        (
            branch_row(BranchMenuTarget::local("feat"), false),
            PopoverKind::BranchMenu {
                repo_id,
                target: BranchMenuTarget::local("feat"),
            },
            vec![("Open worktree", "Open worktree")],
        ),
        (
            branch_row(BranchMenuTarget::remote("origin", "feat"), false),
            PopoverKind::BranchMenu {
                repo_id,
                target: BranchMenuTarget::remote("origin", "feat"),
            },
            vec![("Checkout…", "Checkout")],
        ),
        (
            BranchSidebarRow::StashItem {
                key: crate::view::branch_sidebar::StashRowKey {
                    id: CommitId("5a5".into()),
                    message: "On main: wip".into(),
                    created_at: None,
                    older_copies: 0,
                },
                index: 0,
                title: "wip".into(),
                branch: Some("main".into()),
            },
            PopoverKind::StashMenu {
                repo_id,
                index: 0,
                message: "On main: wip".into(),
            },
            vec![
                ("Apply", "Apply stash"),
                ("Pop", "Pop stash"),
                ("copy", "Copy stash SHA"),
            ],
        ),
        (
            submodule_row("vendor/unloaded", SubmoduleStatus::NotInitialized, None),
            submodule_menu("vendor/unloaded"),
            vec![("Load", "Load submodule"), ("copy", "Copy recorded SHA")],
        ),
        (
            submodule_row("vendor/moved", SubmoduleStatus::HeadMismatch, Some("2222")),
            submodule_menu("vendor/moved"),
            vec![
                ("Open", "Open submodule"),
                ("Use recorded", "Check out recorded commit"),
                ("copy", "Copy recorded SHA"),
            ],
        ),
    ];
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.popover_host.update(cx, |host, cx| {
                for (row, menu, pairs) in &cases {
                    let model = host
                        .context_menu_model(menu, cx)
                        .expect("the row has a menu");
                    let entry = |label: &str| {
                        model
                            .items
                            .iter()
                            .find_map(|item| match item {
                                ContextMenuItem::Entry {
                                    label: entry,
                                    action,
                                    disabled: false,
                                    ..
                                } if entry.as_ref() == label => Some((**action).clone()),
                                _ => None,
                            })
                            .unwrap_or_else(|| panic!("no enabled {label:?} in {row:?}'s menu"))
                    };
                    let checkouts = crate::view::worktree_checkouts::WorktreeCheckouts::new(
                        repo,
                        std::slice::from_ref(repo),
                    );
                    let worktree =
                        crate::view::sidebar_details::WorktreeFacts::for_row(repo, &checkouts, row);
                    let lines = item_details(repo, row, worktree.as_ref(), &checkouts)
                        .expect("the row has details");
                    for (button, menu_label) in pairs {
                        let action = if *button == "copy" {
                            lines
                                .iter()
                                .find_map(DetailLine::copy_action)
                                .map(|action| action.menu_action(repo_id))
                        } else {
                            lines.iter().find_map(|line| match line {
                                DetailLine::Actions(actions) => actions
                                    .iter()
                                    .find(|action| action.label() == *button)
                                    .map(|action| {
                                        assert_eq!(
                                            action.menu_label(),
                                            *menu_label,
                                            "{button:?}'s tooltip names its menu entry"
                                        );
                                        action.menu_action(repo_id)
                                    }),
                                _ => None,
                            })
                        }
                        .unwrap_or_else(|| panic!("no {button:?} in {row:?}'s details"));
                        assert!(
                            action == entry(menu_label),
                            "{button:?} of {row:?} runs another command than {menu_label:?}"
                        );
                    }
                }
            })
        })
    });
}
