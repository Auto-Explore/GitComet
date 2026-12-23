use super::*;
use gitcomet_core::domain::Upstream;
use gitcomet_extension_api::RefMenuTarget;
use gitcomet_state::msg::BranchOp;
use std::path::PathBuf;

pub(super) fn model(
    this: &PopoverHost,
    repo_id: RepoId,
    target: &BranchMenuTarget,
) -> ContextMenuModel {
    build_menu(this, repo_id, target, None)
}

pub(super) fn worktree_submenu(
    this: &PopoverHost,
    repo_id: RepoId,
    name: &str,
    path: &std::path::Path,
) -> ContextMenuModel {
    build_menu(this, repo_id, &BranchMenuTarget::local(name), Some(path))
}

pub(super) fn branch_entry(
    label: impl Into<SharedString>,
    icon: &'static str,
    disabled_reason: Option<SharedString>,
    action: ContextMenuAction,
) -> ContextMenuItem {
    ContextMenuItem::Entry {
        label: label.into(),
        icon: Some(icon.into()),
        shortcut: None,
        disabled_reason,
        action: Box::new(action),
    }
}

/// The branch as a revision argument, kept distinct from its display name. A
/// local branch can itself be named refs/heads/x, and a custom fetch refspec
/// can rename a remote-tracking ref. Pull and delete use the original names.
pub(super) fn revision(target: &BranchMenuTarget, tip: Option<&CommitId>) -> Option<String> {
    match target {
        BranchMenuTarget::Local { name } => Some(format!("refs/heads/{name}")),
        BranchMenuTarget::Remote { .. } => tip.map(|id| id.as_ref().to_owned()),
    }
}

fn build_menu(
    this: &PopoverHost,
    repo_id: RepoId,
    target: &BranchMenuTarget,
    parent_worktree: Option<&std::path::Path>,
) -> ContextMenuModel {
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
    let name = target.display_name();
    let tip = repo.and_then(|repo| crate::view::rows::sidebar::branch_commit_id(repo, target));
    let reference = revision(target, tip.as_ref());
    let (header, checkout) = match target {
        BranchMenuTarget::Local { name } => (
            "Local branch",
            ContextMenuAction::CheckoutBranch {
                repo_id,
                name: name.to_string(),
            },
        ),
        BranchMenuTarget::Remote { remote, branch } => (
            "Remote branch",
            ContextMenuAction::OpenPopover {
                kind: PopoverKind::CheckoutRemoteBranchPrompt {
                    repo_id,
                    remote: remote.to_string(),
                    branch: branch.to_string(),
                },
            },
        ),
    };
    let mut items = if parent_worktree.is_some() {
        vec![ContextMenuItem::Header(target.label().into())]
    } else {
        vec![
            ContextMenuItem::Header(header.into()),
            ContextMenuItem::Label(target.label().into()),
        ]
    };
    items.push(ContextMenuItem::Separator);
    items.push(branch_entry(
        "Checkout",
        "icons/git_branch.svg",
        None,
        checkout,
    ));
    // A click can outlive a prune. Never resolve a missing remote by
    // display name, which may now identify an unrelated local branch.
    if let Some(reference) = reference.as_deref() {
        items.push(branch_entry(
            "Create branch",
            "icons/plus.svg",
            None,
            ContextMenuAction::OpenPopover {
                kind: PopoverKind::CreateBranchFromRefPrompt {
                    repo_id,
                    target: reference.to_owned(),
                    source_selectable: false,
                    name_prefix: String::new(),
                },
            },
        ));
        if let Some(repo) = repo {
            items.extend(worktree_entries(
                repo,
                &this.state.repos,
                target,
                parent_worktree,
            ));
        }
    }
    if let BranchMenuTarget::Local { name } = target {
        items.push(branch_entry(
            "Rename branch",
            "icons/pencil.svg",
            None,
            ContextMenuAction::OpenPopover {
                kind: PopoverKind::RenameBranchPrompt {
                    repo_id,
                    name: name.to_string(),
                    is_current_branch: false,
                },
            },
        ));
    }
    push_view_entries(&mut items, this, repo_id, repo, target, &name, tip.as_ref());
    items.push(ContextMenuItem::Separator);
    let head = repo.and_then(|r| r.head_branch.ready()).map(String::as_str);
    let is_current = matches!(target, BranchMenuTarget::Local { name } if head == Some(name));
    let checked_out_here = is_current && !repo.is_some_and(RepoState::is_bare);
    if let (BranchMenuTarget::Local { name }, Some(repo), false) = (target, repo, checked_out_here)
    {
        items.push(branch_update_menu(repo_id, repo, name));
    }
    if !is_current {
        push_integration_entries(
            &mut items,
            this,
            repo_id,
            repo,
            target,
            &name,
            reference.as_deref(),
        );
    }
    match target {
        BranchMenuTarget::Local { name } => {
            items.extend(super::git_flow::branch_entries(repo_id, repo, name));
            items.push(branch_entry(
                "Delete branch",
                "icons/trash.svg",
                is_current
                    .then(|| "Switch to another branch before deleting the current branch.".into()),
                ContextMenuAction::DeleteBranch {
                    repo_id,
                    name: name.to_string(),
                },
            ));
        }
        BranchMenuTarget::Remote { remote, branch } => {
            push_remote_entries(&mut items, repo_id, repo, remote, branch, tip.is_some());
        }
    }
    ContextMenuModel::new(items)
}

