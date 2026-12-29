use super::*;
use gitcomet_core::domain::{Branch, RemoteBranch, RepoSpec};
use gitcomet_state::model::{AppState, Loadable, RepoState};

fn open_repo(repo_id: RepoId, workdir: &str) -> RepoState {
    let mut repo = RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: workdir.into(),
        },
    );
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo
}

#[gpui::test]
fn commit_prompt_field_aligns_with_its_footer_and_scrolls_inside_the_border(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let repo_id = RepoId(1);
    store.replace_snapshot_for_test(Arc::new(AppState {
        repos: vec![open_repo(repo_id, "/tmp/commit-prompt-field-layout")],
        active_repo: Some(repo_id),
        ..AppState::test_default()
    }));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let (input, scroll) = cx.update(|window, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| {
            host.open_popover_centered(PopoverKind::CommitPrompt { repo_id }, window, cx);
            (
                host.commit_prompt_message_input.clone(),
                host.commit_prompt_message_scroll.clone(),
            )
        })
    });
    for percent in [100, 150] {
        cx.update(|_, app| crate::ui_scale::set_default(app, percent));
        for message in [
            "A commit message".to_owned(),
            "A commit message\n".repeat(50),
        ] {
            cx.update(|_, app| input.update(app, |input, cx| input.set_text(message.clone(), cx)));
            for _ in 0..4 {
                crate::test_support::refresh_and_draw(cx);
            }
            let field = cx.debug_bounds("scrollable_text_input_field").unwrap();
            let submit = cx.debug_bounds("commit_prompt_submit").unwrap();
            let author = cx
                .debug_bounds("commit_prompt_author_line_empty")
                .expect("space for the author");
            let rule = cx.debug_bounds("commit_prompt_rule").unwrap();
            assert!(
                ((field.top() - rule.bottom()) - (submit.top() - author.bottom())).abs()
                    <= gpui::px(1.0),
                "the field and the author must have equal spacing above and below"
            );
            assert!(
                (field.right() - submit.right()).abs() <= gpui::px(1.0),
                "the field border must fill the same width as the footer"
            );
            assert!(field.size.height <= gpui::px(200.0 * percent as f32 / 100.0) + gpui::px(1.0));
            assert_eq!(
                scroll.max_offset().y > gpui::px(0.0),
                message.contains('\n')
            );
            let viewport = scroll.bounds();
            assert!(viewport.left() >= field.left() && viewport.right() <= field.right());
        }
    }
}

#[gpui::test]
fn commit_prompt_shows_the_author_as_soon_as_git_answers(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::commit_identity::{CommitAuthors, CommitIdentity, CommitIdentityState};

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let repo_id = RepoId(1);
    let mut state = AppState {
        repos: vec![open_repo(repo_id, "/tmp/commit-prompt-author")],
        active_repo: Some(repo_id),
        ..AppState::test_default()
    };
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let push = |cx: &mut gpui::VisualTestContext, state: &AppState| {
        let state = Arc::new(state.clone());
        cx.update(|_, app| {
            view.update(app, |this, cx| {
                crate::view::test_support::push_test_state(this, state, cx)
            })
        });
        cx.run_until_parked();
    };
    let host = cx.update(|_, app| view.read(app).popover_host.clone());
    cx.update(|window, app| {
        host.update(app, |host, cx| {
            host.open_popover_centered(PopoverKind::CommitPrompt { repo_id }, window, cx);
        });
    });
    cx.run_until_parked();
    let empty = cx
        .debug_bounds("commit_prompt_author_line_empty")
        .expect("space for the answer");

    let me = CommitIdentityState::Known(CommitIdentity {
        name: "me".into(),
        email: "me@example.invalid".into(),
    });
    state.repos[0].commit_authors = Some(Arc::new(CommitAuthors {
        author: me.clone(),
        committer: me,
        picked: None,
        amended: None,
    }));
    state.repos[0].commit_authors_rev += 1;
    push(cx, &state);
    assert_eq!(cx.debug_bounds("commit_prompt_author_line"), Some(empty));

    let picked = CommitIdentity {
        name: "picked".into(),
        email: "picked@example.invalid".into(),
    };
    Arc::make_mut(state.repos[0].commit_authors.as_mut().unwrap()).picked = Some(picked);
    state.repos[0].commit_authors_rev += 1;
    push(cx, &state);
    let tooltip = crate::kit::test_support::hover_tooltip(cx, "commit_prompt_author_line");
    assert!(tooltip.is_some_and(|text| text.starts_with("The cherry-pick keeps")));

    state.commit_identity_resolver_installed = true;
    push(cx, &state);
    assert!(cx.debug_bounds("commit_prompt_submit").is_some());
    assert!(cx.debug_bounds("commit_prompt_author_line").is_none());
}

