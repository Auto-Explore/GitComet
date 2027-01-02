//! The window of `git mergetool` on a real repository, from its first file to
//! its last one.

mod loose;

use super::*;
use crate::view::merge_files::{MergeFileState, MergeFiles, test_support};
use crate::view::panes::diff::input::DiffPaneInput;
use crate::view::panes::diff::merge::MergeLayout;
use crate::{
    CallerGone, CallerPresence, FocusedMergetoolConfig, MergeCaller, MergeOutcome, MergeRequest,
    caller_presence,
};
use gitcomet_core::services::GitBackend;
use std::sync::Mutex;

type View = gpui::Entity<GitCometView>;

/// What the processes that asked for a file exited with, in that order.
type Answers = Arc<Mutex<Vec<(String, i32)>>>;

struct Process {
    file: String,
    answers: Answers,
    gone: Option<CallerGone>,
}

impl MergeCaller for Process {
    fn answer(self: Box<Self>, outcome: MergeOutcome) {
        let answer = (self.file.clone(), outcome.exit_code());
        self.answers.lock().unwrap().push(answer);
    }

    fn gone(&mut self) -> Option<CallerGone> {
        self.gone.take()
    }
}

/// A merge window on files that have one conflict each.
struct MergeRun<'a> {
    // Declared first, so the window is gone before its folder.
    view: View,
    store: AppStore,
    answers: Answers,
    directory: tempfile::TempDir,
    cx: &'a mut gpui::VisualTestContext,
}

impl<'a> MergeRun<'a> {
    /// Git asks for the first of `files`, which have conflicts.
    fn start(cx: &'a mut gpui::TestAppContext, files: &[&str]) -> (Self, CallerPresence) {
        let directory = crate::test_support::canonical_tempdir();
        super::status_staging::conflicted_merge_files(directory.path(), false, files);
        let first = Self::in_repository(directory.path(), files[0]);
        Self::open(cx, directory, Arc::new(gitcomet_git_gix::GixBackend), first)
    }

    fn in_repository(root: &Path, file: &str) -> FocusedMergetoolConfig {
        FocusedMergetoolConfig {
            repo_path: root.to_path_buf(),
            ..test_support::config(file)
        }
    }

    /// Another process asks for `first`, and has the window for it.
    fn open(
        cx: &'a mut gpui::TestAppContext,
        directory: tempfile::TempDir,
        backend: Arc<dyn GitBackend>,
        first: FocusedMergetoolConfig,
    ) -> (Self, CallerPresence) {
        let (store, events) = AppStore::new_test(backend);
        store.disable_repo_monitors_for_test();
        store.replace_snapshot_for_test(Arc::new(AppState {
            git_runtime: gitcomet_core::process::GitRuntimeState {
                preference: gitcomet_core::process::GitExecutablePreference::SystemPath,
                availability: gitcomet_core::process::GitExecutableAvailability::Available {
                    version_output: "git version 2.55.0".to_string(),
                },
            },
            ..AppState::test_default()
        }));
        let config = GitCometViewConfig {
            view_mode: GitCometViewMode::FocusedMergetool,
            focused_mergetool: Some(first.clone()),
            ..GitCometViewConfig::default()
        };
        let window_store = store.clone();
        let (view, cx) = cx.add_window_view(|window, cx| {
            let view = GitCometView::new_with_config(window_store, events, config, window, cx);
            let focus = window.focused(cx);
            assert!(focus.is_some(), "a window can be active from the start");
            view
        });
        cx.simulate_resize(gpui::size(px(1280.0), px(800.0)));
        let mut run = Self {
            view,
            store,
            answers: Answers::default(),
            directory,
            cx,
        };
        let presence = run.ask_for(first);
        (run, presence)
    }

    /// Another process asks for `file`, and waits until the presence drops.
    fn ask(&mut self, file: &str) -> CallerPresence {
        self.ask_for(Self::in_repository(self.directory.path(), file))
    }

