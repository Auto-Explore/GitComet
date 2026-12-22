use super::*;

/// The whole focus rule for a sidebar worktree click, in one table.
#[test]
fn a_worktree_click_focuses_its_changes_or_the_commit_it_sits_on() {
    let head = CommitId("head-sha".into());

    // This tab's own changes are the pinned row at the top of the log.
    assert_eq!(
        worktree_reveal_target(true, true, Some(false), Some(head.clone())),
        WorktreeRevealTarget::WorkingTreeSummaryRow
    );
    assert_eq!(
        worktree_reveal_target(true, false, Some(false), Some(head.clone())),
        WorktreeRevealTarget::Commit {
            head: head.clone(),
            fallback_scope: Some(LogScope::FullReachable),
        }
    );
    // A linked worktree's changes live in a row of their own.
    assert_eq!(
        worktree_reveal_target(false, false, Some(true), Some(head.clone())),
        WorktreeRevealTarget::WorktreeRow {
            head: head.clone(),
            fallback_scope: Some(LogScope::AllBranches),
        }
    );
    // Clean linked worktree: its branch may sit outside the current scope.
    assert_eq!(
        worktree_reveal_target(false, false, Some(false), Some(head.clone())),
        WorktreeRevealTarget::Commit {
            head: head.clone(),
            fallback_scope: Some(LogScope::AllBranches),
        }
    );
}

/// The first scan has not replied when a repo opens, and "no answer yet" is
/// not the answer that the worktree is clean. Aiming at the commit on an
/// unknown fixes the reveal against a row set that is about to grow.
#[test]
fn an_unscanned_worktree_is_revealed_as_a_row_not_as_its_commit() {
    let head = CommitId("head-sha".into());
    assert_eq!(
        worktree_reveal_target(false, false, None, Some(head.clone())),
        WorktreeRevealTarget::WorktreeRow {
            head,
            fallback_scope: Some(LogScope::AllBranches),
        }
    );
}

/// The current worktree's own changes never appear as a linked-worktree row,
/// so a dirty *other* worktree must not divert this tab's click.
#[test]
fn the_current_worktree_ignores_other_worktrees_dirt() {
    let head = CommitId("head-sha".into());
    assert_eq!(
        worktree_reveal_target(true, true, Some(true), Some(head)),
        WorktreeRevealTarget::WorkingTreeSummaryRow
    );
}

#[test]
fn a_clean_worktree_with_no_resolvable_head_focuses_nothing() {
    assert_eq!(
        worktree_reveal_target(false, false, Some(false), None),
        WorktreeRevealTarget::Nothing
    );
    // Even a dirty one: its row is anchored by that same HEAD.
    assert_eq!(
        worktree_reveal_target(false, false, Some(true), None),
        WorktreeRevealTarget::Nothing
    );
}

#[test]
fn only_tips_in_the_walk_allow_removing_an_author_filter() {
    use gitcomet_core::domain::{HistoryFocus, HistoryFocusSet, StashEntry};
    let mut repo = RepoState::new_opening(
        RepoId(7),
        RepoSpec {
            workdir: "/tmp/author-filter".into(),
        },
    );
    repo.head_branch = Loadable::Ready("main".into());
    repo.branches = Loadable::Ready(Arc::new(vec![
        branch("main", "head"),
        branch("topic", "local"),
    ]));
    repo.remote_branches = Loadable::Ready(Arc::new(vec![RemoteBranch {
        remote: "origin".into(),
        name: "topic".into(),
        target: CommitId("remote".into()),
    }]));
    repo.stashes = Loadable::Ready(Arc::new(vec![StashEntry {
        index: 0,
        id: CommitId("stash".into()),
        message: "wip".into(),
        created_at: None,
    }]));
    let known = |repo: &RepoState, id: &str| {
        PendingHistoryReveal {
            repo_id: repo.id,
            commit_id: CommitId(id.into()),
            fallback_scope: Some(LogScope::AllBranches),
            hidden_by: None,
            target: HistoryRevealTarget::Commit,
            store_request: None,
        }
        .is_known_log_tip(repo)
    };
    repo.history_state.history_scope = LogScope::FirstParent;
    assert!(known(&repo, "head"));
    assert!(!known(&repo, "local"));
    repo.history_state.history_scope = LogScope::AllBranches;
    for id in ["head", "local", "remote", "stash"] {
        assert!(known(&repo, id));
    }
    assert!(!known(&repo, "unknown"));
    repo.history_state.hidden_refs = gitcomet_core::services::HistoryRefFilter::excluding([
        "refs/heads/topic",
        "refs/remotes/origin",
        "refs/stash",
    ]);
    for id in ["local", "remote", "stash"] {
        assert!(!known(&repo, id));
    }
    repo.history_state.history_focus =
        HistoryFocusSet::from_iter([HistoryFocus::local_branch("topic")]);
    assert!(!known(&repo, "head"));
}

