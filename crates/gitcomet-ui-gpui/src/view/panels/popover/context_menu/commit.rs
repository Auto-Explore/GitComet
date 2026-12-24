use super::super::commit_rewrite_confirm;
use super::*;
use crate::view::branch_ops::commit_actions;
use gitcomet_core::permalink;
use gitcomet_core::services::{CommitRewrite, InteractiveRebaseAction, InteractiveRebaseEntry};

type InteractiveRebaseSourceColor = (String, u8);
type MultiCherryPickPlan = (
    Vec<InteractiveRebaseEntry>,
    Vec<InteractiveRebaseSourceColor>,
);

fn multi_cherry_pick_plan(
    this: &PopoverHost,
    repo_id: RepoId,
    commit_id: &CommitId,
) -> Option<MultiCherryPickPlan> {
    let repo = this.active_repo().filter(|repo| repo.id == repo_id)?;
    let selection = &repo.history_state.multi_selection;
    if !selection.is_multi_with(commit_id) {
        return None;
    }
    let lanes = crate::view::lane_colors::BranchLaneColors::for_repo(repo);
    let style = crate::view::caches::HistoryGraphStyle::for_repo(repo, &lanes);
    let initial_color = |id: &str| {
        let tips = &style.tip_colors;
        tips.priority.assign(tips.seed(id), |_| true)
    };
    if let Some(index) = &repo.history_state.indexed.range_index {
        let mut selected: Vec<_> = selection
            .commits
            .iter()
            .filter_map(|id| index.position(id.as_ref()).map(|row| (row, id)))
            .collect();
        if selected.len() == selection.commits.len() {
            selected.sort_unstable_by_key(|(row, _)| std::cmp::Reverse(*row));
            let entries = selected
                .iter()
                .map(|(row, id)| {
                    let summary = repo
                        .history_state
                        .indexed
                        .commit(&index.snapshot, *row)
                        .map_or_else(String::new, |commit| commit.summary.to_string());
                    InteractiveRebaseEntry {
                        action: InteractiveRebaseAction::Pick,
                        commit_id: id.as_ref().to_owned(),
                        message: summary.clone(),
                        summary,
                        new_message: None,
                    }
                })
                .collect();
            let colors = selected
                .iter()
                .map(|(_, id)| (id.as_ref().to_owned(), initial_color(id.as_ref())))
                .collect();
            return Some((entries, colors));
        }
        // Never silently cherry-pick just the loaded part of a selection.
        return None;
    }
    let Loadable::Ready(page) = &repo.history_state.log else {
        return None;
    };

    let mut selected = page
        .commits
        .iter()
        .enumerate()
        .filter(|(_, commit)| selection.contains(&commit.id))
        .collect::<Vec<_>>();
    if selected.len() < 2 {
        return None;
    }

    let branches = repo.branches.ready().map_or(&[][..], |b| b.as_slice());
    let stashes = repo.stashes.ready().map_or(&[][..], |s| s.as_slice());
    let remote_branches = repo.history_remote_branches();
    // The colours of the rows the history list shows for these commits.
    let graph = crate::view::panes::history::build_history_page_graph(
        repo.history_state.history_scope,
        crate::view::lane_colors::detached_head(repo),
        repo.head_branch.ready().map(String::as_str),
        branches,
        &remote_branches,
        stashes,
        &page.commits,
        &style,
    );
    // Use reversed page order as the stable oldest-first baseline. Before the
    // editor becomes available, the repository-backed setup load follows the
    // complete graph through unselected commits and corrects any ancestry
    // inversions caused by clock skew.
    selected.reverse();

    let mut entries = Vec::with_capacity(selected.len());
    let mut source_colors = Vec::with_capacity(selected.len());
    for (page_ix, commit) in selected {
        entries.push(InteractiveRebaseEntry {
            action: InteractiveRebaseAction::Pick,
            commit_id: commit.id.as_ref().to_string(),
            summary: commit.summary.to_string(),
            // The log page only carries the subject; the state layer loads
            // the full messages right after the setup opens so a reword
            // edit does not start from a body-less seed.
            message: commit.summary.to_string(),
            new_message: None,
        });
        let color_ix = graph
            .row_for_commit_ix(page_ix)
            .map(|row| row.node_color_ix)
            .unwrap_or_else(|| initial_color(commit.id.as_ref()));
        source_colors.push((commit.id.as_ref().to_string(), color_ix));
    }

    Some((entries, source_colors))
}

