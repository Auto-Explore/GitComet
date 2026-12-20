//! The section header menus, and the stash and submodule row menus.

use super::*;
use crate::view::ShelfPopoverKind;
use gitcomet_core::domain::{Remote, RepoSpec, RepoStatus, StashEntry, Submodule, SubmoduleStatus};
use std::collections::BTreeSet;

const REPO: RepoId = RepoId(4711);

/// The menu `kind` builds over a repository `edit` has set up.
fn menu_model(
    cx: &mut gpui::TestAppContext,
    edit: impl FnOnce(&mut RepoState),
    kind: PopoverKind,
) -> ContextMenuModel {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                REPO,
                RepoSpec {
                    workdir: std::env::temp_dir().join("gitcomet_ui_test_section_menus"),
                },
            );
            edit(&mut repo);
            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(REPO),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
        });
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host
                .update(cx, |host, cx| host.context_menu_model(&kind, cx))
        })
        .unwrap_or_else(|| panic!("expected a menu for {kind:?}"))
    })
}

/// The entry labelled `label`: whether it is disabled, its reason tooltip and
/// its action.
fn entry<'a>(
    model: &'a ContextMenuModel,
    label: &str,
) -> (bool, Option<&'a SharedString>, &'a ContextMenuAction) {
    model
        .items
        .iter()
        .enumerate()
        .find_map(|(ix, item)| match item {
            ContextMenuItem::Entry {
                label: entry_label,
                disabled_reason,
                action,
                ..
            } if entry_label.as_ref() == label => Some((
                disabled_reason.is_some(),
                model.tooltip(ix),
                action.as_ref(),
            )),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no entry {label:?} in {:?}", model.entry_labels()))
}

fn description(model: &ContextMenuModel) -> String {
    model
        .items
        .iter()
        .find_map(|item| match item {
            ContextMenuItem::Description(text) => Some(text.as_ref().to_owned()),
            _ => None,
        })
        .expect("expected a description")
}

pub(super) fn stash(index: usize, id: &str, message: &str) -> StashEntry {
    StashEntry {
        index,
        id: CommitId(id.into()),
        message: message.into(),
        created_at: Some(SystemTime::now()),
    }
}

/// An empty section lists nothing, so its header's menu is where something
/// is added to it.
#[gpui::test]
fn every_section_headers_menu_adds_to_the_section(cx: &mut gpui::TestAppContext) {
    for section in SidebarSection::DEFAULT_ORDER {
        let branch_menu = |section| PopoverKind::BranchSectionMenu {
            repo_id: REPO,
            section,
        };
        let (menu, label, prompt) = match section {
            SidebarSection::Worktrees => (
                PopoverKind::worktree(REPO, WorktreePopoverKind::SectionMenu),
                "Add worktree",
                PopoverKind::worktree(REPO, WorktreePopoverKind::AddPrompt),
            ),
            SidebarSection::Local => (
                branch_menu(BranchSection::Local),
                "Add branch",
                PopoverKind::CreateBranchFromRefPrompt {
                    repo_id: REPO,
                    target: "main".into(),
                    source_selectable: true,
                    name_prefix: String::new(),
                },
            ),
            SidebarSection::Remote => (
                branch_menu(BranchSection::Remote),
                "Add remote",
                PopoverKind::remote(REPO, RemotePopoverKind::AddPrompt),
            ),
            SidebarSection::Submodules => (
                PopoverKind::submodule(REPO, SubmodulePopoverKind::SectionMenu),
                "Add submodule",
                PopoverKind::submodule(REPO, SubmodulePopoverKind::AddPrompt),
            ),
            SidebarSection::Stashes => (
                PopoverKind::StashSectionMenu { repo_id: REPO },
                "Stash changes",
                PopoverKind::stash_all(),
            ),
            SidebarSection::Shelf => (
                PopoverKind::shelf(REPO, ShelfPopoverKind::SectionMenu),
                "Shelve changes",
                PopoverKind::shelf(REPO, ShelfPopoverKind::Shelve),
            ),
            SidebarSection::Tags => (
                PopoverKind::TagSectionMenu { repo_id: REPO },
                "Create tag on HEAD",
                PopoverKind::CreateTagPrompt {
                    repo_id: REPO,
                    target: "HEAD".into(),
                },
            ),
            // git-annex lists where content lives; a remote adds to it.
            SidebarSection::Annex => continue,
        };
        let model = menu_model(
            cx,
            |repo| {
                repo.head_branch = Loadable::Ready("main".into());
                // Shelving needs a commit to start from.
                repo.detached_head_commit = Some(CommitId("b".repeat(40).into()));
            },
            menu,
        );
        let (disabled, _, action) = entry(&model, label);
        assert!(!disabled, "{label}");
        assert!(
            *action == ContextMenuAction::OpenPopover { kind: prompt },
            "{label}"
        );
    }
}

#[gpui::test]
fn the_stashes_menu_says_why_its_entries_are_off(cx: &mut gpui::TestAppContext) {
    let model = menu_model(
        cx,
        |repo| {
            repo.status = Loadable::Ready(RepoStatus::default().into());
            repo.stashes = Loadable::Ready(Arc::new(Vec::new()));
        },
        PopoverKind::StashSectionMenu { repo_id: REPO },
    );
    let (disabled, reason, _) = entry(&model, "Stash changes");
    assert!(disabled);
    assert_eq!(reason.map(AsRef::as_ref), Some("No changes to stash"));
    for label in ["Apply stash", "Pop stash", "Drop stash"] {
        let (disabled, reason, _) = entry(&model, label);
        assert!(disabled, "{label}");
        assert_eq!(reason.map(AsRef::as_ref), Some("No stashes"), "{label}");
    }
    assert!(!entry(&model, "Refresh stashes").0);
}

#[gpui::test]
fn the_stashes_menu_opens_the_prompt_and_pickers(cx: &mut gpui::TestAppContext) {
    let model = menu_model(
        cx,
        |repo| {
            repo.status = Loadable::Ready(
                RepoStatus {
                    staged: Arc::new(Vec::new()),
                    unstaged: Arc::new(vec![gitcomet_core::domain::FileStatus {
                        path: "a.txt".into(),
                        kind: gitcomet_core::domain::FileStatusKind::Modified,
                        conflict: None,
                        submodule: None,
                    }]),
                }
                .into(),
            );
            repo.stashes = Loadable::Ready(Arc::new(vec![stash(0, "aaaa", "On main: x")]));
        },
        PopoverKind::StashSectionMenu { repo_id: REPO },
    );
    assert!(matches!(
        entry(&model, "Stash changes"),
        (
            false,
            None,
            ContextMenuAction::OpenPopover {
                kind: PopoverKind::StashPrompt(StashSeed::All)
            }
        )
    ));
    assert!(matches!(
        entry(&model, "Pop stash"),
        (
            false,
            None,
            ContextMenuAction::OpenPopover {
                kind: PopoverKind::StashPickerPrompt {
                    purpose: StashPickerPurpose::Pop,
                    ..
                }
            }
        )
    ));
    assert!(matches!(
        entry(&model, "Refresh stashes").2,
        ContextMenuAction::LoadStashes { repo_id: REPO }
    ));
}

fn hide_stashes(view: &Entity<GitCometView>, cx: &mut gpui::VisualTestContext) {
    cx.update(|_, app| {
        view.read(app).sidebar_pane.clone().update(app, |pane, cx| {
            pane.set_sidebar_preferences(
                crate::view::preferences::SidebarPreferences::hiding(BTreeSet::from([
                    crate::view::branch_sidebar::stash_section_storage_key().to_string(),
                ])),
                cx,
            );
        })
    });
    crate::view::test_support::drain_store_worker(view, cx);
}

#[gpui::test]
fn the_stash_picker_loads_entries_independently_of_the_sidebar(cx: &mut gpui::TestAppContext) {
    use crate::view::test_support;
    let (store, events, repo, _dir) = super::branch::create_tracking_store("stash-picker");
    let repo_id = store.snapshot().active_repo.unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    hide_stashes(&view, cx);
    let saved = stash(0, "abcd", "On main: saved");
    *repo.stashes.lock().unwrap() = vec![saved.clone()];
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            let mut state = store.snapshot();
            let repo = &mut Arc::make_mut(&mut state).repos[0];
            assert!(!repo.sidebar_data_request.stashes);
            repo.stashes = Loadable::NotLoaded;
            repo.stashes_rev += 1;
            store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state, cx);
            view.open_popover_centered(
                PopoverKind::StashPickerPrompt {
                    repo_id,
                    purpose: StashPickerPurpose::Apply,
                },
                window,
                cx,
            );
        });
    });
    test_support::drain_store_worker(&view, cx);
    assert!(!matches!(
        store.snapshot().repos[0].stashes,
        Loadable::NotLoaded
    ));
    super::branch::wait_until("picker's stash list", || {
        store.snapshot().repos[0]
            .stashes
            .ready()
            .is_some_and(|entries| entries.as_slice() == std::slice::from_ref(&saved))
    });
}

