//! The files that the merge window works on, in the order they were asked for.
//!
//! Git starts the merge tool for one file at a time, and only asks for the
//! next one after the tool answered for the last. So a finished file leaves
//! the window waiting for a while, and the next file opens in it when Git
//! asks. Other tools ask for several files at once; those wait in the list
//! until the ones before them are done.
//!
//! Files that are in no repository come from other programs than Git. Nobody
//! knows whether one more follows, so their window closes after the last.

use super::FocusedMergetoolBootstrap;
use crate::{FocusedMergetoolConfig, MergeCaller, MergeOutcome, MergeRequest};
use gitcomet_core::domain::{DiffArea, FileConflictKind};
use gitcomet_state::model::RepoState;
use gpui::{Context, EventEmitter, Subscription, Task};
use std::path::Path;
use std::time::Duration;

/// How long the window waits for Git to ask for the next file. Between two
/// files, Git writes the versions of the next one to disk, and starting
/// programs takes a while on Windows. When nothing comes in time, the window
/// closes; a file that comes later opens a window of its own.
const NEXT_FILE: Duration = Duration::from_secs(5);

/// What happened to a file of the merge window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum MergeFileState {
    /// Asked for, and not on screen yet or no longer.
    Waiting,
    Open,
    Saved,
    /// Closed without a save.
    Closed,
}

struct Caller {
    id: u64,
    process: Box<dyn MergeCaller>,
}

/// Stands for one file of the window, whatever else is on screen by now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct MergeFileId(u64);

pub(in crate::view) struct MergeFile {
    id: MergeFileId,
    config: FocusedMergetoolConfig,
    /// Where the store has it.
    target: FocusedMergetoolBootstrap,
    callers: Vec<Caller>,
    state: MergeFileState,
    /// What the callers hear when the window closes now. A file that is saved
    /// already stays open if somebody went on with it during the save.
    closes_as: MergeOutcome,
}

impl MergeFile {
    fn new(id: u64, config: FocusedMergetoolConfig) -> Self {
        Self {
            id: MergeFileId(id),
            target: FocusedMergetoolBootstrap::for_file(&config),
            config,
            callers: Vec::new(),
            state: MergeFileState::Waiting,
            closes_as: MergeOutcome::Cancelled,
        }
    }

    pub(in crate::view) fn path(&self) -> &Path {
        &self.config.conflicted_file_path
    }

    fn is_same_file(&self, other: &FocusedMergetoolConfig) -> bool {
        self.path() == other.conflicted_file_path && self.config.repo_path == other.repo_path
    }

    pub(in crate::view) fn state(&self) -> MergeFileState {
        self.state
    }

    fn is_pending(&self) -> bool {
        matches!(self.state, MergeFileState::Waiting | MergeFileState::Open)
    }

    /// Stands for the file, unless it is done.
    pub(in crate::view) fn pending_id(&self) -> Option<MergeFileId> {
        self.is_pending().then_some(self.id)
    }

    /// What the callers hear of a file that ends like this. Closing one without
    /// another save does not take back what the last save wrote.
    fn ends_as(&self, outcome: MergeOutcome) -> MergeOutcome {
        match (self.closes_as, outcome) {
            (MergeOutcome::Saved, MergeOutcome::Cancelled) => MergeOutcome::Saved,
            _ => outcome,
        }
    }

    fn answer(&mut self, outcome: MergeOutcome) {
        for caller in self.callers.drain(..) {
            caller.process.answer(outcome);
        }
    }
}

/// Conflicts that Git hands to a merge tool: files with both sides. It asks
/// in the terminal about a file that one side deleted.
fn opens_in_a_tool(conflict: Option<FileConflictKind>) -> bool {
    matches!(
        conflict,
        Some(FileConflictKind::BothModified | FileConflictKind::BothAdded)
    )
}

/// What the window has to do about its files.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum MergeFilesEvent {
    /// Someone asked for a file.
    Asked,
    /// Another file is on screen.
    Shown,
    /// The file on screen is done.
    Finished,
    /// Nobody waits for this file any more. It can have unsaved work, on screen
    /// or while it waits.
    Abandoned(MergeFileId),
    /// No other file came in time.
    NothingCame,
}

pub(crate) struct MergeFiles {
    files: Vec<MergeFile>,
    open: Option<usize>,
    /// Whether another process can still ask for a file.
    takes_more: bool,
    /// Whoever asked for the file on screen is gone, and so is whoever would
    /// ask for the file after it.
    abandoned: bool,
    /// The last number that a file or a caller got.
    last_id: u64,
    /// What is left to do until the file on screen has loaded.
    bootstrap: Option<FocusedMergetoolBootstrap>,
    waiting: Option<Task<()>>,
    _on_quit: Subscription,
}