#[gpui::test]
fn clean_repo_disables_commit_prompt_submission(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let repo_id = RepoId(1);
    let mut repo = open_repo(repo_id, "/tmp/clean-commit-prompt");
    repo.staged_status = Loadable::Ready(Arc::new(Vec::new()));
    store.replace_snapshot_for_test(Arc::new(AppState {
        repos: vec![repo],
        active_repo: Some(repo_id),
        ..AppState::test_default()
    }));

    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CommitPrompt { repo_id },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
                host.commit_prompt_message_input
                    .update(cx, |input, cx| input.set_text("Commit message", cx));

                assert!(
                    host.commit_prompt_disabled_reason(cx).is_some(),
                    "expected a clean repo to disable the Commit button"
                );
                host.submit_commit_prompt(window, cx);
                assert!(
                    matches!(host.popover, Some(PopoverKind::CommitPrompt { .. })),
                    "expected disabled submission to keep the dialog open"
                );
            });
        });
    });
}

#[gpui::test]
fn commit_prompt_restores_drafts_per_repo(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let repo_a = RepoId(11);
    let repo_b = RepoId(12);
    store.replace_snapshot_for_test(Arc::new(AppState {
        repos: vec![
            open_repo(repo_a, "/tmp/commit-prompt-a"),
            open_repo(repo_b, "/tmp/commit-prompt-b"),
        ],
        active_repo: Some(repo_a),
        ..AppState::test_default()
    }));

    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                let anchor = gpui::point(gpui::px(120.0), gpui::px(72.0));
                host.open_popover_at(
                    PopoverKind::CommitPrompt { repo_id: repo_a },
                    anchor,
                    window,
                    cx,
                );
                host.commit_prompt_message_input
                    .update(cx, |input, cx| input.set_text("repo A draft", cx));
                host.dismiss_prompt_popover(window, cx);

                host.open_popover_at(
                    PopoverKind::CommitPrompt { repo_id: repo_b },
                    anchor,
                    window,
                    cx,
                );
                assert_eq!(host.commit_prompt_message_input.read(cx).text(), "");
                host.commit_prompt_message_input
                    .update(cx, |input, cx| input.set_text("repo B draft", cx));
                host.dismiss_prompt_popover(window, cx);

                host.open_popover_at(
                    PopoverKind::CommitPrompt { repo_id: repo_a },
                    anchor,
                    window,
                    cx,
                );
                assert_eq!(
                    host.commit_prompt_message_input.read(cx).text(),
                    "repo A draft"
                );
                host.dismiss_prompt_popover(window, cx);

                host.open_popover_at(
                    PopoverKind::CommitPrompt { repo_id: repo_b },
                    anchor,
                    window,
                    cx,
                );
                assert_eq!(
                    host.commit_prompt_message_input.read(cx).text(),
                    "repo B draft"
                );
            });
        });
    });
}