#[gpui::test]
fn the_stash_picker_retries_a_cancelled_load_with_the_section_hidden(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::test_support;
    let (store, events, repo, _dir) =
        super::branch::create_tracking_store("stash-picker-cancelled");
    let repo_id = store.snapshot().active_repo.unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    hide_stashes(&view, cx);
    let saved = stash(0, "abcd", "On main: saved");
    let publish = |state_of_list, cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                let mut state = store.snapshot();
                let repo = &mut Arc::make_mut(&mut state).repos[0];
                assert!(!repo.sidebar_data_request.stashes);
                repo.stashes = state_of_list;
                repo.stashes_rev += 1;
                store.replace_snapshot_for_test(state.clone());
                test_support::push_test_state(view, state, cx);
            });
        });
    };
    publish(Loadable::Loading, cx);
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.open_popover_centered(
                PopoverKind::StashPickerPrompt {
                    repo_id,
                    purpose: StashPickerPurpose::Pop,
                },
                window,
                cx,
            )
        });
    });
    *repo.stashes.lock().unwrap() = vec![saved];
    publish(Loadable::NotLoaded, cx);
    test_support::drain_store_worker(&view, cx);
    super::branch::wait_until("picker refresh", || {
        store.snapshot().repos[0]
            .stashes
            .ready()
            .is_some_and(|rows| rows.len() == 1 && rows[0].id.as_ref() == "abcd")
    });
}

#[gpui::test]
fn the_stash_picker_refreshes_an_empty_list_after_an_external_stash(cx: &mut gpui::TestAppContext) {
    use crate::view::test_support;
    use gitcomet_state::model::LoadKind;
    let (store, events, repo, _dir) = super::branch::create_tracking_store("stash-picker-empty");
    let repo_id = store.snapshot().active_repo.unwrap();
    let (view, cx) = GitCometView::open_test_window(cx, store.clone(), events);
    hide_stashes(&view, cx);
    // A real load, not a replaced snapshot: a replacement copied while the
    // startup load is in flight restores its flag after the barrier reduces
    // the completion, and the picker's request then never runs.
    let stashes_rev = |store: &AppStore| store.snapshot().repos[0].stashes_rev;
    let before_empty_load = stashes_rev(&store);
    store.dispatch(Msg::LoadStashes { repo_id });
    super::branch::wait_until("the empty stash list to load", || {
        let snapshot = store.snapshot();
        let repo = &snapshot.repos[0];
        repo.stashes_rev != before_empty_load
            && repo.stashes.ready().is_some_and(|rows| rows.is_empty())
            && !repo.loads_in_flight.is_in_flight(LoadKind::Stashes)
    });
    super::drain_and_sync_store(&view, cx);
    let before_refresh = stashes_rev(&store);
    let saved = stash(0, "abcd", "On main: saved");
    *repo.stashes.lock().unwrap() = vec![saved.clone()];
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.open_popover_centered(
                PopoverKind::StashPickerPrompt {
                    repo_id,
                    purpose: StashPickerPurpose::Apply,
                },
                window,
                cx,
            )
        });
    });
    test_support::drain_store_worker(&view, cx);
    super::branch::wait_until("picker refresh", || {
        let snapshot = store.snapshot();
        let repo = &snapshot.repos[0];
        repo.stashes_rev != before_refresh
            && repo
                .stashes
                .ready()
                .is_some_and(|rows| rows.as_slice() == std::slice::from_ref(&saved))
    });
    test_support::redraw_from_store(&view, cx);
    let rows = cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert!(host.is_open(), "the picker stays open across its refresh");
        super::super::stash_picker_prompt::cached(host, "")
            .payloads
            .iter()
            .map(|row| row.key.message.to_string())
            .collect::<Vec<_>>()
    });
    assert_eq!(rows, ["On main: saved"]);
    assert!(cx.debug_bounds("picker_prompt_item_0").is_some());
}