impl EventEmitter<MergeFilesEvent> for MergeFiles {}

impl Drop for MergeFiles {
    fn drop(&mut self) {
        self.answer_all();
    }
}

impl MergeFiles {
    /// A window that opens with `first`, whose caller is added with the first
    /// request.
    pub(crate) fn new(first: FocusedMergetoolConfig, cx: &mut Context<Self>) -> Self {
        // Quitting does not always release this.
        let on_quit = cx.on_app_quit(|files, _| {
            files.answer_all();
            async {}
        });
        let mut files = Self {
            files: vec![MergeFile::new(0, first)],
            open: None,
            takes_more: true,
            abandoned: false,
            last_id: 0,
            bootstrap: None,
            waiting: None,
            _on_quit: on_quit,
        };
        files.show(0, cx);
        files
    }

    pub(in crate::view) fn files(&self) -> &[MergeFile] {
        &self.files
    }

    pub(in crate::view) fn open_index(&self) -> Option<usize> {
        self.open
    }

    pub(in crate::view) fn open_file(&self) -> Option<&MergeFile> {
        self.open.and_then(|index| self.files.get(index))
    }

    pub(in crate::view) fn open_id(&self) -> Option<MergeFileId> {
        self.open_file().map(|file| file.id)
    }

    /// The file at `path` in `folder`. Git can ask again for one that is done,
    /// and then this is the one that is not.
    pub(in crate::view) fn file_at(&self, folder: &Path, path: &Path) -> Option<&MergeFile> {
        let is_there = |file: &&MergeFile| {
            let target = &file.target;
            target.repo_path == folder && target.target_path == path
        };
        let files = self.files.iter().filter(is_there);
        files.max_by_key(|file| file.is_pending())
    }

    /// The file at `path` in `folder`, unless it is done.
    pub(in crate::view) fn pending_at(&self, folder: &Path, path: &Path) -> Option<MergeFileId> {
        self.file_at(folder, path)?.pending_id()
    }

    fn pending_mut(&mut self, id: MergeFileId) -> Option<&mut MergeFile> {
        let mut files = self.files.iter_mut();
        files.find(|file| file.id == id && file.is_pending())
    }

    /// What the list calls `file`. Files of two folders can have one name, and
    /// then the folder tells which is which.
    pub(in crate::view) fn label(&self, file: &MergeFile) -> String {
        let folder = &file.config.repo_path;
        let is_elsewhere =
            |other: &MergeFile| other.path() == file.path() && other.config.repo_path != *folder;
        if self.files.iter().any(is_elsewhere) {
            folder.join(file.path()).display().to_string()
        } else {
            file.path().display().to_string()
        }
    }

    /// What the file on screen was opened with.
    pub(in crate::view) fn open_config(&self) -> Option<&FocusedMergetoolConfig> {
        self.open_file().map(|file| &file.config)
    }

    pub(in crate::view) fn bootstrap(&self) -> Option<&FocusedMergetoolBootstrap> {
        self.bootstrap.as_ref()
    }

    pub(in crate::view) fn finish_bootstrap(&mut self) {
        self.bootstrap = None;
    }

    /// The store was told to select the file on screen.
    pub(in crate::view) fn note_selected(&mut self) {
        if let Some(bootstrap) = &mut self.bootstrap {
            bootstrap.is_selected = true;
        }
    }

    /// Whether the files are of more than one folder.
    pub(in crate::view) fn have_several_folders(&self) -> bool {
        let mut folders = self.files.iter().map(|file| &file.target.repo_path);
        let first = folders.next();
        folders.any(|folder| Some(folder) != first)
    }

    /// The first file that waits for its turn.
    pub(in crate::view) fn next_waiting(&self) -> Option<usize> {
        self.files
            .iter()
            .position(|file| file.state == MergeFileState::Waiting)
    }

    /// Whether the files are in no repository, and Git knows nothing of them.
    pub(in crate::view) fn are_loose(&self) -> bool {
        let first = self.files.first();
        first.is_some_and(|first| first.config.loose_sides.is_some())
    }

    /// Whether Git is there to ask for another file.
    fn git_may_ask(&self) -> bool {
        self.takes_more && !self.abandoned && !self.are_loose()
    }

