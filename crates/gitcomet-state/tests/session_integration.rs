#![allow(
    clippy::disallowed_methods,
    reason = "tests use the clock and the disk directly"
)]

use gitcomet_core::domain::{HistoryMode, LogScope, RepoSpec};
use gitcomet_core::test_support::child_test;
use gitcomet_state::model::{AppState, RepoId, RepoState};
use gitcomet_state::session::{self, ExternalCodeEditorSetting, UiSession, UiSettings};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const SESSION_FILE_ENV: &str = "GITCOMET_SESSION_FILE";
const DISABLE_SESSION_PERSIST_ENV: &str = "GITCOMET_DISABLE_SESSION_PERSIST";

fn unique_temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gitcomet-state-session-integration-{label}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_session_json(path: &Path, value: serde_json::Value) {
    let bytes = serde_json::to_vec(&value).expect("serialize session json");
    fs::write(path, bytes).expect("write session file");
}

#[test]
fn wrapper_apis_return_defaults_without_session_path() {
    let directory = tempfile::tempdir().unwrap();
    if !child_test::in_child(
        "GITCOMET_TEST_SESSION_DEFAULTS",
        module_path!(),
        "wrapper_apis_return_defaults_without_session_path",
        |command| {
            command
                .env_remove(SESSION_FILE_ENV)
                .env_remove(DISABLE_SESSION_PERSIST_ENV)
                .env("GITCOMET_PROFILE_ROOT", directory.path());
        },
    ) {
        return;
    }

    assert_eq!(session::load(), UiSession::default());
    assert!(session::persist_from_state(&AppState::default()).is_ok());
    assert!(session::persist_ui_settings(UiSettings::default()).is_ok());

    let repo = Path::new("/tmp/gitcomet-session-wrapper");
    assert_eq!(session::load_repo_history_scope(repo), None);
    assert!(session::load_repo_history_scopes().is_empty());
    assert!(session::persist_repo_history_scope(repo, LogScope::CurrentBranch).is_ok());
    let profile_state = gitcomet_core::platform::dirs::state_dir().unwrap();
    assert!(!profile_state.join("session.json").exists());
}

#[test]
fn profile_paths_work_when_an_application_runs_from_a_deps_directory() {
    const CHILD_PROFILE: &str = "GITCOMET_TEST_CHILD_PROFILE";
    if let Some(profile) = std::env::var_os(CHILD_PROFILE) {
        let profile = PathBuf::from(profile);
        let name = gitcomet_core::identity::current().directory_name();
        let state = profile.join("state").join(name);
        assert_eq!(
            session::browser_instance_file_path(),
            Some(state.join("browser-instance.json"))
        );
        assert_eq!(
            session::merge_window_file_path("key"),
            Some(state.join("merge-windows").join("key.json"))
        );
        assert_eq!(session::journal_storage_dir(), Some(state.join("journal")));
        assert_eq!(
            session::user_themes_dir(),
            Some(profile.join("data").join(name).join("themes"))
        );
        session::persist_ui_settings(UiSettings {
            theme_mode: Some("dark".into()),
            ..Default::default()
        })
        .unwrap();
        assert!(state.join("session.json").is_file());
        assert_eq!(session::load().theme_mode.as_deref(), Some("dark"));
        return;
    }

    let directory = tempfile::tempdir().unwrap();
    let deps = directory.path().join("deps");
    fs::create_dir(&deps).unwrap();
    let executable = deps.join(format!("profile-probe{}", std::env::consts::EXE_SUFFIX));
    gitcomet_core::test_support::script::copy_executable(
        &std::env::current_exe().unwrap(),
        &executable,
    );
    let profile = directory.path().join("profile");
    let mut command = Command::new(executable);
    command
        .env(CHILD_PROFILE, &profile)
        .env("GITCOMET_PROFILE_ROOT", &profile)
        .env_remove(SESSION_FILE_ENV)
        .env_remove(DISABLE_SESSION_PERSIST_ENV);
    child_test::run(
        &mut command,
        module_path!(),
        "profile_paths_work_when_an_application_runs_from_a_deps_directory",
    );
}