    fn ask_for(&mut self, file: FocusedMergetoolConfig) -> CallerPresence {
        let (presence, gone) = caller_presence();
        let request = MergeRequest {
            caller: Box::new(Process {
                file: file.conflicted_file_path.display().to_string(),
                answers: Arc::clone(&self.answers),
                gone: Some(gone),
            }),
            file,
        };
        let files = self.files();
        self.cx
            .update(|_, app| files.update(app, |files, cx| files.add(request, cx)));
        presence
    }

    fn files(&mut self) -> gpui::Entity<MergeFiles> {
        self.cx
            .update(|_, app| self.view.read(app).merge_files())
            .expect("a merge window")
    }

    /// The window gets a state that is `older` than what it asked for since.
    fn is_behind(&mut self, older: Arc<AppState>) {
        self.cx.update(|_, app| {
            self.view.update(app, |view, cx| {
                crate::view::test_support::push_test_state(view, older, cx)
            });
        });
        self.cx.run_until_parked();
    }

    fn wait(&mut self, what: &str, ready: impl Fn(&GitCometView, &gpui::App) -> bool) {
        let (view, store) = (self.view.clone(), self.store.clone());
        shortcuts::wait_until(self.cx, what, |cx| {
            crate::view::test_support::drain_store_worker(&view, cx);
            cx.update(|_, app| {
                view.update(app, |view, cx| {
                    crate::view::test_support::push_test_state(view, store.snapshot(), cx)
                });
            });
            cx.run_until_parked();
            cx.update(|_, app| ready(view.read(app), app))
        });
        draw_and_drain_test_window(self.cx);
    }

    /// Wait until the merge of `file` is on screen, and the status is known.
    fn shows(&mut self, file: &str) {
        let renderer = crate::view::test_support::diff_renderer(self.cx, &self.view);
        self.wait(&format!("the merge of {file}"), |_, app| {
            let pane = renderer.read(app);
            let is_on_screen = pane.conflict_resolver.path.as_deref() == Some(Path::new(file))
                && pane
                    .merge_view()
                    .is_some_and(|merge| merge.read(app).document().is_some());
            let status = pane
                .active_repo()
                .and_then(|repo| repo.status_entries_for_area(DiffArea::Unstaged));
            is_on_screen && status.is_some()
        });
    }

    /// Wait until the open merge has all of its versions. Until then it only
    /// knows what its file marks.
    fn has_its_sides(&mut self) {
        let renderer = crate::view::test_support::diff_renderer(self.cx, &self.view);
        self.wait("the sides", |_, app| renderer.read(app).merge_has_base(app));
    }

    /// Every file that the list has, with what it says about it. The ones that
    /// can be chosen have a star.
    fn list(&mut self) -> Vec<String> {
        let menu = PopoverKind::MergeHeaderMenu(MergeHeaderMenu::Files);
        let host = self
            .cx
            .update(|_, app| self.view.read(app).popover_host.clone());
        let model = self
            .cx
            .update(|_, app| host.update(app, |host, cx| host.context_menu_model(&menu, cx)));
        let model = model.expect("the list of files");
        let entries = model.items.iter().filter_map(|item| match item {
            ContextMenuItem::Entry {
                label,
                disabled_reason,
                ..
            } => Some(format!(
                "{label}{}",
                if disabled_reason.is_none() { " *" } else { "" }
            )),
            _ => None,
        });
        entries.collect()
    }

    fn click(&mut self, selector: &'static str) {
        draw_and_drain_test_window(self.cx);
        let bounds = self.cx.debug_bounds(selector);
        let center = bounds
            .unwrap_or_else(|| panic!("{selector} is on screen"))
            .center();
        self.cx.simulate_click(center, Modifiers::default());
        draw_and_drain_test_window(self.cx);
    }

    fn is_on_screen(&mut self, selector: &'static str) -> bool {
        draw_and_drain_test_window(self.cx);
        self.cx.debug_bounds(selector).is_some()
    }

    /// Take Local for every conflict, and save.
    fn save(&mut self) {
        take_local(self.cx, &self.view);
        self.click("conflict_save_close");
    }