#[test]
fn history_default_selection_uses_dirty_changes_then_head() {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/history-default-selection"),
        },
    );
    repo.head_branch = Loadable::Ready("feature".to_string());
    repo.branches = Loadable::Ready(Arc::new(vec![branch("feature", "feature-tip")]));

    repo.worktree_status = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::FileStatus {
        path: "a.txt".into(),
        kind: gitcomet_core::domain::FileStatusKind::Modified,
        conflict: None,
        submodule: None,
    }]));
    assert_eq!(
        history_primary_selection(&repo),
        Some(HistoryPrimarySelection::WorkingTree),
        "a dirty workspace should select its uncommitted row"
    );
    repo.worktree_status = Loadable::Ready(Arc::new(Vec::new()));
    let clean_selection = history_primary_selection(&repo);
    assert_eq!(
        clean_selection,
        Some(HistoryPrimarySelection::Commit(CommitId(
            "feature-tip".into()
        ))),
        "a clean workspace should select its active HEAD"
    );
    assert!(matches!(
        clean_selection,
        Some(HistoryPrimarySelection::Commit(_))
    ));
    assert_eq!(
        peek_history_selected_list_index(
            None,
            repo.id,
            1,
            1,
            LogScope::AllBranches,
            &HistoryListPlan::new(false, Vec::new()),
            clean_selection.as_ref(),
            &HistoryVisibleIndices::all(2),
            &[
                commit("feature-tip", &["base"], "feature tip"),
                commit("base", &[], "base"),
            ],
        ),
        Some(0),
        "keyboard navigation should start at the implicit HEAD row"
    );

    repo.history_state.selected_commit = Some(CommitId("older".into()));
    assert_eq!(
        history_primary_selection(&repo),
        Some(HistoryPrimarySelection::Commit(CommitId("older".into()))),
        "an explicit selection made in the active tab should win"
    );

    repo.history_state.worktree_selection = Some(PathBuf::from("/tmp/linked"));
    assert_eq!(
        history_primary_selection(&repo),
        Some(HistoryPrimarySelection::Worktree(PathBuf::from(
            "/tmp/linked"
        ))),
        "a linked-worktree row selection should remain distinct from HEAD"
    );
}

/// Selecting a worktree row also leaves the commit selection empty, which is
/// the state the working-tree row uses to decide it is selected. Claiming
/// index 0 here is what made both rows light up at once.
#[test]
fn a_selected_worktree_row_does_not_claim_the_working_tree_row() {
    let plan = HistoryListPlan::new(true, Vec::new());
    let commits = vec![commit("aaa", &[], "tip")];
    let visible = HistoryVisibleIndices::all(1);

    let working_tree = peek_history_selected_list_index(
        None,
        RepoId(1),
        1,
        1,
        LogScope::AllBranches,
        &plan,
        Some(&HistoryPrimarySelection::WorkingTree),
        &visible,
        &commits,
    );
    assert_eq!(
        working_tree,
        Some(0),
        "with nothing else selected the working-tree row owns index 0"
    );

    let worktree = peek_history_selected_list_index(
        None,
        RepoId(1),
        1,
        1,
        LogScope::AllBranches,
        &plan,
        Some(&HistoryPrimarySelection::Worktree(PathBuf::from(
            "/tmp/linked",
        ))),
        &visible,
        &commits,
    );
    assert_eq!(
        worktree, None,
        "a selected worktree row must not report the working-tree row's index"
    );
}

