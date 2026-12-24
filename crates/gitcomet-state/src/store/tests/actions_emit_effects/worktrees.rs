use super::*;

#[test]
fn worktree_commands_reload_worktrees_on_success() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    let repo_id = RepoId(1);
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: RepoCommandKind::AddWorktree {
                path: PathBuf::from("/tmp/worktree"),
                checkout: gitcomet_core::services::WorktreeCheckout::NewBranch {
                    name: "wt".to_string(),
                    start: None,
                },
                open_after: false,
            },
            result: Ok(CommandOutput::empty_success(
                "git worktree add /tmp/worktree",
            )),
        }),
    );

    assert!(state.repos[0].worktrees.is_loading());
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::LoadWorktrees { repo_id: id } if *id == repo_id))
    );

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::WorktreesLoaded {
            repo_id,
            read: crate::msg::WorktreeListRead::explicit(),
            result: Ok(Arc::new(Vec::new())),
        }),
    );
    state.repos[0].set_worktrees(Loadable::NotLoaded);
    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: RepoCommandKind::RemoveWorktree {
                path: PathBuf::from("/tmp/worktree"),
                delete_branch: None,
            },
            result: Ok(CommandOutput::empty_success(
                "git worktree remove /tmp/worktree",
            )),
        }),
    );

    assert!(state.repos[0].worktrees.is_loading());
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::LoadWorktrees { repo_id: id } if *id == repo_id))
    );
}

#[test]
fn worktree_commands_keep_sidebar_rows_until_refresh_finishes() {
    let repo_id = RepoId(1);
    let removed_path = PathBuf::from("/tmp/worktree");
    let existing = vec![
        gitcomet_core::domain::Worktree {
            bare: false,
            path: PathBuf::from("/tmp/repo"),
            head: Some(CommitId("a".into())),
            branch: Some("main".into()),
            detached: false,
            last_activity: None,
            missing: false,
            locked: None,
        },
        gitcomet_core::domain::Worktree {
            bare: false,
            path: removed_path.clone(),
            head: Some(CommitId("b".into())),
            branch: Some("feature".into()),
            detached: false,
            last_activity: None,
            missing: false,
            locked: None,
        },
    ];
    for command in [
        RepoCommandKind::AddWorktree {
            path: PathBuf::from("/tmp/new-worktree"),
            checkout: gitcomet_core::services::WorktreeCheckout::NewBranch {
                name: "wt".to_string(),
                start: None,
            },
            open_after: false,
        },
        RepoCommandKind::RemoveWorktree {
            path: removed_path.clone(),
            delete_branch: None,
        },
        RepoCommandKind::ForceRemoveWorktree {
            path: removed_path,
            delete_branch: None,
        },
    ] {
        let mut repos = RepositoryRuntimes::default();
        let id_alloc = AtomicU64::new(1);
        let mut state = AppState::test_default();
        let mut repo = RepoState::new_opening(
            repo_id,
            RepoSpec {
                workdir: PathBuf::from("/tmp/repo"),
            },
        );
        repo.open = Loadable::Ready(());
        repo.set_worktrees(Loadable::Ready(existing.clone()));
        let worktrees_rev = repo.worktrees_rev;
        state.repos.push(repo);
        state.active_repo = Some(repo_id);

        let mut refreshed = existing.clone();
        if let RepoCommandKind::AddWorktree { path, .. } = &command {
            let mut added = existing[1].clone();
            added.path = path.clone();
            refreshed.push(added);
        } else {
            refreshed.pop();
        }
        let effects = reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
                repo_id,
                command,
                result: Ok(CommandOutput::empty_success("git worktree")),
            }),
        );

        assert_eq!(
            state.repos[0].worktrees,
            Loadable::Ready(Arc::new(existing.clone())),
            "replacing visible worktrees with a loading row collapses the sidebar scroll range"
        );
        assert_eq!(state.repos[0].worktrees_rev, worktrees_rev);
        assert!(effects.iter().any(
            |effect| matches!(effect, Effect::LoadWorktrees { repo_id: id } if *id == repo_id)
        ));

        assert!(
            state.repos[0]
                .loads_in_flight
                .is_in_flight(crate::model::LoadKind::Worktrees),
            "a worktree command must register the list load it starts"
        );
        let repeated = reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::LoadWorktrees { repo_id },
        );
        assert!(
            repeated.is_empty(),
            "a concurrent list request must coalesce"
        );

        let replay = reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::Internal(crate::msg::InternalMsg::WorktreesLoaded {
                repo_id,
                read: crate::msg::WorktreeListRead::explicit(),
                result: Ok(Arc::new(refreshed.clone())),
            }),
        );
        // A listing with a linked worktree also reads counts against the
        // main worktree.
        let (counts, rest) = replay.split_at(replay.len().saturating_sub(1));
        assert!(matches!(rest, [Effect::LoadWorktrees { .. }]));
        assert!(
            counts
                .iter()
                .all(|effect| matches!(effect, Effect::WorktreeOps(_)))
        );
        assert_eq!(
            state.repos[0].worktrees,
            Loadable::Ready(Arc::new(refreshed))
        );
    }
}