fn push_view_entries(
    items: &mut Vec<ContextMenuItem>,
    this: &PopoverHost,
    repo_id: RepoId,
    repo: Option<&RepoState>,
    target: &BranchMenuTarget,
    name: &str,
    tip: Option<&CommitId>,
) {
    if let Some(commit_id) = tip {
        items.push(super::comparison_submenu(
            repo_id,
            repo,
            commit_id,
            name,
            "icons/git_branch.svg",
        ));
    }
    let extension_target = match target {
        BranchMenuTarget::Local { name } => RefMenuTarget::LocalBranch {
            name: name.to_string(),
        },
        BranchMenuTarget::Remote { remote, branch } => RefMenuTarget::RemoteBranch {
            remote: remote.to_string(),
            branch: branch.to_string(),
        },
    };
    items.extend(super::ref_menu::entries(this, repo_id, extension_target));
    items.push(super::focus::entry(this, repo_id, target.history_focus()));
    items.push(branch_entry(
        "Copy branch name",
        "icons/copy.svg",
        None,
        ContextMenuAction::copy_text("Branch name", name.to_owned()),
    ));
    let key = target.key();
    let pinned = this.is_sidebar_item_pinned(repo_id, &key);
    items.push(branch_entry(
        if pinned { "Unpin branch" } else { "Pin branch" },
        "icons/pin.svg",
        None,
        ContextMenuAction::ToggleSidebarPin { repo_id, key },
    ));
}

