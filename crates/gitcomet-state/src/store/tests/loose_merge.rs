//! End-to-end: a merge tool's files that are in no repository, through the
//! real loose-files backend.
use super::worktree_redirect::{open_repo_and_wait, wait_until};
use super::*;
use crate::model::{ConflictFileLoadMode, RepoState, RepositoryPreferenceUpdate};
use gitcomet_core::domain::{FileSource, HistoryMode};
use gitcomet_core::filesystem::DiskVersion;
use gitcomet_git_gix::{LooseMergeBackend, LooseMergeFiles};

const OUTPUT: &str = "output.txt";

struct Merge {
    _dir: tempfile::TempDir,
    root: PathBuf,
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
        Self { _dir: dir, root }
    }

    fn store(&self) -> AppStore {
        AppStore::new_test(Arc::new(LooseMergeBackend::new(LooseMergeFiles {
            base: Some(self.root.join("base")),
            local: self.root.join("local"),
            remote: self.root.join("remote"),
            directory: self.root.clone(),
            output: OUTPUT.into(),
        })))
        .0
    }
}

fn repo(store: &AppStore) -> RepoState {
    store.snapshot().repos[0].clone()
}

fn load(store: &AppStore, repo_id: RepoId, mode: ConflictFileLoadMode) {
    let before = repo(store).conflict_state.load_request();
    store.dispatch(Msg::LoadConflictFile {
        repo_id,
        path: OUTPUT.into(),
        mode,
    });
    wait_until("the conflict to load", || {
        let conflict = repo(store).conflict_state;
        conflict.load_request() != before && !matches!(conflict.conflict_file, Loadable::Loading)
    });
}

/// The window asks for the output's own text first. With none there, the
/// sides come in the same load, or it would show a merge with nothing to
/// resolve.
#[test]
fn an_unwritten_output_loads_its_sides_at_once() {
    for content in [None, Some("")] {
        let merge = Merge::new();
        let output = merge.root.join(OUTPUT);
        if let Some(content) = content {
            fs::write(&output, content).expect("write the output");
        }
        let store = merge.store();
        let repo_id = open_repo_and_wait(&store, &merge.root);
        load(&store, repo_id, ConflictFileLoadMode::CurrentOnly);

        let conflict = repo(&store).conflict_state;
        assert_eq!(
            conflict.conflict_file_load_mode,
            ConflictFileLoadMode::Full,
            "{content:?}"
        );
        let Loadable::Ready(Some(file)) = &conflict.conflict_file else {
            panic!("{:?}", conflict.conflict_file);
        };
        assert_eq!(file.base.as_deref(), Some("base\n"));
        assert_eq!(file.ours.as_deref(), Some("local\n"));
        assert_eq!(file.theirs.as_deref(), Some("remote\n"));
        assert!(file.current.is_none() && file.current_bytes.is_none());
        let on_disk = content.map(|_| DiskVersion::read_file(&output, u64::MAX).expect("version"));
        assert_eq!(file.disk_version, Ok(on_disk), "{content:?}");
        let session = conflict.conflict_session.as_ref().expect("a session");
        assert_eq!(session.unsolved_count(), 1, "{content:?}");

        // Another program writes the output, and the file is read again in
        // the mode the state kept.
        fs::write(&output, "written elsewhere\n").expect("write the output");
        load(&store, repo_id, conflict.conflict_file_load_mode);
        let Loadable::Ready(Some(file)) = repo(&store).conflict_state.conflict_file else {
            panic!("the reload answers");
        };
        assert_eq!(file.current.as_deref(), Some("written elsewhere\n"));
        assert_eq!(file.ours.as_deref(), Some("local\n"), "{content:?}");
    }
}

/// Another program writes the output while the sides are being read.
struct WrittenDuringLoad {
    files: Arc<dyn GitRepository>,
}

impl GitRepository for WrittenDuringLoad {
    fn spec(&self) -> &RepoSpec {
        self.files.spec()
    }
    fn conflict_output_is_unwritten(&self, path: &Path) -> bool {
        self.files.conflict_output_is_unwritten(path)
    }
    fn conflict_session(
        &self,
        path: &Path,
        encoding: Option<gitcomet_core::text_format::TextEncoding>,
    ) -> Result<Option<gitcomet_core::conflict_session::ConflictSession>> {
        let session = self.files.conflict_session(path, encoding);
        fs::write(self.spec().workdir.join(OUTPUT), "written meanwhile\n").expect("write");
        session
    }