fn push_up_to_entry(
    repo_id: RepoId,
    offer: crate::view::branch_ops::Offer<gitcomet_core::branch_ops::PushBranchTo>,
) -> ContextMenuItem {
    branch_op_entry(
        repo_id,
        "Push up to here",
        "icons/arrow_up.svg",
        offer.map(gitcomet_state::msg::BranchOp::Push),
    )
}

fn merge_submenu(
    repo_id: RepoId,
    commit_id: &CommitId,
    short: &str,
    current_branch: &str,
    blocker: Option<&'static str>,
) -> ContextMenuItem {
    let mut merge = Vec::new();
    for (label, shortcut, fast_forward) in [
        (
            format!("Merge {short} into {current_branch}"),
            "M",
            MergeFastForward::Allow,
        ),
        (
            format!("Merge {short} (no fast-forward) into {current_branch}"),
            "N",
            MergeFastForward::Never,
        ),
    ] {
        merge.push(ContextMenuItem::Entry {
            label: label.into(),
            icon: Some("icons/swap.svg".into()),
            shortcut: Some(shortcut.into()),
            disabled_reason: blocker.map(Into::into),
            action: Box::new(ContextMenuAction::OpenPopover {
                kind: PopoverKind::MergeCommitConfirm {
                    repo_id,
                    commit_id: commit_id.clone(),
                    fast_forward,
                },
            }),
        });
    }
    ContextMenuItem::submenu("Merge", "icons/git_merge.svg", ContextMenuModel::new(merge))
}

/// Folding or dropping this one commit. Empty for a selection of several.
fn rewrite_items(repo: &RepoState, commit_id: &CommitId) -> Vec<ContextMenuItem> {
    let selection = &repo.history_state.multi_selection;
    let Some(expected_head) = repo
        .head_commit_id()
        .filter(|_| !selection.is_multi_with(commit_id))
    else {
        return Vec::new();
    };
    [
        (
            CommitRewrite::Fold,
            "Fold into previous commit",
            "icons/arrow_down.svg",
            "F",
        ),
        (CommitRewrite::Drop, "Drop commit", "icons/trash.svg", "X"),
    ]
    .map(|(rewrite, label, icon, shortcut)| ContextMenuItem::Entry {
        label: label.into(),
        icon: Some(icon.into()),
        shortcut: Some(shortcut.into()),
        disabled_reason: commit_rewrite_confirm::disabled_reason(repo, commit_id, rewrite)
            .map(Into::into),
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::CommitRewriteConfirm {
                repo_id: repo.id,
                commit_id: commit_id.clone(),
                expected_head: expected_head.clone(),
                rewrite,
            },
        }),
    })
    .into()
}

fn commit_summary(repo: &RepoState, id: &CommitId) -> Option<String> {
    let commit = repo.loaded_commit(id)?;
    Some(format!("{} — {}", commit.author, commit.summary))
}

/// Offer remote branch names only when the menu has no local branch to copy.
fn remote_names_to_copy(
    repo: &RepoState,
    commit_id: &CommitId,
    refs: &CommitMenuRefs,
) -> Vec<String> {
    repo.history_remote_branches_iter()
        .filter(|branch| {
            branch.target == *commit_id
                && refs.admits(&HistoryMenuRef::Branch(BranchMenuTarget::remote(
                    &branch.remote,
                    &branch.name,
                )))
        })
        .map(|branch| format!("{}/{}", branch.remote, branch.name))
        .collect()
}

pub(super) fn model(
    this: &PopoverHost,
    repo_id: RepoId,
    commit_id: &CommitId,
    refs: &CommitMenuRefs,
) -> ContextMenuModel {
    model_with_header(this, repo_id, commit_id, refs, true)
}

pub(super) fn action_items(
    this: &PopoverHost,
    repo_id: RepoId,
    commit_id: &CommitId,
) -> ContextMenuModel {
    model_with_header(this, repo_id, commit_id, &CommitMenuRefs::All, false)
}