#[test]
fn worktree_command_coalesces_with_an_existing_list_load() {
    let repo_id = RepoId(1);
    let mut repos = RepositoryRuntimes::default();
    let ids = AtomicU64::new(2);
    let mut repo = RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: "/repo".into(),
        },
    );
    repo.set_open(Loadable::Ready(()));
    let mut state = AppState {
        repos: vec![repo],
        ..AppState::test_default()
    };
    assert_eq!(
        reduce(&mut repos, &ids, &mut state, Msg::LoadWorktrees { repo_id }).len(),
        1
    );
    let effects = reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: RepoCommandKind::AddWorktree {
                path: "/linked".into(),
                checkout: gitcomet_core::services::WorktreeCheckout::NewBranch {
                    name: "wt".to_string(),
                    start: None,
                },
                open_after: false,
            },
            result: Ok(CommandOutput::empty_success("git worktree add")),
        }),
    );
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::LoadWorktrees { .. })),
        "the command must queue a repeat, not occupy the list lane twice"
    );
    let effects = reduce(
        &mut repos,
        &ids,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::WorktreesLoaded {
            repo_id,
            read: crate::msg::WorktreeListRead::explicit(),
            result: Ok(Arc::new(Vec::new())),
        }),
    );
    assert!(matches!(effects.as_slice(), [Effect::LoadWorktrees { .. }]));
    assert!(
        state.repos[0]
            .loads_in_flight
            .is_in_flight(crate::model::LoadKind::Worktrees)
    );
}

#[test]
fn worktree_remove_closes_tab_for_removed_worktree() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();

    state.repos.push(RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.repos.push(RepoState::new_opening(
        RepoId(2),
        RepoSpec {
            workdir: PathBuf::from("/tmp/worktree"),
        },
    ));
    state.active_repo = Some(RepoId(2));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id: RepoId(1),
            command: RepoCommandKind::RemoveWorktree {
                path: PathBuf::from("/tmp/worktree"),
                delete_branch: None,
            },
            result: Ok(CommandOutput::empty_success(
                "git worktree remove /tmp/worktree",
            )),
        }),
    );

    assert_eq!(state.repos.len(), 1);
    assert_eq!(state.repos[0].id, RepoId(1));
    assert_eq!(state.active_repo, Some(RepoId(1)));
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::LoadWorktrees { repo_id } if *repo_id == RepoId(1)))
    );
}

#[test]
fn discard_worktree_changes_path_emits_effect() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(2);
    let mut state = AppState::test_default();
    state.repos.push(RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(RepoId(1));

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::DiscardWorktreeChangesPath {
            repo_id: RepoId(1),
            path: PathBuf::from("a.txt"),
        },
    );

    assert!(matches!(
        effects.as_slice(),
        [Effect::DiscardWorktreeChangesPath {
            repo_id: RepoId(1),
            path: _
        }]
    ));
}

