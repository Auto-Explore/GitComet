use super::*;
use crate::test_support::git;
use crate::view::panels::tests::{app_state_with_repo, opening_repo_state, push_test_state};
use crate::view::{GitCometView, PopoverKind};
use gitcomet_core::branch_cleanup::{CleanupBlocker, CleanupWorktree};
use gitcomet_core::domain::{CommitId, Remote, RepositoryMode};
use gitcomet_core::services::GitBackend as _;
use gitcomet_core::test_support::git_fixture::append_config;
use gitcomet_git_gix::GixBackend;
use gitcomet_state::store::AppStore;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const REPO: RepoId = RepoId(7462);

fn branch(reason: CleanupReason, lost_commits: LostCommits) -> CleanupBranch {
    CleanupBranch {
        name: "topic".into(),
        tip: CommitId("0123456789abcdef0123456789abcdef01234567".into()),
        committed_at: None,
        reason,
        lost_commits,
        worktree: None,
    }
}

#[test]
fn only_a_deleted_remote_branch_that_loses_nothing_starts_checked() {
    let worktree = |blocked| {
        Some(CleanupWorktree {
            path: PathBuf::from("/tree"),
            blocked,
        })
    };
    let safe = branch(CleanupReason::RemoteDeleted, LostCommits::Counted(0));
    let cases = [
        (safe.clone(), true),
        (
            branch(CleanupReason::RemoteDeleted, LostCommits::Counted(1)),
            false,
        ),
        (
            branch(CleanupReason::RemoteDeleted, LostCommits::Unknown),
            false,
        ),
        (
            branch(
                CleanupReason::MergedInto("main".into()),
                LostCommits::Counted(0),
            ),
            false,
        ),
        (
            branch(CleanupReason::Inactive, LostCommits::Counted(0)),
            false,
        ),
        (
            CleanupBranch {
                worktree: worktree(None),
                ..safe.clone()
            },
            false,
        ),
        (
            CleanupBranch {
                worktree: worktree(Some(CleanupBlocker::Locked)),
                ..safe
            },
            false,
        ),
    ];
    for (branch, checked) in cases {
        let name = format!("{branch:?}");
        assert_eq!(
            Row::new(branch, SystemTime::now()).checked,
            checked,
            "{name}"
        );
    }
}

#[test]
fn a_checked_row_still_needs_verified_commits_and_a_confirmed_reason() {
    for branch in [
        branch(CleanupReason::Inactive, LostCommits::Counted(1)),
        branch(CleanupReason::RemoteDeleted, LostCommits::UnverifiedReflog),
        branch(CleanupReason::RemoteDeleted, LostCommits::Unknown),
        branch(CleanupReason::UpstreamMissing, LostCommits::Counted(0)),
    ] {
        let row = Row {
            checked: true,
            ..Row::new(branch, SystemTime::now())
        };
        assert!(!row.selected());
    }
}

#[test]
fn the_delete_button_names_each_kind_of_selected_item() {
    let label = |branches, worktrees| {
        SelectionCounts {
            branches,
            worktrees,
        }
        .label()
    };
    assert_eq!(label(0, 0), "Delete branches");
    assert_eq!(label(1, 0), "Delete 1 branch");
    assert_eq!(label(1, 1), "Delete 1 branch and 1 worktree");
    assert_eq!(label(3, 2), "Delete 3 branches and 2 worktrees");
}

#[test]
fn only_eligible_checked_worktrees_count_toward_removal() {
    let linked = |checked, blocked| {
        let mut branch = branch(CleanupReason::Inactive, LostCommits::Counted(0));
        branch.worktree = Some(CleanupWorktree {
            path: PathBuf::from("linked"),
            blocked,
        });
        Row {
            checked,
            ..Row::new(branch, SystemTime::now())
        }
    };
    let rows = [
        Row::new(
            branch(CleanupReason::RemoteDeleted, LostCommits::Counted(0)),
            SystemTime::now(),
        ),
        linked(true, None),
        linked(false, None),
        linked(true, Some(CleanupBlocker::ExtraFiles)),
    ];
    assert_eq!(
        SelectionCounts::from_rows(&rows).label(),
        "Delete 2 branches and 1 worktree"
    );
}