#[gpui::test]
fn a_history_stash_loads_its_menu_without_unhiding_the_section(cx: &mut gpui::TestAppContext) {
    use crate::view::test_support;
    let (store, events, backend, _dir) =
        super::branch::create_tracking_store("stash-history-hidden");
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    hide_stashes(&view, cx);
    settle_startup_stashes(&view, cx);
    let chosen = stash(0, "abcdef0123456789", "On main: saved");
    *backend.stashes.lock().unwrap() = vec![chosen.clone()];
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            let mut state = store.snapshot();
            let repo = &mut Arc::make_mut(&mut state).repos[0];
            assert!(!repo.sidebar_data_request.stashes);
            repo.stashes = Loadable::NotLoaded;
            repo.stashes_rev += 1;
            repo.history_state.selected_commit = Some(chosen.id.clone());
            repo.history_state.commit_details =
                Loadable::Ready(Arc::new(gitcomet_core::domain::CommitDetails {
                    id: chosen.id.clone(),
                    message: chosen.message.to_string(),
                    author_name: "User".into(),
                    author_email: String::new(),
                    authored_at_unix: 0,
                    committed_at: String::new(),
                    committed_at_unix: 0,
                    parent_ids: vec![CommitId("aaaaaa11".into()), CommitId("bbbbbb22".into())],
                    files: vec![],
                }));
            store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state, cx);
        });
    });
    test_support::drain_store_worker(&view, cx);
    assert!(!matches!(
        store.snapshot().repos[0].stashes,
        Loadable::NotLoaded
    ));
    super::branch::wait_until("selected stash's menu", || {
        store.snapshot().repos[0]
            .stashes
            .ready()
            .is_some_and(|s| s.as_slice() == std::slice::from_ref(&chosen))
    });
    test_support::redraw_from_store(&view, cx);
    assert!(!store.snapshot().repos[0].sidebar_data_request.stashes);
    assert!(cx.debug_bounds("commit_card_stash_menu_0").is_some());
}

#[gpui::test]
fn the_tags_menu_fetches_tags_from_each_remote(cx: &mut gpui::TestAppContext) {
    let model = menu_model(
        cx,
        |repo| {
            repo.remotes = Loadable::Ready(Arc::new(
                ["origin", "upstream"]
                    .into_iter()
                    .map(|name| Remote {
                        name: name.into(),
                        url: None,
                        default_branch: None,
                    })
                    .collect(),
            ));
        },
        PopoverKind::TagSectionMenu { repo_id: REPO },
    );
    assert!(matches!(
        entry(&model, "Create tag on HEAD").2,
        ContextMenuAction::OpenPopover {
            kind: PopoverKind::CreateTagPrompt { repo_id: REPO, target }
        } if target == "HEAD"
    ));
    for remote in ["origin", "upstream"] {
        assert!(matches!(
            entry(&model, &format!("Fetch tags from {remote}")),
            (false, None, ContextMenuAction::FetchTags { repo_id: REPO, remote: r }) if r == remote
        ));
    }
    assert!(matches!(
        entry(&model, "Prune local tags").2,
        ContextMenuAction::PruneLocalTags { repo_id: REPO }
    ));

    let without_remotes = menu_model(
        cx,
        |repo| repo.remotes = Loadable::Ready(Arc::new(Vec::new())),
        PopoverKind::TagSectionMenu { repo_id: REPO },
    );
    let (disabled, reason, _) = entry(&without_remotes, "Fetch tags");
    assert!(disabled);
    assert_eq!(reason.map(AsRef::as_ref), Some("No remotes"));
}

#[gpui::test]
fn a_stash_menu_describes_the_stash_and_branches_from_it(cx: &mut gpui::TestAppContext) {
    let message = "WIP on main: 1a2b3c4 Add x";
    let chosen = stash(1, "bbbb", message);
    let model = menu_model(
        cx,
        |repo| {
            repo.stashes = Loadable::Ready(Arc::new(vec![
                stash(0, "aaaa", "On main: newer"),
                chosen.clone(),
            ]))
        },
        PopoverKind::StashMenu {
            repo_id: REPO,
            stash: StashTarget::at(std::slice::from_ref(&chosen), 1).unwrap(),
        },
    );
    assert!(description(&model).starts_with("stash@{1} · on main · "));
    assert_eq!(
        model.entry_labels(),
        [
            "Apply stash",
            "Pop stash",
            "Create branch from stash",
            "Compare with working tree",
            "Copy stash SHA",
            "Copy message",
            "Drop stash",
        ]
    );
    assert!(matches!(
        entry(&model, "Create branch from stash").2,
        ContextMenuAction::OpenPopover {
            kind: PopoverKind::StashBranchPrompt { repo_id: REPO, stash, .. }
        } if stash.key.id.as_ref() == "bbbb"
    ));
    assert!(matches!(
        entry(&model, "Copy message").2,
        ContextMenuAction::CopyText { subject: "Stash message", text } if text == message
    ));
    assert!(matches!(
        entry(&model, "Copy stash SHA").2,
        ContextMenuAction::CopyCommitSha { kind: ShaKind::Stash, commit_id } if commit_id == &chosen.id
    ));
}

#[gpui::test]
fn copying_a_sha_names_the_object_and_writes_the_full_id(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    for (i, (kind, subject, sha)) in [
        (
            ShaKind::Commit,
            "Commit",
            "0123456789abcdef0123456789abcdef01234567",
        ),
        (
            ShaKind::Stash,
            "Stash SHA",
            "89abcdef0123456789abcdef0123456789abcdef",
        ),
        (
            ShaKind::Recorded,
            "Recorded SHA",
            "fedcba9876543210fedcba9876543210fedcba98",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        cx.update(|window, app| {
            let host = view.read(app).popover_host.clone();
            host.update(app, |host, cx| {
                host.context_menu_activate_action(
                    ContextMenuAction::CopyCommitSha {
                        kind,
                        commit_id: CommitId(sha.into()),
                    },
                    window,
                    cx,
                );
            });
        });
        cx.run_until_parked();
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some(sha)
        );
        let notices = cx.update(|_, app| view.read(app).toast_host.read(app).toasts_for_tests(app));
        assert_eq!(notices.len(), i + 1);
        assert_eq!(
            notices.last(),
            Some(&(
                components::ToastKind::Success,
                format!("{subject} {} copied to clipboard", &sha[..8])
            ))
        );
    }
}

/// Lets the startup stash load finish. A snapshot copied while it is in
/// flight restores that flag after the reply cleared it, and every later
/// stash load then waits for a reply that never comes.
fn settle_startup_stashes(view: &Entity<GitCometView>, cx: &mut gpui::VisualTestContext) {
    use gitcomet_state::model::LoadKind;
    crate::view::test_support::drain_store_worker(view, cx);
    let store = cx.update(|_, app| view.read(app).store.clone());
    super::branch::wait_until("the startup stash load to settle", || {
        !store.snapshot().repos[0]
            .loads_in_flight
            .is_in_flight(LoadKind::Stashes)
    });
}

