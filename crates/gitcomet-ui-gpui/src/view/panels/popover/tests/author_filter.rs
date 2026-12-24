use super::*;
// Explicit: `use super::*` would otherwise resolve `author_filter` to this test
// module rather than the popover panel it exercises.
use crate::view::panels::popover::author_filter;
use crate::view::panels::tests::{app_state_with_repo, push_test_state};
use gitcomet_core::commit_identity::{CommitAuthors, CommitIdentity, CommitIdentityState};
use gitcomet_core::domain::{Commit, CommitId, CommitParentIds, HistoryAuthorFilter, LogPage};

fn repo_with_authors(repo_id: RepoId, log_rev: u64, authors: &[&str]) -> RepoState {
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_author_filter_memo",
        std::process::id()
    ));
    let mut repo = RepoState::new_opening(repo_id, gitcomet_core::domain::RepoSpec { workdir });
    let page: Loadable<Arc<LogPage>> = Loadable::Ready(
        LogPage {
            commits: authors
                .iter()
                .enumerate()
                .map(|(ix, author)| Commit {
                    id: CommitId(format!("{ix:016x}").into()),
                    parent_ids: CommitParentIds::new(),
                    summary: "msg".into(),
                    author: (*author).into(),
                    time: SystemTime::UNIX_EPOCH,
                })
                .collect(),
            next_cursor: None,
        }
        .into(),
    );
    repo.history_state.log = page.clone();
    repo.history_state.log = page;
    repo.history_state.log_rev = log_rev;
    repo
}

fn by_name(name: &str) -> HistoryAuthorFilter {
    HistoryAuthorFilter::Name(name.to_owned())
}

/// Git's answer to who the user is.
fn set_user(repo: &mut RepoState, user: CommitIdentityState) {
    repo.commit_authors = Some(Arc::new(CommitAuthors {
        author: user.clone(),
        committer: user,
        picked: None,
        amended: None,
    }));
    repo.commit_authors_rev += 1;
}

fn user(email: &str) -> CommitIdentityState {
    CommitIdentityState::Known(CommitIdentity {
        name: "Alice".into(),
        email: email.into(),
    })
}

fn suggestion_names(authors: &[SharedString]) -> Vec<String> {
    authors.iter().map(|a| a.to_string()).collect()
}

/// The dropdown re-renders on every mouse move over it, so collecting authors —
/// a walk of the whole accumulated log — must happen once per log revision, not
/// once per frame.
#[gpui::test]
fn author_suggestions_are_reused_until_the_log_changes(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(9001);

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let repo = repo_with_authors(repo_id, 1, &["Bob", "Alice", "bob"]);
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });

    let (first, second) = cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, _cx| {
                (
                    author_filter::suggestions(host, repo_id),
                    author_filter::suggestions(host, repo_id),
                )
            })
        })
    });

    assert_eq!(suggestion_names(&first), vec!["Alice", "Bob"]);
    assert!(
        Arc::ptr_eq(&first, &second),
        "a second call at the same log revision must reuse the collected list"
    );

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let repo = repo_with_authors(repo_id, 2, &["Bob", "Alice", "Carol"]);
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });

    let third = cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host
                .update(cx, |host, _cx| author_filter::suggestions(host, repo_id))
        })
    });

    assert_eq!(
        suggestion_names(&third),
        vec!["Alice", "Bob", "Carol"],
        "a new log revision must refresh the suggestions"
    );
}

/// Once a filter is applied the log holds that author's commits alone.
/// Recollecting from it would leave the dropdown showing only the name already
/// selected, with no way to switch to anyone else.
#[gpui::test]
fn author_suggestions_survive_an_applied_filter(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(9002);

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let repo = repo_with_authors(repo_id, 1, &["Alice", "Bob"]);
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host
                .update(cx, |host, _cx| author_filter::suggestions(host, repo_id));
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = repo_with_authors(repo_id, 2, &["Alice"]);
            repo.history_state.history_author_filter = Some(by_name("Alice"));
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });

    let filtered = cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host
                .update(cx, |host, _cx| author_filter::suggestions(host, repo_id))
        })
    });

    assert_eq!(suggestion_names(&filtered), vec!["Alice", "Bob"]);
}