    fn wait_for_answers(&mut self, expected: &[(&str, i32)]) {
        let answers = Arc::clone(&self.answers);
        let count = expected.len();
        self.wait("the answer", |_, _| answers.lock().unwrap().len() == count);
        let answers = self.answers.lock().unwrap().clone();
        let answers: Vec<_> = answers
            .iter()
            .map(|(file, code)| (file.as_str(), *code))
            .collect();
        assert_eq!(answers, expected);
    }

    /// Whether the buttons that end a file say that another one comes.
    fn goes_on(&mut self) -> bool {
        let renderer = crate::view::test_support::diff_renderer(self.cx, &self.view);
        let (goes_on, then) = self.cx.update(|_, app| {
            let pane = renderer.read(app);
            (pane.merge_window_goes_on(app), pane.next_or_close(app))
        });
        assert_eq!(then, if goes_on { "next" } else { "close" });
        goes_on
    }

    /// What the messages on screen say.
    fn messages(&mut self) -> Vec<String> {
        draw_and_drain_test_window(self.cx);
        let toasts = self.cx.update(|_, app| {
            let host = self.view.read(app).toast_host.read(app);
            host.toasts_for_tests(app)
        });
        toasts.into_iter().map(|(_, text)| text).collect()
    }

    fn on_disk(&self, file: &str) -> String {
        std::fs::read_to_string(self.directory.path().join(file)).unwrap()
    }

    /// What Git does with a file that the tool saved.
    fn stage(&mut self, file: &str) {
        crate::test_support::git(self.directory.path(), &["add", file]);
    }
}

/// The conflicts of a long file are there before its sides are.
#[gpui::test]
fn a_decision_made_before_the_sides_are_loaded_stays(cx: &mut gpui::TestAppContext) {
    let (mut run, _presence) = MergeRun::start(cx, &["a.txt"]);
    run.shows("a.txt");
    run.has_its_sides();
    let renderer = crate::view::test_support::diff_renderer(run.cx, &run.view);
    let is_modified = |app: &gpui::App| renderer.read(app).conflict_resolved_output_is_modified();
    let loaded = run.store.snapshot();
    let show = |run: &mut MergeRun, state: Arc<AppState>| {
        let input = DiffPaneInput::selected(state);
        run.cx.update(|_, app| {
            renderer.update(app, |pane, cx| {
                pane.apply_input(input, cx);
                pane.merge_has_base(cx)
            })
        })
    };
    assert!(!show(&mut run, without_sides(&loaded)));
    take_local(run.cx, &run.view);
    assert!(show(&mut run, loaded));
    assert_eq!(merge_result(run.cx, &run.view), "ours\n");
    assert!(run.cx.update(|_, app| is_modified(app)));
    run.click("conflict_save_close");
    run.wait_for_answers(&[("a.txt", 0)]);
}

#[gpui::test]
fn files_that_git_asks_for_one_by_one_open_in_the_same_window(cx: &mut gpui::TestAppContext) {
    let (mut run, first) = MergeRun::start(cx, &["a.txt", "b.txt", "c.txt"]);
    run.shows("a.txt");
    assert_eq!(
        run.list(),
        [
            "a.txt (1 conflict left) *",
            "b.txt (opens next)",
            "c.txt (waiting)"
        ],
        "Git asks for the others later"
    );
    assert!(run.is_on_screen("merge_files"));
    assert!(run.goes_on());
    run.save();
    run.wait_for_answers(&[("a.txt", 0)]);
    drop(first);
    assert_eq!(run.on_disk("a.txt"), "ours\n");
    run.stage("a.txt");
    assert!(run.is_on_screen("merge_window_waiting"));
    let title = run.cx.window_title().expect("a title");
    assert!(title.ends_with("Mergetool"), "{title}");

    let second = run.ask("b.txt");
    run.shows("b.txt");
    let title = run.cx.window_title().expect("a title");
    assert!(title.ends_with("Mergetool (b.txt)"), "{title}");
    assert!(!run.is_on_screen("merge_window_waiting"));
    assert_eq!(
        run.list(),
        [
            "a.txt (saved)",
            "b.txt (1 conflict left) *",
            "c.txt (opens next)"
        ]
    );
    take_local(run.cx, &run.view);
    assert_eq!(run.list()[1], "b.txt (no conflicts left) *");
    run.save();
    run.wait_for_answers(&[("a.txt", 0), ("b.txt", 0)]);
    drop(second);
    run.stage("b.txt");

    let _third = run.ask("c.txt");
    run.shows("c.txt");
    assert!(!run.goes_on(), "it is the last one");
    run.save();
    run.wait_for_answers(&[("a.txt", 0), ("b.txt", 0), ("c.txt", 0)]);
    let states = run.files();
    run.cx.update(|_, app| {
        let states = states.read(app);
        assert!(
            states
                .files()
                .iter()
                .all(|file| file.state() == MergeFileState::Saved)
        );
    });
}