pub(super) fn replace_stashes(
    view: &Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    entries: Vec<StashEntry>,
) {
    settle_startup_stashes(view, cx);
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            let mut state = view.store.snapshot();
            let repo = &mut Arc::make_mut(&mut state).repos[0];
            repo.stashes = Loadable::Ready(Arc::new(entries));
            repo.stashes_rev += 1;
            repo.branch_sidebar_rev += 1;
            view.store.replace_snapshot_for_test(state.clone());
            crate::view::test_support::push_test_state(view, state, cx);
        });
    });
}

fn open_stash_branch(
    view: &Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    repo_id: RepoId,
    chosen: &StashEntry,
) {
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.popover_host.update(cx, |host, cx| {
                let menu = PopoverKind::StashMenu {
                    repo_id,
                    stash: StashTarget::at(
                        host.state.repos[0].stashes.ready().unwrap(),
                        chosen.index,
                    )
                    .unwrap(),
                };
                let model = host.context_menu_model(&menu, cx).unwrap();
                let action = entry(&model, "Create branch from stash").2.clone();
                host.context_menu_activate_action(action, window, cx);
                assert!(matches!(
                    host.popover,
                    Some(PopoverKind::StashBranchPrompt { .. })
                ));
            })
        })
    });
}

#[gpui::test]
fn the_branch_prompt_follows_the_chosen_copy_of_a_stash_when_a_new_stash_arrives(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events, repo, _workdir) =
        super::branch::create_tracking_store("stash-branch-reindex");
    let repo_id = store.snapshot().active_repo.unwrap();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut newest = stash(0, "bbbb", "On main: first");
    let mut chosen = stash(1, "bbbb", "On main: second");
    replace_stashes(&view, cx, vec![newest.clone(), chosen.clone()]);
    open_stash_branch(&view, cx, repo_id, &chosen);
    newest.index += 1;
    chosen.index += 1;
    let entries = vec![stash(0, "cccc", "third"), newest, chosen];
    *repo.stashes.lock().unwrap() = entries.clone();
    replace_stashes(&view, cx, entries);
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.popover_host.update(cx, |host, cx| {
                host.create_branch_input
                    .update(cx, |input, cx| input.set_text("restored", cx));
                host.submit_stash_branch(window, cx);
            })
        })
    });
    super::branch::wait_until("create branch from stash", || repo.actions().len() >= 2);
    assert_eq!(
        repo.actions(),
        ["stash branch restored bbbb", "stash drop 2"]
    );
}

#[gpui::test]
fn pop_refuses_another_stash_at_the_same_index_before_refresh(cx: &mut gpui::TestAppContext) {
    let (store, events, repo, _workdir) = super::branch::create_tracking_store("stash-pop-stale");
    let repo_id = store.snapshot().active_repo.unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let chosen = stash(0, "chosen", "same message");
    let other = stash(0, "other", "same message");
    replace_stashes(&view, cx, vec![chosen.clone()]);
    // A previous pop already finished, but the sidebar still has its old list.
    *repo.stashes.lock().unwrap() = vec![other.clone()];
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.popover_host.update(cx, |host, cx| {
                let menu = PopoverKind::StashMenu {
                    repo_id,
                    stash: StashTarget::at(
                        host.state.repos[0].stashes.ready().unwrap(),
                        chosen.index,
                    )
                    .unwrap(),
                };
                let model = host.context_menu_model(&menu, cx).unwrap();
                let action = entry(&model, "Pop stash").2.clone();
                host.context_menu_activate_action(action, window, cx);
            })
        })
    });
    super::branch::wait_until("pop to refresh the stale stash list", || {
        !repo.actions().is_empty()
            || store.snapshot().repos[0]
                .stashes
                .ready()
                .is_some_and(|entries| entries.as_slice() == std::slice::from_ref(&other))
    });
    assert_eq!(repo.actions(), Vec::<String>::new());
    assert_eq!(*repo.stashes.lock().unwrap(), [other]);
}

#[gpui::test]
fn the_stash_picker_does_not_transfer_a_keyboard_choice_to_a_new_occupant(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events, repo, _dir) = super::branch::create_tracking_store("stash-picker-slot");
    let repo_id = store.snapshot().active_repo.unwrap();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let entries = vec![stash(0, "aa", "first"), stash(1, "bb", "chosen")];
    *repo.stashes.lock().unwrap() = entries.clone();
    replace_stashes(&view, cx, entries);
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.open_popover_centered(
                PopoverKind::StashPickerPrompt {
                    repo_id,
                    purpose: StashPickerPurpose::Pop,
                },
                window,
                cx,
            );
            view.popover_host.update(cx, |host, _| {
                host.stash_picker_prompt_selected_index = Some(1)
            });
        })
    });
    let updated = vec![
        stash(0, "cc", "third"),
        stash(1, "aa", "first"),
        stash(2, "bb", "chosen"),
    ];
    *repo.stashes.lock().unwrap() = updated.clone();
    replace_stashes(&view, cx, updated);
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert!(!host.is_open(), "a changed list requires a fresh choice");
    });
    assert!(repo.actions().is_empty());
}

#[gpui::test]
fn a_branch_name_survives_a_refresh_that_has_not_reached_the_menu(cx: &mut gpui::TestAppContext) {
    let (store, events, backend, _dir) =
        super::branch::create_tracking_store("stash-branch-store-loading");
    let repo_id = store.snapshot().active_repo.unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let chosen = stash(0, "aa", "chosen");
    replace_stashes(&view, cx, vec![chosen.clone()]);
    open_stash_branch(&view, cx, repo_id, &chosen);
    let mut state = store.snapshot();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.stashes = Loadable::Loading;
    repo.stashes_rev += 1;
    store.replace_snapshot_for_test(state);
    cx.update(|window, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            host.create_branch_input
                .update(cx, |input, cx| input.set_text("restored", cx));
            host.submit_stash_branch(window, cx);
            assert!(host.is_open(), "keep the draft through a pending refresh");
            assert_eq!(host.create_branch_input.read(cx).text(), "restored");
        });
    });
    let updated = vec![stash(0, "new", "other"), StashEntry { index: 1, ..chosen }];
    *backend.stashes.lock().unwrap() = updated.clone();
    replace_stashes(&view, cx, updated);
    cx.update(|window, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            host.submit_stash_branch(window, cx);
            assert!(!host.is_open());
        });
    });
    super::branch::wait_until("resume branch creation", || backend.actions().len() >= 2);
    assert_eq!(
        backend.actions(),
        ["stash branch restored aa", "stash drop 1"]
    );
}