fn submit_prompt_with_staged_repo(
    cx: &mut gpui::TestAppContext,
    repo_id: RepoId,
) -> (
    gpui::Entity<GitCometView>,
    RepoState,
    &mut gpui::VisualTestContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let mut repo = open_repo(repo_id, "/tmp/commit-prompt-submit");
    repo.staged_status = Loadable::Ready(Arc::new(Vec::new()));
    repo.merge_commit_message = Loadable::Ready(Some("Merge branch 'topic'".to_string()));
    store.replace_snapshot_for_test(Arc::new(AppState {
        repos: vec![repo.clone()],
        active_repo: Some(repo_id),
        ..AppState::test_default()
    }));

    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                let anchor = gpui::point(gpui::px(120.0), gpui::px(72.0));
                host.open_popover_at(PopoverKind::CommitPrompt { repo_id }, anchor, window, cx);
                host.commit_prompt_message_input
                    .update(cx, |input, cx| input.set_text("finish merge", cx));
                assert!(host.commit_prompt_disabled_reason(cx).is_none());
                host.submit_commit_prompt(window, cx);
            });
        });
    });
    (view, repo, cx)
}

fn reopened_prompt_text(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    repo_id: RepoId,
) -> String {
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                let anchor = gpui::point(gpui::px(120.0), gpui::px(72.0));
                host.open_popover_at(PopoverKind::CommitPrompt { repo_id }, anchor, window, cx);
                host.commit_prompt_message_input.read(cx).text().to_string()
            })
        })
    })
}

#[gpui::test]
fn successful_commit_prompt_submission_clears_draft(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(21);
    let (view, mut repo, cx) = submit_prompt_with_staged_repo(cx, repo_id);

    // The commit ends the merge.
    repo.merge_commit_message = Loadable::Ready(None);
    finish_commit(cx, &view, vec![repo]);

    assert_eq!(reopened_prompt_text(&view, cx, repo_id), "");
}

/// The commit in the first of `repos` succeeds; the last one is active.
fn finish_commit(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    mut repos: Vec<RepoState>,
) {
    repos[0]
        .feedback_mut()
        .push_command_result(gitcomet_state::model::CommandLogEntry {
            kind: gitcomet_state::model::CommandLogKind::Other,
            time: std::time::UNIX_EPOCH,
            ok: true,
            command: "Commit".to_string(),
            summary: "Commit: test".to_string(),
            stdout: "".into(),
            stderr: "".into(),
            announce_success: true,
            handled_by_prompt: false,
            failure_id: None,
            hook_operation_id: None,
            source: gitcomet_state::model::CommandSource::User,
        });
    push_repos(cx, view, repos);
}

/// Shows `repos` with the last one active.
fn push_repos(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    repos: Vec<RepoState>,
) {
    let state = Arc::new(AppState {
        active_repo: repos.last().map(|repo| repo.id),
        repos,
        ..AppState::test_default()
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            crate::view::test_support::push_test_state(this, state, cx);
        });
    });
    cx.run_until_parked();
}

/// The dialog on a repository with the template "{ticket}: ", on a branch
/// for ABC-1, during the merge `merging` names.
fn dialog_with_a_template<'a>(
    cx: &'a mut gpui::TestAppContext,
    repo_id: RepoId,
    merging: Option<&str>,
) -> (gpui::Entity<GitCometView>, &'a mut gpui::VisualTestContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let mut repo = open_repo(repo_id, "/tmp/commit-prompt-template");
    repo.merge_commit_message = Loadable::Ready(merging.map(str::to_string));
    repo.head_branch = Loadable::Ready("feat/ABC-1".into());
    repo.commit_template = Some("{ticket}: ".into());
    store.replace_snapshot_for_test(Arc::new(AppState {
        repos: vec![repo],
        active_repo: Some(repo_id),
        ..AppState::test_default()
    }));
    cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx))
}

/// The first repository, with something staged.
fn shown_repo(cx: &mut gpui::VisualTestContext, view: &gpui::Entity<GitCometView>) -> RepoState {
    let mut repo = cx.update(|_, app| view.read(app).popover_host.read(app).state.repos[0].clone());
    repo.staged_status = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::FileStatus {
        path: "x".into(),
        kind: gitcomet_core::domain::FileStatusKind::Modified,
        conflict: None,
        submodule: None,
    }]));
    repo.staged_status_rev += 1;
    repo
}

