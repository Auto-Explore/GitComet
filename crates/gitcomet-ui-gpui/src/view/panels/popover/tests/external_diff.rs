use super::file_actions::context_menu_action_for;
use crate::kit::components::ToastKind;
use crate::test_support::git;
use crate::view::external_tools::ExternalTool;
use crate::view::panels::tests::{app_state_with_repo, opening_repo_state, push_test_state};
use crate::view::settings_window::SettingsWindowView;
use crate::view::{GitCometView, PopoverKind};
use gitcomet_core::domain::{DiffArea, FileStatusKind, RepositoryMode};
use gitcomet_core::services::CancellationToken;
use gitcomet_git_gix::{GixBackend, open_test_repo_with_trusted_config};
use gitcomet_state::model::{Loadable, RepoId};
use gitcomet_state::store::AppStore;
use std::fs;
use std::path::Path;
use std::sync::Arc;

fn launch_staged_rename<'a>(
    cx: &'a mut gpui::TestAppContext,
    git_config: &[&str],
    command: impl FnOnce(&Path) -> Option<String>,
) -> (
    tempfile::TempDir,
    gpui::Entity<GitCometView>,
    &'a mut gpui::VisualTestContext,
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

    let repo_id = RepoId(1);
    let backend = open_test_repo_with_trusted_config(root, git_config);
    let status = backend.status(&CancellationToken::new()).unwrap();
    assert_eq!(status.staged[0].kind, FileStatusKind::Renamed);
    assert_eq!(status.unstaged[0].kind, FileStatusKind::Modified);
    let (view, cx) = status_window(cx, root, repo_id, backend, status);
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
            ExternalTool::Diff.set(command(root), cx);
            host.context_menu_activate_action(action, window, cx);
        });
    });
    cx.run_until_parked();
    (dir, view, cx)
}

fn status_window<'a>(
    cx: &'a mut gpui::TestAppContext,
    root: &Path,
    repo_id: RepoId,
    backend: Arc<dyn gitcomet_core::services::GitRepository>,
    status: gitcomet_core::domain::RepoStatus,
) -> (gpui::Entity<GitCometView>, &'a mut gpui::VisualTestContext) {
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
    (view, cx)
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
    let (dir, _view, _cx) = launch_staged_rename(
        cx,
        &["diff.tool=other", "difftool.other.cmd=touch unexpected"],
        |root| Some(recorder(root)),
    );
    assert!(!dir.path().join("unexpected").exists());
    let result = dir.path().join("result");
    assert_eq!(
        fs::read_to_string(result).unwrap().replace("\r\n", "\n"),
        "original.txt\nrenamed.txt\nstagedstaged"
    );
}

const GIT_RECORDER: &str =
    r#"difftool.record.cmd=cat "$LOCAL" "$REMOTE" > result && printf '%s' "$MERGED" >> result"#;

#[gpui::test]
fn unset_command_uses_git_for_identical_staged_rename_snapshots(cx: &mut gpui::TestAppContext) {
    let (dir, _view, cx) = launch_staged_rename(cx, &["diff.tool=record", GIT_RECORDER], |_| None);
    assert_eq!(
        fs::read_to_string(dir.path().join("result")).unwrap(),
        "stagedstagedrenamed.txt"
    );
    cx.update(|_, app| {
        assert!(
            app.windows()
                .into_iter()
                .all(|w| w.downcast::<SettingsWindowView>().is_none())
        );
    });
}

#[gpui::test]
fn git_gui_tool_takes_priority_over_diff_tool(cx: &mut gpui::TestAppContext) {
    let (dir, _view, _cx) = launch_staged_rename(
        cx,
        &[
            "diff.tool=other",
            "difftool.other.cmd=touch unexpected",
            "diff.guitool=record",
            GIT_RECORDER,
        ],
        |_| None,
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("result")).unwrap(),
        "stagedstagedrenamed.txt"
    );
    assert!(!dir.path().join("unexpected").exists());
}

#[gpui::test]
fn invalid_override_opens_settings_instead_of_running_git(cx: &mut gpui::TestAppContext) {
    let (dir, _view, cx) = launch_staged_rename(cx, &["diff.tool=record", GIT_RECORDER], |_| {
        Some("meld $1".into())
    });
    assert!(!dir.path().join("result").exists());
    cx.update(|_, app| {
        assert!(
            app.windows()
                .into_iter()
                .any(|w| w.downcast::<SettingsWindowView>().is_some())
        );
    });
}