#[test]
fn apply_worktree_patch_command_finished_reloads_png_diff_preview() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(1);
    let mut state = AppState::test_default();
    let repo_id = RepoId(1);
    let mut repo_state = RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    );
    let target = DiffTarget::working_tree(PathBuf::from("image.png"), DiffArea::Unstaged);
    repo_state.diff_state.diff_target = Some(target.clone());
    repo_state.diff_state.diff = Loadable::NotLoaded;
    repo_state.diff_state.diff_file = Loadable::NotLoaded;
    repo_state.diff_state.diff_file_image = Loadable::NotLoaded;
    state.repos.push(repo_state);
    state.active_repo = Some(repo_id);

    let effects = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id,
            command: RepoCommandKind::ApplyWorktreePatch { reverse: true },
            result: Ok(CommandOutput::empty_success("git apply -R")),
        }),
    );

    let repo_state = state.repos.first().expect("repo");
    assert!(repo_state.diff_state.diff.is_loading());
    assert!(matches!(
        repo_state.diff_state.diff_file,
        Loadable::NotLoaded
    ));
    assert!(repo_state.diff_state.diff_file_image.is_loading());
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::LoadDiff {
            repo_id: RepoId(1),
            target: diff_target
        } if diff_target == &target
    )));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::LoadDiffFileImage {
            repo_id: RepoId(1),
            target: diff_target
        } if diff_target == &target
    )));
    assert!(
        effects
            .iter()
            .all(|effect| !matches!(effect, Effect::LoadDiffFile { .. })),
        "png reload should request image preview only"
    );
}

fn finish_add_worktree(
    repos: &mut RepositoryRuntimes,
    id_alloc: &AtomicU64,
    state: &mut AppState,
    path: PathBuf,
    open_after: bool,
    result: std::result::Result<CommandOutput, gitcomet_core::error::Error>,
) -> Vec<Effect> {
    reduce(
        repos,
        id_alloc,
        state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id: RepoId(1),
            command: RepoCommandKind::AddWorktree {
                path,
                checkout: gitcomet_core::services::WorktreeCheckout::Existing {
                    reference: "feature".to_string(),
                },
                open_after,
            },
            result,
        }),
    )
}

/// A repo at `<tmp>/repo` beside an existing `<tmp>/wt` folder.
fn state_beside_new_worktree() -> (tempfile::TempDir, AppState, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let workdir = dir.path().join("repo");
    let worktree = dir.path().join("wt");
    std::fs::create_dir_all(&workdir).expect("workdir");
    std::fs::create_dir_all(&worktree).expect("worktree");
    let mut state = AppState::test_default();
    // The repo's own canonicaliser, as repositories are opened: on Windows it
    // drops the `\\?\` prefix `std::fs::canonicalize` adds.
    state.repos.push(RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: gitcomet_core::path_utils::canonicalize_or_original(workdir),
        },
    ));
    state.active_repo = Some(RepoId(1));
    let worktree = gitcomet_core::path_utils::canonicalize_or_original(worktree);
    (dir, state, worktree)
}

#[test]
fn added_worktree_opens_in_a_tab_when_asked() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(2);
    let (_dir, mut state, worktree) = state_beside_new_worktree();

    // Git ran in the workdir, so "../wt" is the sibling folder, not one beside
    // the process's own working directory.
    let effects = finish_add_worktree(
        &mut repos,
        &id_alloc,
        &mut state,
        PathBuf::from("../wt"),
        true,
        Ok(CommandOutput::empty_success(
            "git worktree add ../wt feature",
        )),
    );

    let opened = state
        .repos
        .iter()
        .find(|repo| repo.spec.workdir == worktree)
        .expect("the new worktree is opened as a tab");
    assert_eq!(state.active_repo, Some(opened.id));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::OpenRepo { repo_id, path } if *repo_id == opened.id && *path == worktree
    )));
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::LoadWorktrees { repo_id } if *repo_id == RepoId(1))),
        "the origin still refreshes its worktree list"
    );
}

#[test]
fn added_worktree_stays_closed_unless_asked() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(2);
    let (_dir, mut state, worktree) = state_beside_new_worktree();

    let effects = finish_add_worktree(
        &mut repos,
        &id_alloc,
        &mut state,
        worktree,
        false,
        Ok(CommandOutput::empty_success("git worktree add wt feature")),
    );

    assert_eq!(state.repos.len(), 1);
    assert_eq!(state.active_repo, Some(RepoId(1)));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenRepo { .. }))
    );
}