    /// The conflicted files of `repo` that Git can still ask for, in its order.
    pub(in crate::view) fn to_come<'a>(
        &'a self,
        repo: Option<&'a RepoState>,
    ) -> impl Iterator<Item = &'a Path> {
        repo.filter(|_| self.git_may_ask())
            .and_then(|repo| repo.status_entries_for_area(DiffArea::Unstaged))
            .into_iter()
            .flatten()
            .filter(|entry| opens_in_a_tool(entry.conflict))
            .map(|entry| entry.path.as_path())
            .filter(|path| self.files.iter().all(|file| file.path() != *path))
    }

    /// Whether Git may ask for another file. Until the status of `repo` is
    /// known, nobody knows what is left.
    pub(in crate::view) fn may_get_more(&self, repo: Option<&RepoState>) -> bool {
        let status = repo.and_then(|repo| repo.status_entries_for_area(DiffArea::Unstaged));
        self.git_may_ask() && (status.is_none() || self.to_come(repo).next().is_some())
    }

    /// Whether another file opens after the one on screen.
    pub(in crate::view) fn goes_on(&self, repo: Option<&RepoState>) -> bool {
        self.next_waiting().is_some() || self.to_come(repo).next().is_some()
    }

    /// Whether the window waits for the next file with none on screen.
    pub(in crate::view) fn is_waiting(&self) -> bool {
        self.open.is_none()
    }

    /// Take a file from another process. A file that is in the list already
    /// gets another caller instead of a second place. One that belongs in
    /// another window is refused, and so are other versions of a file whose
    /// merge is not done: nobody would see them here.
    pub(crate) fn add(&mut self, request: MergeRequest, cx: &mut Context<Self>) {
        let MergeRequest { file, mut caller } = request;
        if self
            .files
            .first()
            .is_some_and(|first| !first.config.shares_a_window_with(&file))
        {
            return;
        }
        let known = self
            .files
            .iter()
            .position(|known| known.is_pending() && known.is_same_file(&file));
        if known.is_some_and(|known| self.files[known].config.loose_sides != file.loose_sides) {
            return;
        }
        caller.taken();
        let id = self.next_id();
        if let Some(gone) = caller.gone() {
            cx.spawn(async move |files, cx| {
                gone.wait().await;
                let _ = files.update(cx, |files, cx| files.caller_left(id, cx));
            })
            .detach();
        }
        let index = known.unwrap_or_else(|| {
            let id = self.next_id();
            self.files.push(MergeFile::new(id, file));
            self.files.len() - 1
        });
        self.files[index].callers.push(Caller {
            id,
            process: caller,
        });
        self.abandoned = false;
        cx.emit(MergeFilesEvent::Asked);
        cx.notify();
    }

    fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    /// No process can ask for a file any more.
    pub(crate) fn stop_taking(&mut self, cx: &mut Context<Self>) {
        self.takes_more = false;
        if self.is_waiting() {
            cx.emit(MergeFilesEvent::NothingCame);
        }
        cx.notify();
    }

    /// Put a file on screen. The one before it waits until it is chosen again.
    pub(in crate::view) fn show(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        if !self.files.get(index).is_some_and(MergeFile::is_pending) {
            return false;
        }
        let before = self.open.replace(index);
        if before != Some(index) {
            if let Some(before) = before {
                self.files[before].state = MergeFileState::Waiting;
            }
            self.bootstrap = Some(self.files[index].target.clone());
        }
        let file = &mut self.files[index];
        file.state = MergeFileState::Open;
        self.abandoned &= file.callers.is_empty();
        self.waiting = None;
        cx.emit(MergeFilesEvent::Shown);
        cx.notify();
        true
    }

    /// Answer for a file that is done. That can be another one than the file
    /// on screen, which stays then.
    pub(in crate::view) fn finish(
        &mut self,
        id: MergeFileId,
        outcome: MergeOutcome,
        cx: &mut Context<Self>,
    ) {
        let is_open = self.open_id() == Some(id);
        let Some(file) = self.pending_mut(id) else {
            return;
        };
        let outcome = file.ends_as(outcome);
        file.state = if outcome == MergeOutcome::Saved {
            MergeFileState::Saved
        } else {
            MergeFileState::Closed
        };
        file.answer(outcome);
        if is_open {
            self.open = None;
            self.bootstrap = None;
            cx.emit(MergeFilesEvent::Finished);
        }
        cx.notify();
    }

    /// What the callers of a file hear when the window closes while it is open.
    pub(in crate::view) fn close_as(&mut self, id: MergeFileId, outcome: MergeOutcome) {
        if let Some(file) = self.pending_mut(id) {
            file.closes_as = file.ends_as(outcome);
        }
    }

    /// Wait a while for the next file, and tell the window when none comes.
    pub(in crate::view) fn wait(&mut self, cx: &mut Context<Self>) {
        self.waiting = Some(cx.spawn(async move |files, cx| {
            cx.background_executor().timer(NEXT_FILE).await;
            let _ = files.update(cx, |files, cx| {
                if files.is_waiting() {
                    cx.emit(MergeFilesEvent::NothingCame);
                }
            });
        }));
        cx.notify();
    }

    fn caller_left(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(index) = self
            .files
            .iter()
            .position(|file| file.callers.iter().any(|caller| caller.id == id))
        else {
            return;
        };
        let file = &mut self.files[index];
        file.callers.retain(|caller| caller.id != id);
        if file.callers.is_empty() {
            cx.emit(MergeFilesEvent::Abandoned(file.id));
            self.abandoned |= self.open == Some(index);
            cx.notify();
        }
    }

    /// The file with this `id`, if it is not done and nobody waits for it.
    pub(in crate::view) fn abandoned_file(&self, id: MergeFileId) -> Option<&MergeFile> {
        let mut files = self.files.iter();
        files.find(|file| file.id == id && file.is_pending() && file.callers.is_empty())
    }

    /// Take a file off the list that nobody waits for, unless it is on screen.
    pub(in crate::view) fn forget(&mut self, id: MergeFileId, cx: &mut Context<Self>) {
        let on_screen = self.open_id();
        if on_screen == Some(id) || self.abandoned_file(id).is_none() {
            return;
        }
        self.files.retain(|file| file.id != id);
        let mut files = self.files.iter();
        self.open = files.position(|file| Some(file.id) == on_screen);
        cx.notify();
    }

    fn answer_all(&mut self) {
        for file in &mut self.files {
            let outcome = file.closes_as;
            file.answer(outcome);
        }
    }
}