#[test]
fn resolve_history_selected_list_index_populates_cache_for_commit_selection() {
    let commits = vec![
        commit("a", &["p0"], "a"),
        commit("b", &["a"], "b"),
        commit("c", &["b"], "c"),
    ];
    let selected = CommitId("c".into());
    let mut cache = None;

    let list_ix = resolve_history_selected_list_index(
        &mut cache,
        RepoId(7),
        11,
        13,
        LogScope::AllBranches,
        &HistoryListPlan::new(true, Vec::new()),
        Some(&HistoryPrimarySelection::Commit(selected.clone())),
        &HistoryVisibleIndices::Filtered(vec![0, 2].into()),
        &commits,
    );

    assert_eq!(list_ix, Some(2));
    assert_eq!(
        cache,
        Some(HistorySelectedListIndexCache {
            repo_id: RepoId(7),
            log_rev: 11,
            stashes_rev: 13,
            history_scope: LogScope::AllBranches,
            show_working_tree_summary_row: true,
            plan_fingerprint: HistoryListPlan::new(true, Vec::new()).fingerprint(),
            selected_commit: Some(selected),
            list_ix: 2,
        })
    );
}

#[test]
fn resolve_history_selected_list_index_reuses_matching_cache() {
    let selected = CommitId("cached".into());
    let mut cache = Some(HistorySelectedListIndexCache {
        repo_id: RepoId(3),
        log_rev: 21,
        stashes_rev: 34,
        history_scope: LogScope::CurrentBranch,
        show_working_tree_summary_row: false,
        plan_fingerprint: HistoryListPlan::new(false, Vec::new()).fingerprint(),
        selected_commit: Some(selected.clone()),
        list_ix: 5,
    });

    let list_ix = resolve_history_selected_list_index(
        &mut cache,
        RepoId(3),
        21,
        34,
        LogScope::CurrentBranch,
        &HistoryListPlan::new(false, Vec::new()),
        Some(&HistoryPrimarySelection::Commit(selected.clone())),
        &HistoryVisibleIndices::all(0),
        &[],
    );

    assert_eq!(list_ix, Some(5));
}

#[test]
fn pending_history_reveal_visible_target_scrolls_and_clears() {
    let commits = vec![
        commit("a", &["p0"], "a"),
        commit("b", &["a"], "b"),
        commit("c", &["b"], "c"),
    ];
    let pending = PendingHistoryReveal {
        repo_id: RepoId(7),
        commit_id: CommitId("c".into()),
        fallback_scope: Some(LogScope::AllBranches),
        hidden_by: None,
        target: HistoryRevealTarget::Commit,
        store_request: None,
    };

    let decision = decide_pending_history_reveal(
        &pending,
        Some(RepoId(7)),
        Some(LogScope::CurrentBranch),
        None,
        11,
        13,
        false,
        Some(&log_page(commits, None)),
        Some(false),
        true,
        Some(&HistoryVisibleIndices::Filtered(vec![0, 2].into())),
        &HistoryListPlan::new(true, Vec::new()),
        None,
        false,
    );

    assert_eq!(
        decision,
        PendingHistoryRevealDecision {
            clear_focus: false,
            set_scope: None,
            select_commit: Some(CommitId("c".into())),
            scroll_to_list_ix: Some(2),
            load_more: false,
            clear_pending: true,
            not_found: false,
        }
    );
}