/// The first file, one that comes after it, and one that is on screen when the
/// window gets the keyboard back from another program.
#[gpui::test]
fn the_merge_takes_keys_before_anybody_clicks_into_it(cx: &mut gpui::TestAppContext) {
    let (mut run, _first) = MergeRun::start(cx, &["a.txt", "b.txt"]);
    shortcuts::bind_app_keys_and_global_diff_fallback_for_test(run.cx);
    run.shows("a.txt");
    run.cx.simulate_keystrokes("b");
    // Enter on a button, which goes away with its file.
    let renderer = crate::view::test_support::diff_renderer(run.cx, &run.view);
    run.cx.update(|window, app| {
        let button = app.focus_handle();
        window.focus(&button, app);
        renderer.update(app, |pane, cx| {
            let repo_id = pane.active_repo_id().unwrap();
            pane.focused_mergetool_save_and_exit(repo_id, "a.txt".into(), cx);
        });
    });
    run.wait_for_answers(&[("a.txt", 0)]);
    assert_eq!(run.on_disk("a.txt"), "ours\n");

    let _second = run.ask("b.txt");
    run.shows("b.txt");
    run.cx.simulate_keystrokes("b");
    assert_eq!(merge_result(run.cx, &run.view), "ours\n");
    run.cx.deactivate_window();
    run.cx.update(|window, _| window.activate());
    run.cx.run_until_parked();
    run.cx.simulate_keystrokes("secondary-s");
    run.wait_for_answers(&[("a.txt", 0), ("b.txt", 0)]);
}

#[gpui::test]
fn files_asked_for_together_can_be_chosen_and_keep_unsaved_work(cx: &mut gpui::TestAppContext) {
    let (mut run, _first) = MergeRun::start(cx, &["a.txt", "b.txt"]);
    shortcuts::bind_app_keys_and_global_diff_fallback_for_test(run.cx);
    run.shows("a.txt");
    // The open list follows what other processes ask for.
    run.click("merge_files");
    run.click("context_menu_b_txt_opens_next");
    assert_eq!(
        run.list()[1],
        "b.txt (opens next)",
        "Git did not ask for it"
    );
    let _second = run.ask("b.txt");
    assert_eq!(
        run.list(),
        ["a.txt (1 conflict left) *", "b.txt (opens next) *"]
    );
    take_local(run.cx, &run.view);
    run.click("context_menu_b_txt_opens_next");
    run.shows("b.txt");
    assert_eq!(
        run.list(),
        ["a.txt (opens next) *", "b.txt (1 conflict left) *"]
    );
    assert!(
        run.answers.lock().unwrap().is_empty(),
        "both are still open"
    );

    run.click("merge_files");
    run.click("context_menu_a_txt_opens_next");
    run.shows("a.txt");
    assert_eq!(
        merge_result(run.cx, &run.view),
        "ours\n",
        "the choice is kept"
    );
    // The keys go to the file that was chosen.
    run.cx.simulate_keystrokes("secondary-s");
    run.wait_for_answers(&[("a.txt", 0)]);
    run.shows("b.txt");
}