struct Fixture {
    dir: tempfile::TempDir,
    view: gpui::Entity<GitCometView>,
    repo: RepoState,
}

impl Fixture {
    /// Opens the dialog on a clone whose `gone` and `gone-ahead` lost their
    /// remote branches; `gone-ahead` has a commit of its own. `done` is part
    /// of `main`, and so is `tree`, whose worktree has an untracked file.
    fn open(cx: &mut gpui::TestAppContext) -> (Self, &mut gpui::VisualTestContext) {
        let dir = tempfile::tempdir().unwrap();
        let (server, work) = (dir.path().join("server"), dir.path().join("work"));
        for path in [&server, &work] {
            std::fs::create_dir(path).unwrap();
        }
        git(&server, &["init", "-q", "--bare", "-b", "main"]);
        git(&work, &["init", "-q", "-b", "main"]);
        append_config(
            &work,
            &[("user.name", "Tester"), ("user.email", "test@example.com")],
        );
        git(&work, &["commit", "-qm", "base", "--allow-empty"]);
        git(&work, &["remote", "add", "origin", "../server"]);
        git(&work, &["checkout", "-qb", "gone-ahead"]);
        git(&work, &["commit", "-qm", "ahead", "--allow-empty"]);
        git(&work, &["checkout", "-q", "main"]);
        for name in ["gone", "done", "tree"] {
            git(&work, &["branch", name]);
        }
        git(
            &work,
            &["push", "-q", "-u", "origin", "main", "gone", "gone-ahead"],
        );
        git(
            &work,
            &["push", "-q", "origin", "--delete", "gone", "gone-ahead"],
        );
        git(&work, &["remote", "set-head", "origin", "main"]);
        GixBackend.open(&work).unwrap().fetch_all(true).unwrap();
        git(&work, &["worktree", "add", "-q", "../tree", "tree"]);
        std::fs::write(dir.path().join("tree/notes.txt"), "mine").unwrap();

        let (store, events) = AppStore::new_test(Arc::new(GixBackend));
        store.disable_repo_monitors_for_test();
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        let mut repo = opening_repo_state(REPO, &work);
        repo.open = Loadable::Ready(());
        repo.repository_mode = Some(RepositoryMode::WorkingTree);
        repo.remotes = Loadable::Ready(Arc::new(vec![Remote {
            name: "origin".into(),
            url: None,
            default_branch: Some("main".into()),
        }]));
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                push_test_state(view, app_state_with_repo(repo.clone(), REPO), cx);
                view.store
                    .insert_repo_for_test(REPO, GixBackend.open(&work).unwrap());
                view.store.barrier_for_test().recv().unwrap();
            });
        });
        // The popover host learns of the repository after that update.
        cx.update(|window, app| {
            view.update(app, |view, cx| {
                view.open_popover_centered(PopoverKind::clean_up_branches(REPO), window, cx);
            });
        });
        cx.run_until_parked();
        (Self { dir, view, repo }, cx)
    }

    fn work(&self) -> PathBuf {
        self.dir.path().join("work")
    }

    fn host(&self, cx: &mut gpui::VisualTestContext) -> gpui::Entity<PopoverHost> {
        cx.update(|_, app| self.view.read(app).popover_host.clone())
    }

    /// Each listed branch and whether it is checked.
    fn rows(&self, cx: &mut gpui::VisualTestContext) -> Vec<(String, bool)> {
        self.host(cx).read_with(cx, |host, _| {
            let cleanup = host.branch_cleanup.as_ref().expect("the dialog is open");
            match &cleanup.rows {
                Loadable::Ready(rows) => rows
                    .iter()
                    .map(|row| (row.branch.name.clone(), row.checked))
                    .collect(),
                Loadable::Error(error) => panic!("the list could not be read: {error}"),
                Loadable::NotLoaded | Loadable::Loading => panic!("the list is still being read"),
            }
        })
    }

    fn checked(&self, cx: &mut gpui::VisualTestContext) -> Vec<String> {
        let rows = self.rows(cx).into_iter();
        rows.filter(|row| row.1).map(|row| row.0).collect()
    }

    fn click(&self, cx: &mut gpui::VisualTestContext, selector: &'static str) {
        cx.update(|window, app| {
            window.refresh();
            let _ = window.draw(app);
        });
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        cx.run_until_parked();
    }

    fn push(&self, repo: RepoState, cx: &mut gpui::VisualTestContext) {
        cx.update(|_, app| {
            self.view.update(app, |view, cx| {
                push_test_state(view, app_state_with_repo(repo, REPO), cx);
            });
        });
        cx.run_until_parked();
    }

    /// The real fetch ends by unlinking the deleted upstreams. A list read
    /// while it writes the configuration fails; the app waits for the fetch.
    fn wait_for_fetch(&self) {
        let config = self.work().join(".git/config");
        wait_until("the fetch to unlink the deleted upstreams", || {
            let config = std::fs::read_to_string(&config).unwrap_or_default();
            // Only `main` still has one.
            config.matches("merge = ").count() == 1
        });
    }

    fn branches(&self) -> Vec<String> {
        let names = git(
            &self.work(),
            &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
        );
        let names = String::from_utf8(names).unwrap();
        names.lines().map(str::to_owned).collect()
    }
}