#[test]
fn wrapper_apis_prefer_session_file_env_even_when_disable_flag_is_set() {
    let directory = tempfile::tempdir().unwrap();
    if !child_test::in_child(
        "GITCOMET_TEST_SESSION_EXPLICIT_PATH",
        module_path!(),
        "wrapper_apis_prefer_session_file_env_even_when_disable_flag_is_set",
        |command| {
            command
                .env(SESSION_FILE_ENV, directory.path().join("session.json"))
                .env(DISABLE_SESSION_PERSIST_ENV, "1");
        },
    ) {
        return;
    }
    let repo = Path::new("/tmp/gitcomet-session-env-repo");

    let state = AppState {
        repos: vec![RepoState::new_opening(
            RepoId(1),
            RepoSpec {
                workdir: repo.to_path_buf(),
            },
        )],
        active_repo: Some(RepoId(1)),
        ..Default::default()
    };

    session::persist_from_state(&state).expect("persist state through wrapper");
    let loaded = session::load();
    assert_eq!(loaded.open_repos, vec![repo.to_path_buf()]);
    assert_eq!(loaded.active_repo, Some(repo.to_path_buf()));

    session::persist_ui_settings(UiSettings {
        window_width: Some(900),
        window_height: Some(700),
        ui_scale_percent: Some(125),
        ..UiSettings::default()
    })
    .expect("persist ui settings through wrapper");
    let loaded = session::load();
    assert_eq!(loaded.window_width, Some(900));
    assert_eq!(loaded.window_height, Some(700));
    assert_eq!(loaded.ui_scale_percent, Some(125));

    session::persist_repo_history_scope(repo, LogScope::CurrentBranch)
        .expect("persist history scope through wrapper");
    assert_eq!(
        session::load_repo_history_scope(repo),
        Some(LogScope::CurrentBranch)
    );
    let scopes = session::load_repo_history_scopes();
    assert_eq!(
        scopes.get(&repo.to_string_lossy().to_string()),
        Some(&LogScope::CurrentBranch)
    );
}

#[test]
fn load_from_path_handles_invalid_json_and_unknown_version() {
    let dir = unique_temp_dir("invalid-json");
    let session_file = dir.join("session.json");

    fs::write(&session_file, b"{not-json").expect("write malformed json");
    assert_eq!(session::load_from_path(&session_file), UiSession::default());

    write_session_json(
        &session_file,
        json!({
            "version": 999,
            "open_repos": ["/tmp/repo"],
            "active_repo": "/tmp/repo"
        }),
    );
    assert_eq!(session::load_from_path(&session_file), UiSession::default());
}

#[test]
fn load_from_path_parses_encoded_paths_and_filters_invalid_active_repo() {
    let dir = unique_temp_dir("path-keys");
    let session_file = dir.join("session.json");

    // Includes:
    // - duplicate plain path
    // - uppercase hex bytes (valid decode)
    // - odd-length hex (invalid decode, falls back to literal key)
    // - invalid-hex bytes (invalid decode, falls back to literal key)
    write_session_json(
        &session_file,
        json!({
            "version": 2,
            "open_repos": [
                "   ",
                "/tmp/alpha",
                "/tmp/alpha",
                "gitcomet-path-bytes:2F746D702F4A",
                "gitcomet-path-bytes:abc",
                "gitcomet-path-bytes:zz"
            ],
            "active_repo": "/tmp/not-listed"
        }),
    );

    let loaded = session::load_from_path(&session_file);
    let mut expected_open_repos = vec![PathBuf::from("/tmp/alpha")];
    #[cfg(unix)]
    expected_open_repos.push(PathBuf::from("/tmp/J"));
    #[cfg(not(unix))]
    expected_open_repos.push(PathBuf::from("gitcomet-path-bytes:2F746D702F4A"));
    expected_open_repos.push(PathBuf::from("gitcomet-path-bytes:abc"));
    expected_open_repos.push(PathBuf::from("gitcomet-path-bytes:zz"));
    assert_eq!(loaded.open_repos, expected_open_repos);
    assert_eq!(loaded.active_repo, None);

    write_session_json(
        &session_file,
        json!({
            "version": 2,
            "open_repos": ["/tmp/alpha"],
            "active_repo": "   "
        }),
    );
    let loaded = session::load_from_path(&session_file);
    assert_eq!(loaded.active_repo, None);
}