#[test]
fn failed_worktree_add_opens_nothing() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(2);
    let (_dir, mut state, worktree) = state_beside_new_worktree();

    let effects = finish_add_worktree(
        &mut repos,
        &id_alloc,
        &mut state,
        worktree,
        true,
        Err(gitcomet_core::error::Error::new(
            gitcomet_core::error::ErrorKind::Backend("already exists".into()),
        )),
    );

    assert_eq!(state.repos.len(), 1);
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenRepo { .. }))
    );
}

#[test]
fn added_worktree_does_not_open_once_its_origin_tab_is_gone() {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(2);
    let mut state = AppState::test_default();

    // "../wt" was relative to the closed tab's workdir; nothing can resolve it now.
    let effects = finish_add_worktree(
        &mut repos,
        &id_alloc,
        &mut state,
        PathBuf::from("../wt"),
        true,
        Ok(CommandOutput::empty_success(
            "git worktree add ../wt feature",
        )),
    );

    assert!(state.repos.is_empty());
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenRepo { .. }))
    );
}

fn state_with_origin_repo() -> AppState {
    let mut state = AppState::test_default();
    state.repos.push(RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(RepoId(1));
    state
}

fn removal_blocked_by_submodules(path: &str) -> Error {
    Error::new(ErrorKind::Git(gitcomet_core::error::GitFailure::new(
        format!("git worktree remove {path}"),
        gitcomet_core::error::GitFailureId::WorktreeRemovalBlocked(
            gitcomet_core::error::WorktreeRemovalBlocker::Submodules,
        ),
        Some(128),
        Vec::new(),
        b"fatal: working trees containing submodules cannot be moved or removed".to_vec(),
        None,
    )))
}

fn finish_removal(
    state: &mut AppState,
    command: RepoCommandKind,
    result: std::result::Result<CommandOutput, Error>,
) -> Vec<Effect> {
    let mut repos: RepositoryRuntimes = Default::default();
    reduce(
        &mut repos,
        &AtomicU64::new(1),
        state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id: RepoId(1),
            command,
            result,
        }),
    )
}

#[test]
fn worktree_removal_tracks_only_pending_paths_through_failure_and_force() {
    let mut state = state_with_origin_repo();
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    let repo_id = RepoId(1);
    let first = PathBuf::from("/tmp/feature");
    let second = PathBuf::from("/tmp/fix");
    for path in [&first, &second] {
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::RemoveWorktree {
                repo_id,
                path: path.clone(),
                delete_branch: None,
            },
        );
    }
    assert_eq!(running_removals(&state), [first.clone(), second.clone()]);
    finish_removal(
        &mut state,
        RepoCommandKind::RemoveWorktree {
            path: first.clone(),
            delete_branch: None,
        },
        Err(removal_blocked_by_submodules("/tmp/feature")),
    );
    assert_eq!(running_removals(&state), std::slice::from_ref(&second));
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::ForceRemoveWorktree {
            repo_id,
            path: first.clone(),
            delete_branch: None,
        },
    );
    finish_removal(
        &mut state,
        RepoCommandKind::RemoveWorktree {
            path: second,
            delete_branch: None,
        },
        Ok(CommandOutput::empty_success("git worktree remove /tmp/fix")),
    );
    assert_eq!(running_removals(&state), std::slice::from_ref(&first));
    finish_removal(
        &mut state,
        RepoCommandKind::ForceRemoveWorktree {
            path: first,
            delete_branch: None,
        },
        Ok(CommandOutput::empty_success(
            "git worktree remove --force /tmp/feature",
        )),
    );
    assert!(running_removals(&state).is_empty());
    assert_eq!(state.repos[0].worktrees_in_flight, 0);
}

