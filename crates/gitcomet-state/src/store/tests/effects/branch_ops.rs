use super::*;
use crate::msg::{BranchOp, RepoCommandEffect};
use crate::store::mutation_gate;
use crate::store::tests::maintenance::CommonDirRepo;
use gitcomet_core::branch_ops::FastForwardBranch;

#[test]
fn a_branch_fetch_allows_saves_in_another_worktree_until_the_update() {
    let dir = tempfile::tempdir().unwrap();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let spec = RepoSpec {
        workdir: dir.path().to_owned(),
    };
    let linked = CommonDirRepo {
        common_dir: spec.workdir.clone(),
        spec: RepoSpec {
            workdir: dir.path().join("linked"),
        },
    };
    std::fs::create_dir(&linked.spec.workdir).unwrap();
    let mut repo = RecordingCheckoutRepo::new(spec, calls.clone());
    let (started, waiting) = std::sync::mpsc::channel();
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    repo.remote_barrier = Some(PreparedPatchBarrier {
        started,
        release: release.clone(),
    });
    let repo_id = RepoId(1);
    let mut repos = RepositoryRuntimes::default();
    repos.attach_repository_for_test(repo_id, Arc::new(repo));
    let executor = super::super::executor::TaskExecutor::new(1);
    let guard = BlockingReleaseGuard { release };
    let backend: Arc<dyn GitBackend> = Arc::new(PanicOpenBackend);
    let (tx, rx) = std::sync::mpsc::channel();
    schedule_effect_for_test(
        &executor,
        &executor,
        &backend,
        &mut repos,
        tx,
        Effect::RepoCommand(RepoCommandEffect::BranchOp {
            repo_id,
            auth: None,
            op: BranchOp::FastForward(FastForwardBranch {
                branch: "topic".into(),
                expected_tip: CommitId("a".repeat(40).into()),
                expected_worktree: Some(linked.spec.workdir.clone()),
                upstream: Upstream {
                    remote: "origin".into(),
                    branch: "topic".into(),
                },
                fetch: true,
            }),
        }),
    );
    wait_for_remote_call(&waiting);
    let file = linked.spec.workdir.join("editor.txt");
    mutation_gate::with_exclusive_worktree(&linked, &Mutex::default(), || {
        std::fs::write(&file, "edited")?;
        Ok(())
    })
    .unwrap();
    drop(guard);
    executor.join();
    loop {
        if let Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished { result, .. }) =
            recv_effect_message(&rx, Duration::from_secs(2)).unwrap()
        {
            result.unwrap();
            break;
        }
    }
    assert_eq!(*calls.lock().unwrap(), ["fetch topic", "update topic"]);
    assert_eq!(std::fs::read_to_string(file).unwrap(), "edited");
}
