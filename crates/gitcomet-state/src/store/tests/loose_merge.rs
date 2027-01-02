//! End-to-end: files of a merge tool that are in no repository, through the
//! backend that opens them.

use super::worktree_redirect::{open_repo_and_wait, wait_until};
use super::*;
use crate::model::{ConflictFileLoadMode, RepoState, RepositoryPreferenceUpdate};
use crate::msg::{ChangedPaths, RepoExternalChange};
use gitcomet_core::domain::{FileSource, HistoryMode};
use gitcomet_core::filesystem::DiskVersion;
use gitcomet_git_gix::{LooseMergeBackend, LooseMergeFiles};

const OUTPUT: &str = "output.txt";

struct Merge {
    _dir: tempfile::TempDir,
    root: PathBuf,
    backend: LooseMergeBackend,
}

impl Merge {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = canonicalize_or_original(dir.path().to_path_buf());
        for (name, text) in [
            ("base", "base\n"),
            ("local", "local\n"),
            ("remote", "remote\n"),
        ] {
            fs::write(root.join(name), text).expect("write a side");
        }
        let merge = Self {
            _dir: dir,
            root,
            backend: LooseMergeBackend::default(),
        };
        merge.add(OUTPUT);
        merge
    }

    /// Another merge of the same sides, into `output`.
    fn add(&self, output: &str) {
        self.backend.add(LooseMergeFiles {
            base: Some(self.root.join("base")),
            local: self.root.join("local"),
            remote: self.root.join("remote"),
            directory: self.root.clone(),
            output: output.into(),
        });
    }

    fn open(&self) -> (AppStore, RepoId) {
        let (store, _events) = AppStore::new_test(Arc::new(self.backend.clone()));
        let repo_id = open_repo_and_wait(&store, &self.root);
        (store, repo_id)
    }
}

fn repo(store: &AppStore) -> RepoState {
    store.snapshot().repos[0].clone()
}

/// The output as the window asks for it.
fn load(store: &AppStore, repo_id: RepoId) {
    let before = repo(store).conflict_state.load_request();
    store.dispatch(Msg::LoadConflictFile {
        repo_id,
        path: OUTPUT.into(),
        mode: ConflictFileLoadMode::Full,
    });
    wait_until("the conflict to load", || {
        let conflict = repo(store).conflict_state;
        conflict.load_request() != before && !matches!(conflict.conflict_file, Loadable::Loading)
    });
}

#[test]
fn an_output_without_text_is_a_conflict_until_somebody_writes_it() {
    for content in [None, Some("")] {
        let merge = Merge::new();
        let output = merge.root.join(OUTPUT);
        if let Some(content) = content {
            fs::write(&output, content).expect("write the output");
        }
        let (store, repo_id) = merge.open();
        load(&store, repo_id);

        let conflict = repo(&store).conflict_state;
        let Loadable::Ready(Some(file)) = &conflict.conflict_file else {
            panic!("{:?}", conflict.conflict_file);
        };
        assert_eq!(file.base.as_deref(), Some("base\n"));
        assert_eq!(file.ours.as_deref(), Some("local\n"));
        assert_eq!(file.theirs.as_deref(), Some("remote\n"));
        // What a save compares the file with: it may only replace what was
        // there when the merge was shown.
        let on_disk = content.map(|_| DiskVersion::read_file(&output, u64::MAX).expect("version"));
        assert_eq!(file.disk_version, Ok(on_disk), "{content:?}");
        let session = conflict.conflict_session.as_ref().expect("a session");
        assert!(session.is_left_unmerged, "{content:?}");
        let plan = session.merge_plan.as_ref().expect("a plan");
        assert_eq!(plan.unresolved_count(), 1, "{content:?}");

        fs::write(&output, "written elsewhere\n").expect("write the output");
        load(&store, repo_id);
        let conflict = repo(&store).conflict_state;
        let Loadable::Ready(Some(file)) = &conflict.conflict_file else {
            panic!("{:?}", conflict.conflict_file);
        };
        assert_eq!(file.current.as_deref(), Some("written elsewhere\n"));
        let session = conflict.conflict_session.as_ref().expect("a session");
        assert!(!session.is_left_unmerged, "{content:?}");
    }
}

