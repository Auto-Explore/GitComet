//! The menu a branch opens when it is dropped on another.
use super::branch::{branch_entry, fast_forward_entry, merge_entries, revision};
use super::{ContextMenuAction, ContextMenuItem, ContextMenuModel};
use super::{history_rewrite_disabled_reason, merge_commit_confirm};
use crate::view::branch_drop::{BranchDrop, Offers};
use crate::view::mod_helpers::{PopoverKind, REPOSITORY_LOADING_REASON};
use crate::view::rows::sidebar::{branch_commit_id, branch_rows::worktree_folder_name};
use crate::view::worktree_checkouts::WorktreeCheckouts;
use gitcomet_state::model::{AppState, RepoId, RepoState};
use gpui::SharedString;
use rustc_hash::FxHashMap;

/// Why an entry that works on the checked-out branch cannot run for `name`.
enum Blocked {
    Now(&'static str),
    Elsewhere(std::path::PathBuf),
    NotCheckedOut,
}

fn blocked(
    repo: &RepoState,
    open_repos: &[RepoState],
    name: &str,
    unavailable: Option<&'static str>,
) -> Option<Blocked> {
    let Some(head) = repo.head_branch.ready() else {
        return Some(Blocked::Now(REPOSITORY_LOADING_REASON));
    };
    if let Some(reason) = unavailable {
        return Some(Blocked::Now(reason));
    }
    if head == name {
        return None;
    }
    let mut checkouts = WorktreeCheckouts::new(repo, open_repos);
    Some(
        checkouts
            .elsewhere
            .remove(name)
            .map_or(Blocked::NotCheckedOut, Blocked::Elsewhere),
    )
}

impl Blocked {
    fn reason(&self, name: &str) -> SharedString {
        match self {
            Self::Now(reason) => (*reason).into(),
            Self::Elsewhere(_) => format!("{name} is checked out in another worktree.").into(),
            Self::NotCheckedOut => format!("Check out {name} first.").into(),
        }
    }

