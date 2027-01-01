use super::*;
use crate::shelf::{ShelfEffect, ShelfMsg};
use gitcomet_core::shelf::ShelfId;
use gitcomet_core::test_support::UnconfiguredRepository;

/// A shelf command reloads the shelf after it runs, even when it fails.
#[test]
fn a_shelf_command_reloads_the_shelf_and_finishes_as_a_repo_action() {
    struct Backend;
    impl GitBackend for Backend {
        fn open(&self, _workdir: &Path) -> std::result::Result<Arc<dyn GitRepository>, Error> {
            Err(Error::new(ErrorKind::Unsupported("test backend")))
        }
    }
    let executor = super::super::executor::TaskExecutor::new(1);
    let backend: Arc<dyn GitBackend> = Arc::new(Backend);
    let mut repos: RepositoryRuntimes = Default::default();
    repos.attach_repository_for_test(
        RepoId(1),
        Arc::new(UnconfiguredRepository::new("/tmp/repo")),
    );
    let (msg_tx, msg_rx) = std::sync::mpsc::channel::<Msg>();
    schedule_effect_for_test(
        &executor,
        &executor,
        &backend,
        &mut repos,
        msg_tx,
        Effect::Shelf(ShelfEffect::Delete {
            repo_id: RepoId(1),
            id: ShelfId::parse("shelf-1-1").unwrap(),
        }),
    );

    let (mut reloaded, mut finished) = (false, false);
    while !(reloaded && finished) {
        match recv_effect_message(&msg_rx, Duration::from_secs(5)).expect("shelf messages") {
            Msg::Shelf(ShelfMsg::Load { repo_id: RepoId(1) }) => reloaded = true,
            Msg::Internal(crate::msg::InternalMsg::RepoActionFinished {
                repo_id: RepoId(1),
                action: RepoActionKind::DeleteShelf,
                result,
            }) => {
                assert!(result.is_err(), "the test repository has no shelf");
                finished = true;
            }
            _ => {}
        }
    }
}
