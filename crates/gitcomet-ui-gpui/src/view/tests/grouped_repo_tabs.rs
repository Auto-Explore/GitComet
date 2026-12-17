use super::*;
use gitcomet_state::model::RepositoryKey;
use gitcomet_state::store::repository_settings::RepositorySettingsTarget;

fn checkout(id: u64, folder: &str, branch: &str, project: &str) -> RepoState {
    let mut repo = RepoState::new_opening(
        RepoId(id),
        RepoSpec {
            workdir: folder.into(),
        },
    );
    repo.common_dir = Some(Arc::from(Path::new(project).join(".git")));
    repo.is_linked_worktree = folder != project;
    repo.open = Loadable::Ready(());
    repo.head_branch = Loadable::Ready(branch.into());
    repo
}

fn interleaved() -> AppState {
    AppState {
        active_repo: Some(RepoId(1)),
        repos: vec![
            checkout(1, "/work/project", "dev", "/work/project"),
            checkout(2, "/other/project", "dev", "/other/project"),
            checkout(3, "/work/feature", "feat/header", "/work/project"),
        ],
        ..AppState::test_default()
    }
}

#[derive(Default)]
struct LocationBackend {
    requests: Mutex<Vec<PathBuf>>,
}

impl GitBackend for LocationBackend {
    fn open(&self, _workdir: &Path) -> Result<Arc<dyn GitRepository>> {
        panic!("location lookup must leave the repository unloaded")
    }

    fn repository_location(
        &self,
        workdir: &Path,
    ) -> Result<gitcomet_core::services::RepositoryLocation> {
        self.requests.lock().unwrap().push(workdir.into());
        Ok(gitcomet_core::services::RepositoryLocation {
            common_dir: Some("/work/project/.git".into()),
            linked: true,
        })
    }
}

#[gpui::test]
fn restored_repo_tab_refreshes_stale_identity_without_an_alias_or_activation(
    cx: &mut gpui::TestAppContext,
) {
    let backend = Arc::new(LocationBackend::default());
    cx.update(|app| {
        crate::app::install_app_shortcuts_for_test(app, backend.clone());
        repository_names::saved(
            &RepositorySettingsTarget {
                key: RepositoryKey::CommonDir("/old/project/.git".into()),
                workdir: "/work/feature".into(),
                linked: true,
                custom_name: None,
            },
            app,
        );
        repository_names::initialize(false, app);
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let mut state = interleaved();
    state.repos[2].common_dir = None;
    state.repos[2].open = Loadable::NotLoaded;
    state.repos[2].head_branch = Loadable::NotLoaded;
    store.replace_snapshot_for_test(Arc::new(state));
    sync_view_snapshot(cx, &view);
    pump_until(cx, "refreshed tab locations", |_| {
        store.snapshot().repo_tab_order() == [1, 3, 2].map(RepoId)
    });
    let state = store.snapshot();
    assert_eq!(state.repos[2].open, Loadable::NotLoaded);
    assert_eq!(state.active_repo, Some(RepoId(1)));
    sync_view_snapshot(cx, &view);
    cx.run_until_parked();
    assert_eq!(
        *backend.requests.lock().unwrap(),
        [PathBuf::from("/work/feature")]
    );
}