#[test]
fn pending_history_reveal_missing_target_requests_load_more() {
    let commits = vec![commit("a", &["p0"], "a"), commit("b", &["a"], "b")];
    let pending = PendingHistoryReveal {
        repo_id: RepoId(7),
        commit_id: CommitId("c".into()),
        fallback_scope: Some(LogScope::AllBranches),
        hidden_by: None,
        target: HistoryRevealTarget::Commit,
        store_request: None,
    };

    let decision = decide_pending_history_reveal(
        &pending,
        Some(RepoId(7)),
        Some(LogScope::CurrentBranch),
        None,
        11,
        13,
        false,
        Some(&log_page(commits, Some("b"))),
        Some(true),
        true,
        Some(&HistoryVisibleIndices::all(2)),
        &HistoryListPlan::new(false, Vec::new()),
        None,
        false,
    );

    assert_eq!(
        decision,
        PendingHistoryRevealDecision {
            clear_focus: false,
            set_scope: None,
            // Selecting is `Msg::RevealCommit`'s job; a target that has not
            // been paged in yet is nobody's cue to touch the selection.
            select_commit: None,
            scroll_to_list_ix: None,
            load_more: true,
            clear_pending: false,
            not_found: false,
        }
    );
}

#[test]
fn pending_history_reveal_switches_to_fallback_scope_after_exhausting_current_mode() {
    let commits = vec![commit("a", &["p0"], "a"), commit("b", &["a"], "b")];
    let pending = PendingHistoryReveal {
        repo_id: RepoId(7),
        commit_id: CommitId("c".into()),
        fallback_scope: Some(LogScope::AllBranches),
        hidden_by: None,
        target: HistoryRevealTarget::Commit,
        store_request: None,
    };

    let decision = decide_pending_history_reveal(
        &pending,
        Some(RepoId(7)),
        Some(LogScope::CurrentBranch),
        None,
        11,
        13,
        false,
        Some(&log_page(commits, None)),
        Some(false),
        true,
        Some(&HistoryVisibleIndices::all(2)),
        &HistoryListPlan::new(false, Vec::new()),
        None,
        false,
    );

    assert_eq!(
        decision,
        PendingHistoryRevealDecision {
            clear_focus: false,
            set_scope: Some(LogScope::AllBranches),
            select_commit: None,
            scroll_to_list_ix: None,
            load_more: false,
            clear_pending: false,
            not_found: false,
        }
    );
}

#[test]
fn pending_history_reveal_missing_target_with_exhausted_history_and_no_fallback_clears() {
    let commits = vec![commit("a", &["p0"], "a"), commit("b", &["a"], "b")];
    let pending = PendingHistoryReveal {
        repo_id: RepoId(7),
        commit_id: CommitId("c".into()),
        fallback_scope: None,
        hidden_by: None,
        target: HistoryRevealTarget::Commit,
        store_request: None,
    };

    let decision = decide_pending_history_reveal(
        &pending,
        Some(RepoId(7)),
        Some(LogScope::CurrentBranch),
        None,
        11,
        13,
        false,
        Some(&log_page(commits, None)),
        Some(false),
        true,
        Some(&HistoryVisibleIndices::all(2)),
        &HistoryListPlan::new(false, Vec::new()),
        None,
        false,
    );

    assert_eq!(
        decision,
        PendingHistoryRevealDecision {
            clear_focus: false,
            set_scope: None,
            select_commit: None,
            scroll_to_list_ix: None,
            load_more: false,
            clear_pending: true,
            not_found: true,
        }
    );
}