/// Several files of one folder come one after another, as each is handed over.
#[test]
fn a_file_that_is_added_to_an_open_folder_shows_up_in_the_status() {
    let merge = Merge::new();
    let (store, repo_id) = merge.open();
    let conflicted = || {
        let repo = repo(&store);
        let files = repo.status_entries_for_area(DiffArea::Unstaged);
        let files = files.into_iter().flatten();
        files.map(|file| file.path.clone()).collect::<Vec<_>>()
    };
    wait_until("the first file", || conflicted() == [Path::new(OUTPUT)]);

    merge.add("second.txt");
    let mut change = RepoExternalChange::worktree();
    change.paths = ChangedPaths::known(vec!["second.txt".into()]);
    store.dispatch(Msg::RepoExternallyChanged { repo_id, change });
    wait_until("the second file", || {
        conflicted() == [Path::new(OUTPUT), Path::new("second.txt")]
    });
}

/// Every read that opening a repository starts has an answer, so no error
/// covers the merge.
#[test]
fn opening_loose_files_reports_no_errors() {
    for mode in [HistoryMode::FullReachable, HistoryMode::AllBranches] {
        let merge = Merge::new();
        let (store, repo_id) = merge.open();
        store.dispatch(Msg::UpdateRepositoryPreference {
            repo_id,
            update: RepositoryPreferenceUpdate::HistoryMode(mode),
        });
        store.dispatch(Msg::IndexedHistory(
            crate::indexed_history::IndexedHistoryMsg::Ensure { repo_id },
        ));
        store.dispatch(Msg::LoadFileBrowser {
            repo_id,
            source: FileSource::WorkingDirectory,
        });
        store.dispatch(Msg::LoadTags { repo_id });
        store.dispatch(Msg::LoadRemoteTags { repo_id });
        load(&store, repo_id);
        wait_until("the repository's reads", || {
            let repo = repo(&store);
            !matches!(
                repo.history_state.log,
                Loadable::Loading | Loadable::NotLoaded
            ) && !matches!(repo.status, Loadable::Loading | Loadable::NotLoaded)
                && !matches!(repo.branches, Loadable::Loading | Loadable::NotLoaded)
                && !matches!(repo.tags, Loadable::Loading)
                && !matches!(repo.worktrees, Loadable::Loading)
                && !matches!(repo.submodules, Loadable::Loading)
                && !matches!(repo.stashes, Loadable::Loading)
                && !repo.loads_in_flight.any_in_flight()
                && repo.history_state.history_scope == mode
        });
        let state = store.snapshot();
        let diagnostics = &state.repos[0].feedback.diagnostics;
        assert!(diagnostics.is_empty(), "{mode:?}: {diagnostics:?}");
        assert!(state.notifications.is_empty(), "{mode:?}");
    }
}

/// A folder where another tool keeps its files for a moment is not one that
/// somebody wants to open again.
#[test]
fn the_saved_session_does_not_change() {
    let saved = tempfile::tempdir().expect("tempdir");
    let session_file = saved.path().join("session.json");
    let content = r#"{"version":3,"open_repos":["/work/mine"],"active_repo":"/work/mine"}"#;
    fs::write(&session_file, content).expect("write the session");
    let _session = crate::session::push_test_session_file_path_override(Some(session_file.clone()));

    let merge = Merge::new();
    let (store, repo_id) = merge.open();
    load(&store, repo_id);
    store.dispatch(Msg::CloseRepo { repo_id });
    wait_until("the close", || store.snapshot().repos.is_empty());
    let stopped = store.shutdown_for_test();
    stopped.recv().expect("the store ends");
    assert_eq!(fs::read_to_string(&session_file).expect("read"), content);
}