/// The dialog's text and why Commit is off, after typing `text` and reopening it.
fn reopen_dialog(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    repo_id: RepoId,
    text: Option<&str>,
) -> (String, Option<&'static str>) {
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                if let Some(text) = text {
                    host.commit_prompt_message_input
                        .update(cx, |input, cx| input.set_text(text.to_string(), cx));
                }
                host.dismiss_prompt_popover(window, cx);
                let anchor = gpui::point(gpui::px(120.0), gpui::px(72.0));
                host.open_popover_at(PopoverKind::CommitPrompt { repo_id }, anchor, window, cx);
                (
                    host.commit_prompt_message_input.read(cx).text().to_string(),
                    host.commit_prompt_disabled_reason(cx),
                )
            })
        })
    })
}

#[gpui::test]
fn the_commit_dialog_starts_with_the_projects_template(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(23);
    let (view, cx) = dialog_with_a_template(cx, repo_id, None);
    let template = "ABC-1: ";
    for text in [None, None, Some("")] {
        let (shown, blocked) = reopen_dialog(cx, &view, repo_id, text);
        assert_eq!(shown, template, "an untouched template is no draft");
        assert!(blocked.is_some());
    }
    let typed = "ABC-1: typed";
    assert_eq!(reopen_dialog(cx, &view, repo_id, Some(typed)).0, typed);
}

fn commit_box_text(cx: &mut gpui::VisualTestContext, view: &gpui::Entity<GitCometView>) -> String {
    cx.update(|_, app| {
        let details = view.read(app).details_pane.read(app);
        details.commit_message_editor.read(app).text(app)
    })
}

fn commit_from_dialog(cx: &mut gpui::VisualTestContext, view: &gpui::Entity<GitCometView>) {
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                assert_eq!(host.commit_prompt_disabled_reason(cx), None);
                host.submit_commit_prompt(window, cx);
            });
        });
    });
}

/// Committing from the dialog, with Git's message or another, uses up what
/// Git prepared: nothing may offer it for the next commit.
#[gpui::test]
fn a_revert_committed_from_the_dialog_leaves_the_commit_box(cx: &mut gpui::TestAppContext) {
    let revert = "Revert \"x\"\n\nThis reverts commit 1.\n";
    let template = "ABC-1: ";
    let repo_id = RepoId(25);
    for (message, leave_tab, amend) in [
        (None, false, false),
        (Some("Take x back"), false, false),
        (None, true, false),
        (None, false, true),
    ] {
        let (view, cx) = dialog_with_a_template(cx, repo_id, None);
        let mut repo = shown_repo(cx, &view);
        repo.suggested_commit_message = Some(revert.into());
        repo.suggested_commit_message_rev += 1;
        push_repos(cx, &view, vec![repo.clone()]);
        assert_eq!(commit_box_text(cx, &view).trim(), revert.trim());
        let toggle_amend = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, app| {
                let details = view.read(app).details_pane.clone();
                details.update(app, |pane, cx| {
                    pane.toggle_commit_amend(cx);
                    assert_eq!(pane.amend_toggle_disabled_reason(), None);
                });
            });
        };
        if amend {
            toggle_amend(cx);
            assert_ne!(commit_box_text(cx, &view).trim(), revert.trim());
        }
        let offered = reopen_dialog(cx, &view, repo_id, None).0;
        assert_eq!(offered.trim(), revert.trim());
        if message.is_some() {
            reopen_dialog(cx, &view, repo_id, message);
        }
        commit_from_dialog(cx, &view);

        let mut repos = vec![repo];
        if leave_tab {
            repos.push(open_repo(RepoId(26), "/tmp/another-tab"));
            push_repos(cx, &view, repos.clone());
        }
        finish_commit(cx, &view, repos.clone());
        if leave_tab {
            repos.rotate_right(1);
            push_repos(cx, &view, repos);
        }
        if amend {
            toggle_amend(cx);
        }
        assert_eq!(commit_box_text(cx, &view), template);
        let (offered, blocked) = reopen_dialog(cx, &view, repo_id, None);
        assert_eq!(offered, template);
        assert!(blocked.is_some());
    }
}