#[test]
fn pending_history_reveal_already_selected_commit_still_scrolls() {
    let commits = vec![commit("a", &["p0"], "a"), commit("b", &["a"], "b")];
    let selected = CommitId("b".into());
    let pending = PendingHistoryReveal {
        repo_id: RepoId(7),
        commit_id: selected.clone(),
        fallback_scope: None,
        hidden_by: None,
        target: HistoryRevealTarget::Commit,
        store_request: None,
    };

    let decision = decide_pending_history_reveal(
        &pending,
        Some(RepoId(7)),
        Some(LogScope::CurrentBranch),
        Some(&selected),
        21,
        34,
        false,
        Some(&log_page(commits, None)),
        Some(false),
        true,
        Some(&HistoryVisibleIndices::all(2)),
        &HistoryListPlan::new(false, Vec::new()),
        None,
        false,
    );

    assert_eq!(
        decision,
        PendingHistoryRevealDecision {
            clear_focus: false,
            set_scope: None,
            select_commit: None,
            scroll_to_list_ix: Some(1),
            load_more: false,
            clear_pending: true,
            not_found: false,
        }
    );
}

#[test]
fn pending_history_reveal_unique_abbreviated_commit_scrolls_and_selects_full_id() {
    let full = "abcdef0123456789abcdef0123456789abcdef01";
    let other = "1234567890abcdef1234567890abcdef12345678";
    let commits = vec![
        commit(other, &["p0"], "other"),
        commit(full, &[other], "target"),
    ];
    let pending = PendingHistoryReveal {
        repo_id: RepoId(7),
        commit_id: CommitId(full[..8].into()),
        fallback_scope: Some(LogScope::AllBranches),
        hidden_by: None,
        target: HistoryRevealTarget::Commit,
        store_request: None,
    };

    let decision = decide_pending_history_reveal(
        &pending,
        Some(RepoId(7)),
        Some(LogScope::CurrentBranch),
        None,
        21,
        34,
        false,
        Some(&log_page(commits, None)),
        Some(false),
        true,
        Some(&HistoryVisibleIndices::all(2)),
        &HistoryListPlan::new(false, Vec::new()),
        None,
        false,
    );

    assert_eq!(
        decision,
        PendingHistoryRevealDecision {
            clear_focus: false,
            set_scope: None,
            select_commit: Some(CommitId(full.into())),
            scroll_to_list_ix: Some(1),
            load_more: false,
            clear_pending: true,
            not_found: false,
        }
    );
}

/// An abbreviation used to force loading the *entire* history before it
/// could be trusted as unambiguous. `Msg::RevealCommit` settles ambiguity
/// against the object database instead, so a visible match is taken at once
/// even with pages left to load.
#[test]
fn pending_history_reveal_abbreviated_commit_takes_a_visible_match_with_pages_left() {
    let full = "abcdef0123456789abcdef0123456789abcdef01";
    let other = "1234567890abcdef1234567890abcdef12345678";
    let commits = vec![
        commit(other, &["p0"], "other"),
        commit(full, &[other], "target"),
    ];
    let pending = PendingHistoryReveal {
        repo_id: RepoId(7),
        commit_id: CommitId(full[..8].into()),
        fallback_scope: Some(LogScope::AllBranches),
        hidden_by: None,
        target: HistoryRevealTarget::Commit,
        store_request: None,
    };

    let decision = decide_pending_history_reveal(
        &pending,
        Some(RepoId(7)),
        Some(LogScope::CurrentBranch),
        None,
        21,
        34,
        false,
        Some(&log_page(commits, Some("next"))),
        Some(true),
        true,
        Some(&HistoryVisibleIndices::all(2)),
        &HistoryListPlan::new(false, Vec::new()),
        None,
        false,
    );

    assert_eq!(
        decision,
        PendingHistoryRevealDecision {
            clear_focus: false,
            set_scope: None,
            select_commit: Some(CommitId(full.into())),
            scroll_to_list_ix: Some(1),
            load_more: false,
            clear_pending: true,
            not_found: false,
        }
    );
}