/// Somebody goes on with another file after a save that failed. Its callers hear
/// nothing of the file that they do not wait for.
#[gpui::test]
fn a_failed_save_does_not_follow_to_another_file(cx: &mut gpui::TestAppContext) {
    let (mut run, _first) = MergeRun::start(cx, &["a.txt", "b.txt"]);
    shortcuts::bind_app_keys_and_global_diff_fallback_for_test(run.cx);
    run.shows("a.txt");
    let _second = run.ask("b.txt");
    take_local(run.cx, &run.view);
    let path = run.directory.path().join("a.txt");
    let conflicted = run.on_disk("a.txt");
    std::fs::write(&path, "by another program\n").unwrap();
    run.click("conflict_save_close");
    let renderer = crate::view::test_support::diff_renderer(run.cx, &run.view);
    run.wait("the failed save", |_, app| {
        renderer.read(app).focused_retry_available().is_some()
    });
    assert!(run.is_on_screen("conflict_save_retry"));
    // From now on, another try would work.
    std::fs::write(&path, &conflicted).unwrap();

    run.click("merge_files");
    run.click("context_menu_b_txt_opens_next");
    run.shows("b.txt");
    assert!(!run.is_on_screen("conflict_save_retry"));
    run.save();
    run.wait_for_answers(&[("b.txt", 0)]);
    assert_eq!(run.on_disk("b.txt"), "ours\n");
    assert_eq!(run.on_disk("a.txt"), conflicted);

    run.shows("a.txt");
    assert_eq!(merge_result(run.cx, &run.view), "ours\n");
    run.click("conflict_save_close");
    run.wait_for_answers(&[("b.txt", 0), ("a.txt", 0)]);
    assert_eq!(run.on_disk("a.txt"), "ours\n");
}

/// Somebody types on during a save, which wrote a whole merge. Git puts the
/// conflict back into a file that is not saved, so it hears that this one is.
fn close_after_an_overtaken_save(cx: &mut gpui::TestAppContext, takes_the_rest_back: bool) {
    let (mut run, _first) = MergeRun::start(cx, &["a.txt", "b.txt"]);
    shortcuts::bind_app_keys_and_global_diff_fallback_for_test(run.cx);
    run.shows("a.txt");
    let _second = run.ask("b.txt");
    take_local(run.cx, &run.view);
    let renderer = crate::view::test_support::diff_renderer(run.cx, &run.view);
    run.cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            let repo_id = pane.active_repo_id().expect("an open repository");
            pane.focused_mergetool_save_and_exit(repo_id, "a.txt".into(), cx);
            type_at_end(pane, "later\n", cx);
        });
    });
    run.wait("the end of the save", |_, app| {
        renderer.read(app).focused_retry_available().is_some()
    });
    assert_eq!(run.on_disk("a.txt"), "ours\n");
    assert_eq!(merge_result(run.cx, &run.view), "ours\nlater\n");
    if takes_the_rest_back {
        let merge = merge_view(run.cx, &run.view);
        run.cx
            .update(|window, app| merge.update(app, |merge, cx| merge.undo(window, cx)));
        assert_eq!(merge_result(run.cx, &run.view), "ours\n");
    }

    run.cx.simulate_keystrokes("escape");
    let asks = !takes_the_rest_back;
    assert_eq!(run.cx.has_pending_prompt(), asks);
    if asks {
        run.cx.simulate_prompt_answer("Close without saving");
        run.cx.run_until_parked();
    }
    run.wait_for_answers(&[("a.txt", 0)]);
    assert_eq!(run.on_disk("a.txt"), "ours\n");
    run.shows("b.txt");
    assert_eq!(run.list()[0], "a.txt (saved)");
}

#[gpui::test]
fn a_save_counts_when_the_edits_after_it_are_given_up(cx: &mut gpui::TestAppContext) {
    close_after_an_overtaken_save(cx, false);
}

