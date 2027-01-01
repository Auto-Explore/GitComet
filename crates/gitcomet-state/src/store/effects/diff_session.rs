//! Runs diff-session loads with the same backend readers as the selected
//! diff, under the session's own token (a child of the repository's). Work
//! on a linked worktree reads through that worktree's cached handle.

use super::*;
use crate::diff_session::{
    ChangeSource, DiffSessionContent, DiffSessionEffect, DiffSessionMsg as Event, DiffSessionWork,
};
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::domain::{CommitFileChange, CommitId, Diff, DiffArea, FileStatusKind};
use gitcomet_core::services::{GitRepository, Result};

fn load_changes(
    repo: &dyn GitRepository,
    source: ChangeSource,
    cancellation: &CancellationToken,
) -> Result<(Option<CommitId>, Vec<CommitFileChange>)> {
    cancellation.check_cancelled()?;
    match source {
        ChangeSource::Worktree {
            area,
            include_untracked,
        }
        | ChangeSource::LinkedWorktree {
            area,
            include_untracked,
            ..
        } => {
            let status = match area {
                DiffArea::Staged => repo.staged_status(cancellation),
                DiffArea::Unstaged => repo.worktree_status(cancellation),
            }?;
            let files = status
                .into_iter()
                .filter(|file| include_untracked || file.kind != FileStatusKind::Untracked)
                .map(|file| CommitFileChange::new(file.path, file.kind))
                .collect();
            Ok((None, files))
        }
        ChangeSource::Commit(id) => repo
            .commit_details(&id)
            .map(|details| (details.parent_ids.first().cloned(), details.files)),
        ChangeSource::Comparison { from, to, options } => repo
            .compare_files(&from, to.as_ref(), &options, cancellation)
            .map(|comparison| (Some(comparison.base), comparison.files)),
    }
}

fn send_failure(tx: &StoreWorkerSender, work: DiffSessionEffect, error: Error) {
    if !work.cancellation.is_cancelled() {
        for reply in work.failed(error) {
            util::send_or_log(tx, Msg::DiffSession(reply));
        }
    }
}

const MAX_PATCH_GROUP: usize = 8;

fn unstaged_path(work: &DiffSessionEffect) -> Option<&std::path::Path> {
    match &work.work {
        DiffSessionWork::Content {
            target:
                DiffTarget::WorkingTree {
                    path,
                    area: DiffArea::Unstaged,
                    worktree: None,
                    ..
                },
            encoding: None,
            patch: true,
            ..
        } => Some(path),
        _ => None,
    }
}

pub(super) fn take_neighbours(
    first: &DiffSessionEffect,
    remaining: &mut std::iter::Peekable<impl Iterator<Item = Effect>>,
) -> Vec<DiffSessionEffect> {
    let mut group = Vec::new();
    if unstaged_path(first).is_none() {
        return group;
    }
    while group.len() + 1 < MAX_PATCH_GROUP
        && let Some(Effect::DiffSession(next)) = remaining.next_if(|effect| {
            matches!(effect, Effect::DiffSession(next)
                if next.repo_id == first.repo_id && next.lifetime == first.lifetime && unstaged_path(next).is_some())
        })
    {
        group.push(next);
    }
    group
}

fn read_patches(
    repo: &dyn GitRepository,
    jobs: &[DiffSessionEffect],
    parent: &CancellationToken,
) -> Option<Vec<Diff>> {
    if jobs.len() < 2 {
        return None;
    }
    let paths = jobs.iter().map(unstaged_path).collect::<Option<Vec<_>>>()?;
    let token = jobs[0].cancellation.clone().with_parent(parent.clone());
    let patches = repo.unstaged_patches(&paths, &token)?;
    if patches.len() != jobs.len() || !patches.iter().zip(jobs).all(|(patch, job)| {
        matches!(&job.work, DiffSessionWork::Content {target, ..} if *target == patch.target)
    }) {
        return None;
    }
    Some(patches)
}

fn fail_group(tx: &StoreWorkerSender, jobs: Vec<DiffSessionEffect>, error: Error) {
    for work in jobs {
        send_failure(tx, work, error.clone());
    }
}

