//! The pane of a conflicted file: how its merge follows what is loaded, and
//! how the rest of the window works with it.

use super::*;
use crate::view::conflict_resolver::document::{MergeAction, MergeSide};
use gitcomet_core::conflict_session::{ConflictPayload, ConflictSession};
use gitcomet_core::domain::{DiffArea, FileConflictKind};
use gitcomet_state::model::{ConflictFileLoadMode, RepoId, RepoState};
use gitcomet_state::session::UiSettings;
use gpui::{Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext};
use std::path::{Path, PathBuf};

mod base;
mod blame;
mod comparing;
mod conflict_list;
mod engine;
mod layout;
mod loading;
mod marker_map;
mod merge_simple;
mod preparing;
mod previews;
mod regrouping;
mod searching;
mod without_merge;

const REPO: RepoId = RepoId(176);

/// A conflicted file: its three sides, and what is on disk.
#[derive(Clone, Debug, Default)]
struct Conflicted {
    path: PathBuf,
    base: String,
    local: String,
    remote: String,
    on_disk: String,
}

impl Conflicted {
    /// A file as Git leaves it, from the base, Local and Remote text of every
    /// line. Both sides changed the lines that are in conflict.
    fn from_lines<'a>(
        path: &str,
        lines: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>,
    ) -> Self {
        let mut file = Self {
            path: path.into(),
            ..Self::default()
        };
        for (base, local, remote) in lines {
            file.base += &format!("{base}\n");
            file.local += &format!("{local}\n");
            file.remote += &format!("{remote}\n");
            file.on_disk += &if local == remote || base == remote {
                format!("{local}\n")
            } else if base == local {
                format!("{remote}\n")
            } else {
                format!("<<<<<<< HEAD\n{local}\n=======\n{remote}\n>>>>>>> theirs\n")
            };
        }
        file
    }

    /// A file of so many lines, with other ones at some of them.
    fn long<'a>(
        path: &str,
        line_count: usize,
        others: &[(usize, (&'a str, &'a str, &'a str))],
    ) -> Self {
        let names: Vec<String> = (0..line_count).map(|line| format!("line {line}")).collect();
        let lines = names.iter().enumerate().map(|(at, name)| {
            let other = others.iter().find(|(line, _)| *line == at);
            other.map_or((&name[..], &name[..], &name[..]), |(_, texts)| *texts)
        });
        Self::from_lines(path, lines)
    }

    /// Two conflicts with a line between them.
    fn twice(path: &str) -> Self {
        Self::from_lines(
            path,
            [
                ("base one", "local one", "remote one"),
                ("middle", "middle", "middle"),
                ("base two", "local two", "remote two"),
            ],
        )
    }

    /// What the store has after it read the file and its sides.
    fn load_into(&self, repo: &mut RepoState) {
        set_test_conflict_file(
            repo,
            &self.path,
            self.base.as_str(),
            self.local.as_str(),
            self.remote.as_str(),
            self.on_disk.as_str(),
        );
        let text = |text: &str| ConflictPayload::Text(text.into());
        let conflict = &mut repo.conflict_state;
        conflict.conflict_file_load_mode = ConflictFileLoadMode::Full;
        conflict.conflict_session = Some(
            ConflictSession::from_stage_inputs_with_current(
                self.path.clone(),
                FileConflictKind::BothModified,
                text(&self.base),
                text(&self.local),
                text(&self.remote),
                Some(text(&self.on_disk)),
            )
            .into(),
        );
        conflict.conflict_rev += 1;
    }

    /// What the store has once it read what is on disk, which comes first.
    fn load_file_into(&self, repo: &mut RepoState) {
        self.load_into(repo);
        let conflict = &mut repo.conflict_state;
        if let Loadable::Ready(Some(file)) = &mut conflict.conflict_file {
            file.base = None;
            file.ours = None;
            file.theirs = None;
        }
        conflict.conflict_file_load_mode = ConflictFileLoadMode::CurrentOnly;
        conflict.conflict_session = Some(
            ConflictSession::from_stage_inputs_with_current(
                self.path.clone(),
                FileConflictKind::BothModified,
                ConflictPayload::Absent,
                ConflictPayload::Absent,
                ConflictPayload::Absent,
                Some(ConflictPayload::Text(self.on_disk.as_str().into())),
            )
            .into(),
        );
    }
}

/// The main window on a conflicted file.
struct Opened<'a> {
    store: AppStore,
    view: Entity<GitCometView>,
    renderer: Entity<DiffRenderer>,
    cx: &'a mut VisualTestContext,
}