#[gpui::test]
fn a_file_is_saved_once_the_edits_after_it_are_undone(cx: &mut gpui::TestAppContext) {
    close_after_an_overtaken_save(cx, true);
}

/// Somebody presses keys once more after a save. The next file is not on screen
/// yet, so they are not about that one.
fn press_keys_after_a_save(cx: &mut gpui::TestAppContext, is_merged_before: bool) {
    let directory = crate::test_support::canonical_tempdir();
    let names = ["a.txt", "b.txt", "c.txt"];
    super::status_staging::conflicted_merge_files(directory.path(), false, &names);
    if is_merged_before {
        // Such a file can be saved again, since the save does not change it.
        std::fs::write(directory.path().join("a.txt"), "ours\n").unwrap();
    }
    let first = MergeRun::in_repository(directory.path(), "a.txt");
    let backend = Arc::new(gitcomet_git_gix::GixBackend);
    let (mut run, _first) = MergeRun::open(cx, directory, backend, first);
    shortcuts::bind_app_keys_and_global_diff_fallback_for_test(run.cx);
    run.shows("a.txt");
    let _waiting = [run.ask("b.txt"), run.ask("c.txt")];
    if !is_merged_before {
        take_local(run.cx, &run.view);
    }

    run.cx.simulate_keystrokes("secondary-s");
    run.wait_for_answers(&[("a.txt", 0)]);
    let renderer = crate::view::test_support::diff_renderer(run.cx, &run.view);
    let on_screen = run
        .cx
        .update(|_, app| renderer.read(app).conflict_resolver.path.clone());
    assert_eq!(on_screen.as_deref(), Some(Path::new("a.txt")));
    run.cx.simulate_keystrokes("secondary-s escape");
    run.shows("b.txt");
    run.wait_for_answers(&[("a.txt", 0)]);
    assert_eq!(
        run.list(),
        [
            "a.txt (saved)",
            "b.txt (1 conflict left) *",
            "c.txt (opens next) *"
        ]
    );
    let messages = run.messages();
    assert!(messages.is_empty(), "{messages:?}");
}

#[gpui::test]
fn keys_after_a_save_do_nothing_to_the_next_file(cx: &mut gpui::TestAppContext) {
    press_keys_after_a_save(cx, true);
}

#[gpui::test]
fn keys_after_a_save_are_no_error(cx: &mut gpui::TestAppContext) {
    press_keys_after_a_save(cx, false);
}

#[gpui::test]
fn cancelling_goes_on_to_a_file_that_waits(cx: &mut gpui::TestAppContext) {
    let (mut run, _first) = MergeRun::start(cx, &["a.txt", "b.txt"]);
    run.shows("a.txt");
    let _second = run.ask("b.txt");
    let before = run.on_disk("a.txt");
    shortcuts::bind_app_keys_and_global_diff_fallback_for_test(run.cx);
    run.cx.simulate_keystrokes("escape");
    run.wait_for_answers(&[("a.txt", 1)]);
    assert_eq!(run.on_disk("a.txt"), before);
    run.shows("b.txt");
    assert_eq!(
        run.list(),
        ["a.txt (closed without saving)", "b.txt (1 conflict left) *"]
    );

    // With nothing left to open, the window closes, and tells Git then. A save
    // that failed before does not count any more.
    let files = run.files();
    run.cx.update(|_, app| {
        files.update(app, |files, _| files.close_open_as(MergeOutcome::Failed));
    });
    run.cx.simulate_keystrokes("escape");
    assert_eq!(run.cx.cx.update(|app| app.windows().len()), 0);
    // Not `TestAppContext::quit`, which frees the context that `run` still has.
    run.cx.cx.update(|app| app.shutdown());
    let answers = run.answers.lock().unwrap().clone();
    assert_eq!(
        answers,
        [("a.txt".to_string(), 1), ("b.txt".to_string(), 1)]
    );
}