/// The store keeps a merge's message after its commit until Git has answered.
#[gpui::test]
fn a_committed_merge_offers_its_message_no_more(cx: &mut gpui::TestAppContext) {
    let merge = "Merge branch 'x'";
    let template = "ABC-1: ";
    let repo_id = RepoId(27);
    for from_box in [false, true] {
        let (view, cx) = dialog_with_a_template(cx, repo_id, Some(merge));
        assert_eq!(commit_box_text(cx, &view), merge);
        let mut repo = shown_repo(cx, &view);
        push_repos(cx, &view, vec![repo.clone()]);
        if from_box {
            cx.update(|window, app| {
                let details = view.read(app).details_pane.clone();
                details.update(app, |pane, cx| {
                    assert!(pane.submit_commit(false, window, cx));
                });
            });
        } else {
            reopen_dialog(cx, &view, repo_id, None);
            commit_from_dialog(cx, &view);
        }
        assert_eq!(reopen_dialog(cx, &view, repo_id, None).0, merge);

        finish_commit(cx, &view, vec![repo.clone()]);
        let shown = cx.update(|_, app| {
            let host = view.read(app).popover_host.read(app);
            host.commit_prompt_message_input
                .read(app)
                .text()
                .to_string()
        });
        assert_eq!(shown, template, "the open dialog");
        assert_eq!(commit_box_text(cx, &view), template);
        assert_eq!(reopen_dialog(cx, &view, repo_id, None).0, template);

        repo.merge_commit_message = Loadable::Ready(None);
        repo.merge_message_rev += 1;
        push_repos(cx, &view, vec![repo.clone()]);
        assert_eq!(reopen_dialog(cx, &view, repo_id, None).0, template);

        repo.merge_commit_message = Loadable::Ready(Some(merge.into()));
        repo.merge_message_rev += 1;
        push_repos(cx, &view, vec![repo]);
        assert_eq!(commit_box_text(cx, &view), merge, "a later merge");
        assert_eq!(reopen_dialog(cx, &view, repo_id, None).0, merge);
    }
}

#[gpui::test]
fn the_commit_dialog_starts_with_the_message_of_a_merge(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(24);
    let merge = "Merge branch 'topic'";
    let (view, cx) = dialog_with_a_template(cx, repo_id, Some(merge));
    let reopened = reopen_dialog(cx, &view, repo_id, None);
    assert_eq!(
        reopened,
        (merge.to_string(), None),
        "Git's message can be committed"
    );
    let cleared = reopen_dialog(cx, &view, repo_id, Some(""));
    assert_eq!(cleared.0, merge, "clearing it keeps no draft either");
    let edited = "Merge the topic";
    assert_eq!(reopen_dialog(cx, &view, repo_id, None).0, merge);
    let drafts = cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        host.commit_prompt_message.drafts.len()
    });
    assert_eq!(
        drafts, 0,
        "Git's own message is no draft to show after the merge"
    );
    assert_eq!(reopen_dialog(cx, &view, repo_id, Some(edited)).0, edited);
}

#[gpui::test]
fn failed_commit_prompt_submission_keeps_draft(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(22);
    let (view, _repo, cx) = submit_prompt_with_staged_repo(cx, repo_id);

    drain_and_sync_store(&view, cx);

    assert_eq!(reopened_prompt_text(&view, cx, repo_id), "finish merge");
}