#[gpui::test]
fn the_stash_branch_prompt_keeps_the_typed_name_during_a_refresh(cx: &mut gpui::TestAppContext) {
    let (store, events, backend, _dir) =
        super::branch::create_tracking_store("stash-branch-loading");
    let repo_id = store.snapshot().active_repo.unwrap();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let chosen = stash(0, "aa", "chosen");
    replace_stashes(&view, cx, vec![chosen.clone()]);
    open_stash_branch(&view, cx, repo_id, &chosen);
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            let mut state = view.store.snapshot();
            let repo = &mut Arc::make_mut(&mut state).repos[0];
            repo.stashes = Loadable::Loading;
            repo.stashes_rev += 1;
            crate::view::test_support::push_test_state(view, state, cx);
        });
    });
    cx.update(|window, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            host.create_branch_input
                .update(cx, |input, cx| input.set_text("restored", cx));
            host.submit_stash_branch(window, cx);
            assert!(host.is_open());
            assert_eq!(
                host.stash_branch_disabled_reason(cx),
                Some("Wait for the stash list to load.")
            );
            assert_eq!(host.create_branch_input.read(cx).text(), "restored");
        });
    });
    assert!(backend.actions().is_empty());
    replace_stashes(&view, cx, vec![chosen]);
    cx.update(|_, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            assert!(host.stash_branch_disabled_reason(cx).is_none());
            assert_eq!(host.create_branch_input.read(cx).text(), "restored");
        });
    });
}

#[gpui::test]
fn removing_one_indistinguishable_stash_cancels_the_branch_prompt(cx: &mut gpui::TestAppContext) {
    let (store, events, _, _workdir) =
        super::branch::create_tracking_store("stash-branch-ambiguous");
    let repo_id = store.snapshot().active_repo.unwrap();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let first = stash(0, "bbbb", "same");
    let other = stash(1, "aaaa", "other");
    let older = StashEntry {
        index: 2,
        ..first.clone()
    };
    replace_stashes(&view, cx, vec![first.clone(), other.clone(), older.clone()]);
    open_stash_branch(&view, cx, repo_id, &older);
    replace_stashes(&view, cx, vec![first, other]);
    cx.update(|_, app| assert!(!view.read(app).popover_host.read(app).is_open()));
}

#[gpui::test]
fn renumbering_stashes_dismisses_an_open_menu_or_drop_confirmation_for_the_old_slot(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events, _, _workdir) = super::branch::create_tracking_store("stash-stale-menu");
    let repo_id = store.snapshot().active_repo.unwrap();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let saved = stash(0, "aaaa", "save");
    let target = StashTarget::at(std::slice::from_ref(&saved), 0).unwrap();
    for kind in [
        PopoverKind::StashMenu {
            repo_id,
            stash: target.clone(),
        },
        PopoverKind::StashDropConfirm {
            repo_id,
            stash: target.clone(),
        },
    ] {
        replace_stashes(&view, cx, vec![saved.clone()]);
        cx.update(|window, app| {
            view.update(app, |view, cx| {
                view.open_popover_centered(kind.clone(), window, cx)
            })
        });
        replace_stashes(&view, cx, vec![saved.clone(), stash(1, "cccc", "older")]);
        cx.update(|_, app| {
            assert_eq!(
                view.read(app).popover_host.read(app).popover.as_ref(),
                Some(&kind)
            )
        });
        let renumbered = StashEntry {
            index: 1,
            ..saved.clone()
        };
        replace_stashes(&view, cx, vec![stash(0, "bbbb", "save"), renumbered]);
        cx.update(|_, app| {
            assert!(
                !view.read(app).popover_host.read(app).is_open(),
                "{kind:?} must close when its index points at another stash"
            )
        });
    }
}

fn submodule(status: SubmoduleStatus) -> Submodule {
    Submodule {
        path: "vendor/lib".into(),
        recorded_head: CommitId("1111111aaaa".into()),
        checked_out_head: Some(CommitId("2222222bbbb".into())),
        status,
        branch: Some("main".into()),
        url: Some("https://example.com/lib.git".into()),
        nested: false,
        sync: None,
    }
}

#[gpui::test]
fn submodule_pickers_show_the_folder_initials_in_a_badge(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut repo = RepoState::new_opening(
        REPO,
        RepoSpec {
            workdir: "/project".into(),
        },
    );
    repo.open = Loadable::Ready(());
    repo.submodules = Loadable::Ready(Arc::new(vec![Submodule {
        path: "fixtures/syntax_test".into(),
        ..submodule(SubmoduleStatus::UpToDate)
    }]));
    let state = Arc::new(AppState {
        repos: vec![repo],
        active_repo: Some(REPO),
        ..AppState::test_default()
    });
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            crate::view::test_support::push_test_state(this, state, cx)
        });
    });
    for picker in [
        SubmodulePopoverKind::OpenPicker,
        SubmodulePopoverKind::RemovePicker,
    ] {
        cx.update(|window, app| {
            view.read(app).popover_host.clone().update(app, |host, cx| {
                host.open_popover_centered(PopoverKind::submodule(REPO, picker), window, cx);
            });
        });
        crate::view::test_support::redraw(cx);
        let badge = cx
            .debug_bounds("submodule_badge_ST")
            .expect("folder initials");
        let slot = cx
            .debug_bounds("picker_prompt_repository_badge_0")
            .expect("repository badge");
        assert_eq!(badge, slot);
        assert_eq!(badge.size, gpui::size(px(18.), px(18.)));
    }
}