#[test]
fn a_worktree_removal_record_says_how_it_ended_until_acknowledged() {
    use crate::model::WorktreeRemovalStatus::{Failed, Finished, Running};
    let mut state = state_with_origin_repo();
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    let refused = PathBuf::from("/tmp/feature");
    let removed = PathBuf::from("/tmp/fix");
    for path in [&refused, &removed] {
        reduce(
            &mut repos,
            &id_alloc,
            &mut state,
            Msg::RemoveWorktree {
                repo_id: RepoId(1),
                path: path.clone(),
                delete_branch: None,
            },
        );
    }
    let statuses = |state: &AppState| {
        state
            .worktree_removals
            .records
            .iter()
            .map(|record| (record.id, record.path.clone(), record.status))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        statuses(&state),
        [(1, refused.clone(), Running), (2, removed.clone(), Running)]
    );

    finish_removal(
        &mut state,
        RepoCommandKind::RemoveWorktree {
            path: refused.clone(),
            delete_branch: None,
        },
        Err(removal_blocked_by_submodules("/tmp/feature")),
    );
    finish_removal(
        &mut state,
        RepoCommandKind::RemoveWorktree {
            path: removed.clone(),
            delete_branch: None,
        },
        Ok(CommandOutput::empty_success("git worktree remove /tmp/fix")),
    );
    assert_eq!(
        statuses(&state),
        [(1, refused.clone(), Failed), (2, removed, Finished)]
    );

    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::AcknowledgeWorktreeRemovals(vec![2]),
    );
    assert_eq!(statuses(&state), [(1, refused, Failed)]);
}

#[test]
fn a_running_worktree_removal_is_not_dropped_by_an_acknowledgement() {
    let mut state = state_with_origin_repo();
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    let path = PathBuf::from("/tmp/feature");
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::RemoveWorktree {
            repo_id: RepoId(1),
            path: path.clone(),
            delete_branch: None,
        },
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::AcknowledgeWorktreeRemovals(vec![1]),
    );
    assert_eq!(running_removals(&state), [path]);
}

#[test]
fn a_worktree_removal_outlives_the_tab_that_asked_for_it() {
    let mut state = state_with_origin_repo();
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    let path = PathBuf::from("/tmp/feature");
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::RemoveWorktree {
            repo_id: RepoId(1),
            path: path.clone(),
            delete_branch: None,
        },
    );
    reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::CloseRepo { repo_id: RepoId(1) },
    );
    assert!(state.repos.is_empty());
    assert_eq!(running_removals(&state), std::slice::from_ref(&path));

    let late = reduce(
        &mut repos,
        &id_alloc,
        &mut state,
        Msg::RemoveWorktree {
            repo_id: RepoId(1),
            path: path.clone(),
            delete_branch: None,
        },
    );
    assert!(late.is_empty(), "a closed tab cannot issue another removal");
    assert_eq!(running_removals(&state), std::slice::from_ref(&path));

    finish_removal(
        &mut state,
        RepoCommandKind::RemoveWorktree {
            path,
            delete_branch: None,
        },
        Ok(CommandOutput::empty_success(
            "git worktree remove /tmp/feature",
        )),
    );
    assert_eq!(
        state.worktree_removals.records[0].status,
        crate::model::WorktreeRemovalStatus::Finished
    );
}

/// The removal a closed tab asked for still ends somewhere the user sees.
#[test]
fn a_removal_that_ends_after_its_tab_closed_reports_what_was_left_undone() {
    use crate::model::AppNotificationKind::{Error as Failed, Warning};
    let removal = |delete_branch: Option<&str>| RepoCommandKind::RemoveWorktree {
        path: PathBuf::from("/tmp/feature"),
        delete_branch: delete_branch.map(str::to_owned),
    };
    let removed = || {
        Ok(CommandOutput::empty_success(
            "git worktree remove /tmp/feature",
        ))
    };
    let notices = |tab_open: bool,
                   command: RepoCommandKind,
                   result: std::result::Result<CommandOutput, Error>| {
        let mut state = state_with_origin_repo();
        if !tab_open {
            state.repos.clear();
        }
        finish_removal(&mut state, command, result);
        state
            .notifications
            .iter()
            .map(|notice| (notice.kind, notice.message.clone()))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        notices(false, removal(Some("topic")), removed()),
        [(
            Warning,
            "The worktree at /tmp/feature was removed, but the branch 'topic' was not deleted: its repository tab was closed.".to_string()
        )]
    );
    let refused = notices(
        false,
        removal(None),
        Err(removal_blocked_by_submodules("/tmp/feature")),
    );
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].0, Failed);
    assert!(
        refused[0]
            .1
            .starts_with("Removing the worktree at /tmp/feature failed:\n\n"),
        "{refused:?}"
    );

    assert_eq!(notices(false, removal(None), removed()), []);
    assert_eq!(notices(true, removal(Some("topic")), removed()), []);
    assert_eq!(
        notices(
            true,
            removal(None),
            Err(removal_blocked_by_submodules("/tmp/feature"))
        ),
        []
    );
}