/// The "Merge into current" entry and the dialog it opens must agree.
///
/// The entry used to resolve the destination through `active_repo()`, which is
/// `None` for a commit belonging to any *other* open repository, so with two
/// repositories open the menu read "into HEAD" while the confirmation it opened
/// -- which resolves through `state.repos` -- read "into release". The same
/// split left the entry enabled for a repository the dialog was about to
/// refuse.
#[gpui::test]
fn merge_entry_names_and_gates_on_the_commits_own_repository(cx: &mut gpui::TestAppContext) {
    fn merge_entry(
        cx: &mut gpui::VisualTestContext,
        view: &gpui::Entity<GitCometView>,
        repo_id: RepoId,
        commit_id: &CommitId,
    ) -> (String, bool) {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(
                        &PopoverKind::CommitMenu {
                            repo_id,
                            commit_id: commit_id.clone(),
                            refs: CommitMenuRefs::All,
                        },
                        cx,
                    )
                })
            })
        })
        .expect("expected a commit context menu model")
        .submenu("Merge")
        .items
        .iter()
        .find_map(|item| match item {
            ContextMenuItem::Entry {
                label,
                disabled_reason,
                ..
            } if label.starts_with("Merge ") => {
                Some((label.to_string(), disabled_reason.is_some()))
            }
            _ => None,
        })
        .expect("expected the merge entry")
    }

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let active_id = RepoId(1);
    let other_id = RepoId(2);
    let commit_id = CommitId("0123456789abcdef".into());

    let apply = |cx: &mut gpui::VisualTestContext, other_busy: bool| {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                let mut active = open_repo(active_id, "/tmp/merge-entry-active");
                active.head_branch = Loadable::Ready("active-branch".into());
                let mut other = open_repo(other_id, "/tmp/merge-entry-other");
                other.head_branch = Loadable::Ready("release".into());
                other.local_actions_in_flight = u32::from(other_busy);

                let state = Arc::new(AppState {
                    repos: vec![active, other],
                    active_repo: Some(active_id),
                    ..AppState::test_default()
                });
                this.state = Arc::clone(&state);
                this.ui_model
                    .update(cx, |model, cx| model.set_state(state, cx));
                cx.notify();
            });
        });
    };

    apply(cx, false);

    let (active_label, _) = merge_entry(cx, &view, active_id, &commit_id);
    assert!(
        active_label.ends_with(" into active-branch"),
        "the active repository still names its own head: {active_label:?}"
    );

    let (other_label, other_disabled) = merge_entry(cx, &view, other_id, &commit_id);
    assert!(
        other_label.ends_with(" into release"),
        "the entry must name the destination its confirmation dialog will: {other_label:?}"
    );
    assert!(
        !other_disabled,
        "an idle repository's commit is mergeable from any menu"
    );

    // And readiness comes from that same repository, not from the active one.
    apply(cx, true);
    let (_, other_disabled) = merge_entry(cx, &view, other_id, &commit_id);
    assert!(
        other_disabled,
        "a busy repository's entry must be disabled, not offered and then refused"
    );
    let (_, active_disabled) = merge_entry(cx, &view, active_id, &commit_id);
    assert!(
        !active_disabled,
        "the other repository being busy says nothing about this one"
    );
}