#[gpui::test]
fn unsaved_work_is_not_given_up_for_the_next_file_without_asking(cx: &mut gpui::TestAppContext) {
    let (mut run, _first) = MergeRun::start(cx, &["a.txt", "b.txt"]);
    run.shows("a.txt");
    let _second = run.ask("b.txt");
    let before = run.on_disk("a.txt");
    take_local(run.cx, &run.view);
    shortcuts::bind_app_keys_and_global_diff_fallback_for_test(run.cx);
    let ask = |run: &mut MergeRun| {
        run.cx.simulate_keystrokes("escape");
        assert!(run.cx.has_pending_prompt());
    };
    let answer = |run: &mut MergeRun, answer: &str| {
        run.cx.simulate_prompt_answer(answer);
        run.cx.run_until_parked();
    };

    ask(&mut run);
    answer(&mut run, "Cancel");
    run.shows("a.txt");
    assert_eq!(merge_result(run.cx, &run.view), "ours\n");

    // The question was not about what was done after it.
    ask(&mut run);
    let renderer = crate::view::test_support::diff_renderer(run.cx, &run.view);
    run.cx
        .update(|_, app| renderer.update(app, |pane, cx| type_at_end(pane, "more\n", cx)));
    answer(&mut run, "Close without saving");
    run.shows("a.txt");
    assert_eq!(merge_result(run.cx, &run.view), "ours\nmore\n");
    assert!(run.answers.lock().unwrap().is_empty());

    ask(&mut run);
    answer(&mut run, "Close without saving");
    run.wait_for_answers(&[("a.txt", 1)]);
    run.shows("b.txt");
    assert_eq!(run.on_disk("a.txt"), before);
}

#[gpui::test]
fn unsaved_work_outlives_the_process_that_asked_for_it(cx: &mut gpui::TestAppContext) {
    let (mut run, first) = MergeRun::start(cx, &["a.txt", "b.txt"]);
    run.shows("a.txt");
    take_local(run.cx, &run.view);
    drop(first);
    run.cx.run_until_parked();
    let messages = run.messages();
    assert!(
        messages
            .iter()
            .any(|text| text.starts_with("Git stopped waiting for a.txt")),
        "{messages:?}"
    );
    run.shows("a.txt");
    assert_eq!(
        run.list(),
        ["a.txt (no conflicts left) *"],
        "Git asks for nothing more"
    );
    run.click("conflict_save_close");
    run.wait("the save", |view, app| {
        view.merge_files()
            .is_some_and(|files| files.read(app).is_waiting())
    });
    assert_eq!(run.on_disk("a.txt"), "ours\n");
    assert!(
        run.answers.lock().unwrap().is_empty(),
        "nobody is there to hear it"
    );
}

/// Somebody stops a run and goes on with the file of another one. Only what is
/// not saved yet keeps its place in the list, and it opens in its turn.
#[gpui::test]
fn unsaved_work_in_a_file_that_waits_outlives_its_process(cx: &mut gpui::TestAppContext) {
    let (mut run, edited) = MergeRun::start(cx, &["a.txt", "b.txt", "c.txt"]);
    run.shows("a.txt");
    run.has_its_sides();
    let _second = run.ask("b.txt");
    let looked_at = run.ask("c.txt");
    take_local(run.cx, &run.view);
    run.click("merge_files");
    run.click("context_menu_c_txt_waiting");
    run.shows("c.txt");
    run.click("merge_files");
    run.click("context_menu_b_txt_waiting");
    run.shows("b.txt");
    assert_eq!(
        run.list(),
        [
            "a.txt (opens next) *",
            "b.txt (1 conflict left) *",
            "c.txt (waiting) *"
        ]
    );

    drop(looked_at);
    run.cx.run_until_parked();
    let messages = run.messages();
    assert!(messages.is_empty(), "nothing is lost: {messages:?}");
    drop(edited);
    run.cx.run_until_parked();
    let messages = run.messages();
    let is_about_the_edited = |text: &String| text.starts_with("Git stopped waiting for a.txt");
    assert!(messages.iter().any(is_about_the_edited), "{messages:?}");
    // The last one is there because Git can still ask for it.
    assert_eq!(
        run.list(),
        [
            "a.txt (opens next) *",
            "b.txt (1 conflict left) *",
            "c.txt (waiting)"
        ]
    );

    run.save();
    run.wait_for_answers(&[("b.txt", 0)]);
    run.shows("a.txt");
    assert_eq!(merge_result(run.cx, &run.view), "ours\n");
    let merge = merge_view(run.cx, &run.view);
    run.cx
        .update(|window, app| merge.update(app, |merge, cx| merge.undo(window, cx)));
    assert_eq!(merge_result(run.cx, &run.view), "base\n");
    run.cx
        .update(|window, app| merge.update(app, |merge, cx| merge.redo(window, cx)));
    run.click("conflict_save_close");
    run.wait("the save", |view, app| {
        view.merge_files()
            .is_some_and(|files| files.read(app).is_waiting())
    });
    assert_eq!(run.on_disk("a.txt"), "ours\n");
    run.wait_for_answers(&[("b.txt", 0)]);
}