pub(super) fn schedule(
    executor: &TaskExecutor,
    repos: &RepositoryRuntimes,
    backend: Arc<dyn GitBackend>,
    msg_tx: StoreWorkerSender,
    cache_lease: WorktreeCacheLease,
    mut jobs: Vec<DiffSessionEffect>,
    parent: CancellationToken,
) {
    let Some(first) = jobs.first() else {
        return;
    };
    let repo_id = first.repo_id;
    let on_missing = jobs.clone();
    util::spawn_detached_with_repo_or_else(
        executor,
        "diff-session",
        repos,
        repo_id,
        msg_tx,
        move |repo, tx| {
            jobs.retain(|job| !job.cancellation.is_cancelled());
            let Some(first) = jobs.first() else {
                return;
            };
            if let Err(error) = parent.check_cancelled() {
                fail_group(&tx, jobs, error);
                return;
            }
            let repo = match first.work.linked_path() {
                None => repo,
                Some(path) => match repo_load::linked_worktree_handle(
                    backend.as_ref(),
                    &cache_lease,
                    repo.as_ref(),
                    path,
                ) {
                    Ok(linked) => linked,
                    Err(error) => {
                        fail_group(&tx, jobs, error);
                        return;
                    }
                },
            };
            let mut patches = read_patches(repo.as_ref(), &jobs, &parent)
                .unwrap_or_default()
                .into_iter();
            for work in jobs {
                let patch = patches.next();
                if !work.cancellation.is_cancelled() {
                    load(repo.as_ref(), &tx, work, parent.clone(), patch);
                }
            }
        },
        move |tx| {
            fail_group(
                &tx,
                on_missing,
                Error::new(ErrorKind::Backend("Repository closed".into())),
            );
        },
    );
}