fn wait_until(what: &str, ready: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui::test]
fn clicking_rows_chooses_what_is_deleted(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::open(cx);
    let rows = fixture.rows(cx);
    let names: Vec<&str> = rows.iter().map(|row| row.0.as_str()).collect();
    // What starts checked comes first.
    assert_eq!(names, ["gone", "done", "gone-ahead", "tree"]);
    assert_eq!(fixture.checked(cx), ["gone"]);

    let top_of = |cx: &mut gpui::VisualTestContext| {
        cx.debug_bounds("branch_cleanup_go")
            .map(|bounds| bounds.top())
    };
    let before = top_of(cx);
    // `tree` cannot be checked while its worktree has an untracked file.
    fixture.click(cx, "branch_cleanup_row_3");
    assert_eq!(fixture.checked(cx), ["gone"]);
    fixture.click(cx, "branch_cleanup_row_0");
    fixture.click(cx, "branch_cleanup_row_1");
    fixture.click(cx, "branch_cleanup_row_2");
    assert_eq!(fixture.checked(cx), ["done"]);
    assert_eq!(
        top_of(cx),
        before,
        "checking a row must not move the buttons"
    );

    fixture.click(cx, "branch_cleanup_go");
    assert!(!fixture.host(cx).read_with(cx, |host, _| host.is_open()));
    wait_until("the checked branches to go", || {
        fixture.branches() == ["gone", "gone-ahead", "main", "tree"]
    });
}

#[gpui::test]
fn the_keyboard_checks_rows_and_enter_deletes_nothing(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::open(cx);
    let host = fixture.host(cx);
    cx.update(|window, app| {
        let focus = host
            .read(app)
            .branch_cleanup
            .as_ref()
            .unwrap()
            .focus
            .clone();
        window.focus(&focus, app);
        let _ = window.draw(app);
    });
    cx.simulate_keystrokes("space");
    assert_eq!(fixture.checked(cx), Vec::<String>::new());
    cx.simulate_keystrokes("down down space");
    assert!(fixture.checked(cx).is_empty());
    // The last row is blocked.
    cx.simulate_keystrokes("end space up up space");
    assert_eq!(fixture.checked(cx), ["done"]);
    cx.simulate_keystrokes("enter");
    assert_eq!(fixture.checked(cx), ["done"]);
    assert_eq!(fixture.branches().len(), 5);
}

