use super::super::*;
use crate::view::test_support::terminal_instance;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{GitBackend, GitRepository};
use gitcomet_ui_kit::test_support::VisualTestContext;

// A 20x6 grid with 100 lines of scrollback.
pub(super) const TEST_COLS: usize = 20;
pub(super) const TEST_ROWS: usize = 6;
pub(super) const TEST_SCROLLBACK: usize = 100;

pub(super) struct TerminalTestBackend;

impl GitBackend for TerminalTestBackend {
    fn open(
        &self,
        _workdir: &std::path::Path,
    ) -> gitcomet_core::services::Result<Arc<dyn GitRepository>> {
        Err(Error::new(ErrorKind::Unsupported(
            "terminal test backend does not open repositories",
        )))
    }
}

pub(super) fn test_root_view_with_active_repo(
    cx: &mut gpui::TestAppContext,
) -> (Entity<GitCometView>, RepoId, &mut VisualTestContext) {
    let repo_id = RepoId(1);
    let (store, events) = AppStore::new_test(Arc::new(TerminalTestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let state = Arc::new(AppState {
        repos: vec![RepoState::new_opening(
            repo_id,
            gitcomet_core::domain::RepoSpec {
                workdir: PathBuf::from("/tmp/terminal-exit-test"),
            },
        )],
        active_repo: Some(repo_id),
        ..AppState::test_default()
    });
    cx.update(|_window, app| {
        view.update(app, |this, _cx| this.state = state);
    });
    (view, repo_id, cx)
}

pub(super) fn test_terminal_session(
    tabs: Vec<(u64, Option<smol::channel::Receiver<TerminalBackendEvent>>)>,
    active_index: usize,
    cx: &mut gpui::Context<GitCometView>,
) -> RepoTerminalSession {
    RepoTerminalSession {
        workdir: PathBuf::from("/tmp/terminal-exit-test"),
        repo_name: "terminal-exit-test".to_string(),
        instances: tabs
            .into_iter()
            .map(|(session_seq, events_rx)| terminal_instance(session_seq, events_rx, cx))
            .collect(),
        active_index,
    }
}