impl<'a> Opened<'a> {
    fn new(cx: &'a mut TestAppContext, file: &Conflicted) -> Self {
        Self::showing(cx, &file.path, |repo| file.load_into(repo))
    }

    /// Open `path`, with what `load` put into the store of it.
    fn showing(cx: &'a mut TestAppContext, path: &Path, load: impl FnOnce(&mut RepoState)) -> Self {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = cx.add_window_view(|window, cx| {
            GitCometView::new(store.clone(), events, None, window, cx)
        });
        cx.update(|window, app| {
            window.activate();
            crate::app::bind_app_keys_for_test(app);
            crate::app::bind_text_input_keys_for_test(app);
            crate::app::install_global_diff_shortcut_fallback_for_test(app);
        });
        crate::view::test_support::drain_store_worker(&view, cx);
        let mut repo = opening_repo_state(REPO, &std::env::temp_dir());
        set_test_conflict_status(&mut repo, path, DiffArea::Unstaged);
        load(&mut repo);
        let renderer = cx.update(|_, app| view.read(app).diff_renderer.clone());
        let mut opened = Self {
            store,
            view,
            renderer,
            cx,
        };
        opened.show(app_state_with_repo(repo, REPO));
        opened
    }

    fn show(&mut self, state: Arc<AppState>) {
        // The pane may have asked the store to read the file, which has no
        // repository to read it from here.
        crate::view::test_support::drain_store_worker(&self.view, self.cx);
        shortcuts::apply_state(self.cx, &self.view, state);
        self.draw();
    }

    fn draw(&mut self) {
        draw_and_drain_test_window(self.cx);
        draw_and_drain_test_window(self.cx);
    }

    /// Let the store have something else.
    fn load(&mut self, load: impl FnOnce(&mut RepoState)) {
        let mut state = self.store.snapshot().as_ref().clone();
        load(&mut state.repos[0]);
        self.show(Arc::new(state));
    }

    fn progress(&mut self) -> MergeProgress {
        merge_progress(self.cx, &self.view).expect("a merge on screen")
    }

    fn pick(&mut self, conflict: usize, action: MergeAction) {
        self.cx.update(|_, app| {
            let renderer = self.renderer.clone();
            renderer.update(app, |pane, cx| pick_conflict(pane, conflict, action, cx));
        });
        self.draw();
    }

    fn write(&mut self, text: &str) {
        self.cx.update(|_, app| {
            let renderer = self.renderer.clone();
            renderer.update(app, |pane, cx| type_at_end(pane, text, cx));
        });
        self.draw();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.draw();
    }

    fn is_shown(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    fn click(&mut self, selector: &'static str) {
        let at = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not on screen"))
            .center();
        self.cx.simulate_click(at, Modifiers::default());
        self.draw();
    }

    fn right_click(&mut self, at: Point<Pixels>) {
        let (right, none) = (MouseButton::Right, Modifiers::default());
        self.cx.simulate_mouse_down(at, right, none);
        self.cx.simulate_mouse_up(at, right, none);
        self.draw();
    }

    /// Put the keyboard into the result.
    fn focus_result(&mut self) {
        self.cx.update(|window, app| {
            let input = result_input(self.renderer.read(app), app);
            let focus = input.read(app).focus_handle();
            window.focus(&focus, app);
        });
        self.draw();
    }

    fn read<R>(&mut self, read: impl FnOnce(&DiffRenderer, &gpui::App) -> R) -> R {
        self.cx.update(|_, app| read(self.renderer.read(app), app))
    }

    fn is_modified(&mut self) -> bool {
        self.read(|pane, _| pane.conflict_resolved_output_is_modified())
    }

    /// What the result says, with the base where a conflict is open.
    fn result(&mut self) -> String {
        self.read(|pane, cx| {
            let input = pane.merge_result_input(cx).expect("a merge on screen");
            input.read(cx).text().to_string()
        })
    }

    /// What a setting was remembered as since the last call.
    fn remembered<T>(&mut self, setting: impl Fn(UiSettings) -> Option<T>) -> Vec<T> {
        let queued = self
            .cx
            .update(|_, app| crate::view::preferences::patch::take_queued(app));
        queued.into_iter().filter_map(setting).collect()
    }
}