#[test]
fn pending_history_reveal_abbreviated_commit_waits_for_display_page_before_selecting() {
    let pending = PendingHistoryReveal {
        repo_id: RepoId(7),
        commit_id: CommitId("abcdef01".into()),
        fallback_scope: Some(LogScope::AllBranches),
        hidden_by: None,
        target: HistoryRevealTarget::Commit,
        store_request: None,
    };

    let decision = decide_pending_history_reveal(
        &pending,
        Some(RepoId(7)),
        Some(LogScope::CurrentBranch),
        None,
        21,
        34,
        false,
        None,
        None,
        true,
        None,
        &HistoryListPlan::new(false, Vec::new()),
        None,
        false,
    );

    assert_eq!(
        decision,
        PendingHistoryRevealDecision {
            clear_focus: false,
            set_scope: None,
            select_commit: None,
            scroll_to_list_ix: None,
            load_more: false,
            clear_pending: false,
            not_found: false,
        }
    );
}

#[test]
fn pending_history_reveal_abbreviated_commit_waits_for_matching_cache_before_selecting() {
    let full = "abcdef0123456789abcdef0123456789abcdef01";
    let commits = vec![commit(full, &["p0"], "target")];
    let pending = PendingHistoryReveal {
        repo_id: RepoId(7),
        commit_id: CommitId(full[..8].into()),
        fallback_scope: Some(LogScope::AllBranches),
        hidden_by: None,
        target: HistoryRevealTarget::Commit,
        store_request: None,
    };

    let decision = decide_pending_history_reveal(
        &pending,
        Some(RepoId(7)),
        Some(LogScope::CurrentBranch),
        None,
        21,
        34,
        false,
        Some(&log_page(commits, None)),
        Some(false),
        false,
        Some(&HistoryVisibleIndices::all(1)),
        &HistoryListPlan::new(false, Vec::new()),
        None,
        false,
    );

    assert_eq!(
        decision,
        PendingHistoryRevealDecision {
            clear_focus: false,
            set_scope: None,
            select_commit: None,
            scroll_to_list_ix: None,
            load_more: false,
            clear_pending: false,
            not_found: false,
        }
    );
}

#[test]
fn pending_history_reveal_uppercase_abbreviated_commit_scrolls_and_selects_full_id() {
    let full = "abcdef0123456789abcdef0123456789abcdef01";
    let other = "1234567890abcdef1234567890abcdef12345678";
    let commits = vec![
        commit(other, &["p0"], "other"),
        commit(full, &[other], "target"),
    ];
    let pending = PendingHistoryReveal {
        repo_id: RepoId(7),
        commit_id: CommitId(full[..8].to_ascii_uppercase().into()),
        fallback_scope: Some(LogScope::AllBranches),
        hidden_by: None,
        target: HistoryRevealTarget::Commit,
        store_request: None,
    };

    let decision = decide_pending_history_reveal(
        &pending,
        Some(RepoId(7)),
        Some(LogScope::CurrentBranch),
        None,
        21,
        34,
        false,
        Some(&log_page(commits, None)),
        Some(false),
        true,
        Some(&HistoryVisibleIndices::all(2)),
        &HistoryListPlan::new(false, Vec::new()),
        None,
        false,
    );

    assert_eq!(
        decision,
        PendingHistoryRevealDecision {
            clear_focus: false,
            set_scope: None,
            select_commit: Some(CommitId(full.into())),
            scroll_to_list_ix: Some(1),
            load_more: false,
            clear_pending: true,
            not_found: false,
        }
    );
}

