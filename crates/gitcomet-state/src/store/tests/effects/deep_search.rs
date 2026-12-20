//! The Deep search worker: repositories one after another, history once per
//! repository, parked tabs opened for the search alone.

// Match ranges are slices of ranges; one match is a one-element slice.
#![allow(clippy::single_range_in_vec_init)]

use super::*;
use crate::deep_search::{DeepSearchEffect, DeepSearchMsg, DeepSearchScope, DeepSearchTarget};
use gitcomet_core::deep_search::{
    DeepSearchChunk, DeepSearchEvent, DeepSearchQuery, DeepSearchRequest, DeepSearchSource,
    DeepSearchSources,
};

type Seen = Arc<Mutex<Vec<(PathBuf, DeepSearchSources)>>>;

/// Records what it is searched for and reports one hit, or fails.
struct SearchRepo {
    spec: RepoSpec,
    seen: Seen,
    fail: bool,
}

impl GitRepository for SearchRepo {
    fn spec(&self) -> &RepoSpec {
        &self.spec
    }
    fn log_head_page(
        &self,
        _limit: usize,
        _cursor: Option<&LogCursor>,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<std::sync::Arc<LogPage>> {
        cancellation.check_cancelled()?;

        unsupported_repo_result()
    }

    fn commit_details(&self, _id: &CommitId) -> Result<CommitDetails> {
        unsupported_repo_result()
    }

    fn reflog_head(&self, _limit: usize) -> Result<Vec<ReflogEntry>> {
        unsupported_repo_result()
    }

    fn current_branch(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<String> {
        cancellation.check_cancelled()?;

        unsupported_repo_result()
    }

    fn list_branches(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<Branch>> {
        cancellation.check_cancelled()?;

        unsupported_repo_result()
    }

    fn list_remotes(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<Remote>> {
        cancellation.check_cancelled()?;

        unsupported_repo_result()
    }

    fn list_remote_branches(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<RemoteBranch>> {
        cancellation.check_cancelled()?;

        unsupported_repo_result()
    }

    fn status(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<RepoStatus> {
        cancellation.check_cancelled()?;

        unsupported_repo_result()
    }

    fn diff_unified(&self, _target: &DiffTarget) -> Result<String> {
        unsupported_repo_result()
    }

    fn create_branch(&self, _name: &str, _target: &CommitId) -> Result<()> {
        unsupported_repo_result()
    }

    fn delete_branch(&self, _name: &str) -> Result<()> {
        unsupported_repo_result()
    }

    fn checkout_branch(&self, _name: &str) -> Result<()> {
        unsupported_repo_result()
    }

    fn checkout_commit(&self, _id: &CommitId) -> Result<()> {
        unsupported_repo_result()
    }

    fn stash_create(&self, _message: &str, _include_untracked: bool) -> Result<()> {
        unsupported_repo_result()
    }

    fn stash_list(
        &self,
        cancellation: &gitcomet_core::services::CancellationToken,
    ) -> Result<Vec<StashEntry>> {
        cancellation.check_cancelled()?;

        unsupported_repo_result()
    }

    fn stash_apply(&self, _commit: &CommitId) -> Result<()> {
        unsupported_repo_result()
    }

    fn stash_drop(&self, _index: usize) -> Result<()> {
        unsupported_repo_result()
    }

    fn stage(&self, _paths: &[&Path]) -> Result<()> {
        unsupported_repo_result()
    }

    fn unstage(&self, _paths: &[&Path]) -> Result<()> {
        unsupported_repo_result()
    }

    fn commit_with_outcome(
        &self,
        _message: &str,
    ) -> Result<gitcomet_core::services::CommitOperationOutcome> {
        unsupported_repo_result()
    }

    fn fetch_all(&self, _prune: bool) -> Result<gitcomet_core::services::CommandOutput> {
        unsupported_repo_result()
    }

    fn pull(
        &self,
        _mode: PullMode,
        _scope: gitcomet_core::services::PullFetchScope,
    ) -> Result<CommandOutput> {
        unsupported_repo_result()
    }

    fn push_with_output(&self) -> Result<CommandOutput> {
        unsupported_repo_result()
    }

    fn discard_worktree_changes(&self, _paths: &[&Path]) -> Result<()> {
        unsupported_repo_result()
    }

    fn deep_search(
        &self,
        request: &DeepSearchRequest,
        _cancellation: &gitcomet_core::services::CancellationToken,
        sink: &mut dyn FnMut(DeepSearchEvent),
    ) -> Result<()> {
        self.seen
            .lock()
            .unwrap()
            .push((self.spec.workdir.clone(), request.query.sources));
        if self.fail {
            return Err(Error::new(ErrorKind::Backend("broken".into())));
        }
        let root: Arc<Path> = Arc::from(self.spec.workdir.as_path());
        let mut chunk = DeepSearchChunk::default();
        chunk.begin_group(DeepSearchSource::Path, &root, Some("hit.txt".into()), None);
        chunk.push_hit(0, None, b"needle", &[0..6]);
        chunk.end_group();
        sink(DeepSearchEvent::Chunk(chunk));
        Ok(())
    }
}

/// Opens only the repositories it was given, and records each open.
struct OpeningBackend {
    repos: Vec<Arc<SearchRepo>>,
    opened: Arc<Mutex<Vec<PathBuf>>>,
}

impl GitBackend for OpeningBackend {
    fn open(&self, path: &Path) -> std::result::Result<Arc<dyn GitRepository>, Error> {
        self.opened.lock().unwrap().push(path.to_path_buf());
        self.repos
            .iter()
            .find(|repo| repo.spec.workdir == path)
            .map(|repo| Arc::clone(repo) as Arc<dyn GitRepository>)
            .ok_or_else(|| Error::new(ErrorKind::Backend("no such repository".into())))
    }
}

#[test]
fn a_workspace_search_reads_each_repository_in_turn_and_survives_a_failing_one() {
    let seen: Seen = Arc::default();
    let repo = |workdir: &str, fail: bool| {
        Arc::new(SearchRepo {
            spec: RepoSpec {
                workdir: workdir.into(),
            },
            seen: Arc::clone(&seen),
            fail,
        })
    };
    let (live, parked, sibling) = (repo("/w/a", false), repo("/w/b", false), repo("/w/c", true));
    let opened = Arc::new(Mutex::new(Vec::new()));
    let backend: Arc<dyn GitBackend> = Arc::new(OpeningBackend {
        repos: vec![Arc::clone(&parked)],
        opened: Arc::clone(&opened),
    });
    let mut repos: RepositoryRuntimes = Default::default();
    repos.attach_repository_for_test(RepoId(1), live);
    repos.attach_repository_for_test(RepoId(3), sibling);

    let target = |id: u64, workdir: &str, history: bool| DeepSearchTarget {
        repo_id: RepoId(id),
        workdir: Arc::from(Path::new(workdir)),
        history,
    };
    let query = DeepSearchQuery {
        text: "needle".into(),
        ..Default::default()
    };
    let effect = Effect::DeepSearch(DeepSearchEffect {
        scope: DeepSearchScope::Workspace,
        seq: 7,
        request: DeepSearchRequest {
            query: query.clone(),
            within: None,
        },
        targets: vec![
            target(1, "/w/a", true),
            target(2, "/w/b", true),
            target(3, "/w/c", false),
        ],
        previous: None,
        cancellation: Default::default(),
    });
    let executor = super::executor::TaskExecutor::new(1);
    let persist = super::executor::TaskExecutor::new(1);
    let (tx, rx) = std::sync::mpsc::channel();
    schedule_effect_for_test(&executor, &persist, &backend, &mut repos, tx, effect);

    let mut started = Vec::new();
    let mut hits = 0;
    let mut warnings = Vec::new();
    let result = loop {
        // The worker always ends with `Finished`, and dropping its sender
        // ends the wait, so a plain receive cannot hang.
        match rx.recv().expect("search message") {
            Msg::DeepSearch(DeepSearchMsg::Update { scope, seq, update }) => {
                assert_eq!((scope, seq), (DeepSearchScope::Workspace, 7));
                if let Some(start) = update.started {
                    started.push((start.index, start.workdir.to_path_buf()));
                }
                hits += update.chunks.iter().map(|c| c.hit_count()).sum::<usize>();
                warnings.extend(update.warnings);
            }
            Msg::DeepSearch(DeepSearchMsg::Finished { result, .. }) => break result,
            _ => {}
        }
    };
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(
        started,
        vec![(0, "/w/a".into()), (1, "/w/b".into()), (2, "/w/c".into())]
    );
    assert_eq!(hits, 2);
    assert_eq!(warnings, vec!["Skipped /w/c: broken".to_owned()]);
    // Only the tab without a backend was opened for the search.
    assert_eq!(*opened.lock().unwrap(), vec![PathBuf::from("/w/b")]);
    let without_history = DeepSearchSources {
        messages: false,
        changes: false,
        ..query.sources
    };
    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            ("/w/a".into(), query.sources),
            ("/w/b".into(), query.sources),
            ("/w/c".into(), without_history),
        ]
    );
}