#[gpui::test]
fn a_submodule_menu_explains_its_status_and_offers_the_recorded_commit(
    cx: &mut gpui::TestAppContext,
) {
    let mismatch = menu_model(
        cx,
        |repo| {
            repo.submodules =
                Loadable::Ready(Arc::new(vec![submodule(SubmoduleStatus::HeadMismatch)]))
        },
        PopoverKind::submodule(
            REPO,
            SubmodulePopoverKind::Menu {
                path: "vendor/lib".into(),
            },
        ),
    );
    assert!(description(&mismatch).contains("differs from the one this repository records"));
    assert!(matches!(
        entry(&mismatch, "Update to recorded commit").2,
        ContextMenuAction::UpdateSubmoduleToRecorded { repo_id: REPO, path } if path.as_os_str() == "vendor/lib"
    ));
    assert!(
        !mismatch
            .entry_labels()
            .contains(&"Check out recorded commit")
    );
    assert_eq!(status_lines(&mismatch), ["Head mismatch"]);
    assert!(matches!(
        entry(&mismatch, "Copy URL").2,
        ContextMenuAction::CopyText { subject: "Submodule URL", text } if text == "https://example.com/lib.git"
    ));
    assert!(matches!(
        entry(&mismatch, "Copy recorded SHA").2,
        ContextMenuAction::CopyCommitSha { kind: crate::view::panels::ShaKind::Recorded, commit_id } if commit_id.as_ref() == "1111111aaaa"
    ));
    let labels = mismatch
        .clone()
        .entry_labels_with_extension_entry("Extension entry");
    assert_eq!(
        labels[labels.len() - 2..],
        ["Extension entry", "Remove"],
        "an extension's entries sit above Remove"
    );

    let unloaded = menu_model(
        cx,
        |repo| {
            repo.submodules = Loadable::Ready(Arc::new(vec![Submodule {
                checked_out_head: None,
                ..submodule(SubmoduleStatus::NotInitialized)
            }]))
        },
        PopoverKind::submodule(
            REPO,
            SubmodulePopoverKind::Menu {
                path: "vendor/lib".into(),
            },
        ),
    );
    let (disabled, reason, _) = entry(&unloaded, "Open submodule");
    assert!(disabled);
    assert_eq!(reason.map(AsRef::as_ref), Some("Load the submodule first"));
    assert!(!entry(&unloaded, "Load submodule").0);
    let (disabled, reason, _) = entry(&unloaded, "Reveal in file manager");
    assert!(disabled);
    assert_eq!(reason.map(AsRef::as_ref), Some("Load the submodule first"));
}

fn status_lines(model: &ContextMenuModel) -> Vec<String> {
    model
        .items
        .iter()
        .filter_map(|item| match item {
            ContextMenuItem::Label(label) => Some(AsRef::<str>::as_ref(label).to_owned()),
            _ => None,
        })
        .skip(1)
        .collect()
}

#[gpui::test]
fn a_submodule_menu_words_its_status_as_the_sidebar_row_does(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::{SubmoduleDrift, SubmoduleSync};
    let menu = |cx: &mut gpui::TestAppContext, listed: Submodule| {
        menu_model(
            cx,
            |repo| repo.submodules = Loadable::Ready(Arc::new(vec![listed.clone()])),
            PopoverKind::submodule(
                REPO,
                SubmodulePopoverKind::Menu {
                    path: "vendor/lib".into(),
                },
            ),
        )
    };
    let behind = menu(
        cx,
        Submodule {
            sync: Some(SubmoduleSync {
                drift: Some(SubmoduleDrift {
                    ahead: 0,
                    behind: 2,
                }),
                has_inner_changes: true,
            }),
            ..submodule(SubmoduleStatus::HeadMismatch)
        },
    );
    assert_eq!(status_lines(&behind), ["2 behind, changes"]);
    let changed = menu(
        cx,
        Submodule {
            checked_out_head: Some(CommitId("1111111aaaa".into())),
            sync: Some(SubmoduleSync {
                drift: Some(SubmoduleDrift::default()),
                has_inner_changes: true,
            }),
            ..submodule(SubmoduleStatus::UpToDate)
        },
    );
    assert_eq!(status_lines(&changed), ["Changes"]);
    assert!(
        !changed
            .entry_labels()
            .contains(&"Update to recorded commit"),
        "already at the recorded commit"
    );
    // The guarded update reaches first-level checkouts only.
    let nested = menu(
        cx,
        Submodule {
            nested: true,
            ..submodule(SubmoduleStatus::HeadMismatch)
        },
    );
    assert!(matches!(
        entry(&nested, "Check out recorded commit").2,
        ContextMenuAction::LoadSubmodule { repo_id: REPO, .. }
    ));
    assert!(!nested.entry_labels().contains(&"Update to recorded commit"));
}

/// Every section header menu, with its section's key and title.
fn section_menus() -> Vec<(PopoverKind, &'static str, &'static str)> {
    use crate::view::branch_sidebar as keys;
    vec![
        (
            PopoverKind::worktree(REPO, WorktreePopoverKind::SectionMenu),
            keys::SidebarSection::Worktrees.storage_key(),
            "Worktrees",
        ),
        (
            PopoverKind::BranchSectionMenu {
                repo_id: REPO,
                section: BranchSection::Local,
            },
            keys::local_section_storage_key(),
            "Local Branches",
        ),
        (
            PopoverKind::BranchSectionMenu {
                repo_id: REPO,
                section: BranchSection::Remote,
            },
            keys::remote_section_storage_key(),
            "Remote Branches",
        ),
        (
            PopoverKind::submodule(REPO, SubmodulePopoverKind::SectionMenu),
            keys::submodules_section_storage_key(),
            "Submodules",
        ),
        (
            PopoverKind::annex(REPO, AnnexPopoverKind::SectionMenu),
            keys::SidebarSection::Annex.storage_key(),
            "git-annex",
        ),
        (
            PopoverKind::StashSectionMenu { repo_id: REPO },
            keys::stash_section_storage_key(),
            "Stashes",
        ),
        (
            PopoverKind::shelf(REPO, crate::view::ShelfPopoverKind::SectionMenu),
            keys::SidebarSection::Shelf.storage_key(),
            "Shelf",
        ),
        (
            PopoverKind::TagSectionMenu { repo_id: REPO },
            keys::tags_section_storage_key(),
            "Tags",
        ),
    ]
}

#[gpui::test]
fn section_menu_actions_omit_trailing_ellipses(cx: &mut gpui::TestAppContext) {
    for (kind, _, title) in section_menus() {
        let model = menu_model(cx, |_| {}, kind);
        for label in model.entry_labels() {
            assert!(
                !label.ends_with('…') && !label.ends_with("..."),
                "{title} action {label:?} ends with an ellipsis"
            );
        }
    }
}