#[test]
fn pending_history_reveal_ambiguous_abbreviated_commit_clears_without_selecting() {
    let first = "abcdef0123456789abcdef0123456789abcdef01";
    let second = "abcdef0123456789abcdef0123456789abcdef02";
    let commits = vec![
        commit(first, &["p0"], "first"),
        commit(second, &["p0"], "second"),
    ];
    let pending = PendingHistoryReveal {
        repo_id: RepoId(7),
        commit_id: CommitId(first[..8].into()),
        fallback_scope: Some(LogScope::AllBranches),
        hidden_by: None,
        target: HistoryRevealTarget::Commit,
        store_request: None,
    };

    let decision = decide_pending_history_reveal(
        &pending,
        Some(RepoId(7)),
        Some(LogScope::CurrentBranch),
        None,
        21,
        34,
        false,
        Some(&log_page(commits, None)),
        Some(false),
        true,
        Some(&HistoryVisibleIndices::all(2)),
        &HistoryListPlan::new(false, Vec::new()),
        None,
        false,
    );

    assert_eq!(
        decision,
        PendingHistoryRevealDecision {
            clear_focus: false,
            set_scope: None,
            select_commit: None,
            scroll_to_list_ix: None,
            load_more: false,
            clear_pending: true,
            not_found: false,
        }
    );
}

#[test]
fn display_log_page_uses_retained_page_while_loading() {
    let mut repo = RepoState::new_opening(
        RepoId(9),
        RepoSpec {
            workdir: "/tmp/repo".into(),
        },
    );
    let page = Arc::new(log_page(vec![commit("a", &[], "a")], None));
    repo.history_state.log = Loadable::Loading;
    repo.history_state.retained_log_while_loading = Some(Arc::clone(&page));

    let display = HistoryView::display_log_page_for_repo(&repo)
        .expect("retained log should remain available while loading");
    assert!(Arc::ptr_eq(&display, &page));
}

#[test]
fn pending_history_reveal_clears_a_focus_that_hides_the_commit() {
    let pending = PendingHistoryReveal {
        repo_id: RepoId(7),
        commit_id: CommitId("cccccccccccccccccccccccccccccccccccccccc".into()),
        fallback_scope: Some(LogScope::AllBranches),
        hidden_by: None,
        target: HistoryRevealTarget::Commit,
        store_request: None,
    };
    let decide = |focus_active| {
        decide_pending_history_reveal(
            &pending,
            Some(RepoId(7)),
            Some(LogScope::AllBranches),
            None,
            1,
            1,
            false,
            Some(&log_page(Vec::new(), None)),
            Some(false),
            true,
            Some(&HistoryVisibleIndices::all(0)),
            &HistoryListPlan::new(false, Vec::new()),
            None,
            focus_active,
        )
    };
    assert_eq!(
        decide(true),
        PendingHistoryRevealDecision {
            clear_focus: true,
            ..PendingHistoryRevealDecision::default()
        },
        "every scope walks only the focused refs"
    );
    assert!(
        decide(false).clear_pending,
        "without a focus the whole history was searched"
    );
}

/// A tag on no branch is in no scope's walk: once every scope was searched the
/// reveal ends as not found, which is what tells a tag click to say so.
#[test]
fn pending_history_reveal_ends_as_not_found_for_a_tag_no_branch_reaches() {
    let pending = PendingHistoryReveal {
        repo_id: RepoId(7),
        commit_id: CommitId("cccccccccccccccccccccccccccccccccccccccc".into()),
        fallback_scope: Some(LogScope::AllBranches),
        hidden_by: None,
        target: HistoryRevealTarget::Tag("v0.1.9".into()),
        store_request: None,
    };
    let decide = |scope, has_more| {
        decide_pending_history_reveal(
            &pending,
            Some(RepoId(7)),
            Some(scope),
            None,
            1,
            1,
            false,
            Some(&log_page(Vec::new(), None)),
            Some(has_more),
            true,
            Some(&HistoryVisibleIndices::all(0)),
            &HistoryListPlan::new(false, Vec::new()),
            None,
            false,
        )
    };
    assert!(
        !decide(LogScope::AllBranches, true).not_found,
        "pages are left to search"
    );
    assert!(
        !decide(LogScope::CurrentBranch, false).not_found,
        "the wider scope is still to search"
    );
    assert_eq!(
        decide(LogScope::AllBranches, false),
        PendingHistoryRevealDecision {
            not_found: true,
            clear_pending: true,
            ..PendingHistoryRevealDecision::default()
        }
    );
}