#[gpui::test]
fn fetch_and_prune_reads_the_list_again_and_starts_the_rows_over(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::open(cx);
    let work = fixture.work();
    git(&work, &["checkout", "-qb", "late"]);
    git(&work, &["commit", "-qm", "late", "--allow-empty"]);
    git(&work, &["push", "-q", "-u", "origin", "late"]);
    git(&work, &["checkout", "-q", "main"]);
    git(
        &fixture.dir.path().join("server"),
        &["update-ref", "-d", "refs/heads/late"],
    );
    fixture.click(cx, "branch_cleanup_row_1");
    assert_eq!(fixture.checked(cx), ["gone", "done"]);

    fixture.click(cx, "branch_cleanup_fetch");
    fixture.wait_for_fetch();
    let mut repo = fixture.repo.clone();
    repo.ops_rev += 1;
    repo.pull_in_flight = 1;
    fixture.push(repo.clone(), cx);
    assert_eq!(fixture.rows(cx).len(), 4, "the fetch is still running");
    // The old rows wait for the new ones and take no clicks.
    fixture.click(cx, "branch_cleanup_row_2");
    fixture.click(cx, "branch_cleanup_go");
    assert_eq!(fixture.checked(cx), ["gone", "done"]);
    assert!(fixture.host(cx).read_with(cx, |host, _| host.is_open()));

    repo.ops_rev += 1;
    repo.pull_in_flight = 0;
    fixture.push(repo, cx);
    let names: Vec<String> = fixture.rows(cx).into_iter().map(|row| row.0).collect();
    assert_eq!(names, ["gone", "done", "gone-ahead", "late", "tree"]);
    assert_eq!(fixture.checked(cx), ["gone"]);
}

/// The list can be empty, unread or still being read when the user fetches.
#[gpui::test]
fn a_fetch_is_shown_and_waited_for_whatever_the_list_was(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::open(cx);
    let host = fixture.host(cx);
    let mut repo = fixture.repo.clone();
    let lists: [fn(&mut PopoverHost, &mut gpui::Context<PopoverHost>); 3] = [
        |host, _| host.branch_cleanup.as_mut().unwrap().rows = Loadable::Ready(Vec::new()),
        |host, _| host.branch_cleanup.as_mut().unwrap().rows = Loadable::Error("no".into()),
        |host, cx| {
            host.branch_cleanup.as_mut().unwrap().rows = Loadable::NotLoaded;
            host.read_cleanup_branches(cx);
        },
    ];
    let seen = |cx: &mut gpui::VisualTestContext| {
        host.read_with(cx, |host, _| {
            let cleanup = host.branch_cleanup.as_ref().unwrap();
            (cleanup.status(), cleanup.refresh)
        })
    };
    for list in lists {
        host.update(cx, |host, cx| {
            list(host, cx);
            host.fetch_for_cleanup(cx);
        });
        cx.run_until_parked();
        let waiting = (
            "Fetching from every remote…".to_string(),
            Refresh::Fetching(repo.ops_rev),
        );
        assert_eq!(seen(cx), waiting);

        repo.ops_rev += 1;
        repo.pull_in_flight = 1;
        fixture.push(repo.clone(), cx);
        // A second click can arrive before the button is drawn disabled.
        host.update(cx, |host, cx| host.fetch_for_cleanup(cx));
        assert_eq!(seen(cx), waiting, "it is fetched once");
        fixture.wait_for_fetch();

        repo.ops_rev += 1;
        repo.pull_in_flight = 0;
        fixture.push(repo.clone(), cx);
        assert_eq!(fixture.rows(cx).len(), 4);
        assert_eq!(
            seen(cx).0,
            "Choose local branches to delete. Remote defaults come from local records."
        );
    }
}

#[gpui::test]
fn the_dialog_closes_with_its_repository(cx: &mut gpui::TestAppContext) {
    // Closed, or closed and opened again.
    for reopened in [false, true] {
        let (fixture, cx) = Fixture::open(cx);
        assert_eq!(fixture.rows(cx).len(), 4);
        if reopened {
            let mut repo = opening_repo_state(REPO, &fixture.work());
            repo.open = Loadable::Ready(());
            fixture.push(repo, cx);
        } else {
            cx.update(|_, app| {
                fixture.view.update(app, |view, cx| {
                    push_test_state(view, Default::default(), cx);
                });
            });
            cx.run_until_parked();
        }
        fixture.host(cx).read_with(cx, |host, _| {
            assert!(!host.is_open(), "opened again: {reopened}");
            assert!(host.branch_cleanup.is_none());
        });
    }
}