fn model_with_header(
    this: &PopoverHost,
    repo_id: RepoId,
    commit_id: &CommitId,
    refs: &CommitMenuRefs,
    include_header: bool,
) -> ContextMenuModel {
    let sha = commit_id.as_ref().to_string();
    let short: SharedString = sha.get(0..8).unwrap_or(&sha).to_string().into();

    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
    let branch_names: Vec<String> = repo
        .and_then(|r| match &r.branches {
            Loadable::Ready(branches) => Some(
                branches
                    .iter()
                    .filter(|b| {
                        b.target == *commit_id
                            && refs
                                .admits(&HistoryMenuRef::Branch(BranchMenuTarget::local(&b.name)))
                    })
                    .map(|b| b.name.clone())
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default();

    let first_branch = branch_names.first().cloned();
    let mut items = Vec::new();
    if include_header {
        let header_text: SharedString = match branch_names.as_slice() {
            [] => format!("Commit {short}").into(),
            [name] => name.clone().into(),
            names => names.join(", ").into(),
        };
        items.push(ContextMenuItem::Header(
            components::ContextMenuText::new(header_text).max_lines(2),
        ));
        if let Some(summary) = repo.and_then(|repo| commit_summary(repo, commit_id)) {
            items.push(ContextMenuItem::Label(
                components::ContextMenuText::new(summary).max_lines(4),
            ));
        }
        items.push(ContextMenuItem::Separator);
    }
    let multi_cherry_pick_plan = multi_cherry_pick_plan(this, repo_id, commit_id);
    let has_multi_cherry_pick = multi_cherry_pick_plan.is_some();
    let is_head_commit = repo
        .and_then(|repo| repo.head_commit_id())
        .is_some_and(|head| head == *commit_id);
    // Cherry-pick, revert, squash, and rebase all contend for git's single
    // sequencer slot, so any in-flight operation (or a merge waiting to be
    // concluded) disables starting every one of them, not just its own kind.
    let history_blocker = repo.and_then(history_rewrite_disabled_reason);

    // "Squash N commits" appears only when the right-clicked commit is part
    // of the active multi-selection and the whole selection passes the squash
    // criteria (contiguous linear first-parent chain, non-root base). The
    // range may end at HEAD or sit anywhere in the chain.
    let squash_plan = repo.and_then(|repo| {
        let selection = &repo.history_state.multi_selection;
        if !selection.is_multi_with(commit_id) {
            return None;
        }
        repo.history_squash_plan()
    });
    if let Some(plan) = squash_plan {
        let label = format!("Squash {} commits", plan.commit_count).into();
        items.push(ContextMenuItem::Entry {
            label,
            // The branch menu's "Squash into current" icon.
            icon: Some("icons/arrow_right.svg".into()),
            shortcut: None,
            disabled_reason: history_blocker.map(Into::into),
            action: Box::new(ContextMenuAction::SquashSelectedCommits { repo_id }),
        });
        items.push(ContextMenuItem::Separator);
    }
    if !is_head_commit && let Some((entries, source_colors)) = multi_cherry_pick_plan {
        let label = format!("Cherry-pick {} commits", entries.len()).into();
        items.push(ContextMenuItem::Entry {
            label,
            icon: Some("icons/arrow_up.svg".into()),
            shortcut: Some("P".into()),
            disabled_reason: history_blocker.map(Into::into),
            action: Box::new(ContextMenuAction::OpenInteractiveCherryPickSetup {
                repo_id,
                entries,
                source_colors,
            }),
        });
        items.push(ContextMenuItem::Separator);
    }
    items.push(ContextMenuItem::Entry {
        label: "Start file browsing".into(),
        icon: Some("icons/history.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::BrowseRepositoryAtCommit {
            repo_id,
            commit_id: commit_id.clone(),
        }),
    });
    // The file history menu embeds these actions without the header and
    // offers its own "Copy SHA" among its file entries.
    if include_header {
        items.push(ContextMenuItem::Entry {
            label: ShaKind::Commit.label().into(),
            icon: Some("icons/copy.svg".into()),
            shortcut: Some("C".into()),
            disabled_reason: None,
            action: Box::new(ShaKind::Commit.action(commit_id.clone())),
        });
        let names = if branch_names.is_empty()
            && let Some(repo) = repo
        {
            remote_names_to_copy(repo, commit_id, refs)
        } else {
            branch_names
        };
        let single = names.len() == 1;
        for name in names {
            items.push(ContextMenuItem::Entry {
                label: if single {
                    "Copy branch name".into()
                } else {
                    format!("Copy branch name {name}").into()
                },
                icon: Some("icons/copy.svg".into()),
                shortcut: None,
                disabled_reason: None,
                action: Box::new(ContextMenuAction::copy_text("Branch name", name)),
            });
        }
    }
    if let Some(permalink) = repo.and_then(|repo| match &repo.remotes {
        Loadable::Ready(remotes) => permalink::commit_permalink(remotes, &repo.ssh_config, &sha),
        _ => None,
    }) {
        items.push(ContextMenuItem::Entry {
            label: "Copy commit permalink".into(),
            icon: Some("icons/copy.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::copy_text("Commit link", permalink)),
        });
    }
    items.push(super::comparison_submenu(
        repo_id,
        repo,
        commit_id,
        &short,
        "icons/git_commit.svg",
    ));
    items.extend(super::ref_menu::entries(
        this,
        repo_id,
        gitcomet_extension_api::RefMenuTarget::Commit {
            id: commit_id.clone(),
        },
    ));
    items.push(super::export::submenu(repo_id, repo, commit_id));
    let add_tag_disabled = !this.state.git_log_settings.show_history_tags;
    items.push(ContextMenuItem::Entry {
        label: "Add tag".into(),
        icon: Some("icons/tag.svg".into()),
        shortcut: Some("T".into()),
        disabled_reason: add_tag_disabled.then_some(
            "Enable “Show tags in history view” in Global Settings > Git log to add tags.".into(),
        ),
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::CreateTagPrompt {
                repo_id,
                target: sha.clone(),
            },
        }),
    });
    items.push(ContextMenuItem::Entry {
        label: "Checkout (detached)".into(),
        icon: Some("icons/git_branch.svg".into()),
        shortcut: Some("D".into()),
        disabled_reason: None,
        action: Box::new(ContextMenuAction::CheckoutCommit {
            repo_id,
            commit_id: commit_id.clone(),
        }),
    });
    items.push(ContextMenuItem::Entry {
        label: "Create branch from this commit".into(),
        icon: Some("icons/git_branch.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::CreateBranchFromRefPrompt {
                repo_id,
                target: sha.clone(),
                source_selectable: false,
                name_prefix: String::new(),
            },
        }),
    });
    if !has_multi_cherry_pick && !is_head_commit {
        items.push(ContextMenuItem::Entry {
            label: "Cherry-pick".into(),
            icon: Some("icons/arrow_up.svg".into()),
            shortcut: Some("P".into()),
            disabled_reason: history_blocker.map(Into::into),
            action: Box::new(ContextMenuAction::CherryPickCommit {
                repo_id,
                commit_id: commit_id.clone(),
            }),
        });
    }
    items.push(ContextMenuItem::Entry {
        label: format!("Revert {short}").into(),
        icon: Some("icons/undo.svg".into()),
        shortcut: Some("R".into()),
        disabled_reason: history_blocker.map(Into::into),
        action: Box::new(ContextMenuAction::RevertCommit {
            repo_id,
            commit_id: commit_id.clone(),
        }),
    });
    let actions = repo
        .map(|repo| commit_actions(repo, commit_id))
        .unwrap_or_default();
    items.extend(actions.push.map(|offer| push_up_to_entry(repo_id, offer)));
    let current_branch = super::super::merge_commit_confirm::merge_commit_destination_label(repo);
    let mut rebase_items = Vec::new();
    if !is_head_commit {
        let target_label: SharedString = first_branch.as_deref().unwrap_or(&short).into();
        let onto_ref = first_branch.unwrap_or_else(|| sha.clone());
        let rebase = ContextMenuItem::Entry {
            label: format!("Rebase {current_branch} onto {target_label}").into(),
            icon: Some("icons/arrow_up.svg".into()),
            shortcut: Some("B".into()),
            disabled_reason: history_blocker.map(Into::into),
            action: Box::new(ContextMenuAction::OpenPopover {
                kind: PopoverKind::RebaseOntoConfirm {
                    repo_id,
                    onto: onto_ref,
                },
            }),
        };
        let irebase_label: SharedString = match actions.linear_distance {
            Some(count) => {
                let noun = if count == 1 { "child" } else { "children" };
                format!("Interactive rebase {count} {noun} of {short}").into()
            }
            None => format!("Interactive rebase {current_branch} onto {target_label}").into(),
        };
        let interactive = ContextMenuItem::Entry {
            label: irebase_label,
            icon: Some("icons/refresh.svg".into()),
            shortcut: Some("I".into()),
            disabled_reason: history_blocker.map(Into::into),
            action: Box::new(ContextMenuAction::LoadInteractiveRebaseSetup {
                repo_id,
                base: sha.clone(),
            }),
        };
        rebase_items.extend([rebase, interactive]);
    }
    // They act on the commit selected in the history, and on one commit only.
    if include_header && let Some(repo) = repo {
        rebase_items.extend(rewrite_items(repo, commit_id));
    }
    if !rebase_items.is_empty() {
        items.push(ContextMenuItem::submenu(
            "Rebase",
            "icons/arrow_up.svg",
            ContextMenuModel::new(rebase_items),
        ));
    }

    let merge_blocker = super::super::merge_commit_confirm::merge_commit_disabled_reason(
        repo,
        &this.state.large_file_settings,
    )
    .or(actions
        .in_head
        .then_some("This commit is already part of the current history."));
    items.push(merge_submenu(
        repo_id,
        commit_id,
        &short,
        &current_branch,
        merge_blocker,
    ));
    items.push(ContextMenuItem::Separator);
    items.push(super::reset_submenu(repo_id, &sha));

    ContextMenuModel::new(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_core::domain::{CommitParentIds, LogPage, RepoSpec};
    use gitcomet_state::model::{Loadable, RepoId, RepoState};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::SystemTime;

    fn repo_state() -> RepoState {
        RepoState::new_opening(
            RepoId(1),
            RepoSpec {
                workdir: PathBuf::from("/tmp/repo"),
            },
        )
    }

    fn commit(id: &str, parents: &[&str]) -> Commit {
        Commit {
            id: CommitId(id.into()),
            parent_ids: parents
                .iter()
                .map(|p| CommitId((*p).into()))
                .collect::<CommitParentIds>(),
            summary: "summary".into(),
            author: "author".into(),
            time: SystemTime::UNIX_EPOCH,
        }
    }

    fn with_log(mut repo: RepoState, head: &str, commits: Vec<Commit>) -> RepoState {
        repo.detached_head_commit = Some(CommitId(head.into()));
        repo.history_state.log = Loadable::Ready(Arc::new(LogPage {
            commits,
            next_cursor: None,
        }));
        repo
    }

    #[test]
    fn head_commit_is_its_own_ancestor() {
        let repo = with_log(repo_state(), "a", vec![commit("a", &[])]);

        assert!(commit_actions(&repo, &CommitId("a".into())).in_head);
    }

    #[test]
    fn commit_reachable_through_parent_chain_is_ancestor() {
        // c -> b -> a (HEAD is c)
        let repo = with_log(
            repo_state(),
            "c",
            vec![commit("c", &["b"]), commit("b", &["a"]), commit("a", &[])],
        );

        assert!(commit_actions(&repo, &CommitId("a".into())).in_head);
    }

    #[test]
    fn commit_on_unrelated_branch_is_not_ancestor() {
        // HEAD is b, which does not descend from the side-branch commit x
        let repo = with_log(
            repo_state(),
            "b",
            vec![commit("b", &["a"]), commit("a", &[])],
        );

        assert!(!commit_actions(&repo, &CommitId("x".into())).in_head);
    }

    #[test]
    fn no_head_commit_is_not_ancestor() {
        let repo = repo_state();

        assert!(!commit_actions(&repo, &CommitId("a".into())).in_head);
    }

    #[test]
    fn merge_entry_disabled_when_commit_is_ancestor_of_head() {
        let repo = with_log(
            repo_state(),
            "c",
            vec![commit("c", &["b"]), commit("b", &[])],
        );

        assert!(commit_actions(&repo, &CommitId("b".into())).in_head);
        assert!(!commit_actions(&repo, &CommitId("missing".into())).in_head);
    }
}