#[gpui::test]
fn every_section_menu_ends_with_hiding_its_section(cx: &mut gpui::TestAppContext) {
    for (kind, key, title) in section_menus() {
        let model = menu_model(cx, |_| {}, kind);
        let label = format!("Hide {title}");
        let Some(ContextMenuItem::Entry {
            label: last,
            disabled_reason,
            action,
            ..
        }) = model.items.last()
        else {
            panic!("{title}: the menu ends with an entry");
        };
        assert_eq!(last.as_ref(), label);
        assert!(disabled_reason.is_none(), "{title}");
        assert!(
            **action
                == ContextMenuAction::HideSidebarSection {
                    section_key: key.into()
                },
            "{title}: it hides its own section"
        );
        // Apart from the menu's own entries, when it has any.
        let entries = model.entry_labels().len();
        let before = &model.items[model.items.len() - 2];
        if entries > 1 {
            assert!(
                matches!(before, ContextMenuItem::Separator),
                "{title}: a separator sets it apart"
            );
        } else {
            assert!(
                matches!(before, ContextMenuItem::Header(_)),
                "{title}: alone it follows the header"
            );
        }
        assert_eq!(
            model
                .entry_labels()
                .iter()
                .filter(|entry| entry.starts_with("Hide "))
                .count(),
            1,
            "{title}"
        );
    }
    // No other menu hides a section.
    let model = menu_model(
        cx,
        |_| {},
        PopoverKind::ExplorerSettingsMenu { repo_id: REPO },
    );
    assert!(
        !model
            .entry_labels()
            .iter()
            .any(|entry| entry.starts_with("Hide ")),
        "{:?}",
        model.entry_labels()
    );
}

#[gpui::test]
fn the_hide_entry_hides_its_section_from_the_list_and_the_rail(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                REPO,
                RepoSpec {
                    workdir: std::env::temp_dir().join("gitcomet_ui_test_hide_section"),
                },
            );
            repo.stashes = Loadable::Ready(Arc::new(vec![stash(0, "aaaa", "On main: x")]));
            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(REPO),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
        });
    });
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    let stash_key = crate::view::branch_sidebar::stash_section_storage_key();
    // Whether the list has the Stashes header, a stash row, and a rail icon.
    let shown = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            pane.update(app, |pane, _| {
                let presentation = pane.branch_sidebar_presentation_cached().unwrap();
                (
                    presentation.structure.headers.contains_key(stash_key),
                    presentation
                        .rows
                        .iter()
                        .any(|row| matches!(row, BranchSidebarRow::StashItem { .. })),
                    pane.collapsed_sidebar_items().iter().any(|item| {
                        item.section == CollapsedSidebarSection::Builtin(SidebarSection::Stashes)
                    }),
                )
            })
        })
    };
    assert_eq!(shown(cx), (true, true, true));

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                let model = host
                    .context_menu_model(&PopoverKind::StashSectionMenu { repo_id: REPO }, cx)
                    .unwrap();
                let (_, _, action) = entry(&model, "Hide Stashes");
                host.context_menu_activate_action(action.clone(), window, cx);
            })
        })
    });
    // The change goes to every window once this update is over.
    cx.run_until_parked();
    assert_eq!(shown(cx), (false, false, false));
    cx.update(|_, app| {
        assert_eq!(
            **pane.read(app).hidden_sections(),
            BTreeSet::from([stash_key.to_string()])
        );
        assert_eq!(
            *view
                .read(app)
                .ui_model
                .read(app)
                .preferences
                .sidebar
                .hidden_sections,
            BTreeSet::from([stash_key.to_string()]),
            "a window opened later starts from the same set"
        );
    });
}

/// An extension that adds one section, as GitComet Pro's coding agents do.
struct Agents;

impl gitcomet_extension_api::Extension for Agents {
    fn id(&self) -> gitcomet_extension_api::ExtensionId {
        gitcomet_extension_api::ExtensionId::new("com.example.agents").unwrap()
    }

    fn register(&self, r: &mut gitcomet_extension_api::Registrar) {
        use gitcomet_extension_api::{
            HostedAction, SidebarProvider, SidebarRow, SidebarSectionRows, SlotSignal,
        };
        r.sidebar_provider(
            "agents",
            SidebarProvider::new(SlotSignal::default(), |_, _| {
                vec![SidebarSectionRows::new(
                    "agents",
                    "Coding agents",
                    vec![SidebarRow::new(
                        "one",
                        "one",
                        HostedAction::new("Open", |_| {}),
                    )],
                )]
            }),
        );
    }
}

#[gpui::test]
fn a_contributed_section_gets_a_menu_that_hides_it_by_its_id(cx: &mut gpui::TestAppContext) {
    use crate::view::panes::hidden_sections;

    cx.update(|cx| {
        crate::view::extension_host::install(
            gitcomet_extension_api::Registry::build(vec![Box::new(Agents)]).unwrap(),
            cx,
        )
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut repo = RepoState::new_opening(
        REPO,
        RepoSpec {
            workdir: "/tmp/gitcomet_ui_test_contributed_section_menu".into(),
        },
    );
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    let state = Arc::new(AppState {
        active_repo: Some(REPO),
        repos: vec![repo],
        ..AppState::test_default()
    });
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            crate::view::test_support::push_test_state(view, state, cx)
        });
        crate::view::extension_host::window_opened(&view, cx);
    });
    cx.run_until_parked();
    crate::view::test_support::redraw(cx);
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    let sections = cx.update(|_, app| pane.read(app).contributed_hideable_sections());
    let [section] = sections.as_slice() else {
        panic!("one contributed section: {sections:?}");
    };
    assert_eq!(section.title.as_ref(), "Coding agents");
    assert!(
        section
            .key
            .starts_with("section:extension:com.example.agents"),
        "{}",
        section.key
    );
    let key = section.key.clone();
    let menu = PopoverKind::SidebarSectionMenu {
        repo_id: REPO,
        section_key: key.clone(),
        title: "Coding agents".into(),
    };
    // The pane hands out that menu for the section, and none for a section
    // no extension has any more: there is no title to hide it by.
    cx.update(|_, app| {
        let pane = pane.read(app);
        assert_eq!(
            pane.section_header_menu(&CollapsedSidebarSection::for_key(&key), REPO)
                .map(|(_, kind)| kind),
            Some(menu.clone())
        );
        assert_eq!(
            pane.section_header_menu(
                &CollapsedSidebarSection::for_key("section:extension:com.example.gone/gone"),
                REPO
            ),
            None
        );
        assert_eq!(
            pane.section_header_menu(
                &CollapsedSidebarSection::Builtin(SidebarSection::Stashes),
                REPO
            )
            .map(|(_, kind)| kind),
            Some(PopoverKind::StashSectionMenu { repo_id: REPO })
        );
    });

    // A right-click on the header and its "⋮" both open the section's menu.
    assert_eq!(
        crate::view::test_support::right_click_menu(cx, &view, "sidebar_contribution_header_0"),
        Some(menu.clone())
    );
    let header_ix = cx.update(|_, app| {
        pane.update(app, |pane, _| {
            pane.branch_sidebar_presentation_cached()
                .unwrap()
                .structure
                .headers[&key]
        })
    });
    assert!(
        cx.debug_bounds(format!("sidebar_section_{header_ix}_actions").leak())
            .is_some()
    );

    // The menu holds the one entry, straight under its header.
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                let model = host.context_menu_model(&menu, cx).unwrap();
                assert_eq!(model.entry_labels(), ["Hide Coding agents"]);
                assert_eq!(model.items.len(), 2);
                assert!(
                    matches!(&model.items[0], ContextMenuItem::Header(title) if title.as_ref() == "Coding agents")
                );
                let (_, _, action) = entry(&model, "Hide Coding agents");
                host.context_menu_activate_action(action.clone(), window, cx);
            })
        })
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        pane.update(app, |pane, _| {
            assert_eq!(**pane.hidden_sections(), BTreeSet::from([key.to_string()]));
            let presentation = pane.branch_sidebar_presentation_cached().unwrap();
            assert!(!presentation.rows.iter().any(|row| matches!(
                row,
                BranchSidebarRow::ContributionHeader { .. }
                    | BranchSidebarRow::ContributionItem { .. }
            )));
            assert!(
                !pane
                    .collapsed_sidebar_items()
                    .iter()
                    .any(|item| item.section == CollapsedSidebarSection::Contributed(key.clone())),
                "the rail does not offer it"
            );
        });
    });
    // Settings still has its name to show it again by. Asked outside the
    // window's own update, as the settings window asks.
    assert_eq!(
        cx.cx
            .update(|app| hidden_sections::known_contributed_sections(app)),
        [hidden_sections::HideableSection {
            key,
            title: "Coding agents".into(),
            placement: Some(gitcomet_extension_api::SidebarPlacement::End),
        }]
    );
}