fn load(
    repo: &dyn GitRepository,
    tx: &StoreWorkerSender,
    work: DiffSessionEffect,
    parent: CancellationToken,
    prepared_patch: Option<Diff>,
) {
    let DiffSessionEffect {
        repo_id,
        view,
        lifetime,
        generation,
        work,
        cancellation,
    } = work;
    let generation_token = cancellation.clone();
    let cancellation = cancellation.with_parent(parent);
    let send = |content| {
        if generation_token.is_cancelled() {
            return;
        }
        util::send_or_log(
            tx,
            Msg::DiffSession(Event::Loaded {
                repo_id,
                view,
                lifetime,
                generation,
                content,
            }),
        );
    };
    match work {
        DiffSessionWork::Content {
            target,
            encoding,
            patch,
            file_text,
            image,
            preview_text_side,
        } => {
            if let Some(path) = target.file_path() {
                send(DiffSessionContent::Attributes(
                    cancellation
                        .check_cancelled()
                        .and_then(|()| repo.text_attributes(path)),
                ));
            }
            if patch {
                send(DiffSessionContent::Patch(
                    cancellation
                        .check_cancelled()
                        .and_then(|()| match prepared_patch {
                            Some(patch) => Ok(patch),
                            None => repo.diff_parsed(&target, encoding, &cancellation),
                        }),
                ));
            }
            // Every part asked for is answered, or the session's
            // pending flags never clear; once cancelled, the readers
            // are skipped and the answer says so.
            if file_text {
                send(DiffSessionContent::FileText(
                    cancellation
                        .check_cancelled()
                        .and_then(|()| repo.diff_file_text(&target, encoding, &cancellation))
                        .map(|text| text.map(Box::new)),
                ));
            }
            if image {
                send(DiffSessionContent::Image(
                    cancellation
                        .check_cancelled()
                        .and_then(|()| repo.diff_file_image(&target, &cancellation)),
                ));
            }
            if let Some(side) = preview_text_side {
                send(DiffSessionContent::PreviewText(
                    cancellation
                        .check_cancelled()
                        .and_then(|()| repo.diff_preview_text_file(&target, side, &cancellation)),
                ));
            }
        }
        DiffSessionWork::Changes { source } => {
            let result = load_changes(repo, source, &cancellation);
            if generation_token.is_cancelled() {
                return;
            }
            util::send_or_log(
                tx,
                Msg::DiffSession(Event::ChangesLoaded {
                    repo_id,
                    view,
                    lifetime,
                    generation,
                    result,
                }),
            );
        }
        DiffSessionWork::Blame { path, source, .. } => {
            send(DiffSessionContent::Blame(
                cancellation
                    .check_cancelled()
                    .and_then(|()| repo_load::load_blame(repo, &path, &source)),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff_session::DiffViewId;
    use gitcomet_core::domain::{DiffArea, DiffTarget};

    fn patch_job(path: &str, area: DiffArea) -> DiffSessionEffect {
        DiffSessionEffect {
            repo_id: RepoId(1),
            view: DiffViewId::next(),
            lifetime: 1,
            generation: 1,
            work: DiffSessionWork::Content {
                target: DiffTarget::working_tree(path.into(), area),
                encoding: None,
                patch: true,
                file_text: false,
                image: false,
                preview_text_side: None,
            },
            cancellation: CancellationToken::new(),
        }
    }

    #[test]
    fn neighbouring_patches_share_a_read_only_within_the_same_repository_and_area() {
        let job = |path: &str| patch_job(path, DiffArea::Unstaged);
        let first = job("a");
        let mut linked = job("linked");
        if let DiffSessionWork::Content { target, .. } = &mut linked.work {
            *target = target.clone().in_worktree("other".into());
        }
        for boundary in [
            DiffSessionEffect {
                repo_id: RepoId(2),
                ..job("another")
            },
            DiffSessionEffect {
                lifetime: 2,
                ..job("reopened")
            },
            patch_job("staged", DiffArea::Staged),
            linked,
        ] {
            let mut queue = [job("b"), boundary, job("c")]
                .into_iter()
                .map(Effect::DiffSession)
                .peekable();
            let group = take_neighbours(&first, &mut queue);
            assert_eq!(group.len(), 1);
            assert_eq!(unstaged_path(&group[0]), Some(std::path::Path::new("b")));
            assert_eq!(queue.count(), 2);
        }
        let mut many = (0..20)
            .map(|ix| Effect::DiffSession(job(&ix.to_string())))
            .peekable();
        assert_eq!(
            take_neighbours(&first, &mut many).len(),
            MAX_PATCH_GROUP - 1
        );
    }

    fn run_jobs(jobs: Vec<DiffSessionEffect>, parent: CancellationToken) -> Vec<Msg> {
        let executor = super::super::super::executor::TaskExecutor::new(1);
        let repo_id = RepoId(1);
        let runtime = crate::store::repository_runtime::RepositoryRuntime::new(
            crate::model::RepoLifetime::allocate(),
        );
        let mut repos: RepositoryRuntimes = Default::default();
        repos.attach_repository_for_test(
            repo_id,
            Arc::new(crate::store::tests::DummyRepo::new(
                "/tmp/diff-session-cancelled",
            )),
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let msg_tx =
            super::super::super::worker_channel::StoreWorkerSender::for_test_msg_sender(tx);
        schedule(
            &executor,
            &repos,
            Arc::new(crate::store::tests::FailingBackend),
            msg_tx,
            runtime.worktree_cache(),
            jobs,
            parent,
        );

        rx.into_iter().collect()
    }

    #[test]
    fn closing_the_first_file_keeps_each_remaining_patch_reply() {
        let closed = patch_job("first", DiffArea::Unstaged);
        closed.cancellation.cancel();
        let second = patch_job("second", DiffArea::Unstaged);
        let third = patch_job("third", DiffArea::Unstaged);
        let expected = [second.view, third.view];
        let messages = run_jobs(vec![closed, second, third], CancellationToken::new());
        let mut views = Vec::new();
        for msg in messages {
            let Msg::DiffSession(Event::Loaded { view, content, .. }) = msg else {
                panic!("unexpected session event");
            };
            assert!(expected.contains(&view));
            if let DiffSessionContent::Patch(result) = content {
                assert!(matches!(
                    result.unwrap_err().kind(),
                    ErrorKind::Unsupported(_)
                ));
                views.push(view);
            }
        }
        assert_eq!(views, expected);
    }

    fn cancelled_load(obsolete: bool) -> Vec<Msg> {
        let parent = CancellationToken::new();
        let cancellation = CancellationToken::new();
        if obsolete {
            cancellation.cancel();
        } else {
            parent.cancel();
        }
        let work = DiffSessionEffect {
            repo_id: RepoId(1),
            view: DiffViewId::next(),
            lifetime: 1,
            generation: 1,
            work: DiffSessionWork::Content {
                target: DiffTarget::working_tree("a.rs".into(), DiffArea::Unstaged),
                encoding: None,
                patch: true,
                file_text: true,
                image: true,
                preview_text_side: Some(gitcomet_core::domain::DiffPreviewTextSide::New),
            },
            cancellation,
        };
        run_jobs(vec![work], parent)
    }

    #[test]
    fn obsolete_loads_dont_queue_replies_for_closed_sections() {
        assert!(cancelled_load(true).is_empty());
    }

    #[test]
    fn a_cancelled_load_answers_every_requested_part() {
        fn cancelled<T>(result: &gitcomet_core::services::Result<T>) -> bool {
            matches!(result, Err(error) if matches!(error.kind(), ErrorKind::Cancelled))
        }
        let mut parts = Vec::new();
        for msg in cancelled_load(false) {
            let Msg::DiffSession(Event::Loaded { content, .. }) = msg else {
                panic!("not a session reply");
            };
            parts.push(match content {
                DiffSessionContent::Attributes(result) => {
                    assert!(cancelled(&result));
                    "attributes"
                }
                DiffSessionContent::Patch(result) => {
                    assert!(cancelled(&result));
                    "patch"
                }
                DiffSessionContent::FileText(result) => {
                    assert!(cancelled(&result));
                    "file_text"
                }
                DiffSessionContent::Image(result) => {
                    assert!(cancelled(&result));
                    "image"
                }
                DiffSessionContent::PreviewText(result) => {
                    assert!(cancelled(&result));
                    "preview_text"
                }
                DiffSessionContent::Blame(_) => "blame",
            });
        }
        assert_eq!(
            parts,
            ["attributes", "patch", "file_text", "image", "preview_text"]
        );
    }

    /// Work on a path that is not one of the repository's linked worktrees
    /// never reaches a reader, and still answers every part it asked for.
    #[test]
    fn work_outside_the_linked_worktrees_answers_every_part_with_an_error() {
        let executor = super::super::super::executor::TaskExecutor::new(1);
        let repo_id = RepoId(1);
        let runtime = crate::store::repository_runtime::RepositoryRuntime::new(
            crate::model::RepoLifetime::allocate(),
        );
        let mut repos: RepositoryRuntimes = Default::default();
        repos.attach_repository_for_test(
            repo_id,
            Arc::new(crate::store::tests::DummyRepo::new(
                "/tmp/diff-session-main",
            )),
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let msg_tx =
            super::super::super::worker_channel::StoreWorkerSender::for_test_msg_sender(tx);
        let target = DiffTarget::working_tree("a.rs".into(), DiffArea::Unstaged)
            .in_worktree("/tmp/not-a-worktree".into());
        let content = DiffSessionEffect {
            repo_id,
            view: DiffViewId::next(),
            lifetime: 1,
            generation: 1,
            work: DiffSessionWork::Content {
                target,
                encoding: None,
                patch: true,
                file_text: true,
                image: false,
                preview_text_side: None,
            },
            cancellation: CancellationToken::new(),
        };
        let changes = DiffSessionEffect {
            work: DiffSessionWork::Changes {
                source: crate::diff_session::ChangeSource::linked_worktree(
                    "/tmp/not-a-worktree".into(),
                    DiffArea::Unstaged,
                    true,
                ),
            },
            ..content.clone()
        };
        for work in [content, changes] {
            schedule(
                &executor,
                &repos,
                Arc::new(crate::store::tests::FailingBackend),
                msg_tx.clone(),
                runtime.worktree_cache(),
                vec![work],
                CancellationToken::new(),
            );
        }
        let mut parts = Vec::new();
        while let Ok(msg) = rx.recv_timeout(std::time::Duration::from_secs(10)) {
            parts.push(match msg {
                Msg::DiffSession(Event::Loaded {
                    content: DiffSessionContent::Attributes(result),
                    ..
                }) => ("attributes", result.is_err()),
                Msg::DiffSession(Event::Loaded {
                    content: DiffSessionContent::Patch(result),
                    ..
                }) => ("patch", result.is_err()),
                Msg::DiffSession(Event::Loaded {
                    content: DiffSessionContent::FileText(result),
                    ..
                }) => ("file_text", result.is_err()),
                Msg::DiffSession(Event::ChangesLoaded { result, .. }) => {
                    ("changes", result.is_err())
                }
                other => panic!("unexpected reply {other:?}"),
            });
            if parts.len() == 4 {
                break;
            }
        }
        parts.sort();
        assert_eq!(
            parts,
            [
                ("attributes", true),
                ("changes", true),
                ("file_text", true),
                ("patch", true)
            ]
        );
    }
}