    gitcomet_core::unimplemented_repository_methods!(
        log_head_page,
        commit_details,
        reflog_head,
        current_branch,
        list_branches,
        list_remotes,
        list_remote_branches,
        status,
        diff_unified,
        create_branch,
        delete_branch,
        checkout_branch,
        checkout_commit,
        stash_create,
        stash_list,
        stash_apply,
        stash_drop,
        stage,
        unstage,
        commit_with_outcome,
        fetch_all,
        pull,
        push_with_output,
        discard_worktree_changes_with_submodules,
    );
}

/// A save may only replace what the window showed.
#[test]
fn an_output_written_during_the_load_is_shown() {
    let merge = Merge::new();
    let store = merge.store();
    let repo_id = open_repo_and_wait(&store, &merge.root);
    let files = store
        .repository(repo_id, repo(&store).lifetime())
        .expect("the open files");
    store.insert_repo_for_test(repo_id, Arc::new(WrittenDuringLoad { files }));
    store.barrier_for_test().recv().expect("the store");
    load(&store, repo_id, ConflictFileLoadMode::CurrentOnly);
    let Loadable::Ready(Some(file)) = repo(&store).conflict_state.conflict_file else {
        panic!("the load answers");
    };
    assert_eq!(file.current.as_deref(), Some("written meanwhile\n"));
}

/// An empty file is what the user has in a Git worktree, not a missing merge.
#[test]
fn an_empty_file_in_a_repository_is_its_content() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = canonicalize_or_original(dir.path().to_path_buf());
    run_git(&root, &["init", "-q", "-b", "main"]);
    for (key, value) in [
        ("user.name", "GitComet"),
        ("user.email", "gitcomet@example.com"),
        ("commit.gpgsign", "false"),
    ] {
        run_git(&root, &["config", key, value]);
    }
    let commit = |text: &str| {
        fs::write(root.join(OUTPUT), text).expect("write");
        run_git(&root, &["add", "."]);
        run_git(&root, &["commit", "-q", "-m", text]);
    };
    commit("base");
    run_git(&root, &["checkout", "-q", "-b", "side"]);
    commit("remote");
    run_git(&root, &["checkout", "-q", "main"]);
    commit("local");
    let merge = std::process::Command::new("git")
        .args(["merge", "-q", "side"])
        .current_dir(&root)
        .output()
        .expect("git merge");
    assert!(!merge.status.success(), "the merge must conflict");
    fs::write(root.join(OUTPUT), "").expect("empty the file");
    let (store, _events) = AppStore::new_test(Arc::new(gitcomet_git_gix::GixBackend));
    let repo_id = open_repo_and_wait(&store, &root);
    load(&store, repo_id, ConflictFileLoadMode::CurrentOnly);

    let conflict = repo(&store).conflict_state;
    assert_eq!(
        conflict.conflict_file_load_mode,
        ConflictFileLoadMode::CurrentOnly
    );
    let Loadable::Ready(Some(file)) = &conflict.conflict_file else {
        panic!("{:?}", conflict.conflict_file);
    };
    assert_eq!(file.current.as_deref(), Some(""));
}

/// Every read that opening a repository starts has an answer, so no error
/// covers the merge.
#[test]
fn opening_loose_files_reports_no_errors() {
    for mode in [HistoryMode::FullReachable, HistoryMode::AllBranches] {
        let merge = Merge::new();
        let store = merge.store();
        let repo_id = open_repo_and_wait(&store, &merge.root);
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
        load(&store, repo_id, ConflictFileLoadMode::CurrentOnly);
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

#[test]
fn the_saved_session_does_not_change() {
    let saved = tempfile::tempdir().expect("tempdir");
    let session_file = saved.path().join("session.json");
    let content = r#"{"version":3,"open_repos":["/work/mine"],"active_repo":"/work/mine"}"#;
    fs::write(&session_file, content).expect("write the session");
    let _session = crate::session::push_test_session_file_path_override(Some(session_file.clone()));

    let merge = Merge::new();
    let store = merge.store();
    let repo_id = open_repo_and_wait(&store, &merge.root);
    load(&store, repo_id, ConflictFileLoadMode::CurrentOnly);
    store.dispatch(Msg::CloseRepo { repo_id });
    wait_until("the close", || store.snapshot().repos.is_empty());
    drop(store);
    assert_eq!(fs::read_to_string(&session_file).expect("read"), content);
}