/// The prompt keeps the removal as data: a path ending in a space is still
/// the one forced, and the branch ticked in the first dialog still goes.
#[test]
fn refused_removal_offers_force_for_the_exact_worktree_and_branch() {
    let mut state = state_with_origin_repo();
    let path = "/tmp/feature ";

    finish_removal(
        &mut state,
        RepoCommandKind::RemoveWorktree {
            path: PathBuf::from(path),
            delete_branch: Some("feat/x".to_string()),
        },
        Err(removal_blocked_by_submodules(path)),
    );

    assert_eq!(
        state.force_remove_worktree_prompts,
        [crate::model::ForceRemoveWorktreePrompt {
            generation: 1,
            repo_id: RepoId(1),
            path: PathBuf::from(path),
            delete_branch: Some("feat/x".to_string()),
            blocker: gitcomet_core::error::WorktreeRemovalBlocker::Submodules,
        }]
    );
    let entry = state.repos[0].feedback.command_log.last().expect("logged");
    assert!(
        entry.handled_by_prompt,
        "the prompt replaces the error toast"
    );
    assert_eq!(state.repos[0].feedback.last_error, None);
}

#[test]
fn other_removal_failures_offer_no_force() {
    let mut state = state_with_origin_repo();

    finish_removal(
        &mut state,
        RepoCommandKind::RemoveWorktree {
            path: PathBuf::from("/tmp/feature"),
            delete_branch: Some("feat/x".to_string()),
        },
        Err(Error::new(ErrorKind::Backend("not a working tree".into()))),
    );

    assert_eq!(state.force_remove_worktree_prompts, []);
    assert!(
        !state.repos[0]
            .feedback
            .command_log
            .last()
            .unwrap()
            .handled_by_prompt
    );
}

#[test]
fn forcing_answers_the_prompt_and_keeps_the_branch_request() {
    let mut state = state_with_origin_repo();
    finish_removal(
        &mut state,
        RepoCommandKind::RemoveWorktree {
            path: PathBuf::from("/tmp/feature"),
            delete_branch: Some("feat/x".to_string()),
        },
        Err(removal_blocked_by_submodules("/tmp/feature")),
    );

    let mut repos: RepositoryRuntimes = Default::default();
    let effects = reduce(
        &mut repos,
        &AtomicU64::new(1),
        &mut state,
        Msg::ForceRemoveWorktree {
            repo_id: RepoId(1),
            path: PathBuf::from("/tmp/feature"),
            delete_branch: Some("feat/x".to_string()),
        },
    );

    assert_eq!(state.force_remove_worktree_prompts, []);
    assert!(matches!(
        effects.as_slice(),
        [Effect::RepoCommand(RepoCommandEffect::RemoveWorktree {
            removal: crate::msg::WorktreeRemoval::Force,
            repo_id: RepoId(1),
            path,
            delete_branch: Some(branch),
        })] if path == &PathBuf::from("/tmp/feature") && branch == "feat/x"
    ));
}

#[test]
fn dismissing_clears_only_the_prompt_it_answers() {
    let mut state = state_with_origin_repo();
    finish_removal(
        &mut state,
        RepoCommandKind::RemoveWorktree {
            path: PathBuf::from("/tmp/feature"),
            delete_branch: None,
        },
        Err(removal_blocked_by_submodules("/tmp/feature")),
    );
    let shown = state.force_remove_worktree_prompts[0].clone();
    let mut repos: RepositoryRuntimes = Default::default();

    let stale = crate::model::ForceRemoveWorktreePrompt {
        path: PathBuf::from("/tmp/other"),
        ..shown.clone()
    };
    reduce(
        &mut repos,
        &AtomicU64::new(1),
        &mut state,
        Msg::AnswerForceRemoveWorktreePrompt {
            prompt: stale,
            force: false,
        },
    );
    assert_eq!(
        state.force_remove_worktree_prompts,
        std::slice::from_ref(&shown)
    );

    reduce(
        &mut repos,
        &AtomicU64::new(1),
        &mut state,
        Msg::AnswerForceRemoveWorktreePrompt {
            prompt: shown,
            force: false,
        },
    );
    assert_eq!(state.force_remove_worktree_prompts, []);
}