#[gpui::test]
fn completed_author_catalog_replaces_bootstrap_suggestions_without_a_log_change(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(9003);
    let mut repo = repo_with_authors(repo_id, 1, &["Recent author"]);
    repo.history_state.history_author_filter = Some(by_name("Recent author"));
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(repo.clone(), repo_id), cx)
        })
    });
    let before = cx.update(|_, app| {
        view.read(app)
            .popover_host
            .clone()
            .update(app, |host, _| author_filter::suggestions(host, repo_id))
    });
    assert_eq!(suggestion_names(&before), ["Recent author"]);

    repo.history_state.authors =
        gitcomet_state::history_authors::HistoryAuthorsState::loaded_for_test(
            &repo,
            vec![
                Arc::from("Older author"),
                Arc::from("Recent author"),
                Arc::from("older author"),
            ]
            .into(),
        );
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(repo.clone(), repo_id), cx)
        })
    });
    let (after, again) = cx.update(|_, app| {
        view.read(app).popover_host.clone().update(app, |host, _| {
            (
                author_filter::suggestions(host, repo_id),
                author_filter::suggestions(host, repo_id),
            )
        })
    });
    assert_eq!(suggestion_names(&after), ["Older author", "Recent author"]);
    assert!(Arc::ptr_eq(&after, &again));
    assert!(!Arc::ptr_eq(&before, &after));

    // The complete list survives a filtered page update and a pending rescan.
    repo.history_state.log_rev += 1;
    repo.history_state.authors.names = Loadable::Loading;
    repo.history_state.authors.rev += 1;
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(repo, repo_id), cx)
        })
    });
    let pending = cx.update(|_, app| {
        view.read(app)
            .popover_host
            .clone()
            .update(app, |host, _| author_filter::suggestions(host, repo_id))
    });
    assert!(Arc::ptr_eq(&after, &pending));
}

#[gpui::test]
fn author_catalog_from_another_scope_is_not_offered(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(9004);
    let mut repo = repo_with_authors(repo_id, 1, &["Current branch author"]);
    repo.history_state.history_scope = gitcomet_core::domain::HistoryMode::AllBranches;
    repo.history_state.authors =
        gitcomet_state::history_authors::HistoryAuthorsState::loaded_for_test(
            &repo,
            vec![Arc::from("Other branch author")].into(),
        );
    repo.history_state.history_scope = gitcomet_core::domain::HistoryMode::FirstParent;
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(repo, repo_id), cx)
        })
    });
    let names = cx.update(|_, app| {
        view.read(app)
            .popover_host
            .clone()
            .update(app, |host, _| author_filter::suggestions(host, repo_id))
    });
    assert_eq!(suggestion_names(&names), ["Current branch author"]);
}

/// The caret blinks every 800 ms for ten seconds after each keystroke,
/// notifying the search box as typing does. The picker works out its navigation
/// targets only for a new query or a navigation key; each blink used to rebuild
/// every author row for them and redraw the popover.
#[gpui::test]
fn author_navigation_targets_wait_for_a_new_query(cx: &mut gpui::TestAppContext) {
    let _cache_guard = crate::view::enable_stable_cached_views_for_test();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = RepoId(9005);
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            let repo = repo_with_authors(repo_id, 1, &["Bob", "Alice", "Carol"]);
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::HistoryAuthorFilter { repo_id },
                    gpui::point(px(72.0), px(72.0)),
                    window,
                    cx,
                );
            });
        });
        let _ = window.draw(app);
    });
    let search = cx.update(|_window, app| {
        view.read(app)
            .popover_host
            .read(app)
            .history_author_filter_search_input_for_test()
            .cloned()
            .expect("the author filter's search box")
    });
    author_filter::take_nav_target_builds_for_tests();

    cx.update(|window, app| {
        search.update(app, |_, cx| cx.notify());
        let _ = window.draw(app);
    });
    assert_eq!(author_filter::take_nav_target_builds_for_tests(), 0);

    cx.update(|window, app| {
        search.update(app, |input, cx| input.set_text("bo", cx));
        let _ = window.draw(app);
    });
    assert_eq!(
        author_filter::take_nav_target_builds_for_tests(),
        1,
        "a new query works them out again"
    );
}