fn branch_update_menu(repo_id: RepoId, repo: &RepoState, name: &str) -> ContextMenuItem {
    use crate::view::branch_ops;
    let mut items = Vec::new();
    let mut details = FxHashMap::default();
    let upstream = repo
        .local_branch(name)
        .and_then(|local| local.configured_upstream())
        .map(|upstream| format!("{}/{}", upstream.remote, upstream.branch));
    for (label, fetch) in [
        ("Fast-forward to upstream", false),
        ("Fetch and fast-forward", true),
    ] {
        let (entry, worktree) = fast_forward_entry(repo, name, label, fetch);
        let mut detail = upstream.as_ref().map_or_else(
            || format!("No upstream for {name}"),
            |upstream| format!("{upstream} → {name}"),
        );
        if let Some(worktree) = worktree {
            detail.push_str(&format!(" · Updates {}", worktree.display()));
        }
        details.insert(items.len(), detail.into());
        items.push(entry);
    }
    let destination = upstream.map_or_else(
        || format!("Choose a destination for {name}…"),
        |remote| format!("{name} → {remote}"),
    );
    details.insert(items.len(), destination.into());
    items.push(branch_op_entry(
        repo_id,
        "Push branch",
        "icons/arrow_up.svg",
        branch_ops::push_branch(repo, name).map(BranchOp::Push),
    ));
    if let Some(local) = repo.local_branch(name) {
        items.push(ContextMenuItem::Separator);
        let label = if let Some(upstream) = local.configured_upstream() {
            let status = if local.upstream.is_some() {
                "Tracks"
            } else {
                "Missing"
            };
            details.insert(
                items.len(),
                format!("{status} {}/{}", upstream.remote, upstream.branch).into(),
            );
            "Change upstream branch"
        } else {
            "Set upstream branch"
        };
        items.push(branch_entry(
            label,
            "icons/link.svg",
            None,
            ContextMenuAction::OpenPopover {
                kind: PopoverKind::upstream_picker(repo_id, local.name.clone()),
            },
        ));
    }
    ContextMenuItem::submenu(
        format!("Update or push “{name}”"),
        "icons/refresh.svg",
        ContextMenuModel::new(items)
            .with_entry_tooltips(details.clone())
            .with_entry_details(details),
    )
}

/// The entry, and the worktree whose files change with it: the one that has
/// the branch checked out.
pub(super) fn fast_forward_entry(
    repo: &RepoState,
    name: &str,
    label: impl Into<SharedString>,
    fetch: bool,
) -> (ContextMenuItem, Option<PathBuf>) {
    let offer = crate::view::branch_ops::fast_forward(repo, name, fetch);
    let worktree = offer
        .as_ref()
        .ok()
        .and_then(|request| request.expected_worktree.clone());
    let entry = branch_op_entry(
        repo.id,
        label,
        "icons/arrow_down.svg",
        offer.map(BranchOp::FastForward),
    );
    (entry, worktree)
}