#[gpui::test]
fn menu_and_picker_refuse_stale_inactive_and_read_only_stash_targets(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events, repo, _workdir) =
        super::branch::create_tracking_store("stash-entry-points");
    let repo_id = store.snapshot().active_repo.unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let entries = vec![stash(0, "chosen", "same message")];
    *repo.stashes.lock().unwrap() = entries.clone();
    replace_stashes(&view, cx, entries);
    let state = store.snapshot();
    let target = state.repos[0].stash_targets().next().unwrap();
    // Simulate each change after the list was drawn but before the UI observes it.
    for case in [
        "available",
        "inactive",
        "bare",
        "replaced",
        "renumbered",
        "read-only",
    ] {
        store.replace_snapshot_for_test(stash_snapshot(&state, repo_id, case));
        cx.update(|window, app| {
            view.read(app).popover_host.clone().update(app, |host, cx| {
                if case == "read-only" {
                    host.store.disable_commands();
                }
                let allowed = case == "available";
                let menu = ContextMenuAction::Stash {
                    purpose: StashPickerPurpose::Drop,
                    repo_id,
                    stash: target.clone(),
                };
                host.context_menu_activate_action(menu, window, cx);
                assert_eq!(
                    matches!(host.popover, Some(PopoverKind::StashDropConfirm { .. })),
                    allowed,
                    "menu {case}"
                );
                host.close_popover(cx);
                super::super::stash_picker_prompt::activate(
                    host,
                    repo_id,
                    StashPickerPurpose::Drop,
                    target.clone(),
                    window,
                    cx,
                );
                assert_eq!(
                    matches!(host.popover, Some(PopoverKind::StashDropConfirm { .. })),
                    allowed,
                    "picker {case}"
                );
                host.close_popover(cx);
            });
        });
    }
    assert!(repo.actions().is_empty());
}

fn stash_snapshot(state: &AppState, repo_id: RepoId, case: &str) -> Arc<AppState> {
    let mut live = state.clone();
    match case {
        "bare" => live.repos[0].repository_mode = Some(gitcomet_core::domain::RepositoryMode::Bare),
        "inactive" => live.active_repo = None,
        "replaced" => {
            let mut other = RepoState::new_opening(repo_id, live.repos[0].spec.clone());
            other.stashes = live.repos[0].stashes.clone();
            other.open = Loadable::Ready(());
            live.repos[0] = other;
        }
        "renumbered" => {
            live.repos[0].stashes = Loadable::Ready(Arc::new(vec![
                stash(0, "other", "same message"),
                stash(1, "chosen", "same message"),
            ]))
        }
        _ => {}
    }
    Arc::new(live)
}

#[gpui::test]
fn stash_drop_rechecks_the_live_repository_after_the_confirmation_opens(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::test_support::drain_store_worker;

    let (store, events, repo, _dir) = super::branch::create_tracking_store("stash-drop-live");
    let repo_id = store.snapshot().active_repo.unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let entries = vec![stash(0, "chosen", "same message")];
    *repo.stashes.lock().unwrap() = entries.clone();
    replace_stashes(&view, cx, entries);
    let shown = store.snapshot();
    let target = shown.repos[0].stash_targets().next().unwrap();
    // Only the live snapshot changes. The backend would happily drop slot 0.
    for case in [
        "inactive",
        "replaced",
        "bare",
        "renumbered",
        "read-only",
        "available",
    ] {
        store.replace_snapshot_for_test(shown.clone());
        // A load during the replacement case can retire the original backend.
        // Restore the handle along with its repository lifetime for each click.
        store.insert_repo_for_test(repo_id, repo.clone());
        cx.update(|window, app| {
            view.read(app).popover_host.clone().update(app, |host, cx| {
                host.open_popover_centered(
                    PopoverKind::StashDropConfirm {
                        repo_id,
                        stash: target.clone(),
                    },
                    window,
                    cx,
                );
            });
        });
        crate::test_support::refresh_and_draw(cx);
        store.replace_snapshot_for_test(stash_snapshot(&shown, repo_id, case));
        let original = cx.update(|_, app| {
            view.read(app).popover_host.clone().update(app, |host, _| {
                let original = host.store.clone();
                if case == "read-only" {
                    host.store.disable_commands();
                }
                original
            })
        });
        super::branch::click_debug_selector(cx, "stash_drop_confirm_go");
        cx.update(|_, app| {
            view.read(app).popover_host.clone().update(app, |host, _| {
                host.store = original;
                assert!(!host.is_open(), "confirmation was not clicked in {case}");
            });
        });
        drain_store_worker(&view, cx);
        if case == "available" {
            super::branch::wait_until("drop confirmed stash", || !repo.actions().is_empty());
            assert_eq!(repo.actions(), ["stash drop 0"]);
        } else {
            assert_eq!(
                store.snapshot().repos[0].ops_rev,
                shown.repos[0].ops_rev,
                "incorrect action in {case}"
            );
            assert!(repo.actions().is_empty(), "{case}");
        }
    }
}