/// The popover redraws whenever its search box does, a caret blink included,
/// and building a row for each of 30,000 authors takes 3.3 ms. The rows are
/// built once per author list and active filter, and reused until either
/// changes.
#[gpui::test]
fn author_rows_are_reused_until_their_data_changes(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(9006);
    let push =
        |cx: &mut gpui::VisualTestContext, log_rev, authors: &[&str], filter: Option<&str>| {
            cx.update(|_window, app| {
                view.update(app, |this, cx| {
                    let mut repo = repo_with_authors(repo_id, log_rev, authors);
                    repo.history_state.history_author_filter = filter.map(by_name);
                    push_test_state(this, app_state_with_repo(repo, repo_id), cx);
                });
            });
        };
    let rows = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                this.popover_host
                    .update(cx, |host, _cx| author_filter::cached(host, repo_id, ""))
            })
        })
    };

    push(cx, 1, &["Bob", "Alice"], None);
    let first = rows(cx);
    assert!(std::rc::Rc::ptr_eq(&first, &rows(cx)), "nothing changed");

    push(cx, 2, &["Bob", "Alice", "Carol"], None);
    let grown = rows(cx);
    assert_eq!(grown.items.len(), 4, "a new author is a new row");

    push(cx, 2, &["Bob", "Alice", "Carol"], Some("Bob"));
    let filtered = rows(cx);
    assert!(!std::rc::Rc::ptr_eq(&grown, &filtered));
    assert_eq!(
        filtered.marked_index,
        Some(2),
        "the active filter's row is marked"
    );

    // Every other input of the author list keys the rows as well. The bumps
    // add up, so each push differs from the last by one input.
    let mut repo = repo_with_authors(repo_id, 2, &["Bob", "Alice", "Carol"]);
    repo.history_state.history_author_filter = Some(by_name("Bob"));
    let mut previous = filtered;
    for (label, bump) in [
        (
            "author catalog",
            (|repo| repo.history_state.authors.rev += 1) as fn(&mut RepoState),
        ),
        ("history scope", |repo| {
            repo.history_state.history_scope = gitcomet_core::domain::HistoryMode::FirstParent
        }),
    ] {
        bump(&mut repo);
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                push_test_state(this, app_state_with_repo(repo.clone(), repo_id), cx);
            });
        });
        let rebuilt = rows(cx);
        assert!(!std::rc::Rc::ptr_eq(&previous, &rebuilt), "{label}");
        previous = rebuilt;
    }
}

/// Git can answer while the menu is open, and the answer can change.
#[gpui::test]
fn only_my_commits_appears_while_the_menu_is_open(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store.clone(), events);
    let repo_id = RepoId(9007);
    let mut repo = repo_with_authors(repo_id, 1, &["Alice", "Bob"]);
    let push = |cx: &mut gpui::VisualTestContext, repo: &RepoState| {
        let state = app_state_with_repo(repo.clone(), repo_id);
        store.replace_snapshot_for_test(state.clone());
        cx.update(|_, app| {
            view.update(app, |this, cx| push_test_state(this, state, cx));
        });
        cx.run_until_parked();
    };
    push(cx, &repo);
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::HistoryAuthorFilter { repo_id },
                    gpui::point(px(72.0), px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.run_until_parked();
    const FOURTH_ROW: &str = "picker_prompt_item_3";
    assert!(cx.debug_bounds(FOURTH_ROW).is_none());

    for (state, shown) in [
        (user("alice@example.com"), true),
        (user(""), false),
        (user("new@example.com"), true),
        (
            CommitIdentityState::Missing {
                reason: "no email was given".into(),
            },
            false,
        ),
    ] {
        set_user(&mut repo, state.clone());
        push(cx, &repo);
        assert_eq!(cx.debug_bounds(FOURTH_ROW).is_some(), shown, "{state:?}");
    }

    set_user(&mut repo, user("alice@example.com"));
    push(cx, &repo);
    let row = cx.debug_bounds("picker_prompt_item_1").expect("the row");
    cx.simulate_click(row.center(), gpui::Modifiers::default());
    store
        .barrier_for_test()
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        store.snapshot().repos[0]
            .history_state
            .history_author_filter,
        Some(HistoryAuthorFilter::Email("alice@example.com".into()))
    );
}
