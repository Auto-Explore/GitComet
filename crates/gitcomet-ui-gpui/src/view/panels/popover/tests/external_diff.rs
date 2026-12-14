use super::file_actions::context_menu_action_for;
use crate::kit::components::ToastKind;
use crate::test_support::git;
use crate::view::external_diff::CommandSetting;
use crate::view::panels::tests::{app_state_with_repo, opening_repo_state, push_test_state};
use crate::view::settings_window::SettingsWindowView;
use crate::view::{GitCometView, PopoverKind};
use gitcomet_core::domain::{DiffArea, FileStatusKind, RepositoryMode};
use gitcomet_core::services::{CancellationToken, GitBackend as _};
use gitcomet_git_gix::GixBackend;
use gitcomet_state::model::{Loadable, RepoId};
use gitcomet_state::store::AppStore;
use std::fs;
use std::path::Path;
use std::sync::Arc;

fn launch_staged_rename(
    cx: &mut gpui::TestAppContext,
    command: impl FnOnce(&Path) -> Option<String>,
) -> (
    tempfile::TempDir,
    gpui::Entity<GitCometView>,
    &mut gpui::VisualTestContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::write(root.join("original.txt"), "staged").unwrap();
    git(root, &["add", "."]);
    git(
        root,
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-qm",
            "base",
        ],
    );
    git(root, &["mv", "original.txt", "renamed.txt"]);
    fs::write(root.join("renamed.txt"), "unstaged").unwrap();

    let backend = GixBackend.open(root).unwrap();
    let status = backend.status(&CancellationToken::new()).unwrap();
    assert_eq!(status.staged[0].kind, FileStatusKind::Renamed);
    assert_eq!(status.unstaged[0].kind, FileStatusKind::Modified);
    let repo_id = RepoId(1);
    let mut repo = opening_repo_state(repo_id, root);
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(RepositoryMode::WorkingTree);
    repo.worktree_status = Loadable::Ready(status.unstaged.clone());
    repo.staged_status = Loadable::Ready(status.staged.clone());
    repo.status = Loadable::Ready(Arc::new(status));
    let state = app_state_with_repo(repo, repo_id);
    let (store, events) = AppStore::new_test(Arc::new(GixBackend));
    store.disable_repo_monitors_for_test();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            push_test_state(this, state, cx);
            this.store.insert_repo_for_test(repo_id, backend);
            this.store.barrier_for_test().recv().unwrap();
        });
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            let model = host
                .context_menu_model(
                    &PopoverKind::StatusFileMenu {
                        repo_id,
                        area: DiffArea::Staged,
                        path: "renamed.txt".into(),
                    },
                    cx,
                )
                .unwrap();
            let action = context_menu_action_for(&model, "View diff in external tool");
            cx.set_global(CommandSetting(command(root)));
            host.context_menu_activate_action(action, window, cx);
        });
    });
    cx.run_until_parked();
    (dir, view, cx)
}

#[cfg(unix)]
fn recorder(root: &Path) -> String {
    let script = root.join("record.sh");
    fs::write(
        &script,
        r#"set -eu
{
    basename "$1"
    basename "$2"
    cat "$1" "$2"
} > "$(dirname "$0")/result"
"#,
    )
    .unwrap();
    format!(
        "sh {} $1 $2",
        shlex::try_quote(script.to_str().unwrap()).unwrap()
    )
}

#[cfg(windows)]
fn recorder(root: &Path) -> String {
    let script = root.join("record.cmd");
    fs::write(
        &script,
        concat!(
            "@echo off\r\n",
            "(echo %~nx1&echo %~nx2&type \"%~1\"&type \"%~2\") > \"%~dp0result\"\r\n",
        ),
    )
    .unwrap();
    format!(r#""{}" $1 $2"#, script.display())
}

#[gpui::test]
fn staged_rename_launch_uses_the_staged_row(cx: &mut gpui::TestAppContext) {
    let (dir, _view, _cx) = launch_staged_rename(cx, |root| Some(recorder(root)));
    let result = dir.path().join("result");
    assert_eq!(
        fs::read_to_string(result).unwrap().replace("\r\n", "\n"),
        "original.txt\nrenamed.txt\nstagedstaged"
    );
}

#[gpui::test]
fn missing_content_reports_an_error_without_launching_the_tool(cx: &mut gpui::TestAppContext) {
    let (dir, view, cx) = launch_staged_rename(cx, |root| {
        let id = String::from_utf8(git(root, &["rev-parse", ":renamed.txt"])).unwrap();
        fs::remove_file(
            root.join(".git/objects")
                .join(&id[..2])
                .join(id[2..].trim()),
        )
        .unwrap();
        Some(recorder(root))
    });
    cx.update(|_, app| {
        let toasts = view.read(app).toast_host.read(app).toasts_for_tests(app);
        assert!(
            toasts
                .iter()
                .any(|(kind, message)| *kind == ToastKind::Error
                    && message.starts_with("Could not open external diff.")),
            "{toasts:?}"
        );
    });
    assert!(!dir.path().join("result").exists());
}

#[gpui::test]
fn unset_command_warns_and_opens_diff_settings(cx: &mut gpui::TestAppContext) {
    let (_dir, view, cx) = launch_staged_rename(cx, |_| None);
    let settings = cx.update(|_, app| {
        let toasts = view.read(app).toast_host.read(app).toasts_for_tests(app);
        assert!(
            toasts
                .iter()
                .any(|(kind, message)| *kind == ToastKind::Warning
                    && message == "Set an external diff command in Settings → Diff."),
            "{toasts:?}"
        );
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("Settings window")
    });
    let mut settings = gpui::VisualTestContext::from_window(settings.into(), cx);
    settings.update(|window, app| {
        let _ = window.draw(app);
    });
    assert!(
        settings
            .debug_bounds("settings_window_external_diff_tool")
            .is_some()
    );
}