#[test]
fn removal_deletes_the_requested_branch_only_once_the_worktree_is_gone() {
    let deletes_branch = |effects: &[Effect]| {
        effects.iter().any(|effect| {
            matches!(effect, Effect::DeleteBranch { repo_id: RepoId(1), name, force: false } if name == "feat/x")
        })
    };
    for force in [false, true] {
        let path = PathBuf::from("/tmp/feature");
        let delete_branch = Some("feat/x".to_string());
        let command = if force {
            RepoCommandKind::ForceRemoveWorktree {
                path,
                delete_branch,
            }
        } else {
            RepoCommandKind::RemoveWorktree {
                path,
                delete_branch,
            }
        };

        let mut state = state_with_origin_repo();
        let removed = finish_removal(
            &mut state,
            command.clone(),
            Ok(CommandOutput::empty_success(
                "git worktree remove /tmp/feature",
            )),
        );
        assert!(deletes_branch(&removed), "force={force}");

        let mut state = state_with_origin_repo();
        let refused = finish_removal(
            &mut state,
            command,
            Err(Error::new(ErrorKind::Backend("not a working tree".into()))),
        );
        assert!(!deletes_branch(&refused), "force={force}");
    }

    let mut state = state_with_origin_repo();
    let kept = finish_removal(
        &mut state,
        RepoCommandKind::RemoveWorktree {
            path: PathBuf::from("/tmp/feature"),
            delete_branch: None,
        },
        Ok(CommandOutput::empty_success(
            "git worktree remove /tmp/feature",
        )),
    );
    assert!(!deletes_branch(&kept), "no branch was asked for");
}

#[test]
fn closing_the_repo_drops_its_force_prompt() {
    let mut state = state_with_origin_repo();
    finish_removal(
        &mut state,
        RepoCommandKind::RemoveWorktree {
            path: PathBuf::from("/tmp/feature"),
            delete_branch: None,
        },
        Err(removal_blocked_by_submodules("/tmp/feature")),
    );
    assert_eq!(state.force_remove_worktree_prompts.len(), 1);

    let mut repos: RepositoryRuntimes = Default::default();
    reduce(
        &mut repos,
        &AtomicU64::new(1),
        &mut state,
        Msg::CloseRepo { repo_id: RepoId(1) },
    );
    assert_eq!(state.force_remove_worktree_prompts, []);
}

fn refuse_removal(state: &mut AppState, path: &str) -> crate::model::ForceRemoveWorktreePrompt {
    finish_removal(
        state,
        RepoCommandKind::RemoveWorktree {
            path: PathBuf::from(path),
            delete_branch: None,
        },
        Err(removal_blocked_by_submodules(path)),
    );
    state
        .force_remove_worktree_prompts
        .iter()
        .find(|prompt| prompt.path == Path::new(path))
        .cloned()
        .expect("prompt")
}

fn request_removal(state: &mut AppState, path: &str, force: bool) {
    let (repo_id, path, delete_branch) = (RepoId(1), PathBuf::from(path), None);
    let msg = if force {
        Msg::ForceRemoveWorktree {
            repo_id,
            path,
            delete_branch,
        }
    } else {
        Msg::RemoveWorktree {
            repo_id,
            path,
            delete_branch,
        }
    };
    let mut repos: RepositoryRuntimes = Default::default();
    reduce(&mut repos, &AtomicU64::new(1), state, msg);
}

