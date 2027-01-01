use crate::model::RepoId;
use crate::msg::{InternalMsg, Msg, WorktreeSaveBaseline};
use crate::store::worker_channel::StoreWorkerCommand;
use crate::store::worker_queue::DeferredCommands;
use std::sync::mpsc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Completion,
    Switch,
    Write,
    Shutdown,
}

impl Kind {
    fn command(self, id: u64) -> StoreWorkerCommand {
        let repo_id = RepoId(id);
        StoreWorkerCommand::Msg(Box::new(match self {
            Self::Completion => Msg::Internal(InternalMsg::TagsLoaded {
                repo_id,
                result: Ok(Vec::new()),
            }),
            Self::Switch => Msg::SetActiveRepo { repo_id },
            Self::Write => Msg::SaveWorktreeFile {
                repo_id,
                path: "a.txt".into(),
                contents: String::new().into(),
                expected_contents: WorktreeSaveBaseline::Absent,
                stage: false,
                completion: None,
            },
            Self::Shutdown => return StoreWorkerCommand::Shutdown,
        }))
    }
}

fn identity(command: StoreWorkerCommand) -> (Kind, u64) {
    match command {
        StoreWorkerCommand::Shutdown => (Kind::Shutdown, 0),
        StoreWorkerCommand::Msg(msg) => match *msg {
            Msg::Internal(InternalMsg::TagsLoaded { repo_id, .. }) => (Kind::Completion, repo_id.0),
            Msg::SetActiveRepo { repo_id } => (Kind::Switch, repo_id.0),
            Msg::SaveWorktreeFile { repo_id, .. } => (Kind::Write, repo_id.0),
            _ => panic!("unexpected message"),
        },
        _ => panic!("unexpected command"),
    }
}

// Small, deliberately direct oracle. Only completions may be passed. The
// first write stops the search even if a control is already waiting behind it.
fn expected_next(pending: &mut Vec<(Kind, u64)>) -> (Kind, u64) {
    let pick = pending
        .iter()
        .take_while(|(kind, _)| *kind != Kind::Write)
        .position(|(kind, _)| matches!(kind, Kind::Switch | Kind::Shutdown))
        .unwrap_or(0);
    pending.remove(pick)
}

#[test]
fn worker_queue_matches_the_ordering_oracle_for_immediate_and_staggered_arrivals() {
    let alphabet = [Kind::Completion, Kind::Switch, Kind::Write, Kind::Shutdown];
    for length in 0..=7 {
        for sequence in 0..4usize.pow(length) {
            for staggered in [false, true] {
                let (tx, rx) = mpsc::channel();
                let mut pending = Vec::new();
                let mut deferred = DeferredCommands::default();
                for index in 0..length {
                    let kind = alphabet[(sequence >> (index * 2)) & 3];
                    let id = if kind == Kind::Shutdown {
                        0
                    } else {
                        index as u64 + 1
                    };
                    tx.send(kind.command(id)).unwrap();
                    pending.push((kind, id));
                    if staggered && index % 2 == 1 {
                        assert_eq!(
                            identity(deferred.recv(&rx).unwrap()),
                            expected_next(&mut pending)
                        );
                    }
                }
                drop(tx);
                while !pending.is_empty() {
                    assert_eq!(
                        identity(deferred.recv(&rx).unwrap()),
                        expected_next(&mut pending)
                    );
                }
                assert!(deferred.recv(&rx).is_err());
            }
        }
    }
}

#[test]
fn worker_queue_classifies_each_completion_exactly_once() {
    for size in [100, 1_000, 10_000] {
        let (tx, rx) = mpsc::channel();
        for id in 0..size {
            tx.send(Kind::Completion.command(id)).unwrap();
        }
        drop(tx);
        let mut deferred = DeferredCommands::default();
        for id in 0..size {
            assert_eq!(
                identity(deferred.recv(&rx).unwrap()),
                (Kind::Completion, id)
            );
        }
        assert_eq!(deferred.classifications, size as usize);
        assert!(deferred.recv(&rx).is_err());
    }
}

#[test]
fn worker_queue_counts_activation_injected_ahead_of_an_existing_write_barrier() {
    let (tx, rx) = mpsc::channel();
    for (i, kind) in [
        Kind::Completion,
        Kind::Completion,
        Kind::Write,
        Kind::Switch,
    ]
    .into_iter()
    .enumerate()
    {
        tx.send(kind.command(i as u64)).unwrap();
    }
    let mut deferred = DeferredCommands::default();
    assert_eq!(identity(deferred.recv(&rx).unwrap()), (Kind::Completion, 0));
    deferred.refresh_worktree(RepoId(9));
    assert!(matches!(deferred.recv(&rx).unwrap(),
        StoreWorkerCommand::Msg(msg) if matches!(*msg, Msg::LoadWorktreeDirty {repo_id: RepoId(9)})));
    assert_eq!(identity(deferred.recv(&rx).unwrap()), (Kind::Completion, 1));
    assert_eq!(identity(deferred.recv(&rx).unwrap()), (Kind::Write, 2));
    assert_eq!(identity(deferred.recv(&rx).unwrap()), (Kind::Switch, 3));
    assert_eq!(deferred.classifications, 5);
}

#[test]
fn worker_queue_reads_fresh_controls_while_more_completions_keep_arriving() {
    let (tx, rx) = mpsc::channel();
    let mut deferred = DeferredCommands::default();
    for i in 0..1_000 {
        tx.send(Kind::Completion.command(i)).unwrap();
        tx.send(Kind::Switch.command(i)).unwrap();
        assert_eq!(identity(deferred.recv(&rx).unwrap()), (Kind::Switch, i));
    }
    drop(tx);
    for i in 0..1_000 {
        assert_eq!(identity(deferred.recv(&rx).unwrap()), (Kind::Completion, i));
    }
    assert_eq!(deferred.classifications, 2_000);
}