#[cfg(test)]
pub(in crate::view) mod test_support {
    use super::*;
    use gpui::context::AppContextEntity as _;
    use gpui::{App, Entity};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI32, Ordering};

    pub(in crate::view) struct ExitCode(pub(in crate::view) Arc<AtomicI32>);

    impl MergeCaller for ExitCode {
        fn answer(self: Box<Self>, outcome: MergeOutcome) {
            self.0.store(outcome.exit_code(), Ordering::SeqCst);
        }
    }

    pub(in crate::view) fn config(path: &str) -> FocusedMergetoolConfig {
        FocusedMergetoolConfig {
            repo_path: "/repo".into(),
            conflicted_file_path: path.into(),
            label_local: String::new(),
            label_remote: String::new(),
            label_base: String::new(),
            loose_sides: None,
        }
    }

    /// The files of a merge window that is open for `path`. `exit_code` gets
    /// what the process that asked for it exits with.
    pub(in crate::view) fn window_for(
        path: &str,
        exit_code: &Arc<AtomicI32>,
        cx: &mut App,
    ) -> Entity<MergeFiles> {
        let files = cx.new(|cx| MergeFiles::new(config(path), cx));
        let request = MergeRequest {
            file: config(path),
            caller: Box::new(ExitCode(Arc::clone(exit_code))),
        };
        files.update(cx, |files, cx| files.add(request, cx));
        files
    }

    impl MergeFiles {
        pub(in crate::view) fn finish_open(
            &mut self,
            outcome: MergeOutcome,
            cx: &mut Context<Self>,
        ) {
            if let Some(open) = self.open_id() {
                self.finish(open, outcome, cx);
            }
        }

        pub(in crate::view) fn close_open_as(&mut self, outcome: MergeOutcome) {
            if let Some(open) = self.open_id() {
                self.close_as(open, outcome);
            }
        }

        /// What the process that asked for the file on screen exits with when
        /// the window closes now.
        pub(in crate::view) fn closing_code(&self) -> Option<i32> {
            self.open_file().map(|file| file.closes_as.exit_code())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::config;
    use super::*;
    use crate::view::normalize_bootstrap_repo_path;
    use crate::{CallerGone, caller_presence};
    use gitcomet_core::domain::{FileStatus, FileStatusKind, RepoSpec};
    use gitcomet_state::model::{Loadable, RepoId};
    use gpui::TestAppContext;
    use gpui::context::AppContextEntity as _;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Answers(Arc<Mutex<Vec<(&'static str, i32)>>>);

    struct TestCaller {
        name: &'static str,
        answers: Answers,
        gone: Option<CallerGone>,
    }

    impl MergeCaller for TestCaller {
        fn answer(self: Box<Self>, outcome: MergeOutcome) {
            self.answers
                .0
                .lock()
                .unwrap()
                .push((self.name, outcome.exit_code()));
        }

        fn gone(&mut self) -> Option<CallerGone> {
            self.gone.take()
        }
    }

    impl Answers {
        fn all(&self) -> Vec<(&'static str, i32)> {
            self.0.lock().unwrap().clone()
        }

        fn request(&self, name: &'static str, path: &str) -> MergeRequest {
            self.leaving(name, path, None)
        }

        fn leaving(
            &self,
            name: &'static str,
            path: &str,
            gone: Option<CallerGone>,
        ) -> MergeRequest {
            MergeRequest {
                file: config(path),
                caller: Box::new(TestCaller {
                    name,
                    answers: self.clone(),
                    gone,
                }),
            }
        }
    }

    fn states(files: &MergeFiles) -> Vec<(String, MergeFileState)> {
        files
            .files()
            .iter()
            .map(|file| (file.path().display().to_string(), file.state()))
            .collect()
    }

    fn named(names: &[(&str, MergeFileState)]) -> Vec<(String, MergeFileState)> {
        names
            .iter()
            .map(|(name, state)| (name.to_string(), *state))
            .collect()
    }

    use MergeFileState::{Closed, Open, Saved, Waiting};

    #[gpui::test]
    fn the_first_request_joins_the_file_that_the_window_opened_with(cx: &mut TestAppContext) {
        let answers = Answers::default();
        let files = cx.new(|cx| MergeFiles::new(config("a.txt"), cx));
        files.update(cx, |files, cx| {
            files.add(answers.request("git", "a.txt"), cx);
            assert_eq!(states(files), named(&[("a.txt", Open)]));
            files.finish_open(MergeOutcome::Saved, cx);
            assert_eq!(states(files), named(&[("a.txt", Saved)]));
            assert!(files.is_waiting());
        });
        assert_eq!(answers.all(), [("git", 0)]);
    }

    #[gpui::test]
    fn files_asked_for_together_open_one_after_another(cx: &mut TestAppContext) {
        let answers = Answers::default();
        let files = cx.new(|cx| MergeFiles::new(config("a.txt"), cx));
        files.update(cx, |files, cx| {
            for path in ["a.txt", "b.txt", "c.txt"] {
                files.add(answers.request("tool", path), cx);
            }
            assert_eq!(files.next_waiting(), Some(1));

            // Chosen in the list: the file on screen waits for its turn again.
            assert!(files.show(2, cx));
            assert_eq!(
                states(files),
                named(&[("a.txt", Waiting), ("b.txt", Waiting), ("c.txt", Open)])
            );
            files.finish_bootstrap();
            assert!(files.show(2, cx));
            assert!(files.bootstrap().is_none(), "it is on screen already");
            files.finish_open(MergeOutcome::Cancelled, cx);
            assert_eq!(files.next_waiting(), Some(0));
            assert!(files.show(0, cx));
            files.finish_open(MergeOutcome::Saved, cx);
            assert!(!files.show(0, cx), "a finished file stays closed");
            assert_eq!(files.next_waiting(), Some(1));
            assert_eq!(
                states(files),
                named(&[("a.txt", Saved), ("b.txt", Waiting), ("c.txt", Closed)])
            );
        });
        assert_eq!(answers.all(), [("tool", 1), ("tool", 0)]);
    }

    /// A save takes a while, and somebody can choose another file meanwhile.
    #[gpui::test]
    fn a_file_that_is_not_on_screen_answers_for_itself(cx: &mut TestAppContext) {
        let answers = Answers::default();
        let files = cx.new(|cx| MergeFiles::new(config("a.txt"), cx));
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&events);
        let _events = cx.update(|cx| {
            cx.subscribe(&files, move |_, event: &MergeFilesEvent, _| {
                seen.lock().unwrap().push(*event);
            })
        });
        // Windows puts a drive in front of "/repo".
        let folder = normalize_bootstrap_repo_path("/repo".into());
        let [first, second] = files.update(cx, |files, cx| {
            for (name, path) in [("a", "a.txt"), ("b", "b.txt"), ("c", "c.txt")] {
                files.add(answers.request(name, path), cx);
            }
            let ids = ["a.txt", "b.txt"].map(|path| {
                let id = files.pending_at(&folder, Path::new(path));
                id.expect("nobody finished it")
            });
            assert_eq!(files.open_id(), Some(ids[0]));
            for (folder, path) in [(&folder, "d.txt"), (&folder.join("other"), "a.txt")] {
                assert_eq!(files.pending_at(folder, Path::new(path)), None);
            }
            assert!(files.show(1, cx));
            assert_eq!(files.open_id(), Some(ids[1]));
            ids
        });
        cx.run_until_parked();
        events.lock().unwrap().clear();

        files.update(cx, |files, cx| {
            files.finish(first, MergeOutcome::Saved, cx);
            assert_eq!(answers.all(), [("a", 0)]);
            let list = [("a.txt", Saved), ("b.txt", Open), ("c.txt", Waiting)];
            assert_eq!(states(files), named(&list));
            assert!(files.bootstrap().is_some(), "it can still be loading");
            // It ended already.
            files.finish(first, MergeOutcome::Cancelled, cx);
            files.close_as(first, MergeOutcome::Failed);
            assert_eq!(states(files), named(&list));
            let done = files.pending_at(&folder, Path::new("a.txt"));
            assert_eq!(done, None);
        });
        cx.run_until_parked();
        assert!(events.lock().unwrap().is_empty(), "nothing opens after it");
        files.update(cx, |files, cx| {
            files.close_as(second, MergeOutcome::Failed);
            assert!(files.show(2, cx));
        });
        drop(files);
        cx.update(|_| {});
        assert_eq!(answers.all(), [("a", 0), ("b", 2), ("c", 1)]);
    }

    #[gpui::test]
    fn the_same_file_asked_for_twice_answers_both(cx: &mut TestAppContext) {
        let answers = Answers::default();
        let files = cx.new(|cx| MergeFiles::new(config("a.txt"), cx));
        files.update(cx, |files, cx| {
            files.add(answers.request("one", "a.txt"), cx);
            files.add(answers.request("two", "a.txt"), cx);
            files.finish_open(MergeOutcome::Saved, cx);
            // Git asks again for a file it did not get.
            files.add(answers.request("again", "a.txt"), cx);
            assert_eq!(
                states(files),
                named(&[("a.txt", Saved), ("a.txt", Waiting)])
            );
            let folder = normalize_bootstrap_repo_path("/repo".into());
            assert_eq!(
                files.pending_at(&folder, Path::new("a.txt")),
                files.files()[1].pending_id()
            );
        });
        assert_eq!(answers.all(), [("one", 0), ("two", 0)]);
    }

    #[gpui::test]
    fn everyone_left_hears_that_the_window_closed(cx: &mut TestAppContext) {
        let answers = Answers::default();
        let files = cx.new(|cx| MergeFiles::new(config("a.txt"), cx));
        files.update(cx, |files, cx| {
            files.add(answers.request("open", "a.txt"), cx);
            files.add(answers.request("waiting", "b.txt"), cx);
            // A save that failed is an error, and not a cancelled merge.
            files.close_open_as(MergeOutcome::Failed);
        });
        drop(files);
        cx.update(|_| {});
        assert_eq!(answers.all(), [("open", 2), ("waiting", 1)]);
    }

    /// Its unsaved work is something that only the window knows of.
    #[gpui::test]
    fn a_file_nobody_waits_for_can_leave_the_list(cx: &mut TestAppContext) {
        let answers = Answers::default();
        let (stay_open, gone_open) = caller_presence();
        let (stay_waiting, gone_waiting) = caller_presence();
        let files = cx.new(|cx| MergeFiles::new(config("a.txt"), cx));
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&events);
        let _events = cx.update(|cx| {
            cx.subscribe(&files, move |_, event: &MergeFilesEvent, _| {
                seen.lock().unwrap().push(*event);
            })
        });
        let [waiting, open, asked_for] = files.update(cx, |files, cx| {
            files.add(answers.leaving("a", "a.txt", Some(gone_waiting)), cx);
            files.add(answers.leaving("b", "b.txt", Some(gone_open)), cx);
            files.add(answers.request("c", "c.txt"), cx);
            assert!(files.show(1, cx));
            [0, 1, 2].map(|index: usize| files.files()[index].id)
        });
        cx.run_until_parked();
        events.lock().unwrap().clear();

        drop(stay_waiting);
        cx.run_until_parked();
        let left = MergeFilesEvent::Abandoned(waiting);
        assert_eq!(events.lock().unwrap().as_slice(), [left]);
        files.update(cx, |files, cx| {
            let list = [("a.txt", Waiting), ("b.txt", Open), ("c.txt", Waiting)];
            assert_eq!(states(files), named(&list));
            assert!(files.may_get_more(None), "Git is there for the one below");
            assert!(files.abandoned_file(asked_for).is_none());
            files.forget(asked_for, cx);
            files.forget(waiting, cx);
            assert_eq!(states(files), named(&list[1..]));
            assert_eq!(files.open_id(), Some(open));
        });

        drop(stay_open);
        cx.run_until_parked();
        let left = [left, MergeFilesEvent::Abandoned(open)];
        assert_eq!(events.lock().unwrap().as_slice(), left);
        files.update(cx, |files, cx| {
            files.forget(open, cx);
            assert_eq!(files.open_id(), Some(open), "it can still be saved");
            // Another run asks for it.
            files.add(answers.request("again", "b.txt"), cx);
            assert!(files.abandoned_file(open).is_none());
        });
        assert!(answers.all().is_empty(), "nobody is there to hear it");
    }

    /// Somebody can go on with a file during its save.
    #[gpui::test]
    fn giving_up_a_file_does_not_take_its_save_back(cx: &mut TestAppContext) {
        use MergeOutcome::{Cancelled, Failed};
        let answers = Answers::default();
        let files = cx.new(|cx| MergeFiles::new(config("a.txt"), cx));
        files.update(cx, |files, cx| {
            for (name, path) in [("a", "a.txt"), ("b", "b.txt"), ("c", "c.txt")] {
                files.add(answers.request(name, path), cx);
            }
            files.close_open_as(MergeOutcome::Saved);
            files.close_open_as(Cancelled);
            files.finish_open(Cancelled, cx);
            assert!(files.show(1, cx));
            files.close_open_as(MergeOutcome::Saved);
            files.close_open_as(Failed);
            files.close_open_as(Cancelled);
            files.finish_open(Cancelled, cx);
            assert!(files.show(2, cx));
            files.close_open_as(MergeOutcome::Saved);
            files.close_open_as(Cancelled);
            let list = [("a.txt", Saved), ("b.txt", Closed), ("c.txt", Open)];
            assert_eq!(states(files), named(&list));
        });
        drop(files);
        cx.update(|_| {});
        assert_eq!(answers.all(), [("a", 0), ("b", 1), ("c", 0)]);
    }

    #[gpui::test]
    fn git_only_asks_for_conflicts_that_have_both_sides(cx: &mut TestAppContext) {
        use FileConflictKind::{AddedByUs, BothAdded, BothDeleted, BothModified, DeletedByThem};
        let mut repo = RepoState::new_opening(
            RepoId(1),
            RepoSpec {
                workdir: "/repo".into(),
            },
        );
        let status = |path: &str, conflict| FileStatus {
            path: path.into(),
            kind: FileStatusKind::Conflicted,
            conflict: Some(conflict),
            submodule: None,
        };
        repo.worktree_status = Loadable::Ready(Arc::new(vec![
            status("a.txt", BothModified),
            status("gone.txt", DeletedByThem),
            status("new.txt", BothAdded),
            status("nowhere.txt", BothDeleted),
            status("ours.txt", AddedByUs),
        ]));
        let repo = Some(&repo);
        let files = cx.new(|cx| MergeFiles::new(config("a.txt"), cx));
        files.update(cx, |files, cx| {
            let to_come: Vec<_> = files.to_come(repo).collect();
            assert_eq!(to_come, [Path::new("new.txt")]);
            assert!(files.goes_on(repo) && files.may_get_more(repo));
            assert!(
                !files.goes_on(None) && files.may_get_more(None),
                "not known yet"
            );

            files.stop_taking(cx);
            assert_eq!(files.to_come(repo).count(), 0);
            assert!(!files.goes_on(repo) && !files.may_get_more(None));
        });
    }

    #[gpui::test]
    fn nothing_more_comes_from_a_run_that_was_stopped(cx: &mut TestAppContext) {
        let answers = Answers::default();
        let (git, gone) = caller_presence();
        let files = cx.new(|cx| MergeFiles::new(config("a.txt"), cx));
        files.update(cx, |files, cx| {
            files.add(answers.leaving("git", "a.txt", Some(gone)), cx);
            files.add(answers.request("tool", "b.txt"), cx);
            assert!(files.may_get_more(None));
        });
        drop(git);
        cx.run_until_parked();
        files.update(cx, |files, cx| {
            assert!(!files.may_get_more(None));
            assert!(files.goes_on(None), "another tool waits for its file");
            assert!(files.show(1, cx));
            assert!(files.may_get_more(None), "and it can ask for more");
        });
    }

    #[gpui::test]
    fn a_file_of_another_repository_needs_another_window(cx: &mut TestAppContext) {
        let answers = Answers::default();
        let files = cx.new(|cx| MergeFiles::new(config("a.txt"), cx));
        let mut request = answers.request("other", "a.txt");
        request.file.repo_path = "/other".into();
        files.update(cx, |files, cx| {
            files.add(request, cx);
            files.finish_open(MergeOutcome::Saved, cx);
            assert_eq!(states(files), named(&[("a.txt", Saved)]));
        });
        assert!(answers.all().is_empty());
    }

    fn loose(folder: &str, path: &str) -> FocusedMergetoolConfig {
        FocusedMergetoolConfig {
            repo_path: folder.into(),
            loose_sides: Some(crate::LooseSides {
                base: None,
                local: "/versions/left".into(),
                remote: "/versions/right".into(),
            }),
            ..config(path)
        }
    }

    #[gpui::test]
    fn files_in_no_repository_share_a_window_that_closes_after_the_last(cx: &mut TestAppContext) {
        let answers = Answers::default();
        let files = cx.new(|cx| MergeFiles::new(loose("/one", "a.txt"), cx));
        files.update(cx, |files, cx| {
            for (name, file) in [
                ("one", loose("/one", "a.txt")),
                ("again", loose("/one", "a.txt")),
                ("two", loose("/two", "b.txt")),
                ("git", config("a.txt")),
            ] {
                let mut request = answers.request(name, "a.txt");
                request.file = file;
                files.add(request, cx);
            }
            assert_eq!(
                states(files),
                named(&[("a.txt", Open), ("b.txt", Waiting)]),
                "a repository has a window of its own"
            );
            let label = |files: &MergeFiles, index: usize| files.label(&files.files()[index]);
            assert_eq!([label(files, 0), label(files, 1)], ["a.txt", "b.txt"]);
            assert!(files.goes_on(None));
            files.finish_open(MergeOutcome::Saved, cx);
            assert_eq!(answers.all(), [("one", 0), ("again", 0)]);

            assert!(files.show(1, cx));
            assert!(!files.goes_on(None) && !files.may_get_more(None));

            let mut twin = answers.request("twin", "b.txt");
            twin.file = loose("/one", "b.txt");
            files.add(twin, cx);
            let whole = |folder: &str| Path::new(folder).join("b.txt").display().to_string();
            assert_eq!(
                [label(files, 1), label(files, 2)],
                [whole("/two"), whole("/one")]
            );
        });
    }

    /// They would have one merge for both, of the versions of one of them.
    #[gpui::test]
    fn other_versions_of_a_file_that_waits_need_another_window(cx: &mut TestAppContext) {
        let answers = Answers::default();
        let files = cx.new(|cx| MergeFiles::new(loose("/one", "a.txt"), cx));
        files.update(cx, |files, cx| {
            let mut ask = |name, path, base: Option<&str>| {
                let mut request = answers.request(name, path);
                request.file = loose("/one", path);
                let sides = request.file.loose_sides.as_mut().unwrap();
                sides.base = base.map(Into::into);
                files.add(request, cx);
            };
            ask("first", "a.txt", None);
            ask("other", "a.txt", Some("/versions/base"));
            ask("waiting", "b.txt", None);
            ask("other", "b.txt", Some("/versions/base"));
            ask("same", "b.txt", None);
            let list = [("a.txt", Open), ("b.txt", Waiting)];
            assert_eq!(states(files), named(&list));
            files.finish_open(MergeOutcome::Saved, cx);
            assert!(files.show(1, cx));
            files.finish_open(MergeOutcome::Saved, cx);
        });
        assert_eq!(answers.all(), [("first", 0), ("waiting", 0), ("same", 0)]);

        // Nobody works on it any more.
        files.update(cx, |files, cx| {
            let mut request = answers.request("later", "a.txt");
            request.file = loose("/one", "a.txt");
            request.file.loose_sides.as_mut().unwrap().base = Some("/versions/base".into());
            files.add(request, cx);
            assert_eq!(files.next_waiting(), Some(2));
        });
    }

    #[gpui::test]
    fn the_window_gives_up_when_git_asks_for_nothing_more(cx: &mut TestAppContext) {
        let files = cx.new(|cx| MergeFiles::new(config("a.txt"), cx));
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&events);
        let _events = cx.update(|cx| {
            cx.subscribe(&files, move |_, event: &MergeFilesEvent, _| {
                seen.lock().unwrap().push(*event);
            })
        });
        files.update(cx, |files, cx| {
            files.finish_open(MergeOutcome::Saved, cx);
            files.wait(cx);
        });
        cx.executor().advance_clock(NEXT_FILE / 2);
        cx.run_until_parked();
        assert_eq!(
            events.lock().unwrap().as_slice(),
            [MergeFilesEvent::Finished]
        );

        // A file that comes in time stops the wait.
        files.update(cx, |files, cx| {
            files.add(Answers::default().request("git", "b.txt"), cx);
            assert!(files.show(1, cx));
        });
        cx.executor().advance_clock(NEXT_FILE);
        cx.run_until_parked();
        assert!(
            !events
                .lock()
                .unwrap()
                .contains(&MergeFilesEvent::NothingCame)
        );

        files.update(cx, |files, cx| {
            files.finish_open(MergeOutcome::Saved, cx);
            files.wait(cx);
        });
        cx.executor().advance_clock(NEXT_FILE);
        cx.run_until_parked();
        assert_eq!(
            events.lock().unwrap().last(),
            Some(&MergeFilesEvent::NothingCame)
        );
    }
}