/// A second refusal used to overwrite the first, leaving its worktree behind.
#[test]
fn refusals_of_two_worktrees_keep_both_offers_and_answering_one_keeps_the_other() {
    let mut state = state_with_origin_repo();
    let first = refuse_removal(&mut state, "/tmp/one");
    let second = refuse_removal(&mut state, "/tmp/two");
    assert_eq!(
        state.force_remove_worktree_prompts,
        [first.clone(), second.clone()]
    );

    request_removal(&mut state, "/tmp/one", true);
    assert_eq!(
        state.force_remove_worktree_prompts,
        std::slice::from_ref(&second)
    );

    let first = refuse_removal(&mut state, "/tmp/one");
    let mut repos: RepositoryRuntimes = Default::default();
    reduce(
        &mut repos,
        &AtomicU64::new(1),
        &mut state,
        Msg::AnswerForceRemoveWorktreePrompt {
            prompt: second,
            force: false,
        },
    );
    assert_eq!(state.force_remove_worktree_prompts, [first]);
}

#[test]
fn two_refusals_of_one_worktree_leave_one_offer_under_a_new_generation() {
    let mut state = state_with_origin_repo();
    let other = refuse_removal(&mut state, "/tmp/other");
    let first = refuse_removal(&mut state, "/tmp/feature");
    let second = refuse_removal(&mut state, "/tmp/feature");

    assert_eq!(state.force_remove_worktree_prompts, [other, second.clone()]);
    assert!(second.generation > first.generation);
}

#[test]
fn a_second_removal_cannot_reuse_a_running_worktrees_path() {
    let mut state = state_with_origin_repo();
    let path = "/tmp/pending";
    request_removal(&mut state, path, false);
    request_removal(&mut state, path, false);
    assert_eq!(running_removals(&state), [PathBuf::from(path)]);
    assert_eq!(state.repos[0].worktrees_in_flight, 1);
}

#[test]
fn a_worktree_removed_from_another_tab_no_longer_offers_to_force_it() {
    let mut state = state_with_origin_repo();
    let path = "/tmp/feature";
    let other = refuse_removal(&mut state, "/tmp/other");
    refuse_removal(&mut state, path);
    state.repos.push(RepoState::new_opening(
        RepoId(2),
        RepoSpec {
            workdir: "/tmp/linked".into(),
        },
    ));
    reduce(
        &mut RepositoryRuntimes::default(),
        &AtomicU64::new(1),
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
            repo_id: RepoId(2),
            command: RepoCommandKind::RemoveWorktree {
                path: path.into(),
                delete_branch: None,
            },
            result: Ok(CommandOutput::empty_success(
                "git worktree remove /tmp/feature",
            )),
        }),
    );
    assert_eq!(state.force_remove_worktree_prompts, [other]);
}

#[test]
fn a_new_plain_removal_request_clears_the_worktree_offer() {
    let mut state = state_with_origin_repo();
    let other = refuse_removal(&mut state, "/tmp/other");
    refuse_removal(&mut state, "/tmp/feature");

    request_removal(&mut state, "/tmp/feature", false);
    assert_eq!(state.force_remove_worktree_prompts, [other]);
}

/// A repeat of the same refusal must still be a new prompt, and answering
/// the old one leaves it.
#[test]
fn a_repeated_refusal_is_a_new_prompt() {
    let mut state = state_with_origin_repo();
    let refuse = |state: &mut AppState| {
        finish_removal(
            state,
            RepoCommandKind::RemoveWorktree {
                path: PathBuf::from("/tmp/feature"),
                delete_branch: None,
            },
            Err(removal_blocked_by_submodules("/tmp/feature")),
        );
        state.force_remove_worktree_prompts[0].clone()
    };

    let first = refuse(&mut state);
    let second = refuse(&mut state);
    assert_ne!(first, second);

    let mut repos: RepositoryRuntimes = Default::default();
    reduce(
        &mut repos,
        &AtomicU64::new(1),
        &mut state,
        Msg::AnswerForceRemoveWorktreePrompt {
            prompt: first,
            force: false,
        },
    );
    assert_eq!(state.force_remove_worktree_prompts, [second]);
}

#[test]
fn a_refusal_for_a_closed_repo_offers_no_prompt() {
    let mut state = AppState::test_default();

    finish_removal(
        &mut state,
        RepoCommandKind::RemoveWorktree {
            path: PathBuf::from("/tmp/feature"),
            delete_branch: None,
        },
        Err(removal_blocked_by_submodules("/tmp/feature")),
    );

    assert_eq!(state.force_remove_worktree_prompts, []);
}
