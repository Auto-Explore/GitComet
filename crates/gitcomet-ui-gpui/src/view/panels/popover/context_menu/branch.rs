use super::*;
use gitcomet_core::domain::Upstream;
use gitcomet_extension_api::RefMenuTarget;

pub(super) fn model(
    this: &PopoverHost,
    repo_id: RepoId,
    target: &BranchMenuTarget,
) -> ContextMenuModel {
    ContextMenuModel::new(items(this, repo_id, target))
}

fn branch_entry(
    label: impl Into<SharedString>,
    icon: &'static str,
    disabled: bool,
    action: ContextMenuAction,
) -> ContextMenuItem {
    ContextMenuItem::Entry {
        label: label.into(),
        icon: Some(icon.into()),
        shortcut: None,
        disabled,
        action: Box::new(action),
    }
}

/// A worktree with an attached branch appends this same menu, including the
/// branch's comparison, extension and history-focus actions.
pub(super) fn items(
    this: &PopoverHost,
    repo_id: RepoId,
    target: &BranchMenuTarget,
) -> Vec<ContextMenuItem> {
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
    let name = target.display_name();
    let tip = repo.and_then(|repo| crate::view::rows::sidebar::branch_commit_id(repo, target));
    // A custom fetch refspec can rename a remote-tracking ref. Local operations
    // use its loaded tip, while pull and delete use the original remote and branch.
    let reference = match target {
        BranchMenuTarget::Local { .. } => Some(name.as_str()),
        BranchMenuTarget::Remote { .. } => tip.as_ref().map(CommitId::as_ref),
    };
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
    let mut items = vec![
        ContextMenuItem::Header(header.into()),
        ContextMenuItem::Label(target.label().into()),
        ContextMenuItem::Separator,
        branch_entry("Checkout", "icons/git_branch.svg", false, checkout),
    ];
    // A click can outlive a prune. Never resolve a missing remote by
    // display name, which may now identify an unrelated local branch.
    if let Some(reference) = reference {
        items.push(branch_entry(
            "Create branch",
            "icons/plus.svg",
            false,
            ContextMenuAction::OpenPopover {
                kind: PopoverKind::CreateBranchFromRefPrompt {
                    repo_id,
                    // Creating a branch resolves its start as a revision.
                    // A short name could select a same-named tag first.
                    target: match target {
                        BranchMenuTarget::Local { name } => format!("refs/heads/{name}"),
                        BranchMenuTarget::Remote { .. } => reference.to_owned(),
                    },
                    source_selectable: false,
                    name_prefix: String::new(),
                },
            },
        ));
        if let Some(repo) = repo {
            items.extend(worktree_entries(repo, &this.state.repos, target));
        }
    }
    if let BranchMenuTarget::Local { name } = target {
        items.push(branch_entry(
            "Rename branch",
            "icons/pencil.svg",
            false,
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
    if !is_current {
        push_integration_entries(&mut items, this, repo_id, repo, target, &name, reference);
    }
    match target {
        BranchMenuTarget::Local { name } => items.push(branch_entry(
            "Delete branch",
            "icons/trash.svg",
            is_current,
            ContextMenuAction::DeleteBranch {
                repo_id,
                name: name.to_string(),
            },
        )),
        BranchMenuTarget::Remote { remote, branch } => {
            push_remote_entries(&mut items, repo_id, repo, remote, branch, tip.is_some());
        }
    }
    items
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
        items.push(branch_entry(
            format!("Mark {name} for comparison"),
            "icons/git_branch.svg",
            false,
            ContextMenuAction::MarkForComparison {
                repo_id,
                commit_id: commit_id.clone(),
                label: name.to_owned(),
            },
        ));
        items.push(branch_entry(
            "Compare with working tree",
            "icons/open_external.svg",
            false,
            ContextMenuAction::CompareWithWorkingTree {
                repo_id,
                commit_id: commit_id.clone(),
                label: name.to_owned(),
            },
        ));
        let mark = repo.and_then(|repo| repo.navigation.comparison_mark.as_ref());
        items.extend(super::marked_comparison_entries(
            repo_id,
            commit_id,
            name,
            mark.map(|mark| (&mark.commit_id, mark.label.as_str())),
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
        false,
        ContextMenuAction::CopyText {
            text: name.to_owned(),
        },
    ));
    let key = target.key();
    let pinned = this.is_sidebar_item_pinned(repo_id, &key);
    items.push(branch_entry(
        if pinned { "Unpin branch" } else { "Pin branch" },
        "icons/pin.svg",
        false,
        ContextMenuAction::ToggleSidebarPin { repo_id, key },
    ));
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
    items.push(branch_entry(
        "Pull into current",
        "icons/arrow_down.svg",
        false,
        ContextMenuAction::PullBranch {
            repo_id,
            remote: remote.to_owned(),
            branch: branch.to_owned(),
        },
    ));
    let Some(reference) = reference else { return };
    let merge_disabled = !super::super::merge_commit_confirm::merge_commit_is_allowed(
        repo,
        &this.state.large_file_settings,
    );
    for (label, fast_forward) in [
        ("Merge into current", MergeFastForward::Allow),
        (
            "Merge into current (no fast-forward)",
            MergeFastForward::Never,
        ),
    ] {
        items.push(branch_entry(
            label,
            "icons/swap.svg",
            merge_disabled,
            ContextMenuAction::MergeRef {
                repo_id,
                reference: reference.to_owned(),
                fast_forward,
            },
        ));
    }
    items.push(branch_entry(
        "Squash into current",
        "icons/arrow_right.svg",
        merge_disabled,
        ContextMenuAction::SquashRef {
            repo_id,
            reference: reference.to_owned(),
        },
    ));
    let current = repo
        .and_then(|r| r.head_branch.ready())
        .map_or("HEAD", String::as_str);
    items.push(branch_entry(
        format!("Rebase {current} onto {name}"),
        "icons/arrow_up.svg",
        repo.is_some_and(|r| r.history_rewrite_busy()),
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
        "Delete remote branch…",
        "icons/trash.svg",
        false,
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
        if let Some(upstream) = &current.upstream {
            items.push(branch_entry(
                "Unlink upstream branch",
                "icons/unlink.svg",
                upstream.remote != remote || upstream.branch != branch,
                ContextMenuAction::UnsetUpstreamBranch {
                    repo_id,
                    branch: current.name.clone(),
                },
            ));
        } else if tip_loaded {
            items.push(branch_entry(
                "Set as tracking upstream",
                "icons/link.svg",
                false,
                ContextMenuAction::SetUpstreamBranch {
                    repo_id,
                    branch: current.name.clone(),
                    upstream: Upstream {
                        remote: remote.to_owned(),
                        branch: branch.to_owned(),
                    },
                },
            ));
        }
    }
    items.push(ContextMenuItem::Separator);
    items.push(branch_entry(
        "Fetch all",
        "icons/arrow_down.svg",
        false,
        ContextMenuAction::FetchAll { repo_id },
    ));
    items.push(branch_entry(
        "Prune merged branches",
        "icons/broom.svg",
        false,
        ContextMenuAction::PruneMergedBranches { repo_id },
    ));
    items.push(branch_entry(
        "Prune local tags",
        "icons/tag.svg",
        false,
        ContextMenuAction::PruneLocalTags { repo_id },
    ));
}

/// What a new worktree for the branch starts from.
enum WorktreeStart<'a> {
    /// A local branch: checked out as-is, or the start of a new branch when
    /// it is checked out somewhere already.
    Local(String),
    /// A remote branch no local branch tracks yet.
    Track { remote: &'a str, branch: &'a str },
}

/// Starts a new worktree for the branch, after opening the other worktree
/// that has it checked out, if any.
fn worktree_entries(
    repo: &RepoState,
    open_repos: &[RepoState],
    target: &BranchMenuTarget,
) -> Vec<ContextMenuItem> {
    let repo_id = repo.id;
    let checkouts = crate::view::worktree_checkouts::WorktreeCheckouts::new(repo, open_repos);
    let start = match target {
        BranchMenuTarget::Local { name } => WorktreeStart::Local(name.to_string()),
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
            .map_or(WorktreeStart::Track { remote, branch }, |local| {
                WorktreeStart::Local(local.name.clone())
            }),
    };
    let local = match &start {
        WorktreeStart::Local(local) => Some(local.as_str()),
        WorktreeStart::Track { .. } => None,
    };
    let mut items = Vec::new();
    if let Some(path) = local.and_then(|local| checkouts.elsewhere.get(local).cloned()) {
        items.push(ContextMenuItem::Entry {
            label: "Open worktree".into(),
            icon: Some("icons/git_worktree.svg".into()),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::OpenRepo { path }),
        });
    }
    // Git checks a branch out in one worktree only.
    let checked_out = local.is_some_and(|local| checkouts.checked_out_at(repo, local).is_some());
    let prefill = match start {
        WorktreeStart::Local(local) => WorktreeAddPrefill {
            source: local,
            create_branch: checked_out,
            new_branch: String::new(),
            open_after: true,
        },
        WorktreeStart::Track { remote, branch } => WorktreeAddPrefill {
            source: format!("{remote}/{branch}"),
            create_branch: true,
            new_branch: branch.to_string(),
            open_after: true,
        },
    };
    items.push(ContextMenuItem::Entry {
        label: "Open in new worktree".into(),
        icon: Some("icons/git_worktree.svg".into()),
        shortcut: None,
        disabled: false,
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
        worktree_entries(repo, std::slice::from_ref(repo), &target)
            .into_iter()
            .map(|item| match item {
                ContextMenuItem::Entry {
                    label,
                    disabled,
                    action,
                    ..
                } => (label.to_string(), disabled, *action),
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

    /// A new branch off `source`, named after the new folder.
    fn new_branch_from(source: &str) -> WorktreeAddPrefill {
        WorktreeAddPrefill {
            source: source.to_string(),
            create_branch: true,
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
    fn a_free_local_branch_is_checked_out_in_a_new_worktree() {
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
        assert_eq!(
            prefill(action),
            WorktreeAddPrefill {
                source: "feat/free".to_string(),
                create_branch: false,
                new_branch: String::new(),
                open_after: true,
            }
        );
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
        let prefill = prefill(action);
        assert_eq!(prefill.source, "local-x");
        assert!(!prefill.create_branch);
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
                source: "origin/feat/new".to_string(),
                create_branch: true,
                new_branch: "feat/new".to_string(),
                open_after: true,
            }
        );
    }
}