/// Whoever asked for a file is gone before the window has it on screen. The
/// file before it is still there then, and comes back.
#[gpui::test]
fn unsaved_work_outlives_a_file_that_was_only_chosen(cx: &mut gpui::TestAppContext) {
    let (mut run, _first) = MergeRun::start(cx, &["a.txt", "b.txt", "c.txt"]);
    run.shows("a.txt");
    run.has_its_sides();
    let chosen = run.ask("b.txt");
    let _third = run.ask("c.txt");
    take_local(run.cx, &run.view);
    let before = run.store.snapshot();
    run.click("merge_files");
    run.click("context_menu_b_txt_opens_next");
    drop(chosen);
    run.cx.run_until_parked();
    run.is_behind(before);
    run.shows("a.txt");
    assert_eq!(
        run.list(),
        [
            "a.txt (no conflicts left) *",
            "b.txt (closed without saving)",
            "c.txt (opens next) *"
        ]
    );

    run.click("merge_files");
    run.click("context_menu_c_txt_opens_next");
    run.shows("c.txt");
    run.click("merge_files");
    run.click("context_menu_a_txt_opens_next");
    run.shows("a.txt");
    assert_eq!(merge_result(run.cx, &run.view), "ours\n");
}

/// Git was stopped and started again while the window had unsaved work.
#[gpui::test]
fn another_run_goes_on_with_the_unsaved_work(cx: &mut gpui::TestAppContext) {
    let (mut run, first) = MergeRun::start(cx, &["a.txt", "b.txt"]);
    run.shows("a.txt");
    take_local(run.cx, &run.view);
    drop(first);
    run.cx.run_until_parked();
    assert_eq!(run.list().len(), 1);
    let _again = run.ask("a.txt");
    assert_eq!(
        run.list(),
        ["a.txt (no conflicts left) *", "b.txt (opens next)"]
    );
    assert_eq!(merge_result(run.cx, &run.view), "ours\n");
    run.click("conflict_save_close");
    run.wait_for_answers(&[("a.txt", 0)]);
    assert!(run.is_on_screen("merge_window_waiting"));
}

#[gpui::test]
fn a_file_nobody_waits_for_makes_room_for_the_next(cx: &mut gpui::TestAppContext) {
    let (mut run, first) = MergeRun::start(cx, &["a.txt", "b.txt"]);
    run.shows("a.txt");
    let _second = run.ask("b.txt");
    drop(first);
    run.shows("b.txt");
    assert_eq!(run.list()[0], "a.txt (closed without saving)");
}

/// The window has no side panes, so the merge has all of its width.
#[gpui::test]
fn the_merge_window_has_room_for_three_columns(cx: &mut gpui::TestAppContext) {
    let (mut run, _first) = MergeRun::start(cx, &["a.txt"]);
    run.shows("a.txt");
    let merge = merge_view(run.cx, &run.view);
    let layout = run.cx.update(|_, app| merge.read(app).layout());
    assert_eq!(layout, MergeLayout::Columns);
    assert!(!run.is_on_screen("merge_files"), "there is only one file");
}