#[gpui::test]
fn copy_branch_name_entries_follow_the_commits_branches(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(1);
    // The active tab is a different, empty repository: the entries must come
    // from the repository the menu was opened for.
    let active_id = RepoId(2);
    let commit_id = CommitId("0123456789abcdef".into());
    let other_commit = CommitId("fedcba9876543210".into());
    let local = |name: &str, target: &CommitId| Branch {
        name: name.into(),
        target: target.clone(),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    };
    let remote = |name: &str, target: &CommitId| RemoteBranch {
        remote: "origin".into(),
        name: name.into(),
        target: target.clone(),
    };

    let copy_entries = |cx: &mut gpui::VisualTestContext,
                        branches: Vec<Branch>,
                        remote_branches: Vec<RemoteBranch>| {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                let mut repo = open_repo(repo_id, "/tmp/copy-branch-name");
                repo.branches = Loadable::Ready(Arc::new(branches));
                repo.remote_branches = Loadable::Ready(Arc::new(remote_branches));
                let state = Arc::new(AppState {
                    repos: vec![repo, open_repo(active_id, "/tmp/copy-branch-name-active")],
                    active_repo: Some(active_id),
                    ..AppState::test_default()
                });
                this.state = Arc::clone(&state);
                this.ui_model
                    .update(cx, |model, cx| model.set_state(state, cx));
                cx.notify();
            });
        });
        // The popover host picks up the new state once that update ends.
        let model = cx
            .update(|_window, app| {
                view.update(app, |this, cx| {
                    this.popover_host.update(cx, |host, cx| {
                        host.context_menu_model(
                            &PopoverKind::CommitMenu {
                                repo_id,
                                commit_id: commit_id.clone(),
                                refs: CommitMenuRefs::All,
                            },
                            cx,
                        )
                    })
                })
            })
            .expect("expected a commit context menu model");
        let labels: Vec<String> = model
            .entry_labels()
            .into_iter()
            .map(str::to_string)
            .collect();
        // The copy entries sit directly under "Copy commit SHA".
        if let Some(first) = labels
            .iter()
            .position(|l| l.starts_with("Copy branch name"))
        {
            assert_eq!(labels[first - 1], "Copy commit SHA");
        }
        model
            .items
            .iter()
            // No ref group is expanded here, so these are only the commit-level
            // entries, not the "Copy branch name" inside a branch's own group.
            .filter_map(|item| match item {
                ContextMenuItem::Entry { label, action, .. }
                    if label.starts_with("Copy branch name") =>
                {
                    match action.as_ref() {
                        ContextMenuAction::CopyText {
                            subject: "Branch name",
                            text,
                        } => Some((label.to_string(), text.clone())),
                        _ => panic!("{label} must copy text"),
                    }
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };

    // One local branch: a plain entry, preferred over its remote-tracking ref.
    assert_eq!(
        copy_entries(
            cx,
            vec![
                local("feat/app-cert-check", &commit_id),
                local("main", &other_commit)
            ],
            vec![remote("feat/app-cert-check", &commit_id)],
        ),
        vec![("Copy branch name".into(), "feat/app-cert-check".into())]
    );

    // Several local branches: one entry each, named.
    assert_eq!(
        copy_entries(
            cx,
            vec![local("feat/a", &commit_id), local("feat/b", &commit_id)],
            Vec::new(),
        ),
        vec![
            ("Copy branch name feat/a".into(), "feat/a".into()),
            ("Copy branch name feat/b".into(), "feat/b".into()),
        ]
    );

    // Only a remote branch: copy it the way its own menu does.
    assert_eq!(
        copy_entries(cx, Vec::new(), vec![remote("feat/x", &commit_id)]),
        vec![("Copy branch name".into(), "origin/feat/x".into())]
    );

    // No branch at this commit: no entry.
    assert_eq!(
        copy_entries(cx, vec![local("main", &other_commit)], Vec::new()),
        Vec::<(String, String)>::new()
    );
}

/// A repository with one staged file, ready to commit.
fn committable_repo(repo_id: RepoId, workdir: &str) -> RepoState {
    let mut repo = open_repo(repo_id, workdir);
    let staged = Arc::new(vec![gitcomet_core::domain::FileStatus {
        path: "staged.txt".into(),
        kind: gitcomet_core::domain::FileStatusKind::Modified,
        conflict: None,
        submodule: None,
    }]);
    repo.staged_status = Loadable::Ready(Arc::clone(&staged));
    repo.status = Loadable::Ready(Arc::new(gitcomet_core::domain::RepoStatus {
        staged,
        unstaged: Arc::new(Vec::new()),
    }));
    repo
}

fn submodule_at(path: &str, changed_inside: bool) -> gitcomet_core::domain::Submodule {
    let head = gitcomet_core::domain::CommitId("c41f9e2".repeat(6)[..40].to_string().into());
    gitcomet_core::domain::Submodule {
        path: path.into(),
        recorded_head: head.clone(),
        checked_out_head: Some(head),
        status: gitcomet_core::domain::SubmoduleStatus::UpToDate,
        branch: None,
        url: None,
        nested: false,
        sync: changed_inside.then(|| gitcomet_core::domain::SubmoduleSync {
            drift: Some(gitcomet_core::domain::SubmoduleDrift::default()),
            has_inner_changes: true,
        }),
    }
}

/// Opens the palette's Commit on `repo_id` and submits `message`.
fn submit_palette_commit(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    repo_id: RepoId,
    message: &str,
) {
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_centered(PopoverKind::CommitPrompt { repo_id }, window, cx);
                host.commit_prompt_message_input
                    .update(cx, |input, cx| input.set_text(message.to_string(), cx));
                assert!(host.commit_prompt_disabled_reason(cx).is_none());
                host.submit_commit_prompt(window, cx);
            });
        });
    });
}