    /// The entry that does what the reason asks for.
    fn step(self, repo_id: RepoId, name: &str) -> Option<ContextMenuItem> {
        match self {
            Self::Now(_) => None,
            Self::Elsewhere(path) => Some(branch_entry(
                "Open worktree",
                "icons/git_worktree.svg",
                None,
                ContextMenuAction::OpenRepo { path },
            )),
            Self::NotCheckedOut => Some(branch_entry(
                format!("Checkout {name}"),
                "icons/git_branch.svg",
                None,
                ContextMenuAction::CheckoutBranch {
                    repo_id,
                    name: name.to_owned(),
                },
            )),
        }
    }
}

pub(super) fn model(state: &AppState, drop: &BranchDrop) -> ContextMenuModel {
    let BranchDrop {
        repo_id,
        source,
        target,
    } = drop;
    let mut items = vec![
        ContextMenuItem::Header(source.label().into()),
        ContextMenuItem::Label(format!("→ {}", target.label()).into()),
        ContextMenuItem::Separator,
    ];
    let Some(repo) = state.repos.iter().find(|repo| repo.id == *repo_id) else {
        return ContextMenuModel::new(items);
    };
    let offers = Offers::new(repo, source, target);
    let mut details = FxHashMap::default();
    let mut tooltips = FxHashMap::default();
    let mut step = None;
    if let Some(name) = offers.merge
        && let Some(reference) = revision(source, branch_commit_id(repo, source).as_ref())
    {
        let blocked = blocked(
            repo,
            &state.repos,
            name,
            merge_commit_confirm::merge_commit_disabled_reason(
                Some(repo),
                &state.large_file_settings,
            ),
        );
        items.extend(merge_entries(
            *repo_id,
            &reference,
            ["Merge", "Merge (no fast-forward)", "Squash"],
            blocked.as_ref().map(|blocked| blocked.reason(name)),
        ));
        step = blocked.and_then(|blocked| blocked.step(*repo_id, name));
    }
    if let Some(name) = offers.rebase
        && let Some(onto) = revision(target, branch_commit_id(repo, target).as_ref())
    {
        let blocked = blocked(
            repo,
            &state.repos,
            name,
            history_rewrite_disabled_reason(repo),
        );
        items.push(branch_entry(
            format!("Rebase {name} onto {}", target.label()),
            "icons/arrow_up.svg",
            blocked.as_ref().map(|blocked| blocked.reason(name)),
            ContextMenuAction::OpenPopover {
                kind: PopoverKind::RebaseOntoConfirm {
                    repo_id: *repo_id,
                    onto,
                },
            },
        ));
        if offers.merge.is_none() {
            step = blocked.and_then(|blocked| blocked.step(*repo_id, name));
        }
    }
    if let Some(name) = offers.fast_forward {
        let label = format!("Fast-forward {name} to {}", source.label());
        let (entry, worktree) = fast_forward_entry(repo, name, label, false);
        if let Some(worktree) = worktree {
            let updates = |folder: &dyn std::fmt::Display| format!("Updates the files in {folder}");
            let folder = worktree_folder_name(&worktree);
            details.insert(items.len(), updates(&folder).into());
            tooltips.insert(items.len(), updates(&worktree.display()).into());
        }
        items.push(entry);
    }
    if let Some(step) = step.filter(|_| !repo.is_bare()) {
        items.push(ContextMenuItem::Separator);
        items.push(step);
    }
    ContextMenuModel::new(items)
        .with_entry_tooltips(tooltips)
        .with_entry_details(details)
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;
    use crate::view::branch_drop;
    use gitcomet_core::domain::{Branch, Remote, RemoteBranch, RepoSpec, Upstream, Worktree};
    use std::path::PathBuf;

    fn id(digit: char) -> CommitId {
        CommitId(digit.to_string().repeat(40).into())
    }

    fn local(name: &str, tip: char, upstream: Option<&str>) -> Branch {
        Branch {
            name: name.into(),
            target: id(tip),
            upstream: upstream.map(|branch| Upstream {
                remote: "origin".into(),
                branch: branch.into(),
            }),
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        }
    }

    fn worktree(path: &str, branch: &str) -> Worktree {
        Worktree {
            bare: false,
            path: path.into(),
            head: None,
            branch: Some(branch.into()),
            detached: false,
            last_activity: None,
            missing: false,
        }
    }

    /// `main` is checked out here and `held` in `/w/held`; `free` is not
    /// checked out. Each tracks the remote branch of its name.
    fn state() -> AppState {
        let mut repo = RepoState::new_opening(
            RepoId(1),
            RepoSpec {
                workdir: "/w/main".into(),
            },
        );
        repo.head_branch = Loadable::Ready("main".into());
        repo.branches = Loadable::Ready(Arc::new(vec![
            local("main", '1', Some("main")),
            local("free", '2', Some("free")),
            local("held", '3', Some("held")),
        ]));
        repo.remotes = Loadable::Ready(Arc::new(vec![Remote {
            name: "origin".into(),
            url: None,
            default_branch: None,
        }]));
        let remote = |name: &str, tip| RemoteBranch {
            remote: "origin".into(),
            name: name.into(),
            target: id(tip),
        };
        repo.remote_branches = Loadable::Ready(Arc::new(vec![
            remote("main", 'a'),
            remote("free", 'b'),
            remote("held", 'c'),
        ]));
        repo.worktrees = Loadable::Ready(Arc::new(vec![
            worktree("/w/main", "main"),
            worktree("/w/held", "held"),
        ]));
        AppState {
            active_repo: Some(RepoId(1)),
            repos: vec![repo],
            ..AppState::test_default()
        }
    }

    fn branch(name: &str) -> BranchMenuTarget {
        match name.strip_prefix("origin/") {
            Some(branch) => BranchMenuTarget::remote("origin", branch.to_owned()),
            None => BranchMenuTarget::local(name.to_owned()),
        }
    }

    fn drop_menu(state: &AppState, source: &str, target: &str) -> ContextMenuModel {
        let drop = BranchDrop {
            repo_id: RepoId(1),
            source: branch(source),
            target: branch(target),
        };
        model(state, &drop)
    }

    type Entry = (String, Option<String>, ContextMenuAction);

    fn entries(menu: &ContextMenuModel) -> Vec<Entry> {
        let entry = |item: &ContextMenuItem| match item {
            ContextMenuItem::Entry {
                label,
                disabled_reason,
                action,
                ..
            } => Some((
                label.to_string(),
                disabled_reason.as_ref().map(ToString::to_string),
                (**action).clone(),
            )),
            _ => None,
        };
        menu.items.iter().filter_map(entry).collect()
    }

    #[track_caller]
    fn assert_entries(state: &AppState, source: &str, target: &str, expected: Vec<Entry>) {
        let menu = entries(&drop_menu(state, source, target));
        let words = |entries: &[Entry]| -> Vec<_> {
            entries
                .iter()
                .map(|(label, reason, _)| (label.clone(), reason.clone()))
                .collect()
        };
        assert_eq!(words(&menu), words(&expected), "{source} on {target}");
        assert!(menu == expected, "{source} on {target} runs something else");
    }

    fn merges(reference: &str, reason: Option<&str>) -> Vec<Entry> {
        let reason = reason.map(str::to_owned);
        let merge = |fast_forward| ContextMenuAction::MergeRef {
            repo_id: RepoId(1),
            reference: reference.into(),
            fast_forward,
        };
        let squash = ContextMenuAction::SquashRef {
            repo_id: RepoId(1),
            reference: reference.into(),
        };
        vec![
            (
                "Merge".into(),
                reason.clone(),
                merge(MergeFastForward::Allow),
            ),
            (
                "Merge (no fast-forward)".into(),
                reason.clone(),
                merge(MergeFastForward::Never),
            ),
            ("Squash".into(), reason, squash),
        ]
    }

    fn rebase(label: &str, onto: &str, reason: Option<&str>) -> Entry {
        let kind = PopoverKind::RebaseOntoConfirm {
            repo_id: RepoId(1),
            onto: onto.into(),
        };
        (
            label.into(),
            reason.map(str::to_owned),
            ContextMenuAction::OpenPopover { kind },
        )
    }

    fn checkout(name: &str) -> Entry {
        let action = ContextMenuAction::CheckoutBranch {
            repo_id: RepoId(1),
            name: name.into(),
        };
        (format!("Checkout {name}"), None, action)
    }

    fn open_held() -> Entry {
        let action = ContextMenuAction::OpenRepo {
            path: "/w/held".into(),
        };
        ("Open worktree".into(), None, action)
    }

    fn fast_forward(name: &str, digits: (char, char), worktree: Option<&str>) -> Entry {
        let request = gitcomet_core::branch_ops::FastForwardBranch {
            branch: name.into(),
            expected_tip: id(digits.0),
            expected_worktree: worktree.map(PathBuf::from),
            upstream: Upstream {
                remote: "origin".into(),
                branch: name.into(),
            },
            fetch: false,
        };
        let action = ContextMenuAction::BranchOp {
            repo_id: RepoId(1),
            op: Some(gitcomet_state::msg::BranchOp::FastForward(request)),
        };
        (
            format!("Fast-forward {name} to origin/{name}"),
            None,
            action,
        )
    }

    /// The dragged branch goes into, or onto, the one it lands on.
    #[test]
    fn each_pair_offers_what_it_can_have() {
        let state = state();
        let onto = |target: &str| format!("refs/heads/{target}");
        let with = |mut entries: Vec<Entry>, more: Vec<Entry>| {
            entries.extend(more);
            entries
        };

        let first = Some("Check out free first.");
        assert_entries(
            &state,
            "free",
            "main",
            with(
                merges(&onto("free"), None),
                vec![rebase("Rebase free onto main", &onto("main"), first)],
            ),
        );
        assert_entries(
            &state,
            "main",
            "free",
            with(
                merges(&onto("main"), first),
                vec![
                    rebase("Rebase main onto free", &onto("free"), None),
                    checkout("free"),
                ],
            ),
        );
        let elsewhere = Some("held is checked out in another worktree.");
        assert_entries(
            &state,
            "free",
            "held",
            with(
                merges(&onto("free"), elsewhere),
                vec![
                    rebase("Rebase free onto held", &onto("held"), first),
                    open_held(),
                ],
            ),
        );
        assert_entries(
            &state,
            "origin/free",
            "free",
            with(
                merges(&"b".repeat(40), first),
                vec![fast_forward("free", ('2', 'b'), None), checkout("free")],
            ),
        );
        assert_entries(
            &state,
            "origin/held",
            "held",
            with(
                merges(&"c".repeat(40), elsewhere),
                vec![
                    fast_forward("held", ('3', 'c'), Some("/w/held")),
                    open_held(),
                ],
            ),
        );
        // Its own upstream is merged, or pulled from the toolbar.
        assert_entries(&state, "origin/main", "main", merges(&"a".repeat(40), None));
        assert_entries(
            &state,
            "main",
            "origin/free",
            vec![rebase(
                "Rebase main onto origin/free",
                &"b".repeat(40),
                None,
            )],
        );
        assert_entries(
            &state,
            "held",
            "origin/free",
            vec![
                rebase("Rebase held onto origin/free", &"b".repeat(40), elsewhere),
                open_held(),
            ],
        );
        for (source, target) in [
            ("main", "main"),
            ("origin/main", "origin/free"),
            ("gone", "main"),
            ("main", "origin/gone"),
        ] {
            let repo = &state.repos[0];
            assert!(
                !branch_drop::accepts(repo, &branch(source), &branch(target)),
                "{source} on {target}"
            );
            assert_entries(&state, source, target, vec![]);
        }
    }

    #[test]
    fn the_heading_names_both_branches_on_their_own_lines() {
        let menu = drop_menu(&state(), "origin/free", "free");
        assert!(
            menu.items[..2]
                == [
                    ContextMenuItem::Header("origin/free".into()),
                    ContextMenuItem::Label("→ free".into()),
                ]
        );
    }

    #[test]
    fn a_fast_forward_says_which_folder_it_updates() {
        let details = |name: &str| -> Vec<SharedString> {
            let menu = drop_menu(&state(), &format!("origin/{name}"), name);
            menu.entry_details.values().cloned().collect()
        };
        assert_eq!(details("held"), ["Updates the files in held"]);
        assert_eq!(details("free"), Vec::<SharedString>::new());
        let menu = drop_menu(&state(), "origin/held", "held");
        let tooltips: Vec<_> = menu.entry_tooltips.values().cloned().collect();
        assert_eq!(tooltips, ["Updates the files in /w/held"]);
    }

    #[test]
    fn a_fast_forward_that_cannot_run_says_why() {
        let divergence =
            |ahead, behind| gitcomet_core::domain::UpstreamDivergence { ahead, behind };
        for (divergence, reason) in [
            (divergence(0, 2), None),
            (
                divergence(1, 0),
                Some("Already up to date with the upstream."),
            ),
            (divergence(1, 1), Some(gitcomet_core::branch_ops::DIVERGED)),
        ] {
            let mut state = state();
            let Loadable::Ready(branches) = &mut state.repos[0].branches else {
                unreachable!()
            };
            Arc::make_mut(branches)[1].divergence = Some(divergence);
            let entries = entries(&drop_menu(&state, "origin/free", "free"));
            let (_, shown, _) = entries
                .iter()
                .find(|(label, ..)| label == "Fast-forward free to origin/free")
                .unwrap();
            assert_eq!(shown.as_deref(), reason, "{divergence:?}");
        }
    }

    /// Checking out another branch would not help while these hold.
    #[test]
    fn a_repository_that_is_loading_or_busy_offers_no_step() {
        let mut loading = state();
        loading.repos[0].head_branch = Loadable::Loading;
        // Nor may a fast-forward take the current branch for another one.
        for (label, shown, _) in entries(&drop_menu(&loading, "origin/main", "main")) {
            assert_eq!(shown.as_deref(), Some(REPOSITORY_LOADING_REASON), "{label}");
        }
        let mut rebasing = state();
        rebasing.repos[0].head_branch = Loadable::Ready("HEAD".into());
        rebasing.repos[0].rebase_in_progress = Loadable::Ready(true);
        let mut running = state();
        running.repos[0].local_actions_in_flight = 1;
        for (state, reason) in [
            (loading, REPOSITORY_LOADING_REASON),
            (rebasing, "Finish or abort the current Git operation first."),
            (running, "Wait for the current Git operation to finish."),
        ] {
            for (source, target) in [("free", "main"), ("main", "free"), ("free", "held")] {
                let entries = entries(&drop_menu(&state, source, target));
                assert_eq!(entries.len(), 4, "{reason}");
                for (label, shown, _) in entries {
                    assert_eq!(shown.as_deref(), Some(reason), "{label}");
                }
            }
        }
    }

    #[test]
    fn a_drop_always_leaves_something_to_choose() {
        let state = state();
        let names = [
            "main",
            "free",
            "held",
            "origin/main",
            "origin/free",
            "origin/held",
        ];
        let mut accepted = 0;
        for source in names {
            for target in names {
                if !branch_drop::accepts(&state.repos[0], &branch(source), &branch(target)) {
                    continue;
                }
                accepted += 1;
                let entries = entries(&drop_menu(&state, source, target));
                assert!(
                    entries.iter().any(|(_, reason, _)| reason.is_none()),
                    "{source} on {target}"
                );
            }
        }
        // Every pair but a branch with itself and two remote branches.
        assert_eq!(accepted, 6 * 6 - 6 - 3 * 2);
    }
}