#[test]
fn persist_from_state_to_path_deduplicates_repos_and_filters_missing_active_id() {
    let dir = unique_temp_dir("persist-state");
    let session_file = dir.join("session.json");
    let repo_a = dir.join("repo-a");
    let repo_b = dir.join("repo-b");
    fs::create_dir_all(&repo_a).expect("create repo_a");
    fs::create_dir_all(&repo_b).expect("create repo_b");

    let state = AppState {
        repos: vec![
            RepoState::new_opening(
                RepoId(1),
                RepoSpec {
                    workdir: repo_a.clone(),
                },
            ),
            RepoState::new_opening(
                RepoId(2),
                RepoSpec {
                    workdir: repo_a.clone(),
                },
            ),
            RepoState::new_opening(
                RepoId(3),
                RepoSpec {
                    workdir: repo_b.clone(),
                },
            ),
        ],
        active_repo: Some(RepoId(2)),
        ..Default::default()
    };

    session::persist_from_state_to_path(&state, &session_file).expect("persist deduped state");
    let loaded = session::load_from_path(&session_file);
    assert_eq!(loaded.open_repos, vec![repo_a.clone(), repo_b.clone()]);
    assert_eq!(loaded.active_repo, Some(repo_a));

    let state = AppState {
        active_repo: Some(RepoId(999)),
        ..state
    };
    session::persist_from_state_to_path(&state, &session_file)
        .expect("persist with missing active id");
    let loaded = session::load_from_path(&session_file);
    assert_eq!(loaded.active_repo, None);
}