#[gpui::test]
fn the_palettes_commit_asks_before_leaving_submodule_changes_behind(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let repo_id = RepoId(31);
    let mut repo = committable_repo(repo_id, "/tmp/commit-prompt-leave-behind");
    repo.submodules = Loadable::Ready(Arc::new(vec![submodule_at("vendor/lib", true)]));
    store.replace_snapshot_for_test(Arc::new(AppState {
        repos: vec![repo],
        active_repo: Some(repo_id),
        ..AppState::test_default()
    }));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    submit_palette_commit(&view, cx, repo_id, "ship it\n\nbody");
    let (prompt, pending) = cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        (
            host.popover.clone(),
            host.pending_commit_prompts.contains_key(&repo_id),
        )
    });
    let Some(PopoverKind::SubmoduleLeaveBehindConfirm(prompt)) = prompt else {
        panic!("the palette's commit asks about vendor/lib first, not {prompt:?}");
    };
    assert!(!pending, "nothing is committed before the answer");
    assert_eq!(
        prompt.submodules,
        vec![std::path::PathBuf::from("vendor/lib")]
    );
    assert_eq!(prompt.subject, "ship it");
    assert_eq!(prompt.palette_message.as_deref(), Some("ship it\n\nbody"));

    crate::view::test_support::redraw(cx);
    let leave = cx
        .debug_bounds("submodule_leave_behind_commit")
        .expect("Leave and commit is drawn")
        .center();
    crate::view::panels::tests::simulate_counted_click(cx, leave, 1);
    cx.run_until_parked();
    let pending = cx.update(|_, app| {
        view.read(app)
            .popover_host
            .read(app)
            .pending_commit_prompts
            .get(&repo_id)
            .map(|pending| pending.message.to_string())
    });
    assert_eq!(pending.as_deref(), Some("ship it\n\nbody"));
}

#[gpui::test]
fn the_palettes_commit_in_a_submodule_tab_is_recorded_in_its_parent(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (parent_id, child_id) = (RepoId(32), RepoId(33));
    let mut parent = committable_repo(parent_id, "/tmp/palette-linked/app");
    parent.submodules = Loadable::Ready(Arc::new(vec![submodule_at("vendor/lib", false)]));
    let mut child = committable_repo(child_id, "/tmp/palette-linked/app/vendor/lib");
    child.superprojects = vec![std::path::PathBuf::from("/tmp/palette-linked/app")].into();
    store.replace_snapshot_for_test(Arc::new(AppState {
        repos: vec![parent, child],
        active_repo: Some(child_id),
        ..AppState::test_default()
    }));
    let (view, cx) = GitCometView::open_test_window(cx, store.clone(), events);

    submit_palette_commit(&view, cx, child_id, "ship it");
    drain_and_sync_store(&view, cx);

    // The test backend fails every commit, so a linked commit's plan ends
    // with this notice: the commit was sent to be recorded in the parent.
    let notices: Vec<String> = store
        .snapshot()
        .notifications
        .iter()
        .map(|notice| notice.message.clone())
        .collect();
    assert!(
        notices.contains(&"Nothing was recorded in app because the commit in lib failed.".into()),
        "{notices:?}"
    );
}