/// The three ways to merge `reference`, under the menu's own labels.
pub(super) fn merge_entries(
    repo_id: RepoId,
    reference: &str,
    [merge, no_fast_forward, squash]: [&'static str; 3],
    blocker: Option<SharedString>,
) -> [ContextMenuItem; 3] {
    let merge_ref = |fast_forward| ContextMenuAction::MergeRef {
        repo_id,
        reference: reference.to_owned(),
        fast_forward,
    };
    [
        branch_entry(
            merge,
            "icons/swap.svg",
            blocker.clone(),
            merge_ref(MergeFastForward::Allow),
        ),
        branch_entry(
            no_fast_forward,
            "icons/swap.svg",
            blocker.clone(),
            merge_ref(MergeFastForward::Never),
        ),
        branch_entry(
            squash,
            "icons/arrow_right.svg",
            blocker,
            ContextMenuAction::SquashRef {
                repo_id,
                reference: reference.to_owned(),
            },
        ),
    ]
}

/// Actions that bring the selected branch into the checked-out one.
fn push_integration_entries(
    items: &mut Vec<ContextMenuItem>,
    this: &PopoverHost,
    repo_id: RepoId,
    repo: Option<&RepoState>,
    target: &BranchMenuTarget,
    name: &str,
    reference: Option<&str>,
) {
    let (remote, branch) = target.remote_parts().unwrap_or((".", name));
    let pull_blocker = repo.map_or(Some(OPEN_REPO_REASON), |repo| {
        crate::view::BranchActions::new(repo, &this.state.large_file_settings)
            .pull_branch_unavailable()
    });
    items.push(branch_entry(
        "Pull into current",
        "icons/arrow_down.svg",
        pull_blocker.map(Into::into),
        ContextMenuAction::PullBranch {
            repo_id,
            remote: remote.to_owned(),
            branch: branch.to_owned(),
        },
    ));
    let Some(reference) = reference else { return };
    let merge_blocker = super::super::merge_commit_confirm::merge_commit_disabled_reason(
        repo,
        &this.state.large_file_settings,
    );
    let merge = merge_entries(
        repo_id,
        reference,
        [
            "Merge into current",
            "Merge into current (no fast-forward)",
            "Squash into current",
        ],
        merge_blocker.map(Into::into),
    );
    items.push(ContextMenuItem::submenu(
        "Merge",
        "icons/git_merge.svg",
        ContextMenuModel::new(merge.into()),
    ));
    let current = repo
        .and_then(|r| r.head_branch.ready())
        .map_or("HEAD", String::as_str);
    items.push(branch_entry(
        format!("Rebase {current} onto {name}"),
        "icons/arrow_up.svg",
        repo.and_then(history_rewrite_disabled_reason)
            .map(Into::into),
        ContextMenuAction::OpenPopover {
            kind: PopoverKind::RebaseOntoConfirm {
                repo_id,
                onto: reference.to_owned(),
            },
        },
    ));
}

fn push_remote_entries(
    items: &mut Vec<ContextMenuItem>,
    repo_id: RepoId,
    repo: Option<&RepoState>,
    remote: &str,
    branch: &str,
    tip_loaded: bool,
) {
    items.push(ContextMenuItem::Separator);
    items.push(branch_entry(
        "Delete remote branch",
        "icons/trash.svg",
        None,
        ContextMenuAction::OpenPopover {
            kind: PopoverKind::remote(
                repo_id,
                RemotePopoverKind::DeleteBranchConfirm {
                    remote: remote.to_owned(),
                    branch: branch.to_owned(),
                },
            ),
        },
    ));
    let current = repo.and_then(RepoState::current_local_branch);
    // Setting an upstream needs a loaded remote ref. Unlinking also works
    // when the configured upstream has been deleted.
    if let Some(current) = current {
        if let Some(upstream) = current.configured_upstream() {
            items.push(branch_entry(
                "Unlink upstream branch",
                "icons/unlink.svg",
                (upstream.remote != remote || upstream.branch != branch)
                    .then(|| "This is not the upstream of the current branch.".into()),
                ContextMenuAction::BranchOp {
                    repo_id,
                    op: Some(BranchOp::UnsetUpstream {
                        branch: current.name.clone(),
                    }),
                },
            ));
        } else if tip_loaded {
            items.push(branch_entry(
                "Set as tracking upstream",
                "icons/link.svg",
                None,
                ContextMenuAction::BranchOp {
                    repo_id,
                    op: Some(BranchOp::SetUpstream {
                        branch: current.name.clone(),
                        upstream: Upstream {
                            remote: remote.to_owned(),
                            branch: branch.to_owned(),
                        },
                    }),
                },
            ));
        }
    }
    items.push(ContextMenuItem::Separator);
    items.push(branch_entry(
        "Fetch all",
        "icons/arrow_down.svg",
        None,
        ContextMenuAction::FetchAll { repo_id },
    ));
    items.push(branch_entry(
        "Prune merged branches",
        "icons/broom.svg",
        None,
        ContextMenuAction::PruneMergedBranches { repo_id },
    ));
    items.push(branch_entry(
        "Prune local tags",
        "icons/tag.svg",
        None,
        ContextMenuAction::PruneLocalTags { repo_id },
    ));
}

/// Starts a new worktree for the branch, after opening the other worktree
/// that has it checked out, if any.
fn worktree_entries(
    repo: &RepoState,
    open_repos: &[RepoState],
    target: &BranchMenuTarget,
    parent_worktree: Option<&std::path::Path>,
) -> Vec<ContextMenuItem> {
    let repo_id = repo.id;
    let checkouts = crate::view::worktree_checkouts::WorktreeCheckouts::new(repo, open_repos);
    let source = match target {
        BranchMenuTarget::Local { name } => WorktreeSource::local(name),
        BranchMenuTarget::Remote { remote, branch } => repo
            .branches
            .ready()
            .and_then(|branches| {
                branches.iter().find(|candidate| {
                    candidate.upstream.as_ref().is_some_and(|upstream| {
                        upstream.remote == *remote && upstream.branch == *branch
                    })
                })
            })
            .map_or_else(
                || WorktreeSource::remote(remote, branch),
                |local| WorktreeSource::local(&local.name),
            ),
    };
    let (local, new_branch) = match &source {
        WorktreeSource::Revision(reference) => {
            (reference.strip_prefix("refs/heads/"), String::new())
        }
        WorktreeSource::Remote(upstream) => (None, upstream.branch.clone()),
    };
    let mut items = Vec::new();
    if let Some(path) = local.and_then(|local| checkouts.elsewhere.get(local))
        && Some(path.as_path()) != parent_worktree
    {
        items.push(ContextMenuItem::Entry {
            label: "Open worktree".into(),
            icon: Some("icons/git_worktree.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::OpenRepo { path: path.clone() }),
        });
    }
    let prefill = WorktreeAddPrefill {
        source,
        new_branch,
        open_after: true,
    };
    items.push(ContextMenuItem::Entry {
        label: "Open in new worktree".into(),
        icon: Some("icons/git_worktree.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenWorktreeAddPrompt { repo_id, prefill }),
    });
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_core::domain::{Branch, RepoSpec, Worktree};
    use std::path::PathBuf;
    use std::sync::Arc;

    fn branch(name: &str, upstream: Option<(&str, &str)>) -> Branch {
        Branch {
            name: name.to_string(),
            target: CommitId(Arc::from("1111111111111111111111111111111111111111")),
            upstream: upstream.map(|(remote, branch)| Upstream {
                remote: remote.to_string(),
                branch: branch.to_string(),
            }),
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        }
    }

    fn worktree(path: &str, branch: &str) -> Worktree {
        Worktree {
            bare: false,
            path: PathBuf::from(path),
            head: None,
            branch: Some(branch.to_string()),
            detached: false,
            last_activity: None,
            missing: false,
        }
    }

    /// `/tmp/ws/main` on `main`, with `feat/held` checked out in `/tmp/ws/held`.
    fn repo() -> RepoState {
        let mut repo = RepoState::new_opening(
            RepoId(1),
            RepoSpec {
                workdir: PathBuf::from("/tmp/ws/main"),
            },
        );
        repo.head_branch = Loadable::Ready("main".to_string());
        repo.branches = Loadable::Ready(Arc::new(vec![
            branch("main", Some(("origin", "main"))),
            branch("feat/free", None),
            branch("feat/held", Some(("origin", "held"))),
            branch("local-x", Some(("origin", "x"))),
        ]));
        repo.worktrees = Loadable::Ready(Arc::new(vec![
            worktree("/tmp/ws/main", "main"),
            worktree("/tmp/ws/held", "feat/held"),
        ]));
        repo
    }

    fn local(name: &str) -> BranchMenuTarget {
        BranchMenuTarget::local(name)
    }

    fn remote(remote: &str, branch: &str) -> BranchMenuTarget {
        BranchMenuTarget::remote(remote, branch)
    }

    /// Each entry's label, whether it is disabled, and its action.
    fn entries_of(
        repo: &RepoState,
        target: BranchMenuTarget,
    ) -> Vec<(String, bool, ContextMenuAction)> {
        worktree_entries(repo, std::slice::from_ref(repo), &target, None)
            .into_iter()
            .map(|item| match item {
                ContextMenuItem::Entry {
                    label,
                    disabled_reason,
                    action,
                    ..
                } => (label.to_string(), disabled_reason.is_some(), *action),
                _ => panic!("the worktree items are entries"),
            })
            .collect()
    }

    fn entry(target: BranchMenuTarget) -> (String, bool, ContextMenuAction) {
        let [entry] = <[_; 1]>::try_from(entries_of(&repo(), target))
            .unwrap_or_else(|_| panic!("one worktree entry"));
        entry
    }

    /// The "Open worktree" entry, then the "Open in new worktree" one.
    fn open_and_new_entries(target: BranchMenuTarget) -> [(String, bool, ContextMenuAction); 2] {
        <[_; 2]>::try_from(entries_of(&repo(), target))
            .unwrap_or_else(|_| panic!("two worktree entries"))
    }

    fn new_branch_from(source: &str) -> WorktreeAddPrefill {
        WorktreeAddPrefill {
            source: WorktreeSource::local(source),
            new_branch: String::new(),
            open_after: true,
        }
    }

    fn prefill(action: ContextMenuAction) -> WorktreeAddPrefill {
        match action {
            ContextMenuAction::OpenWorktreeAddPrompt { repo_id, prefill } => {
                assert_eq!(repo_id, RepoId(1));
                prefill
            }
            _ => panic!("expected the Add-worktree action"),
        }
    }

    #[test]
    fn a_free_local_branch_starts_a_new_branch_in_a_new_worktree() {
        let (label, disabled, action) = entry(local("feat/free"));
        assert_eq!(label, "Open in new worktree");
        assert_eq!(
            crate::view::menu_presentation::entry_presentation(
                &label,
                Some("icons/git_worktree.svg".into()),
                &action,
                false,
            )
            .1,
            gitcomet_ui_kit::components::ContextMenuTone::Success,
            "creating a worktree is green, whatever the label says"
        );
        assert!(!disabled);
        assert_eq!(prefill(action), new_branch_from("feat/free"));
    }

    #[test]
    fn the_current_branch_starts_a_new_branch_in_a_new_worktree() {
        let (label, disabled, action) = entry(local("main"));
        assert_eq!(label, "Open in new worktree");
        assert!(!disabled);
        assert_eq!(
            prefill(action),
            new_branch_from("main"),
            "git refuses to check main out a second time"
        );
    }

    #[test]
    fn the_current_branch_starts_a_new_branch_before_worktrees_load() {
        let mut repo = repo();
        repo.worktrees = Loadable::NotLoaded;
        let [(_, disabled, action)] = <[_; 1]>::try_from(entries_of(&repo, local("main")))
            .unwrap_or_else(|_| panic!("one worktree entry"));
        assert!(!disabled);
        assert_eq!(prefill(action), new_branch_from("main"));
    }

    #[test]
    fn a_branch_held_by_another_worktree_opens_it_or_starts_a_new_branch() {
        let [(open_label, _, open), (new_label, disabled, new)] =
            open_and_new_entries(local("feat/held"));
        assert_eq!(open_label, "Open worktree");
        assert!(matches!(
            open,
            ContextMenuAction::OpenRepo { path } if path == std::path::Path::new("/tmp/ws/held")
        ));
        assert_eq!(new_label, "Open in new worktree");
        assert!(!disabled);
        assert_eq!(prefill(new), new_branch_from("feat/held"));
    }

    #[test]
    fn a_remote_branch_reuses_the_local_branch_tracking_it() {
        let (_, disabled, action) = entry(remote("origin", "x"));
        assert!(!disabled);
        assert_eq!(prefill(action), new_branch_from("local-x"));
    }

    #[test]
    fn a_remote_branch_whose_tracking_branch_is_held_opens_it_or_starts_a_new_branch() {
        let [(open_label, _, open), (_, _, new)] = open_and_new_entries(remote("origin", "held"));
        assert_eq!(open_label, "Open worktree");
        assert!(matches!(
            open,
            ContextMenuAction::OpenRepo { path } if path == std::path::Path::new("/tmp/ws/held")
        ));
        assert_eq!(prefill(new), new_branch_from("feat/held"));
    }

    #[test]
    fn an_untracked_remote_branch_gets_a_new_tracking_branch() {
        let (label, disabled, action) = entry(remote("origin", "feat/new"));
        assert_eq!(label, "Open in new worktree");
        assert!(!disabled);
        assert_eq!(
            prefill(action),
            WorktreeAddPrefill {
                source: WorktreeSource::remote("origin", "feat/new"),
                new_branch: "feat/new".to_string(),
                open_after: true,
            }
        );
    }

    #[test]
    fn upstream_picker_keeps_the_menu_available_for_an_untracked_linked_branch() {
        let mut repo = repo();
        let Loadable::Ready(branches) = &mut repo.branches else {
            unreachable!()
        };
        Arc::make_mut(branches)[2].upstream = None;
        let item = branch_update_menu(RepoId(1), &repo, "feat/held");
        assert!(item.is_selectable());
        let ContextMenuItem::Submenu { menu, .. } = item else {
            panic!("expected a submenu")
        };
        let ix = menu.first_selectable().expect("an upstream can be set");
        let ContextMenuItem::Entry { label, action, .. } = &menu.items[ix] else {
            panic!("expected an upstream entry")
        };
        assert_eq!(label.as_ref(), "Set upstream branch");
        assert!(
            matches!(action.as_ref(), ContextMenuAction::OpenPopover { kind }
            if *kind == PopoverKind::upstream_picker(RepoId(1), "feat/held".into()))
        );
    }

    #[test]
    fn branch_updates_respect_tracking_state_even_in_linked_worktrees() {
        let mut repo = repo();
        if let Loadable::Ready(branches) = &mut repo.branches {
            let branches = Arc::make_mut(branches);
            branches[3].divergence = Some(gitcomet_core::domain::UpstreamDivergence {
                ahead: 1,
                behind: 1,
            });
        }
        repo.remote_branches = Loadable::Ready(Arc::new(Vec::new()));
        repo.remotes = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Remote {
            name: "origin".into(),
            url: None,
            default_branch: None,
        }]));
        let entries = |name: &str| {
            let ContextMenuItem::Submenu { label, menu, .. } =
                branch_update_menu(RepoId(1), &repo, name)
            else {
                panic!("expected a submenu")
            };
            assert_eq!(label.as_ref(), format!("Update or push “{name}”"));
            if name == "feat/held" {
                assert_eq!(
                    menu.entry_details[&1].as_ref(),
                    "origin/held → feat/held · Updates /tmp/ws/held"
                );
                assert_eq!(menu.entry_details[&2].as_ref(), "feat/held → origin/held");
                assert_eq!(menu.entry_details[&4].as_ref(), "Tracks origin/held");
            }
            menu.items
                .iter()
                .filter(|item| !matches!(item, ContextMenuItem::Separator))
                .map(|item| match item {
                    ContextMenuItem::Entry {
                        label,
                        disabled_reason,
                        action,
                        ..
                    } => (
                        label.to_string(),
                        disabled_reason.as_ref().map(|reason| reason.to_string()),
                        matches!(**action, ContextMenuAction::BranchOp { op: Some(_), .. }),
                    ),
                    _ => panic!("only entries"),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            entries("local-x"),
            [
                (
                    "Fast-forward to upstream".into(),
                    Some(gitcomet_core::branch_ops::UPSTREAM_GONE.into()),
                    false
                ),
                ("Fetch and fast-forward".into(), None, true),
                ("Push branch".into(), None, true),
                ("Change upstream branch".into(), None, false),
            ]
        );
        let held = entries("feat/held");
        assert_eq!(
            held[0].1.as_deref(),
            Some(gitcomet_core::branch_ops::UPSTREAM_GONE)
        );
        assert!(held[1].2);
        assert_eq!(held[2], ("Push branch".into(), None, true));
        let free = entries("feat/free");
        assert_eq!(
            free[1].1.as_deref(),
            Some(gitcomet_core::branch_ops::NO_UPSTREAM)
        );
        assert!(free[2].2, "a first push sets the upstream");
    }
}