#[test]
fn persist_ui_settings_to_path_updates_optional_fields_and_requires_both_window_dims() {
    let dir = unique_temp_dir("ui-settings");
    let session_file = dir.join("session.json");

    write_session_json(
        &session_file,
        json!({
            "version": 2,
            "open_repos": [],
            "active_repo": null,
            "window_width": 100,
            "window_height": 200
        }),
    );

    session::persist_ui_settings_to_path(
        UiSettings {
            window_width: Some(300),
            window_height: None,
            sidebar_width: Some(42),
            details_width: Some(84),
            repo_sidebar_collapsed_items: None,
            theme_mode: Some("light".to_string()),
            ui_scale_percent: Some(110),
            ui_font_family: Some(".SystemUIFont".to_string()),
            editor_font_family: Some("JetBrains Mono".to_string()),
            use_font_ligatures: Some(false),
            date_time_format: Some("ymd_hm_utc".to_string()),
            timezone: Some("UTC".to_string()),
            show_timezone: Some(true),
            change_tracking_view: Some("split_untracked".to_string()),
            diff_scroll_sync: Some("both".to_string()),
            diff_whitespace_mode: Some("ignore".to_string()),
            diff_view_mode: Some("inline".to_string()),
            diff_reveal_whitespace_chars: Some(true),
            diff_word_wrap: Some(true),
            change_tracking_height: Some(222),
            untracked_height: Some(111),
            history_show_graph: Some(true),
            history_show_author: Some(false),
            history_show_date: Some(true),
            history_show_sha: Some(false),
            terminal_external_mode: Some("custom_program".to_string()),
            terminal_external_program: Some("wezterm".to_string()),
            terminal_external_args: Some(vec![
                "start".to_string(),
                "--cwd".to_string(),
                "{cwd}".to_string(),
            ]),
            terminal_action_bar_target: Some("external".to_string()),
            history_show_tags: Some(false),
            history_tag_fetch_mode: Some(gitcomet_state::model::GitLogTagFetchMode::Disabled),
            git_executable_path: None,
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("persist partial settings");

    let loaded = session::load_from_path(&session_file);
    assert_eq!(loaded.window_width, Some(100));
    assert_eq!(loaded.window_height, Some(200));
    assert_eq!(loaded.sidebar_width, Some(42));
    assert_eq!(loaded.details_width, Some(84));
    assert_eq!(loaded.theme_mode.as_deref(), Some("light"));
    assert_eq!(loaded.ui_scale_percent, Some(110));
    assert_eq!(loaded.ui_font_family.as_deref(), Some(".SystemUIFont"));
    assert_eq!(loaded.editor_font_family.as_deref(), Some("JetBrains Mono"));
    assert_eq!(loaded.use_font_ligatures, Some(false));
    assert_eq!(loaded.date_time_format.as_deref(), Some("ymd_hm_utc"));
    assert_eq!(loaded.timezone.as_deref(), Some("UTC"));
    assert_eq!(loaded.show_timezone, Some(true));
    assert_eq!(
        loaded.change_tracking_view.as_deref(),
        Some("split_untracked")
    );
    assert_eq!(loaded.diff_scroll_sync.as_deref(), Some("both"));
    assert_eq!(loaded.diff_whitespace_mode.as_deref(), Some("ignore"));
    assert_eq!(loaded.diff_view_mode.as_deref(), Some("inline"));
    assert_eq!(loaded.diff_reveal_whitespace_chars, Some(true));
    assert_eq!(loaded.diff_word_wrap, Some(true));
    assert_eq!(loaded.change_tracking_height, Some(222));
    assert_eq!(loaded.untracked_height, Some(111));
    assert_eq!(loaded.history_show_graph, Some(true));
    assert_eq!(loaded.history_show_author, Some(false));
    assert_eq!(loaded.history_show_date, Some(true));
    assert_eq!(loaded.history_show_sha, Some(false));
    assert_eq!(
        loaded.terminal_external_mode.as_deref(),
        Some("custom_program")
    );
    assert_eq!(loaded.terminal_external_program.as_deref(), Some("wezterm"));
    assert_eq!(
        loaded.terminal_external_args,
        Some(vec![
            "start".to_string(),
            "--cwd".to_string(),
            "{cwd}".to_string()
        ])
    );
    assert_eq!(
        loaded.terminal_action_bar_target.as_deref(),
        Some("external")
    );
    assert_eq!(loaded.history_show_tags, Some(false));
    assert_eq!(
        loaded.history_tag_fetch_mode,
        Some(gitcomet_state::model::GitLogTagFetchMode::Disabled)
    );

    session::persist_ui_settings_to_path(
        UiSettings {
            window_width: Some(640),
            window_height: Some(480),
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("persist complete dimensions");

    let loaded = session::load_from_path(&session_file);
    assert_eq!(loaded.window_width, Some(640));
    assert_eq!(loaded.window_height, Some(480));
}

#[test]
fn external_code_editor_round_trips_detected_custom_and_none() {
    let dir = unique_temp_dir("external-code-editor");
    let session_file = dir.join("session.json");
    let code_path = dir.join("bin/code");
    let custom_path = dir.join("bin/custom-editor");

    session::persist_ui_settings_to_path(
        UiSettings {
            external_code_editor: Some(Some(ExternalCodeEditorSetting::Detected {
                id: "vscode".to_string(),
                path: code_path.clone(),
            })),
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("persist detected editor");

    let loaded = session::load_from_path(&session_file);
    assert_eq!(
        loaded.external_code_editor,
        Some(ExternalCodeEditorSetting::Detected {
            id: "vscode".to_string(),
            path: code_path,
        })
    );

    session::persist_ui_settings_to_path(
        UiSettings {
            external_code_editor: Some(Some(ExternalCodeEditorSetting::Custom {
                executable: custom_path.clone(),
                arguments: Some("--reuse-window {path}".to_string()),
            })),
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("persist custom editor");

    let loaded = session::load_from_path(&session_file);
    assert_eq!(
        loaded.external_code_editor,
        Some(ExternalCodeEditorSetting::Custom {
            executable: custom_path,
            arguments: Some("--reuse-window {path}".to_string()),
        })
    );

    session::persist_ui_settings_to_path(
        UiSettings {
            external_code_editor: Some(None),
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("clear external editor");

    let loaded = session::load_from_path(&session_file);
    assert_eq!(loaded.external_code_editor, None);
}

#[test]
fn external_code_editor_missing_older_session_field_defaults_to_none() {
    let dir = unique_temp_dir("external-code-editor-missing");
    let session_file = dir.join("session.json");

    write_session_json(
        &session_file,
        json!({
            "version": 3,
            "open_repos": [],
            "active_repo": null
        }),
    );

    let loaded = session::load_from_path(&session_file);
    assert_eq!(loaded.external_code_editor, None);
}

#[test]
fn external_code_editor_persistence_distinguishes_clear_from_unchanged() {
    let dir = unique_temp_dir("external-code-editor-clear-unchanged");
    let session_file = dir.join("session.json");
    let code_path = dir.join("bin/code");

    session::persist_ui_settings_to_path(
        UiSettings {
            external_code_editor: Some(Some(ExternalCodeEditorSetting::Detected {
                id: "vscode".to_string(),
                path: code_path.clone(),
            })),
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("persist detected editor");

    session::persist_ui_settings_to_path(
        UiSettings {
            ui_scale_percent: Some(125),
            external_code_editor: None,
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("persist unrelated settings");

    let loaded = session::load_from_path(&session_file);
    assert_eq!(
        loaded.external_code_editor,
        Some(ExternalCodeEditorSetting::Detected {
            id: "vscode".to_string(),
            path: code_path,
        })
    );

    session::persist_ui_settings_to_path(
        UiSettings {
            external_code_editor: Some(None),
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("clear external editor");

    let loaded = session::load_from_path(&session_file);
    assert_eq!(loaded.external_code_editor, None);
}

#[test]
fn sidebar_collapse_state_round_trips_via_ui_settings() {
    let dir = unique_temp_dir("sidebar-collapse");
    let session_file = dir.join("session.json");
    let repo_a = dir.join("repo-a");
    let repo_b = dir.join("repo-b");

    let mut repo_sidebar_collapsed_items = BTreeMap::new();
    repo_sidebar_collapsed_items.insert(
        repo_a.clone(),
        BTreeSet::from([
            "section:branches".to_string(),
            "section:worktrees".to_string(),
            "group:local:feature".to_string(),
        ]),
    );
    repo_sidebar_collapsed_items.insert(
        repo_b.clone(),
        BTreeSet::from(["group:remote:origin:release".to_string()]),
    );

    session::persist_ui_settings_to_path(
        UiSettings {
            repo_sidebar_collapsed_items: Some(repo_sidebar_collapsed_items.clone()),
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("persist sidebar collapse state");

    let loaded = session::load_from_path(&session_file);
    assert_eq!(
        loaded.repo_sidebar_collapsed_items,
        repo_sidebar_collapsed_items
    );
}

#[test]
fn history_scope_round_trips_for_individual_and_bulk_loaders() {
    let dir = unique_temp_dir("history-scope");
    let session_file = dir.join("session.json");
    let repo_a = dir.join("repo-a");
    let repo_b = dir.join("repo-b");

    session::persist_repo_history_scope_to_path(&repo_a, LogScope::CurrentBranch, &session_file)
        .expect("persist current-branch scope");
    session::persist_repo_history_scope_to_path(&repo_b, LogScope::AllBranches, &session_file)
        .expect("persist all-branches scope");

    assert_eq!(
        session::load_repo_history_scope_from_path(&repo_a, &session_file),
        Some(LogScope::CurrentBranch)
    );
    assert_eq!(
        session::load_repo_history_scope_from_path(&repo_b, &session_file),
        Some(LogScope::AllBranches)
    );
    assert_eq!(
        session::load_repo_history_scope_from_path(Path::new("/tmp/missing"), &session_file),
        None
    );

    let scopes = session::load_repo_history_scopes_from_path(&session_file);
    assert_eq!(scopes.len(), 2);
    assert_eq!(
        scopes.get(&repo_a.to_string_lossy().to_string()),
        Some(&LogScope::CurrentBranch)
    );
    assert_eq!(
        scopes.get(&repo_b.to_string_lossy().to_string()),
        Some(&LogScope::AllBranches)
    );

    let missing = session::load_repo_history_scopes_from_path(&dir.join("does-not-exist.json"));
    assert!(missing.is_empty());
}

#[test]
fn default_history_mode_round_trips_via_ui_settings_and_loaders() {
    let dir = unique_temp_dir("default-history-mode");
    let session_file = dir.join("session.json");

    session::persist_ui_settings_to_path(
        UiSettings {
            default_history_mode: Some(HistoryMode::MergesOnly),
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("persist default history mode");

    let loaded = session::load_from_path(&session_file);
    assert_eq!(loaded.default_history_mode, Some(HistoryMode::MergesOnly));
    assert_eq!(
        session::load_default_history_mode_from_path(&session_file),
        Some(HistoryMode::MergesOnly)
    );
}

#[test]
fn history_mode_round_trips_for_individual_and_bulk_loaders() {
    let dir = unique_temp_dir("history-mode");
    let session_file = dir.join("session.json");
    let repo_a = dir.join("repo-a");
    let repo_b = dir.join("repo-b");

    session::persist_repo_history_mode_to_path(&repo_a, HistoryMode::FirstParent, &session_file)
        .expect("persist first-parent mode");
    session::persist_repo_history_mode_to_path(&repo_b, HistoryMode::AllBranches, &session_file)
        .expect("persist all-branches mode");

    assert_eq!(
        session::load_repo_history_mode_from_path(&repo_a, &session_file),
        Some(HistoryMode::FirstParent)
    );
    assert_eq!(
        session::load_repo_history_mode_from_path(&repo_b, &session_file),
        Some(HistoryMode::AllBranches)
    );
    assert_eq!(
        session::load_repo_history_mode_from_path(Path::new("/tmp/missing"), &session_file),
        None
    );

    let modes = session::load_repo_history_modes_from_path(&session_file);
    assert_eq!(modes.len(), 2);
    assert_eq!(
        modes.get(&repo_a.to_string_lossy().to_string()),
        Some(&HistoryMode::FirstParent)
    );
    assert_eq!(
        modes.get(&repo_b.to_string_lossy().to_string()),
        Some(&HistoryMode::AllBranches)
    );

    let missing = session::load_repo_history_modes_from_path(&dir.join("does-not-exist.json"));
    assert!(missing.is_empty());
}

#[test]
fn legacy_history_scope_current_branch_maps_to_first_parent_mode() {
    let dir = unique_temp_dir("legacy-history-scope");
    let session_file = dir.join("session.json");
    let repo_a = dir.join("repo-a");
    let repo_b = dir.join("repo-b");

    write_session_json(
        &session_file,
        json!({
            "version": 2,
            "open_repos": [],
            "active_repo": null,
            "repo_history_scopes": {
                (repo_a.to_string_lossy().to_string()): "current_branch",
                (repo_b.to_string_lossy().to_string()): "all_branches"
            }
        }),
    );

    assert_eq!(
        session::load_repo_history_scope_from_path(&repo_a, &session_file),
        Some(HistoryMode::FirstParent)
    );
    assert_eq!(
        session::load_repo_history_scope_from_path(&repo_b, &session_file),
        Some(HistoryMode::AllBranches)
    );

    let scopes = session::load_repo_history_scopes_from_path(&session_file);
    assert_eq!(
        scopes.get(&repo_a.to_string_lossy().to_string()),
        Some(&HistoryMode::FirstParent)
    );
    assert_eq!(
        scopes.get(&repo_b.to_string_lossy().to_string()),
        Some(&HistoryMode::AllBranches)
    );
}

/// `UiSettings` is a struct literal, so a missing field is a compile error —
/// but the `apply_setting!` line that actually writes it is not. Without this
/// the layout preference would work all session and silently never persist.
#[test]
fn file_list_layout_round_trips_through_persist_and_load() {
    let dir = unique_temp_dir("file-list-layout");
    let session_file = dir.join("session.json");

    write_session_json(
        &session_file,
        json!({ "version": 3, "open_repos": [], "active_repo": null }),
    );

    session::persist_ui_settings_to_path(
        UiSettings {
            file_list_layout: Some("tree".to_string()),
            ..Default::default()
        },
        &session_file,
    )
    .expect("persist file_list_layout");

    let loaded = session::load_from_path(&session_file);
    assert_eq!(loaded.file_list_layout.as_deref(), Some("tree"));

    // A `None` field leaves the stored value alone.
    session::persist_ui_settings_to_path(
        UiSettings {
            theme_mode: Some("light".to_string()),
            ..Default::default()
        },
        &session_file,
    )
    .expect("persist an unrelated field");
    assert_eq!(
        session::load_from_path(&session_file)
            .file_list_layout
            .as_deref(),
        Some("tree")
    );
}

/// Same trap as the layout: the sort default needs its `apply_setting!` line.
#[test]
fn file_list_sort_round_trips_through_persist_and_load() {
    let dir = unique_temp_dir("file-list-sort");
    let session_file = dir.join("session.json");

    write_session_json(
        &session_file,
        json!({ "version": 3, "open_repos": [], "active_repo": null }),
    );

    session::persist_ui_settings_to_path(
        UiSettings {
            file_list_sort: Some("edits".to_string()),
            ..Default::default()
        },
        &session_file,
    )
    .expect("persist file_list_sort");
    assert_eq!(
        session::load_from_path(&session_file)
            .file_list_sort
            .as_deref(),
        Some("edits")
    );

    session::persist_ui_settings_to_path(
        UiSettings {
            file_list_layout: Some("groups".to_string()),
            ..Default::default()
        },
        &session_file,
    )
    .expect("persist the layout alone");
    let loaded = session::load_from_path(&session_file);
    assert_eq!(loaded.file_list_sort.as_deref(), Some("edits"));
    assert_eq!(loaded.file_list_layout.as_deref(), Some("groups"));
}

#[test]
fn large_file_settings_round_trip_and_default_to_unset() {
    let dir = unique_temp_dir("large-file-settings");
    let session_file = dir.join("session.json");
    assert_eq!(
        session::load_from_path(&session_file).annex_hide_bookkeeping_refs,
        None
    );

    session::persist_ui_settings_to_path(
        UiSettings {
            annex_hide_bookkeeping_refs: Some(false),
            annex_pull_push_on_adjusted: Some(false),
            annex_sync_content: Some(true),
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("persist large-file settings");

    let loaded = session::load_from_path(&session_file);
    assert_eq!(loaded.annex_hide_bookkeeping_refs, Some(false));
    assert_eq!(loaded.annex_pull_push_on_adjusted, Some(false));
    assert_eq!(loaded.annex_sync_content, Some(true));
}