#[gpui::test]
fn missing_content_reports_an_error_without_launching_the_tool(cx: &mut gpui::TestAppContext) {
    let (dir, view, cx) = launch_staged_rename(cx, &[], |root| {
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
fn no_git_tool_or_override_warns_and_opens_diff_settings(cx: &mut gpui::TestAppContext) {
    let (_dir, view, cx) = launch_staged_rename(cx, &[], |_| None);
    let settings = cx.update(|_, app| {
        let toasts = view.read(app).toast_host.read(app).toasts_for_tests(app);
        assert!(
            toasts
                .iter()
                .any(|(kind, message)| *kind == ToastKind::Warning
                    && message == "Set diff.guitool or diff.tool in Git, or enter a command in Global Settings → Diff."),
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

fn launch_conflict<'a>(
    cx: &'a mut gpui::TestAppContext,
    command: Option<&str>,
    configure_git: bool,
) -> (
    tempfile::TempDir,
    gpui::Entity<GitCometView>,
    &'a mut gpui::VisualTestContext,
) {
    use crate::view::test_support::{apply_state_snapshot_for_test, drain_store_worker};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    if configure_git {
        git(root, &["config", "merge.tool", "record"]);
        git(
            root,
            &[
                "config",
                "mergetool.record.cmd",
                r#"printf git > "$MERGED""#,
            ],
        );
        gitcomet_git_gix::allow_test_repo_local_mergetool_command(root, "record");
    }
    let [base, theirs, ours] = ["base", "theirs", "ours"].map(|contents| {
        fs::write(root.join("both.txt"), contents).unwrap();
        git(root, &["add", "both.txt"]);
        String::from_utf8(git(root, &["write-tree"])).unwrap()
    });
    git(
        root,
        &["read-tree", "-m", base.trim(), ours.trim(), theirs.trim()],
    );
    fs::write(root.join("both.txt"), "unresolved").unwrap();
    #[cfg(unix)]
    fs::write(root.join("resolve.sh"), r#"cat "$1" "$2" "$3" > "$4""#).unwrap();

    let repo_id = RepoId(1);
    let backend = open_test_repo_with_trusted_config(root, &[]);
    let status = backend.status(&CancellationToken::new()).unwrap();
    let (view, cx) = status_window(cx, root, repo_id, backend, status);
    cx.update(|window, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            let model = host
                .context_menu_model(
                    &PopoverKind::StatusConflictMenu {
                        repo_id,
                        area: DiffArea::Unstaged,
                        path: "both.txt".into(),
                    },
                    cx,
                )
                .unwrap();
            let action = context_menu_action_for(&model, "Open in external merge tool");
            ExternalTool::Merge.set(command.map(str::to_owned), cx);
            host.context_menu_activate_action(action, window, cx);
        });
    });
    drain_store_worker(&view, cx);
    let store = cx.update(|_, app| view.read(app).store.clone());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while store.snapshot().repos[0].local_actions_in_flight != 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "merge command did not finish"
        );
        drain_store_worker(&view, cx);
    }
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            apply_state_snapshot_for_test(view, store.snapshot(), cx)
        })
    });
    cx.run_until_parked();
    (dir, view, cx)
}

#[gpui::test]
#[cfg(unix)]
fn external_merge_menu_applies_the_settings_command_to_the_index(cx: &mut gpui::TestAppContext) {
    let (dir, _view, _cx) = launch_conflict(cx, Some("sh resolve.sh $1 $2 $3 $4"), true);
    assert_eq!(git(dir.path(), &["show", ":both.txt"]), b"baseourstheirs");
}

#[gpui::test]
#[cfg(unix)]
fn external_merge_menu_uses_git_when_the_override_is_blank(cx: &mut gpui::TestAppContext) {
    let (dir, _view, _cx) = launch_conflict(cx, Some("   "), true);
    assert_eq!(git(dir.path(), &["show", ":both.txt"]), b"git");
}

#[gpui::test]
fn external_merge_invalid_command_does_not_fall_back_to_git(cx: &mut gpui::TestAppContext) {
    let (dir, _view, cx) = launch_conflict(cx, Some("meld $1 $2"), true);
    assert!(!git(dir.path(), &["ls-files", "-u"]).is_empty());
    cx.update(|_, app| {
        assert!(
            app.windows()
                .into_iter()
                .any(|w| w.downcast::<SettingsWindowView>().is_some())
        )
    });
}

#[gpui::test]
fn external_merge_without_a_tool_opens_diff_settings(cx: &mut gpui::TestAppContext) {
    let (dir, view, cx) = launch_conflict(cx, None, false);
    assert!(!git(dir.path(), &["ls-files", "-u"]).is_empty());
    let settings = cx.update(|_, app| {
        let toasts = view.read(app).toast_host.read(app).toasts_for_tests(app);
        assert!(
            toasts.iter().any(
                |(kind, message)| *kind == ToastKind::Warning && message.contains("merge.tool")
            ),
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
            .debug_bounds("settings_window_external_merge_tool")
            .is_some()
    );
}
