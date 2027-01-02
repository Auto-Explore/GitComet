use super::history_mode::HistoryScopeSetting;
#[cfg(unix)]
use super::paths::hex_encode;
use super::repos::SESSION_REPOS_SNAPSHOT_CACHE;
use super::survey::SurveyPromptSession;
use super::*;
use crate::model::{RepoId, RepoState};
use gitcomet_core::domain::{HistoryFocus, HistoryFocusSet, HistoryMode, LogScope, RepoSpec};

fn clear_session_repos_snapshot_cache() {
    SESSION_REPOS_SNAPSHOT_CACHE.with(|cache| {
        cache.borrow_mut().take();
    });
}

#[test]
fn unchanged_preference_patches_skip_encoding_and_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    let settings = UiSettings {
        diff_engine: Some("difftastic".into()),
        diff_word_wrap: Some(false),
        external_diff_command: Some(Some("diff $1 $2".into())),
        terminal_external_args: Some(vec!["  --new ".into(), " ".into()]),
        history_verify_commit_signatures: Some(false),
        windows_renderer: Some("auto".into()),
        ..Default::default()
    };
    persist_ui_settings_to_path(settings.clone(), &path).unwrap();
    let initial = (session_writes_on_this_thread(), SESSION_ENCODED_BYTES.get());
    for patch in [
        settings,
        UiSettings::default(),
        UiSettings {
            terminal_external_args: Some(vec!["--new".into()]),
            ..Default::default()
        },
    ] {
        persist_ui_settings_to_path(patch, &path).unwrap();
    }
    let delta = || {
        (
            session_writes_on_this_thread() - initial.0,
            SESSION_ENCODED_BYTES.get() - initial.1,
        )
    };
    assert_eq!(delta(), (0, 0));

    let clear = UiSettings {
        external_diff_command: Some(None),
        ..Default::default()
    };
    persist_ui_settings_to_path(clear.clone(), &path).unwrap();
    persist_ui_settings_to_path(clear, &path).unwrap();
    assert_eq!(delta(), (1, fs::read(&path).unwrap().len()));
    let file = load_from_path(&path);
    assert!(file.external_diff_command.is_none());
    assert_eq!(file.diff_word_wrap, Some(false));
    assert_eq!(file.windows_renderer.as_deref(), Some("auto"));
}

#[test]
fn fallback_font_order_round_trips_and_can_be_cleared() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("session.json");
    fs::write(&path, r#"{"version":3,"open_repos":[],"active_repo":null}"#).unwrap();
    assert!(load_from_path(&path).font_fallback_families.is_empty());

    let names = [
        "Noto Sans CJK JP".to_string(),
        "Uninstalled Font".to_string(),
    ];
    settings::persist_font_fallback_families_to_path(names.to_vec(), &path).unwrap();
    persist_ui_settings_to_path(
        UiSettings {
            theme_mode: Some("dark".into()),
            ..Default::default()
        },
        &path,
    )
    .unwrap();
    assert_eq!(load_from_path(&path).font_fallback_families, names);
    settings::persist_font_fallback_families_to_path(Vec::new(), &path).unwrap();
    assert!(load_from_path(&path).font_fallback_families.is_empty());
}

#[test]
fn external_merge_command_survives_diff_changes_and_unrelated_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    let merge = r#""/opt/Merge Files" $1 $2 $3 --output=$4"#;
    let save_merge = |value| {
        persist_ui_settings_to_path(
            UiSettings {
                external_merge_command: Some(value),
                ..Default::default()
            },
            &path,
        )
        .unwrap();
    };
    save_merge(Some(merge.to_owned()));
    persist_ui_settings_to_path(
        UiSettings {
            external_diff_command: Some(Some("meld $1 $2".into())),
            ..Default::default()
        },
        &path,
    )
    .unwrap();
    persist_ui_settings_to_path(UiSettings::default(), &path).unwrap();
    assert_eq!(
        load_from_path(&path).external_merge_command.as_deref(),
        Some(merge)
    );
    save_merge(None);
    let session = load_from_path(&path);
    assert_eq!(session.external_merge_command, None);
    assert_eq!(session.external_diff_command.as_deref(), Some("meld $1 $2"));
}

#[test]
fn external_diff_command_round_trips_survives_other_writes_and_can_be_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    let command = r#""/opt/Compare Files" --wait "$1" "$2""#;
    let save = |value| {
        persist_ui_settings_to_path(
            UiSettings {
                external_diff_command: value,
                ..Default::default()
            },
            &path,
        )
        .unwrap();
    };
    save(Some(Some(command.to_owned())));
    save(None);
    assert_eq!(
        load_from_path(&path).external_diff_command.as_deref(),
        Some(command)
    );
    save(Some(None));
    assert_eq!(load_from_path(&path).external_diff_command, None);
}

#[test]
fn image_sampling_settings_round_trip_and_survive_other_writers() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");
    assert!(load_from_path(&path).image_sampling_mode.is_none());
    persist_ui_settings_to_path(
        UiSettings {
            image_sampling_mode: Some("smooth".into()),
            image_smooth_filter: Some("hann".into()),
            image_compare_mode: Some("swipe".into()),
            image_transparency_grid: Some(true),
            ..Default::default()
        },
        &path,
    )
    .unwrap();
    persist_ui_settings_to_path(
        UiSettings {
            theme_mode: Some("dark".into()),
            ..Default::default()
        },
        &path,
    )
    .unwrap();
    let session = load_from_path(&path);
    assert_eq!(session.image_sampling_mode.as_deref(), Some("smooth"));
    assert_eq!(session.image_smooth_filter.as_deref(), Some("hann"));
    assert_eq!(session.image_compare_mode.as_deref(), Some("swipe"));
    assert_eq!(session.image_transparency_grid, Some(true));
    assert_eq!(session.theme_mode.as_deref(), Some("dark"));
}

#[test]
fn signature_verification_requires_fresh_opt_in_and_survives_other_writers() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");
    for legacy in ["true", "false", "null"] {
        fs::write(&path, format!(r#"{{"version":3,"open_repos":[],"active_repo":null,"history_verify_commit_signatures":{legacy}}}"#)).unwrap();
        assert_eq!(
            load_from_path(&path).history_verify_commit_signatures,
            Some(false)
        );
        persist_ui_settings_to_path(
            UiSettings {
                window_width: Some(1200),
                ..Default::default()
            },
            &path,
        )
        .unwrap();
        assert_eq!(
            load_from_path(&path).history_verify_commit_signatures,
            Some(false)
        );
        persist_ui_settings_to_path(
            UiSettings {
                history_verify_commit_signatures: Some(true),
                ..Default::default()
            },
            &path,
        )
        .unwrap();
        persist_ui_settings_to_path(
            UiSettings {
                window_height: Some(800),
                ..Default::default()
            },
            &path,
        )
        .unwrap();
        assert_eq!(
            load_from_path(&path).history_verify_commit_signatures,
            Some(true)
        );
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["history_verify_commit_signatures_opt_in"], true);
        assert_eq!(saved["history_verify_commit_signatures"], true);
        assert_eq!(saved["version"], CURRENT_SESSION_FILE_VERSION);
    }
}

#[test]
fn history_branch_names_survives_other_session_writers() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");
    assert_eq!(load_from_path(&path).history_branch_names, None);
    for mode in ["inline", "separate_column"] {
        persist_ui_settings_to_path(
            UiSettings {
                history_branch_names: Some(mode.into()),
                ..Default::default()
            },
            &path,
        )
        .unwrap();
        // A later geometry/settings snapshot must not reset placement.
        persist_ui_settings_to_path(
            UiSettings {
                history_show_graph: Some(false),
                window_width: Some(1200),
                window_height: Some(800),
                ..Default::default()
            },
            &path,
        )
        .unwrap();
        let loaded = load_from_path(&path);
        assert_eq!(loaded.history_branch_names.as_deref(), Some(mode));
        assert_eq!(loaded.history_show_graph, Some(false));
        assert_eq!(loaded.window_width, Some(1200));
    }
}

fn assert_session_writer_waits_for_shared_lock(
    label: &str,
    persist: impl FnOnce(PathBuf) -> io::Result<()> + Send + 'static,
) {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let guard = session_file_persist_lock()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();

    let handle = std::thread::spawn(move || {
        started_tx.send(()).expect("send writer started");
        let result = persist(path);
        done_tx.send(result).expect("send writer result");
    });

    started_rx
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("writer thread started");
    assert!(
        done_rx
            .recv_timeout(std::time::Duration::from_millis(100))
            .is_err(),
        "{label} writer finished while the session persist lock was held"
    );
    drop(guard);

    // Parallel session tests also use this process-wide lock. This wait detects
    // deadlocks, not write latency; the assertion above checks the lock contract.
    done_rx
        .recv_timeout(gitcomet_core::test_support::IO_TIMEOUT)
        .unwrap_or_else(|err| panic!("{label} writer did not finish after lock release: {err}"))
        .expect("writer persist succeeds");
    handle.join().expect("writer thread joins");
}

#[test]
fn session_file_persist_lock_is_shared_by_session_writers() {
    assert_session_writer_waits_for_shared_lock("persist-repos-snapshot", |path| {
        let repo = path.with_file_name("repo-snapshot");
        let repo_text = repo.to_string_lossy().into_owned();
        let open_repos: Arc<[Arc<str>]> =
            Arc::from(vec![Arc::<str>::from(repo_text)].into_boxed_slice());
        let snapshot = SessionReposSnapshot {
            open_repos,
            active_repo_index: Some(0),
        };
        persist_repos_snapshot_to_path(&snapshot, &path)
    });
    assert_session_writer_waits_for_shared_lock("persist-recent-repo", |path| {
        let repo = path.with_file_name("recent-repo");
        fs::create_dir_all(&repo)?;
        persist_recent_repo_to_path(&repo, &path)
    });
    assert_session_writer_waits_for_shared_lock("remove-recent-repo", |path| {
        let repo = path.with_file_name("remove-recent-repo");
        persist_to_path(
            &path,
            &UiSessionFile {
                version: CURRENT_SESSION_FILE_VERSION,
                recent_repos: Some(vec![path_storage_key(&repo)]),
                ..UiSessionFile::default()
            },
        )?;
        remove_recent_repo_to_path(&repo, &path)
    });
    assert_session_writer_waits_for_shared_lock("persist-ui-settings", |path| {
        persist_ui_settings_to_path(
            UiSettings {
                external_code_editor: Some(Some(ExternalCodeEditorSetting::Custom {
                    executable: PathBuf::from("/usr/bin/editor"),
                    arguments: Some("--reuse-window".to_string()),
                })),
                ..UiSettings::default()
            },
            &path,
        )
    });
    assert_session_writer_waits_for_shared_lock("persist-history-mode", |path| {
        let repo = path.with_file_name("history-mode-repo");
        persist_repo_history_mode_to_path(&repo, HistoryMode::NoMerges, &path)
    });
    assert_session_writer_waits_for_shared_lock("persist-history-mode-batch", |path| {
        let repo = path.with_file_name("history-mode-batch-repo");
        persist_repo_history_modes_batch_to_path(&[(repo, HistoryMode::FirstParent)], &path)
    });
    assert_session_writer_waits_for_shared_lock("persist-history-scope", |path| {
        let repo = path.with_file_name("history-scope-repo");
        persist_repo_history_scope_to_path(&repo, LogScope::AllBranches, &path)
    });
    assert_session_writer_waits_for_shared_lock("persist-survey-opened", |path| {
        persist_survey_prompt_opened_to_path(&path, "survey", 123)
    });
    assert_session_writer_waits_for_shared_lock("persist-survey-postponed", |path| {
        persist_survey_prompt_postponed_to_path(&path, "survey", 60, 123)
    });
    assert_session_writer_waits_for_shared_lock("claim-maintenance-check", |path| {
        let repo = path.with_file_name("maintenance-repo");
        claim_repo_maintenance_check_to_path(&path, &repo, 123).map(|_| ())
    });
    assert_session_writer_waits_for_shared_lock("persist-maintenance-snooze", |path| {
        let repo = path.with_file_name("maintenance-repo");
        persist_repo_maintenance_snooze_to_path(&path, &repo, 123)
    });
}

#[test]
fn session_file_round_trips() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    let file = UiSessionFileV1 {
        version: SESSION_FILE_VERSION_V1,
        open_repos: vec!["/a".into(), "/b".into()],
        active_repo: Some("/b".into()),
    };
    persist_to_path(&path, &file).expect("persist succeeds");

    let contents = fs::read_to_string(&path).expect("read succeeds");
    let loaded: UiSessionFileV1 = serde_json::from_str(&contents).expect("json parses");
    assert_eq!(loaded.version, SESSION_FILE_VERSION_V1);
    assert_eq!(loaded.open_repos, vec!["/a".to_string(), "/b".to_string()]);
    assert_eq!(loaded.active_repo.as_deref(), Some("/b"));
}

#[test]
fn path_storage_key_keeps_utf8_plain_text() {
    let path = Path::new("/tmp/gitcomet-repo");
    let key = path_storage_key(path);
    assert_eq!(key, "/tmp/gitcomet-repo");
    assert_eq!(path_from_storage_key(&key), path);
}

#[cfg(unix)]
#[test]
fn path_storage_key_round_trips_non_utf8_unix_bytes() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    let path = Path::new(OsStr::from_bytes(b"/tmp/gitcomet-\xff"));
    let key = path_storage_key(path);
    assert!(key.starts_with(SESSION_PATH_BYTES_PREFIX), "{key}");
    let restored = path_from_storage_key(&key);
    assert_eq!(restored.as_os_str().as_bytes(), path.as_os_str().as_bytes());
}

#[test]
fn load_repo_session_preferences_collects_current_and_legacy_history_settings() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let session_file = dir.join("session.json");
    let repo_mode = dir.join("repo-mode");
    let repo_legacy = dir.join("repo-legacy");
    let _ = fs::create_dir_all(&repo_mode);
    let _ = fs::create_dir_all(&repo_legacy);

    assert_eq!(
        load_repo_session_preferences_from_path(&dir.join("missing.json")),
        RepoSessionPreferences::default()
    );

    persist_ui_settings_to_path(
        UiSettings {
            default_history_mode: Some(HistoryMode::MergesOnly),
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("persist default history mode");
    persist_repo_history_mode_to_path(&repo_mode, HistoryMode::NoMerges, &session_file)
        .expect("persist explicit history mode");
    persist_repo_history_scope_to_path(&repo_legacy, LogScope::CurrentBranch, &session_file)
        .expect("persist legacy history scope");

    let loaded = load_repo_session_preferences_from_path(&session_file);
    assert_eq!(loaded.default_history_mode, Some(HistoryMode::MergesOnly));
    assert_eq!(
        loaded.repo_history_modes.get(&path_storage_key(&repo_mode)),
        Some(&HistoryMode::NoMerges)
    );
    assert_eq!(
        loaded
            .repo_history_scopes
            .get(&path_storage_key(&repo_legacy)),
        Some(&HistoryMode::FirstParent)
    );
}

#[test]
fn persist_ui_settings_round_trips_sidebar_collapsed() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let session_file = dir.join("session.json");

    // Default (unset) leaves the field absent.
    assert_eq!(load_from_path(&session_file).sidebar_collapsed, None);

    persist_ui_settings_to_path(
        UiSettings {
            sidebar_collapsed: Some(true),
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("persist collapsed");
    assert_eq!(load_from_path(&session_file).sidebar_collapsed, Some(true));

    // A later settings write that doesn't touch the field preserves it.
    persist_ui_settings_to_path(
        UiSettings {
            theme_mode: Some("dark".to_string()),
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("persist theme");
    assert_eq!(load_from_path(&session_file).sidebar_collapsed, Some(true));

    persist_ui_settings_to_path(
        UiSettings {
            sidebar_collapsed: Some(false),
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("persist expanded");
    assert_eq!(load_from_path(&session_file).sidebar_collapsed, Some(false));
}

#[test]
fn persist_repo_history_modes_batch_skips_empty_and_unchanged_updates() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let session_file = dir.join("session.json");
    let missing_file = dir.join("missing.json");
    let repo_a = dir.join("repo-a");
    let repo_b = dir.join("repo-b");
    let repo_c = dir.join("repo-c");
    let _ = fs::create_dir_all(&repo_a);
    let _ = fs::create_dir_all(&repo_b);
    let _ = fs::create_dir_all(&repo_c);

    persist_repo_history_modes_batch_to_path(&[], &missing_file)
        .expect("empty updates should succeed");
    assert!(
        !missing_file.exists(),
        "empty batch updates should not create a session file"
    );

    persist_ui_settings_to_path(
        UiSettings {
            default_history_mode: Some(HistoryMode::MergesOnly),
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("persist default history mode");
    persist_repo_history_scope_to_path(&repo_b, LogScope::CurrentBranch, &session_file)
        .expect("persist legacy history scope");
    persist_repo_history_mode_to_path(&repo_a, HistoryMode::FirstParent, &session_file)
        .expect("persist repo_a history mode");

    let before = fs::read_to_string(&session_file).expect("read session file");

    persist_repo_history_modes_batch_to_path(&[], &session_file)
        .expect("empty updates should not rewrite the file");
    assert_eq!(
        fs::read_to_string(&session_file).expect("read session file after empty batch"),
        before
    );

    persist_repo_history_modes_batch_to_path(
        &[(repo_a.clone(), HistoryMode::FirstParent)],
        &session_file,
    )
    .expect("unchanged updates should not rewrite the file");
    assert_eq!(
        fs::read_to_string(&session_file).expect("read session file after unchanged batch"),
        before
    );

    persist_repo_history_modes_batch_to_path(
        &[
            (repo_b.clone(), HistoryMode::AllBranches),
            (repo_c.clone(), HistoryMode::NoMerges),
        ],
        &session_file,
    )
    .expect("persist changed batch updates");

    let loaded = load_repo_session_preferences_from_path(&session_file);
    assert_eq!(loaded.default_history_mode, Some(HistoryMode::MergesOnly));
    assert_eq!(
        loaded.repo_history_modes.get(&path_storage_key(&repo_a)),
        Some(&HistoryMode::FirstParent)
    );
    assert_eq!(
        loaded.repo_history_modes.get(&path_storage_key(&repo_b)),
        Some(&HistoryMode::AllBranches)
    );
    assert_eq!(
        loaded.repo_history_modes.get(&path_storage_key(&repo_c)),
        Some(&HistoryMode::NoMerges)
    );
    assert_eq!(
        loaded.repo_history_scopes.get(&path_storage_key(&repo_b)),
        Some(&HistoryMode::FirstParent)
    );
}

#[test]
fn survey_prompt_requires_recorded_repository() {
    const SURVEY_ID: &str = "gitcomet_user_survey_2026_04";
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let session_file = dir.join("session.json");

    assert!(!should_show_survey_prompt_from_path(
        &session_file,
        SURVEY_ID,
        100
    ));

    fs::write(&session_file, b"{not-json").expect("write malformed session");
    assert!(!should_show_survey_prompt_from_path(
        &session_file,
        SURVEY_ID,
        100
    ));

    fs::write(&session_file, br#"{"version":3}"#).expect("write version-only session");
    assert!(!should_show_survey_prompt_from_path(
        &session_file,
        SURVEY_ID,
        100
    ));

    persist_to_path(
        &session_file,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            survey_prompt: Some(SurveyPromptSession {
                survey_id: SURVEY_ID.to_string(),
                opened_at_unix_seconds: None,
                postponed_until_unix_seconds: Some(50),
            }),
            ..UiSessionFile::default()
        },
    )
    .expect("persist survey-only session");
    assert!(!should_show_survey_prompt_from_path(
        &session_file,
        SURVEY_ID,
        100
    ));

    persist_to_path(
        &session_file,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            window_width: Some(1200),
            window_height: Some(800),
            theme_mode: Some("dark".to_string()),
            repo_history_scopes: Some(BTreeMap::from([(
                "/tmp/repo".to_string(),
                HistoryScopeSetting::AllBranches,
            )])),
            ..UiSessionFile::default()
        },
    )
    .expect("persist non-repo session data");
    assert!(!should_show_survey_prompt_from_path(
        &session_file,
        SURVEY_ID,
        100
    ));
}

#[test]
fn survey_prompt_accepts_recorded_repository_sources() {
    const SURVEY_ID: &str = "gitcomet_user_survey_2026_04";
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let session_file = dir.join("session.json");

    persist_to_path(
        &session_file,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: vec![" /tmp/open-repo ".to_string()],
            ..UiSessionFile::default()
        },
    )
    .expect("persist open repo session");
    assert!(should_show_survey_prompt_from_path(
        &session_file,
        SURVEY_ID,
        100
    ));

    persist_to_path(
        &session_file,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            active_repo: Some("/tmp/active-repo".to_string()),
            ..UiSessionFile::default()
        },
    )
    .expect("persist active repo session");
    assert!(should_show_survey_prompt_from_path(
        &session_file,
        SURVEY_ID,
        100
    ));

    persist_to_path(
        &session_file,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            recent_repos: Some(vec!["\t/tmp/recent-repo\n".to_string()]),
            ..UiSessionFile::default()
        },
    )
    .expect("persist recent repo session");
    assert!(should_show_survey_prompt_from_path(
        &session_file,
        SURVEY_ID,
        100
    ));
}

#[test]
fn survey_prompt_respects_id_opened_and_postponed_state() {
    const SURVEY_ID: &str = "gitcomet_user_survey_2026_04";
    const NEXT_SURVEY_ID: &str = "gitcomet_user_survey_2026_05";
    const POSTPONE_SECONDS: u64 = 60 * 60 * 24 * 7;
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let session_file = dir.join("session.json");

    persist_to_path(
        &session_file,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: vec!["/tmp/repo".to_string()],
            ..UiSessionFile::default()
        },
    )
    .expect("persist eligible session");
    assert!(should_show_survey_prompt_from_path(
        &session_file,
        SURVEY_ID,
        100
    ));

    persist_survey_prompt_postponed_to_path(&session_file, SURVEY_ID, POSTPONE_SECONDS, 100)
        .expect("persist postponed survey");
    let postponed_json: serde_json::Value =
        serde_json::from_slice(&fs::read(&session_file).expect("read postponed session"))
            .expect("postponed session json parses");
    assert_eq!(
        postponed_json
            .pointer("/survey_prompt/survey_id")
            .and_then(|value| value.as_str()),
        Some(SURVEY_ID)
    );
    assert_eq!(
        postponed_json
            .pointer("/survey_prompt/postponed_until_unix_seconds")
            .and_then(|value| value.as_u64()),
        Some(100 + POSTPONE_SECONDS)
    );
    assert!(
        postponed_json
            .pointer("/survey_prompt/opened_at_unix_seconds")
            .is_none()
    );
    assert!(!should_show_survey_prompt_from_path(
        &session_file,
        SURVEY_ID,
        100 + POSTPONE_SECONDS - 1
    ));
    assert!(should_show_survey_prompt_from_path(
        &session_file,
        SURVEY_ID,
        100 + POSTPONE_SECONDS
    ));
    assert!(should_show_survey_prompt_from_path(
        &session_file,
        NEXT_SURVEY_ID,
        100
    ));

    persist_survey_prompt_opened_to_path(&session_file, SURVEY_ID, 200)
        .expect("persist opened survey");
    let opened_json: serde_json::Value =
        serde_json::from_slice(&fs::read(&session_file).expect("read opened session"))
            .expect("opened session json parses");
    assert_eq!(
        opened_json
            .pointer("/survey_prompt/survey_id")
            .and_then(|value| value.as_str()),
        Some(SURVEY_ID)
    );
    assert_eq!(
        opened_json
            .pointer("/survey_prompt/opened_at_unix_seconds")
            .and_then(|value| value.as_u64()),
        Some(200)
    );
    assert!(
        opened_json
            .pointer("/survey_prompt/postponed_until_unix_seconds")
            .is_none()
    );
    assert!(!should_show_survey_prompt_from_path(
        &session_file,
        SURVEY_ID,
        300
    ));
    assert!(should_show_survey_prompt_from_path(
        &session_file,
        NEXT_SURVEY_ID,
        300
    ));
}

#[test]
fn survey_prompt_persistence_preserves_existing_session_fields() {
    const SURVEY_ID: &str = "gitcomet_user_survey_2026_04";
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let session_file = dir.join("session.json");
    let repo = dir.join("repo");

    persist_to_path(
        &session_file,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: vec![path_storage_key(&repo)],
            active_repo: Some(path_storage_key(&repo)),
            recent_repos: Some(vec![path_storage_key(&repo)]),
            theme_mode: Some("dark".to_string()),
            repo_history_scopes: Some(BTreeMap::from([(
                path_storage_key(&repo),
                HistoryScopeSetting::AllBranches,
            )])),
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_survey_prompt_opened_to_path(&session_file, SURVEY_ID, 123)
        .expect("persist survey opened");

    let file = load_file(&session_file).expect("load session file");
    assert_eq!(file.open_repos, vec![path_storage_key(&repo)]);
    assert_eq!(
        file.active_repo.as_deref(),
        Some(path_storage_key(&repo).as_str())
    );
    assert_eq!(file.theme_mode.as_deref(), Some("dark"));
    assert_eq!(
        file.repo_history_scopes
            .as_ref()
            .and_then(|scopes| scopes.get(&path_storage_key(&repo))),
        Some(&HistoryScopeSetting::AllBranches)
    );
    assert_eq!(
        file.survey_prompt,
        Some(SurveyPromptSession {
            survey_id: SURVEY_ID.to_string(),
            opened_at_unix_seconds: Some(123),
            postponed_until_unix_seconds: None,
        })
    );
}

#[test]
fn persist_from_state_and_load_from_path_round_trip() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    let repo_a = dir.join("repo-a");
    let repo_b = dir.join("repo-b");
    let _ = fs::create_dir_all(&repo_a);
    let _ = fs::create_dir_all(&repo_b);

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
                    workdir: repo_b.clone(),
                },
            ),
        ],
        active_repo: Some(RepoId(2)),
        ..AppState::test_default()
    };

    persist_from_state_to_path(&state, &path).expect("persist succeeds");
    let loaded = load_from_path(&path);
    assert_eq!(loaded.open_repos, vec![repo_a, repo_b.clone()]);
    assert_eq!(loaded.active_repo, Some(repo_b));
}

#[test]
fn snapshot_repos_from_state_dedups_and_filters_inactive_selection() {
    let repo_a = PathBuf::from("/tmp/repo-a");
    let repo_b = PathBuf::from("/tmp/repo-b");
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
        ],
        active_repo: Some(RepoId(999)),
        ..AppState::test_default()
    };

    let snapshot = snapshot_repos_from_state(&state);
    assert_eq!(
        snapshot.open_repos.as_ref(),
        &[path_storage_key_shared(&repo_a)]
    );
    assert_eq!(snapshot.active_repo_index, None);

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
                    workdir: repo_b.clone(),
                },
            ),
        ],
        active_repo: Some(RepoId(2)),
        ..AppState::test_default()
    };
    let snapshot = snapshot_repos_from_state(&state);
    assert_eq!(snapshot.active_repo_index, Some(1));
    assert_eq!(snapshot.open_repos[1].as_ref(), "/tmp/repo-b");
}

#[test]
fn snapshot_repos_from_state_reuses_cached_open_repo_slice_for_same_repo_list() {
    let state = AppState {
        repos: vec![
            RepoState::new_opening(
                RepoId(1),
                RepoSpec {
                    workdir: PathBuf::from("/tmp/repo-a"),
                },
            ),
            RepoState::new_opening(
                RepoId(2),
                RepoSpec {
                    workdir: PathBuf::from("/tmp/repo-b"),
                },
            ),
        ],
        active_repo: Some(RepoId(2)),
        ..AppState::test_default()
    };

    let first = snapshot_repos_from_state(&state);
    let second = snapshot_repos_from_state(&state);

    assert!(Arc::ptr_eq(&first.open_repos, &second.open_repos));
}

#[test]
fn snapshot_excludes_provisional_drop_and_preserves_its_previous_active_tab() {
    clear_session_repos_snapshot_cache();

    let repo_a = PathBuf::from("/tmp/repo-a");
    let repo_b = PathBuf::from("/tmp/repo-b");
    let dropped = PathBuf::from("/tmp/dropped-repo");
    let mut first = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: repo_a.clone(),
        },
    );
    first.last_active_at =
        Some(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1));
    let mut second = RepoState::new_opening(
        RepoId(2),
        RepoSpec {
            workdir: repo_b.clone(),
        },
    );
    second.last_active_at =
        Some(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(2));
    let provisional = RepoState::new_external_drop_opening(
        RepoId(3),
        RepoSpec {
            workdir: dropped.clone(),
        },
        Some(RepoId(1)),
    );
    let mut state = AppState {
        repos: vec![first, second, provisional],
        active_repo: Some(RepoId(3)),
        ..AppState::test_default()
    };

    let pending = snapshot_repos_from_state(&state);
    assert_eq!(
        pending.open_repos.as_ref(),
        &[
            path_storage_key_shared(&repo_a),
            path_storage_key_shared(&repo_b),
        ]
    );
    assert_eq!(pending.active_repo_index, Some(0));

    assert!(state.repos[2].commit_external_drop_open());
    let committed = snapshot_repos_from_state(&state);
    assert_eq!(
        committed.open_repos.as_ref(),
        &[
            path_storage_key_shared(&repo_a),
            path_storage_key_shared(&repo_b),
            path_storage_key_shared(&dropped),
        ]
    );
    assert_eq!(committed.active_repo_index, Some(2));
}

#[test]
fn snapshot_repos_from_state_cache_keeps_dedup_index_for_duplicate_workdirs() {
    let repo_a = PathBuf::from("/tmp/repo-a");
    let mut state = AppState {
        repos: vec![
            RepoState::new_opening(
                RepoId(1),
                RepoSpec {
                    workdir: repo_a.clone(),
                },
            ),
            RepoState::new_opening(RepoId(2), RepoSpec { workdir: repo_a }),
        ],
        active_repo: Some(RepoId(1)),
        ..AppState::test_default()
    };

    let first = snapshot_repos_from_state(&state);
    state.active_repo = Some(RepoId(2));
    let second = snapshot_repos_from_state(&state);

    assert!(Arc::ptr_eq(&first.open_repos, &second.open_repos));
    assert_eq!(second.active_repo_index, Some(0));
}

#[test]
fn snapshot_repos_from_state_preserves_first_seen_order_for_repeated_workdirs() {
    clear_session_repos_snapshot_cache();

    let repo_a = PathBuf::from("/tmp/repo-a");
    let repo_b = PathBuf::from("/tmp/repo-b");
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
                    workdir: repo_b.clone(),
                },
            ),
            RepoState::new_opening(
                RepoId(3),
                RepoSpec {
                    workdir: repo_a.clone(),
                },
            ),
        ],
        active_repo: Some(RepoId(3)),
        ..AppState::test_default()
    };

    let snapshot = snapshot_repos_from_state(&state);
    assert_eq!(
        snapshot.open_repos.as_ref(),
        &[
            path_storage_key_shared(&repo_a),
            path_storage_key_shared(&repo_b)
        ]
    );
    assert_eq!(snapshot.active_repo_index, Some(0));
}

#[test]
fn snapshot_repos_from_state_cache_invalidates_when_repo_order_changes() {
    clear_session_repos_snapshot_cache();

    let repo_a = PathBuf::from("/tmp/repo-a");
    let repo_b = PathBuf::from("/tmp/repo-b");
    let mut state = AppState {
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
                    workdir: repo_b.clone(),
                },
            ),
        ],
        active_repo: Some(RepoId(1)),
        ..AppState::test_default()
    };

    let first = snapshot_repos_from_state(&state);
    state.repos.swap(0, 1);
    let second = snapshot_repos_from_state(&state);

    assert!(
        !Arc::ptr_eq(&first.open_repos, &second.open_repos),
        "reordering repos should invalidate the cached open-repo slice"
    );
    assert_eq!(
        second.open_repos.as_ref(),
        &[
            path_storage_key_shared(&repo_b),
            path_storage_key_shared(&repo_a)
        ]
    );
    assert_eq!(second.active_repo_index, Some(1));
}

#[test]
fn snapshot_repos_from_state_cache_invalidates_when_repo_spec_changes() {
    clear_session_repos_snapshot_cache();

    let repo_a = PathBuf::from("/tmp/repo-a");
    let repo_b = PathBuf::from("/tmp/repo-b");
    let mut state = AppState {
        repos: vec![RepoState::new_opening(
            RepoId(1),
            RepoSpec {
                workdir: repo_a.clone(),
            },
        )],
        active_repo: Some(RepoId(1)),
        ..AppState::test_default()
    };

    let first = snapshot_repos_from_state(&state);
    state.repos[0].set_spec(RepoSpec {
        workdir: repo_b.clone(),
    });
    let second = snapshot_repos_from_state(&state);

    assert!(
        !Arc::ptr_eq(&first.open_repos, &second.open_repos),
        "changing the repo spec should invalidate the cached open-repo slice"
    );
    assert_eq!(
        second.open_repos.as_ref(),
        &[path_storage_key_shared(&repo_b)]
    );
    assert_eq!(second.active_repo_index, Some(0));
}

#[test]
fn load_from_path_migrates_v1_files() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    let repo_a = dir.join("repo-a");
    let repo_b = dir.join("repo-b");
    let _ = fs::create_dir_all(&repo_a);
    let _ = fs::create_dir_all(&repo_b);

    persist_to_path(
        &path,
        &UiSessionFileV1 {
            version: SESSION_FILE_VERSION_V1,
            open_repos: vec![path_storage_key(&repo_a), path_storage_key(&repo_b)],
            active_repo: Some(path_storage_key(&repo_b)),
        },
    )
    .expect("persist succeeds");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.open_repos, vec![repo_a, repo_b.clone()]);
    assert_eq!(loaded.active_repo, Some(repo_b));
    assert!(loaded.recent_repos.is_empty());
    assert_eq!(loaded.window_width, None);
    assert_eq!(loaded.date_time_format, None);
}

#[test]
fn load_from_path_migrates_v2_scaled_dimensions_to_design_units() {
    let cases = [
        (100, 280, 420, 222, 111),
        (125, 350, 525, 278, 139),
        (200, 560, 840, 444, 222),
    ];

    for (percent, sidebar_width, details_width, change_tracking_height, untracked_height) in cases {
        let dir_guard = tempfile::tempdir().expect("create tempdir");
        let dir = dir_guard.path().to_path_buf();
        let path = dir.join("session.json");

        persist_to_path(
            &path,
            &UiSessionFile {
                version: SESSION_FILE_VERSION_V2,
                open_repos: Vec::new(),
                active_repo: None,
                sidebar_width: Some(sidebar_width),
                details_width: Some(details_width),
                ui_scale_percent: Some(percent),
                change_tracking_height: Some(change_tracking_height),
                untracked_height: Some(untracked_height),
                ..UiSessionFile::default()
            },
        )
        .expect("persist succeeds");

        let loaded = load_from_path(&path);
        assert_eq!(loaded.ui_scale_percent, Some(percent));
        assert_eq!(loaded.sidebar_width, Some(280));
        assert_eq!(loaded.details_width, Some(420));
        assert_eq!(loaded.change_tracking_height, Some(222));
        assert_eq!(loaded.untracked_height, Some(111));
    }
}

#[test]
fn load_from_path_migrates_v2_scaled_dimensions_without_saved_zoom_as_100_percent() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: SESSION_FILE_VERSION_V2,
            open_repos: Vec::new(),
            active_repo: None,
            sidebar_width: Some(280),
            details_width: Some(420),
            change_tracking_height: Some(222),
            untracked_height: Some(111),
            ..UiSessionFile::default()
        },
    )
    .expect("persist succeeds");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.sidebar_width, Some(280));
    assert_eq!(loaded.details_width, Some(420));
    assert_eq!(loaded.change_tracking_height, Some(222));
    assert_eq!(loaded.untracked_height, Some(111));
}

#[test]
fn persist_recent_repo_round_trips_dedup_and_reorders() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    let repo_a = dir.join("repo-a");
    let repo_b = dir.join("repo-b");
    let _ = fs::create_dir_all(&repo_a);
    let _ = fs::create_dir_all(&repo_b);

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_recent_repo_to_path(&repo_a, &path).expect("persist first repo");
    persist_recent_repo_to_path(&repo_b, &path).expect("persist second repo");
    persist_recent_repo_to_path(&repo_a, &path).expect("move repo to front");

    // Recents are stored canonicalized so they compare equal to the workdir
    // an open repository carries.
    let canonical = |path: &std::path::Path| {
        gitcomet_core::path_utils::canonicalize_or_original(path.to_path_buf())
    };
    let loaded = load_from_path(&path);
    assert_eq!(
        loaded.recent_repos,
        vec![canonical(&repo_a), canonical(&repo_b)]
    );
}

#[test]
fn history_highlight_commit_chain_round_trips_and_defaults_to_unset() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let session_file = dir.join("session.json");

    // Absent from the file, so the UI applies its own default rather than
    // the setting silently reading as "off".
    assert_eq!(
        load_from_path(&session_file).history_highlight_commit_chain,
        None
    );

    persist_ui_settings_to_path(
        UiSettings {
            history_highlight_commit_chain: Some(false),
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("persist highlight setting");
    assert_eq!(
        load_from_path(&session_file).history_highlight_commit_chain,
        Some(false)
    );

    persist_ui_settings_to_path(
        UiSettings {
            history_highlight_commit_chain: Some(true),
            ..UiSettings::default()
        },
        &session_file,
    )
    .expect("re-enable highlight setting");
    assert_eq!(
        load_from_path(&session_file).history_highlight_commit_chain,
        Some(true)
    );
}

#[test]
fn history_show_graph_gradient_round_trips_and_survives_other_writers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    assert_eq!(load_from_path(&path).history_show_graph_gradient, None);

    for enabled in [false, true] {
        persist_ui_settings_to_path(
            UiSettings {
                history_show_graph_gradient: Some(enabled),
                ..UiSettings::default()
            },
            &path,
        )
        .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(json["history_show_graph_gradient"], enabled);
        persist_ui_settings_to_path(
            UiSettings {
                history_show_graph: Some(true),
                ..UiSettings::default()
            },
            &path,
        )
        .unwrap();
        persist_recent_repo_to_path(dir.path(), &path).unwrap();
        assert_eq!(
            load_from_path(&path).history_show_graph_gradient,
            Some(enabled)
        );
    }
}

#[test]
fn repo_tab_settings_round_trip_and_survive_other_writers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    assert_eq!(load_from_path(&path).show_repo_tab_close_button, None);
    assert_eq!(load_from_path(&path).group_worktree_tabs, None);

    for enabled in [false, true] {
        persist_ui_settings_to_path(
            UiSettings {
                show_repo_tab_close_button: Some(enabled),
                group_worktree_tabs: Some(!enabled),
                ..UiSettings::default()
            },
            &path,
        )
        .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(json["show_repo_tab_close_button"], enabled);
        assert_eq!(json["group_worktree_tabs"], !enabled);
        // A writer that does not own the setting leaves it alone.
        persist_ui_settings_to_path(
            UiSettings {
                show_timezone: Some(true),
                ..UiSettings::default()
            },
            &path,
        )
        .unwrap();
        persist_recent_repo_to_path(dir.path(), &path).unwrap();
        assert_eq!(
            load_from_path(&path).show_repo_tab_close_button,
            Some(enabled)
        );
        assert_eq!(load_from_path(&path).group_worktree_tabs, Some(!enabled));
    }
}

#[test]
fn sidebar_worktree_sort_survives_other_settings_and_can_return_to_git_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    let save = |settings| persist_ui_settings_to_path(settings, &path).unwrap();
    assert_eq!(load_from_path(&path).sidebar_worktree_sort, None);
    for key in ["activity_newest", "git_order"] {
        save(UiSettings {
            sidebar_worktree_sort: Some(key.to_owned()),
            ..Default::default()
        });
        save(UiSettings {
            sidebar_section_order: Some(vec!["section:tags".to_owned()]),
            ..Default::default()
        });
        let json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(json["sidebar_worktree_sort"], key);
        assert_eq!(
            load_from_path(&path).sidebar_worktree_sort.as_deref(),
            Some(key)
        );
    }
}

#[test]
fn sidebar_section_order_round_trips_and_defaults_to_none_saved() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    // No file, and a file written before the setting existed: the default.
    assert!(load_from_path(&path).sidebar_section_order.is_empty());
    fs::write(
        &path,
        format!(r#"{{"version":{CURRENT_SESSION_FILE_VERSION},"open_repos":[]}}"#),
    )
    .unwrap();
    assert!(load_from_path(&path).sidebar_section_order.is_empty());

    let order = vec![
        "section:tags".to_string(),
        "section:extension:com.example.agents/agents".to_string(),
        "section:worktrees".to_string(),
    ];
    persist_ui_settings_to_path(
        UiSettings {
            sidebar_section_order: Some(order.clone()),
            ..UiSettings::default()
        },
        &path,
    )
    .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        json["sidebar_section_order"],
        serde_json::json!([
            "section:tags",
            "section:extension:com.example.agents/agents",
            "section:worktrees"
        ])
    );
    // A writer that does not own the setting leaves it alone.
    persist_ui_settings_to_path(
        UiSettings {
            show_timezone: Some(true),
            ..UiSettings::default()
        },
        &path,
    )
    .unwrap();
    assert_eq!(load_from_path(&path).sidebar_section_order, order);

    // Going back to the default writes the empty order, not "unchanged".
    persist_ui_settings_to_path(
        UiSettings {
            sidebar_section_order: Some(Vec::new()),
            ..UiSettings::default()
        },
        &path,
    )
    .unwrap();
    assert!(load_from_path(&path).sidebar_section_order.is_empty());
}

#[test]
fn sidebar_hidden_sections_round_trip_and_default_to_none_hidden() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    // No file, and a file written before the setting existed: all shown.
    assert!(load_from_path(&path).sidebar_hidden_sections.is_empty());
    fs::write(
        &path,
        format!(r#"{{"version":{CURRENT_SESSION_FILE_VERSION},"open_repos":[]}}"#),
    )
    .unwrap();
    assert!(load_from_path(&path).sidebar_hidden_sections.is_empty());

    let hidden = BTreeSet::from([
        "section:tags".to_string(),
        "section:extension:pro/agents".to_string(),
    ]);
    persist_ui_settings_to_path(
        UiSettings {
            sidebar_hidden_sections: Some(hidden.clone()),
            ..UiSettings::default()
        },
        &path,
    )
    .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        json["sidebar_hidden_sections"],
        serde_json::json!(["section:extension:pro/agents", "section:tags"])
    );
    // A writer that does not own the setting leaves it alone.
    persist_ui_settings_to_path(
        UiSettings {
            show_timezone: Some(true),
            ..UiSettings::default()
        },
        &path,
    )
    .unwrap();
    assert_eq!(load_from_path(&path).sidebar_hidden_sections, hidden);

    // Showing everything again writes the empty set, not "unchanged".
    persist_ui_settings_to_path(
        UiSettings {
            sidebar_hidden_sections: Some(BTreeSet::new()),
            ..UiSettings::default()
        },
        &path,
    )
    .unwrap();
    assert!(load_from_path(&path).sidebar_hidden_sections.is_empty());
}

#[test]
fn history_hidden_refs_round_trip_and_survive_other_writers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    let loaded = load_from_path(&path);
    assert_eq!(loaded.history_hidden_refs_enabled, None);
    assert_eq!(loaded.history_hidden_ref_presets, None);
    assert_eq!(loaded.history_hidden_ref_prefixes, None);

    persist_ui_settings_to_path(
        UiSettings {
            history_hidden_refs_enabled: Some(false),
            history_hidden_ref_presets: Some(BTreeMap::from([("git-notes".into(), false)])),
            history_hidden_ref_prefixes: Some(vec!["refs/review".into()]),
            ..UiSettings::default()
        },
        &path,
    )
    .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(json["history_hidden_refs_enabled"], false);
    assert_eq!(json["history_hidden_ref_presets"]["git-notes"], false);
    assert_eq!(json["history_hidden_ref_prefixes"][0], "refs/review");
    persist_ui_settings_to_path(
        UiSettings {
            history_show_graph: Some(true),
            ..UiSettings::default()
        },
        &path,
    )
    .unwrap();

    let loaded = load_from_path(&path);
    assert_eq!(loaded.history_hidden_refs_enabled, Some(false));
    assert_eq!(
        loaded.history_hidden_ref_presets,
        Some(BTreeMap::from([("git-notes".into(), false)]))
    );
    assert_eq!(
        loaded.history_hidden_ref_prefixes,
        Some(vec!["refs/review".to_string()])
    );
}

#[test]
fn history_hidden_refs_settings_convert_through_the_session() {
    use crate::model::{HiddenRefPrefix, HiddenRefSettings};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    assert_eq!(
        load_from_path(&path).hidden_ref_settings(),
        HiddenRefSettings::default(),
        "nothing saved means the defaults"
    );

    let mut expected = HiddenRefSettings::default();
    expected.enabled = false;
    expected.preset_overrides.insert("t3-code".into(), false);
    expected.add_custom_prefix(HiddenRefPrefix::parse("refs/review").unwrap());
    let mut settings = UiSettings::default();
    settings.set_hidden_ref_settings(&expected);
    let saved = settings.history_hidden_ref_prefixes.as_mut().unwrap();
    saved.push("refs/heads/wip".into());
    saved.push("refs/review/".into());
    persist_ui_settings_to_path(settings, &path).unwrap();

    assert_eq!(
        load_from_path(&path).hidden_ref_settings(),
        expected,
        "a saved prefix that no longer parses, or repeats, is dropped"
    );
}

#[test]
fn remove_recent_repo_drops_matching_entry() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    let repo_a = dir.join("repo-a");
    let repo_b = dir.join("repo-b");
    let _ = fs::create_dir_all(&repo_a);
    let _ = fs::create_dir_all(&repo_b);

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            recent_repos: Some(vec![path_storage_key(&repo_a), path_storage_key(&repo_b)]),
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    remove_recent_repo_to_path(&repo_b, &path).expect("remove invalid recent repo");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.recent_repos, vec![repo_a]);
}

#[test]
fn load_if_changed_rereads_only_a_written_file() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");
    let repo = dir.join("repo");
    let _ = fs::create_dir_all(&repo);
    let mut stamp = None;
    assert!(
        load_from_path_if_changed(&path, &mut stamp).is_none(),
        "no file, nothing to read"
    );

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            recent_repos: Some(vec![path_storage_key(&repo)]),
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");
    let session = load_from_path_if_changed(&path, &mut stamp).expect("a new file is read");
    assert_eq!(session.recent_repos, vec![repo]);
    assert!(
        load_from_path_if_changed(&path, &mut stamp).is_none(),
        "an unchanged file is not read again"
    );

    fs::remove_file(&path).expect("remove session file");
    let session = load_from_path_if_changed(&path, &mut stamp).expect("a removal is read");
    assert!(session.recent_repos.is_empty());
}

#[test]
fn persist_pinned_repo_appends_in_pin_order_and_dedupes() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    let repo_a = dir.join("repo-a");
    let repo_b = dir.join("repo-b");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_pinned_repo_to_path(&repo_a, &path).expect("pin first repo");
    persist_pinned_repo_to_path(&repo_b, &path).expect("pin second repo");
    // Re-pinning keeps the original position rather than moving the repo,
    // unlike the recents, which are an MRU list.
    persist_pinned_repo_to_path(&repo_a, &path).expect("re-pin first repo");

    let loaded = load_from_path(&path);
    assert_eq!(
        loaded.pinned_repos,
        vec![repo_a.clone(), repo_b.clone()],
        "re-pinning must not reorder the pin list"
    );

    remove_pinned_repo_to_path(&repo_b, &path).expect("unpin second repo");
    assert_eq!(load_from_path(&path).pinned_repos, vec![repo_a]);
}

/// The stored keys are written trimmed, but a hand-edited file can pad them.
/// A padded copy is still the same repository, so it must not survive the
/// promotion as a second entry.
#[test]
fn persist_recent_repo_collapses_a_padded_duplicate() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");
    let repo = dir.join("repo-padded");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            recent_repos: Some(vec![
                format!("  {}  ", path_storage_key(&repo)),
                "   ".to_owned(),
            ]),
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_recent_repo_to_path(&repo, &path).expect("record repo as recent");

    assert_eq!(
        load_from_path(&path).recent_repos,
        vec![repo],
        "the padded entry and the blank should both be gone"
    );
}

#[test]
fn pinned_repos_survive_the_recent_repository_cap() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");
    let pinned = dir.join("repo-pinned");

    persist_pinned_repo_to_path(&pinned, &path).expect("pin repo");
    persist_recent_repo_to_path(&pinned, &path).expect("record repo as recent");
    for ix in 0..MAX_RECENT_REPOS {
        persist_recent_repo_to_path(&dir.join(format!("repo-{ix}")), &path)
            .expect("push the pinned repo off the recents tail");
    }

    let loaded = load_from_path(&path);
    assert!(
        !loaded.recent_repos.contains(&pinned),
        "the pinned repository should have fallen off the capped recents list"
    );
    assert_eq!(
        loaded.pinned_repos,
        vec![pinned],
        "pins are a separate, uncapped list, so the repository is still reachable"
    );
}

/// The repository switcher lists and searches every recent repository, so the
/// list keeps 150 of them before the oldest starts falling off.
#[test]
fn recent_repos_keep_the_last_150_repositories() {
    assert_eq!(MAX_RECENT_REPOS, 150);

    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");
    let repos: Vec<PathBuf> = (0..150)
        .map(|ix| dir.join(format!("repo-{ix:03}")))
        .collect();
    for repo in &repos {
        persist_recent_repo_to_path(repo, &path).expect("record repo as recent");
    }

    let newest_first: Vec<PathBuf> = repos.iter().rev().cloned().collect();
    assert_eq!(
        load_from_path(&path).recent_repos,
        newest_first,
        "all 150 repositories are kept, most recent first"
    );

    let newest = dir.join("repo-150");
    persist_recent_repo_to_path(&newest, &path).expect("record one more repo");
    let loaded = load_from_path(&path).recent_repos;
    assert_eq!(loaded.len(), 150);
    assert_eq!(loaded.first(), Some(&newest));
    assert!(
        !loaded.contains(&repos[0]),
        "the 151st repository pushes the oldest off the list"
    );
    assert_eq!(loaded.last(), Some(&repos[1]));
}

/// A UI holding its own copy of the recents has to be able to apply a bump
/// without re-reading the file, and the copy has to still match the file
/// afterwards — including at the cap, where the file drops its tail.
#[test]
fn promote_recent_repo_matches_the_file_at_the_cap() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    // One more repository than the list can hold, so the cap is in play.
    let repos: Vec<PathBuf> = (0..=MAX_RECENT_REPOS)
        .map(|ix| dir.join(format!("repo-{ix}")))
        .collect();
    for repo in &repos {
        persist_recent_repo_to_path(repo, &path).expect("record repo as recent");
    }

    let mut cached = load_from_path(&path).recent_repos;
    assert_eq!(cached.len(), MAX_RECENT_REPOS);

    // The one the cap pushed off comes back to the front, on both sides.
    let evicted = repos[0].clone();
    assert!(!cached.contains(&evicted));
    promote_recent_repo(&mut cached, &evicted);
    persist_recent_repo_to_path(&evicted, &path).expect("re-record the evicted repo");

    assert_eq!(
        cached.len(),
        MAX_RECENT_REPOS,
        "the in-memory list has to honour the same cap the file does"
    );
    assert_eq!(
        cached,
        load_from_path(&path).recent_repos,
        "a promoted cache must match what the next load returns"
    );

    // Re-promoting something already listed moves it without growing the list.
    let already_listed = cached[3].clone();
    promote_recent_repo(&mut cached, &already_listed);
    assert_eq!(cached.len(), MAX_RECENT_REPOS);
    assert_eq!(cached.first(), Some(&already_listed));
    assert_eq!(
        cached
            .iter()
            .filter(|path| **path == already_listed)
            .count(),
        1
    );
}

#[test]
fn persist_ui_settings_round_trips_repo_picker_collapsed_sections() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    assert!(
        load_from_path(&path)
            .repo_picker_collapsed_sections
            .is_empty()
    );

    let collapsed = BTreeSet::from(["open".to_string(), "recently_closed".to_string()]);
    persist_ui_settings_to_path(
        UiSettings {
            repo_picker_collapsed_sections: Some(collapsed.clone()),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist collapsed sections");
    assert_eq!(
        load_from_path(&path).repo_picker_collapsed_sections,
        collapsed
    );

    // An unrelated write must leave the collapse state alone.
    persist_ui_settings_to_path(
        UiSettings {
            repo_picker_sort: Some("name".to_string()),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist unrelated setting");
    assert_eq!(
        load_from_path(&path).repo_picker_collapsed_sections,
        collapsed
    );
}

#[test]
fn remove_recent_repo_drops_entries_written_uncanonicalized() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    let repo = dir.join("repo-a");
    let _ = fs::create_dir_all(&repo);
    let canonical = gitcomet_core::path_utils::canonicalize_or_original(repo.clone());
    // Only meaningful where the temp directory is reached through a symlink
    // (macOS /var -> /private/var); elsewhere the two forms coincide.
    if canonical == repo {
        return;
    }

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            // The uncanonicalized form an older build would have written.
            recent_repos: Some(vec![path_storage_key(&repo)]),
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    remove_recent_repo_to_path(&repo, &path).expect("remove legacy recent repo");

    let loaded = load_from_path(&path);
    assert!(
        loaded.recent_repos.is_empty(),
        "legacy uncanonicalized entry should have been removed, got {:?}",
        loaded.recent_repos
    );
}

/// The mirror of the case above: the caller spells the repository one way
/// and the stored entry spells it another. Matching on the caller's key
/// alone misses it, so removal normalizes the stored side too.
#[test]
fn remove_recent_repo_matches_an_entry_spelled_through_a_symlink() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    let repo = dir.join("repo-a");
    let _ = fs::create_dir_all(&repo);
    let canonical = gitcomet_core::path_utils::canonicalize_or_original(repo.clone());
    // Only meaningful where the temp directory is reached through a symlink
    // (macOS /var -> /private/var); elsewhere the two forms coincide.
    if canonical == repo {
        return;
    }

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            // Stored uncanonicalized, while the caller below passes the
            // canonical form -- so neither of the two keys built from the
            // caller's path matches this string.
            recent_repos: Some(vec![path_storage_key(&repo)]),
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    remove_recent_repo_to_path(&canonical, &path).expect("remove recent repo");

    let loaded = load_from_path(&path);
    assert!(
        loaded.recent_repos.is_empty(),
        "an entry that resolves to the same directory should have been removed, got {:?}",
        loaded.recent_repos
    );
}

/// Storage keys are not paths: a non-UTF-8 workdir is stored hex-encoded
/// behind [`SESSION_PATH_BYTES_PREFIX`], so normalizing an entry has to run
/// it back through [`path_from_storage_key`] first. Reading the encoded key
/// as a literal path makes it look relative, and the entry is skipped.
///
/// Exercised with an encoded key for a *UTF-8* path, which the encoder
/// itself never produces but a hand-edited or older file can hold: APFS
/// rejects the invalid bytes outright, so a genuinely non-UTF-8 directory
/// cannot be created to test against.
#[cfg(unix)]
#[test]
fn remove_recent_repo_normalizes_an_encoded_entry_through_its_decoder() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    let repo = dir.join("repo-a");
    let _ = fs::create_dir_all(&repo);
    let canonical = gitcomet_core::path_utils::canonicalize_or_original(repo.clone());
    // Only meaningful where the two spellings differ (macOS /var -> /private/var):
    // the entry has to need normalizing, not just decoding.
    if canonical == repo {
        return;
    }

    let encoded = format!(
        "{SESSION_PATH_BYTES_PREFIX}{}",
        hex_encode(repo.as_os_str().as_encoded_bytes())
    );
    assert_eq!(
        path_from_storage_key(&encoded),
        repo,
        "the fixture has to decode back to the repository it names"
    );

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            recent_repos: Some(vec![encoded]),
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    remove_recent_repo_to_path(&canonical, &path).expect("remove recent repo");

    let loaded = load_from_path(&path);
    assert!(
        loaded.recent_repos.is_empty(),
        "an encoded entry naming the same directory should have been removed, got {:?}",
        loaded.recent_repos
    );
}

/// Entries a hand-edited file can hold that must never be resolved against
/// the process working directory.
#[test]
fn remove_recent_repo_leaves_relative_entries_alone() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            recent_repos: Some(vec![".".to_string(), "../elsewhere".to_string()]),
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    // `.` resolves to whatever directory the test process happens to be in.
    // Removing some unrelated repository must not take it with it.
    remove_recent_repo_to_path(&dir.join("repo-a"), &path).expect("remove recent repo");

    let loaded = load_from_path(&path);
    assert_eq!(
        loaded.recent_repos.len(),
        2,
        "relative entries must survive an unrelated removal, got {:?}",
        loaded.recent_repos
    );
}

#[test]
fn persist_recent_repo_truncates_to_max_entries_and_skips_blank_values() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");
    let repo_new = dir.join("repo-new");

    let mut recent_repos = vec!["   ".to_string()];
    recent_repos
        .extend((0..MAX_RECENT_REPOS).map(|ix| path_storage_key(&dir.join(format!("repo-{ix}")))));

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            recent_repos: Some(recent_repos),
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_recent_repo_to_path(&repo_new, &path).expect("persist latest repo");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.recent_repos.len(), MAX_RECENT_REPOS);
    assert_eq!(loaded.recent_repos.first(), Some(&repo_new));
    assert_eq!(
        loaded.recent_repos.last(),
        Some(&dir.join(format!("repo-{}", MAX_RECENT_REPOS - 2)))
    );
    assert!(
        !loaded
            .recent_repos
            .contains(&dir.join(format!("repo-{}", MAX_RECENT_REPOS - 1)))
    );
    assert!(
        !loaded
            .recent_repos
            .iter()
            .any(|path| path.as_os_str().is_empty())
    );
}

#[test]
fn load_from_path_filters_blank_and_duplicate_recent_repos() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    let repo_a = dir.join("repo-a");
    let repo_b = dir.join("repo-b");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            recent_repos: Some(vec![
                "   ".to_string(),
                path_storage_key(&repo_a),
                path_storage_key(&repo_a),
                path_storage_key(&repo_b),
                "".to_string(),
            ]),
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.recent_repos, vec![repo_a, repo_b]);
}

#[test]
fn persist_ui_settings_round_trips_repo_sidebar_collapsed_items() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");
    let repo_a = dir.join("repo-a");
    let repo_b = dir.join("repo-b");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    let mut repo_sidebar_collapsed_items = BTreeMap::new();
    repo_sidebar_collapsed_items.insert(
        repo_a.clone(),
        BTreeSet::from([
            "section:branches".to_string(),
            "group:local:feature".to_string(),
        ]),
    );
    repo_sidebar_collapsed_items.insert(
        repo_b.clone(),
        BTreeSet::from(["section:worktrees".to_string()]),
    );

    persist_ui_settings_to_path(
        UiSettings {
            window_width: None,
            window_height: None,
            sidebar_width: None,
            details_width: None,
            repo_sidebar_collapsed_items: Some(repo_sidebar_collapsed_items.clone()),
            theme_mode: None,
            ui_font_family: None,
            editor_font_family: None,
            use_font_ligatures: None,
            date_time_format: None,
            timezone: None,
            show_timezone: None,
            change_tracking_view: None,
            diff_scroll_sync: None,
            change_tracking_height: None,
            untracked_height: None,
            history_show_author: None,
            history_show_date: None,
            history_show_sha: None,
            git_executable_path: None,
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");

    let loaded = load_from_path(&path);
    assert_eq!(
        loaded.repo_sidebar_collapsed_items,
        repo_sidebar_collapsed_items
    );
}

#[test]
fn persist_ui_settings_round_trips_repo_sidebar_pinned_branches() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");
    let repo_a = dir.join("repo-a");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    let mut repo_sidebar_pinned_branches = BTreeMap::new();
    repo_sidebar_pinned_branches.insert(
        repo_a.clone(),
        BTreeSet::from([
            "local:main".to_string(),
            "remote:origin/main".to_string(),
            "group:local:feat/nested".to_string(),
            "group:remote:team/origin:feat".to_string(),
        ]),
    );

    persist_ui_settings_to_path(
        UiSettings {
            repo_sidebar_pinned_branches: Some(repo_sidebar_pinned_branches.clone()),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");

    let loaded = load_from_path(&path);
    assert_eq!(
        loaded.repo_sidebar_pinned_branches,
        repo_sidebar_pinned_branches
    );
}

#[test]
fn persist_ui_settings_round_trips_date_time_format() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_ui_settings_to_path(
        UiSettings {
            window_width: None,
            window_height: None,
            sidebar_width: None,
            details_width: None,
            repo_sidebar_collapsed_items: None,
            theme_mode: None,
            ui_font_family: None,
            editor_font_family: None,
            use_font_ligatures: None,
            date_time_format: Some("ymd_hm_utc".to_string()),
            timezone: None,
            show_timezone: None,
            change_tracking_view: None,
            diff_scroll_sync: None,
            change_tracking_height: None,
            untracked_height: None,
            history_show_author: None,
            history_show_date: None,
            history_show_sha: None,
            git_executable_path: None,
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.date_time_format.as_deref(), Some("ymd_hm_utc"));
}

#[test]
fn persist_ui_settings_round_trips_show_timezone() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_ui_settings_to_path(
        UiSettings {
            window_width: None,
            window_height: None,
            sidebar_width: None,
            details_width: None,
            repo_sidebar_collapsed_items: None,
            theme_mode: None,
            ui_font_family: None,
            editor_font_family: None,
            use_font_ligatures: Some(false),
            date_time_format: None,
            timezone: None,
            show_timezone: Some(false),
            change_tracking_view: None,
            diff_scroll_sync: None,
            change_tracking_height: None,
            untracked_height: None,
            history_show_author: None,
            history_show_date: None,
            history_show_sha: None,
            git_executable_path: None,
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.show_timezone, Some(false));
}

#[test]
fn persist_ui_settings_round_trips_font_ligatures() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_ui_settings_to_path(
        UiSettings {
            window_width: None,
            window_height: None,
            sidebar_width: None,
            details_width: None,
            repo_sidebar_collapsed_items: None,
            theme_mode: None,
            ui_font_family: None,
            editor_font_family: None,
            use_font_ligatures: Some(true),
            date_time_format: None,
            timezone: None,
            show_timezone: None,
            change_tracking_view: None,
            diff_scroll_sync: None,
            change_tracking_height: None,
            untracked_height: None,
            history_show_author: None,
            history_show_date: None,
            history_show_sha: None,
            git_executable_path: None,
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.use_font_ligatures, Some(true));
}

#[test]
fn persist_ui_settings_round_trips_italic_comments_and_keeps_it_when_unset() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");
    assert_eq!(load_from_path(&path).italic_comments, None);

    persist_ui_settings_to_path(
        UiSettings {
            italic_comments: Some(true),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");
    assert_eq!(load_from_path(&path).italic_comments, Some(true));

    persist_ui_settings_to_path(
        UiSettings {
            use_font_ligatures: Some(false),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");
    assert_eq!(load_from_path(&path).italic_comments, Some(true));
}

/// The palette is stored by key as an opaque string: the UI maps a key it
/// does not know to red and green, so a newer build's choice is kept.
#[test]
fn the_diff_palette_round_trips_and_older_or_unknown_values_still_load() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let seed = |palette: Option<serde_json::Value>| {
        let mut file = serde_json::json!({
            "version": CURRENT_SESSION_FILE_VERSION,
            "italic_comments": true,
        });
        if let Some(palette) = palette {
            file["diff_palette"] = palette;
        }
        persist_to_path(&path, &file).expect("seed session file");
        load_from_path(&path)
    };
    assert_eq!(seed(None).diff_palette, None);
    assert_eq!(
        seed(Some("something-newer".into())).diff_palette.as_deref(),
        Some("something-newer")
    );
    let wrong_type = seed(Some(7.into()));
    assert_eq!(wrong_type.diff_palette, None);
    assert_eq!(wrong_type.italic_comments, Some(true));

    for (settings, expected) in [
        (
            UiSettings {
                diff_palette: Some("orange_blue".into()),
                ..UiSettings::default()
            },
            "orange_blue",
        ),
        (
            UiSettings {
                italic_comments: Some(false),
                ..UiSettings::default()
            },
            "orange_blue",
        ),
        (
            UiSettings {
                diff_palette: Some("red_green".into()),
                ..UiSettings::default()
            },
            "red_green",
        ),
    ] {
        persist_ui_settings_to_path(settings, &path).expect("persist ui settings");
        assert_eq!(
            load_from_path(&path).diff_palette.as_deref(),
            Some(expected)
        );
    }
}

#[test]
fn show_marker_map_is_optional_and_survives_unrelated_settings_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    assert_eq!(load_from_path(&path).show_marker_map, None);
    for enabled in [false, true] {
        for settings in [
            UiSettings {
                show_marker_map: Some(enabled),
                ..Default::default()
            },
            UiSettings {
                diff_show_line_numbers: Some(!enabled),
                ..Default::default()
            },
        ] {
            persist_ui_settings_to_path(settings, &path).unwrap();
            assert_eq!(load_from_path(&path).show_marker_map, Some(enabled));
        }
    }
}

#[test]
fn persist_ui_settings_round_trips_change_tracking_view() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_ui_settings_to_path(
        UiSettings {
            window_width: None,
            window_height: None,
            sidebar_width: None,
            details_width: None,
            repo_sidebar_collapsed_items: None,
            theme_mode: None,
            ui_font_family: None,
            editor_font_family: None,
            use_font_ligatures: None,
            date_time_format: None,
            timezone: None,
            show_timezone: None,
            change_tracking_view: Some("split_untracked".to_string()),
            diff_scroll_sync: None,
            change_tracking_height: None,
            untracked_height: None,
            history_show_author: None,
            history_show_date: None,
            history_show_sha: None,
            git_executable_path: None,
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");

    let loaded = load_from_path(&path);
    assert_eq!(
        loaded.change_tracking_view.as_deref(),
        Some("split_untracked")
    );
}

#[test]
fn persist_ui_settings_round_trips_diff_scroll_sync() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_ui_settings_to_path(
        UiSettings {
            window_width: None,
            window_height: None,
            sidebar_width: None,
            details_width: None,
            repo_sidebar_collapsed_items: None,
            theme_mode: None,
            ui_font_family: None,
            editor_font_family: None,
            use_font_ligatures: None,
            date_time_format: None,
            timezone: None,
            show_timezone: None,
            change_tracking_view: None,
            diff_scroll_sync: Some("horizontal".to_string()),
            change_tracking_height: None,
            untracked_height: None,
            history_show_author: None,
            history_show_date: None,
            history_show_sha: None,
            git_executable_path: None,
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.diff_scroll_sync.as_deref(), Some("horizontal"));
}

#[test]
fn persist_ui_settings_round_trips_the_diff_stream_toggle() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_ui_settings_to_path(
        UiSettings {
            diff_stream: Some(true),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");

    assert_eq!(load_from_path(&path).diff_stream, Some(true));
}

#[test]
fn persist_ui_settings_round_trips_diff_content_mode() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_ui_settings_to_path(
        UiSettings {
            window_width: None,
            window_height: None,
            sidebar_width: None,
            details_width: None,
            repo_sidebar_collapsed_items: None,
            theme_mode: None,
            ui_font_family: None,
            editor_font_family: None,
            use_font_ligatures: None,
            date_time_format: None,
            timezone: None,
            show_timezone: None,
            change_tracking_view: None,
            diff_scroll_sync: None,
            diff_content_mode: Some("changed_lines_only".to_string()),
            change_tracking_height: None,
            untracked_height: None,
            history_show_author: None,
            history_show_date: None,
            history_show_sha: None,
            git_executable_path: None,
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");

    let loaded = load_from_path(&path);
    assert_eq!(
        loaded.diff_content_mode.as_deref(),
        Some("changed_lines_only")
    );
}

#[test]
fn persist_ui_settings_round_trips_diff_engine_and_whitespace_mode() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_ui_settings_to_path(
        UiSettings {
            window_width: None,
            window_height: None,
            sidebar_width: None,
            details_width: None,
            repo_sidebar_collapsed_items: None,
            theme_mode: None,
            ui_font_family: None,
            editor_font_family: None,
            use_font_ligatures: None,
            date_time_format: None,
            timezone: None,
            show_timezone: None,
            change_tracking_view: None,
            diff_scroll_sync: None,
            diff_content_mode: None,
            diff_whitespace_mode: Some("ignore".to_string()),
            diff_case_mode: Some("ignore".to_string()),
            diff_engine: Some("difftastic".to_string()),
            change_tracking_height: None,
            untracked_height: None,
            history_show_author: None,
            history_show_date: None,
            history_show_sha: None,
            git_executable_path: None,
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.diff_whitespace_mode.as_deref(), Some("ignore"));
    assert_eq!(loaded.diff_case_mode.as_deref(), Some("ignore"));
    assert_eq!(loaded.diff_engine.as_deref(), Some("difftastic"));
}

#[test]
fn persist_ui_settings_round_trips_diff_render_settings() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_ui_settings_to_path(
        UiSettings {
            diff_reveal_whitespace_chars: Some(true),
            diff_word_wrap: Some(true),
            diff_lens: Some(true),
            diff_show_line_numbers: Some(false),
            mergetool_show_line_numbers: Some(false),
            mergetool_view_three_way: Some(false),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.diff_reveal_whitespace_chars, Some(true));
    assert_eq!(loaded.diff_word_wrap, Some(true));
    assert_eq!(loaded.diff_lens, Some(true));
    assert_eq!(loaded.diff_show_line_numbers, Some(false));
    assert_eq!(loaded.mergetool_show_line_numbers, Some(false));
    assert_eq!(loaded.mergetool_view_three_way, Some(false));
}

#[test]
fn persist_ui_settings_round_trips_auto_save_file_edits() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("session.json");

    // Absent from the file means "not chosen yet", which the UI reads as off.
    assert_eq!(load_from_path(&path).auto_save_file_edits, None);

    persist_ui_settings_to_path(
        UiSettings {
            auto_save_file_edits: Some(true),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");
    assert_eq!(load_from_path(&path).auto_save_file_edits, Some(true));

    // A later write that says nothing about the toggle must not clear it.
    persist_ui_settings_to_path(
        UiSettings {
            diff_word_wrap: Some(true),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist unrelated ui settings");
    assert_eq!(load_from_path(&path).auto_save_file_edits, Some(true));

    persist_ui_settings_to_path(
        UiSettings {
            auto_save_file_edits: Some(false),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");
    assert_eq!(load_from_path(&path).auto_save_file_edits, Some(false));
}

#[test]
fn commit_message_limits_survive_changes_to_auto_wrap() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    for settings in [
        UiSettings {
            commit_summary_warning: Some(60),
            commit_line_limit: Some(90),
            ..Default::default()
        },
        UiSettings {
            commit_message_auto_wrap: Some(false),
            ..Default::default()
        },
    ] {
        persist_ui_settings_to_path(settings, &path).unwrap();
    }
    let session = load_from_path(&path);
    assert_eq!(session.commit_summary_warning, Some(60));
    assert_eq!(session.commit_line_limit, Some(90));
    assert_eq!(session.commit_message_auto_wrap, Some(false));
}

#[test]
fn persist_ui_settings_round_trips_commit_message_auto_wrap() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    assert_eq!(load_from_path(&path).commit_message_auto_wrap, None);

    let persist = |value: Option<bool>| {
        persist_ui_settings_to_path(
            UiSettings {
                commit_message_auto_wrap: value,
                ..UiSettings::default()
            },
            &path,
        )
        .expect("persist");
    };
    persist(Some(false));
    assert_eq!(load_from_path(&path).commit_message_auto_wrap, Some(false));
    // A write that says nothing about the toggle keeps it.
    persist(None);
    assert_eq!(load_from_path(&path).commit_message_auto_wrap, Some(false));
    persist(Some(true));
    assert_eq!(load_from_path(&path).commit_message_auto_wrap, Some(true));
}

#[test]
fn persist_ui_settings_round_trips_open_next_file_after_last_change() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("session.json");
    assert_eq!(load_from_path(&path).open_next_file_after_last_change, None);

    let persist = |value: Option<bool>| {
        persist_ui_settings_to_path(
            UiSettings {
                open_next_file_after_last_change: value,
                ..UiSettings::default()
            },
            &path,
        )
        .expect("persist ui settings");
    };
    persist(Some(false));
    assert_eq!(
        load_from_path(&path).open_next_file_after_last_change,
        Some(false)
    );
    // A write that says nothing about the toggle keeps it.
    persist(None);
    assert_eq!(
        load_from_path(&path).open_next_file_after_last_change,
        Some(false)
    );
    persist(Some(true));
    assert_eq!(
        load_from_path(&path).open_next_file_after_last_change,
        Some(true)
    );
}

#[test]
fn persist_ui_settings_round_trips_security_preferences() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("session.json");

    persist_ui_settings_to_path(
        UiSettings {
            remote_markdown_image_policy: Some("ask".to_string()),
            allowed_remote_protocols: Some(
                ["https", "ssh", "http"]
                    .into_iter()
                    .map(str::to_string)
                    .collect(),
            ),
            check_for_updates_on_startup: Some(false),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist security preferences");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.remote_markdown_image_policy.as_deref(), Some("ask"));
    assert_eq!(
        loaded.allowed_remote_protocols,
        Some(
            ["http", "https", "ssh"]
                .into_iter()
                .map(str::to_string)
                .collect()
        )
    );
    assert_eq!(loaded.check_for_updates_on_startup, Some(false));
}

#[test]
fn persist_ui_settings_round_trips_change_tracking_heights() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_ui_settings_to_path(
        UiSettings {
            window_width: None,
            window_height: None,
            sidebar_width: None,
            details_width: None,
            repo_sidebar_collapsed_items: None,
            theme_mode: None,
            ui_font_family: None,
            editor_font_family: None,
            use_font_ligatures: None,
            date_time_format: None,
            timezone: None,
            show_timezone: None,
            change_tracking_view: None,
            diff_scroll_sync: None,
            change_tracking_height: Some(222),
            untracked_height: Some(111),
            history_show_author: None,
            history_show_date: None,
            history_show_sha: None,
            git_executable_path: None,
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.change_tracking_height, Some(222));
    assert_eq!(loaded.untracked_height, Some(111));
}

#[test]
fn persist_ui_settings_round_trips_theme_mode() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_ui_settings_to_path(
        UiSettings {
            window_width: None,
            window_height: None,
            sidebar_width: None,
            details_width: None,
            repo_sidebar_collapsed_items: None,
            theme_mode: Some("dark".to_string()),
            ui_font_family: None,
            editor_font_family: None,
            use_font_ligatures: None,
            date_time_format: None,
            timezone: None,
            show_timezone: None,
            change_tracking_view: None,
            diff_scroll_sync: None,
            change_tracking_height: None,
            untracked_height: None,
            history_show_author: None,
            history_show_date: None,
            history_show_sha: None,
            git_executable_path: None,
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.theme_mode.as_deref(), Some("dark"));
}

#[test]
fn persist_ui_settings_round_trips_terminal_preferences() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_ui_settings_to_path(
        UiSettings {
            terminal_external_mode: Some("custom_program".to_string()),
            terminal_external_program: Some("wezterm".to_string()),
            terminal_external_args: Some(vec![
                "start".to_string(),
                "--cwd".to_string(),
                "{cwd}".to_string(),
            ]),
            terminal_action_bar_target: Some("external".to_string()),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");

    let loaded = load_from_path(&path);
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
}

#[test]
fn persist_ui_settings_round_trips_ui_scale_percent() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_ui_settings_to_path(
        UiSettings {
            ui_scale_percent: Some(125),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.ui_scale_percent, Some(125));
}

#[test]
fn persist_ui_settings_round_trips_empty_custom_git_executable_path() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_ui_settings_to_path(
        UiSettings {
            window_width: None,
            window_height: None,
            sidebar_width: None,
            details_width: None,
            repo_sidebar_collapsed_items: None,
            theme_mode: None,
            ui_font_family: None,
            editor_font_family: None,
            use_font_ligatures: None,
            date_time_format: None,
            timezone: None,
            show_timezone: None,
            change_tracking_view: None,
            diff_scroll_sync: None,
            change_tracking_height: None,
            untracked_height: None,
            history_show_author: None,
            history_show_date: None,
            history_show_sha: None,
            git_executable_path: Some(Some(PathBuf::new())),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.git_executable_path, Some(PathBuf::new()));
}

#[test]
fn a_session_with_retired_options_still_loads_and_saves() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("session.json");
    let previous = serde_json::json!({
        "version": CURRENT_SESSION_FILE_VERSION,
        "theme_mode": "dark",
        "commit_push_after_enabled": true,
        "diff_layout_mode": "exact",
        "diff_case_mode": "ignore",
    });
    fs::write(&path, previous.to_string()).unwrap();
    assert_eq!(load_from_path(&path).theme_mode.as_deref(), Some("dark"));

    persist_ui_settings_to_path(
        UiSettings {
            theme_mode: Some("light".into()),
            ..UiSettings::default()
        },
        &path,
    )
    .unwrap();

    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["theme_mode"], "light");
    assert_eq!(saved["diff_case_mode"], "ignore");
    assert!(saved.get("commit_push_after_enabled").is_none());
    assert!(saved.get("diff_layout_mode").is_none());
}

#[test]
fn persist_ui_settings_round_trips_git_activity_auto_open() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");
    assert_eq!(load_from_path(&path).git_activity_auto_open, None);

    for mode in [
        GitActivityAutoOpen::OnFailure,
        GitActivityAutoOpen::Never,
        GitActivityAutoOpen::OnStart,
    ] {
        persist_ui_settings_to_path(
            UiSettings {
                git_activity_auto_open: Some(mode),
                ..UiSettings::default()
            },
            &path,
        )
        .expect("persist Git activity setting");
        assert_eq!(load_from_path(&path).git_activity_auto_open, Some(mode));
    }

    persist_ui_settings_to_path(UiSettings::default(), &path).expect("persist other settings");
    assert_eq!(
        load_from_path(&path).git_activity_auto_open,
        Some(GitActivityAutoOpen::OnStart)
    );
    let stored: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("read session"))
            .expect("parse session");
    assert_eq!(stored["git_activity_auto_open"], "on_start");
}

#[test]
fn persist_ui_settings_round_trips_recommend_repo_maintenance() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("session.json");
    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");
    assert_eq!(load_from_path(&path).recommend_repo_maintenance, None);

    persist_ui_settings_to_path(
        UiSettings {
            recommend_repo_maintenance: Some(false),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist maintenance setting");

    assert_eq!(
        load_from_path(&path).recommend_repo_maintenance,
        Some(false)
    );
}

#[test]
fn persist_ui_settings_round_trips_follow_submodule_pointers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("session.json");
    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");
    assert_eq!(load_from_path(&path).follow_submodule_pointers, None);

    persist_ui_settings_to_path(
        UiSettings {
            follow_submodule_pointers: Some(false),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist submodule setting");

    assert_eq!(load_from_path(&path).follow_submodule_pointers, Some(false));
}

#[test]
fn persist_ui_settings_round_trips_fetch_prune_deleted_remote_branches() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_ui_settings_to_path(
        UiSettings {
            fetch_prune_deleted_remote_branches: Some(false),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist remote pruning setting");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.fetch_prune_deleted_remote_branches, Some(false));
}

#[test]
fn persist_ui_settings_round_trips_pull_fetch_all_branches() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");
    assert_eq!(load_from_path(&path).pull_fetch_all_branches, None);

    persist_ui_settings_to_path(
        UiSettings {
            pull_fetch_all_branches: Some(true),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist pull fetch setting");
    assert_eq!(load_from_path(&path).pull_fetch_all_branches, Some(true));

    persist_ui_settings_to_path(UiSettings::default(), &path).expect("persist other settings");
    assert_eq!(load_from_path(&path).pull_fetch_all_branches, Some(true));
}

#[test]
fn automatic_fetch_settings_survive_other_preference_writers() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");
    persist_ui_settings_to_path(
        UiSettings {
            auto_fetch_enabled: Some(true),
            auto_fetch_interval_minutes: AutoFetchInterval::new(45),
            ..Default::default()
        },
        &path,
    )
    .expect("persist automatic fetch settings");
    persist_ui_settings_to_path(
        UiSettings {
            fetch_prune_deleted_remote_branches: Some(false),
            theme_mode: Some("light".into()),
            ..Default::default()
        },
        &path,
    )
    .expect("persist unrelated settings");
    let loaded = load_from_path(&path);
    assert_eq!(loaded.auto_fetch_enabled, Some(true));
    assert_eq!(
        loaded
            .auto_fetch_interval_minutes
            .map(AutoFetchInterval::minutes),
        Some(45)
    );
    let stored: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).expect("read saved session"))
            .expect("parse session");
    assert_eq!(stored["auto_fetch_enabled"], true);
    assert_eq!(stored["auto_fetch_interval_minutes"], 45);
    persist_ui_settings_to_path(
        UiSettings {
            auto_fetch_enabled: Some(false),
            ..Default::default()
        },
        &path,
    )
    .expect("disable automatic fetching");
    assert_eq!(
        load_from_path(&path)
            .auto_fetch_interval_minutes
            .map(AutoFetchInterval::minutes),
        Some(45)
    );
}

#[test]
fn malformed_automatic_fetch_intervals_do_not_discard_the_session() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");
    for invalid in [
        serde_json::json!(0),
        serde_json::json!(1441),
        serde_json::json!(-1),
        serde_json::json!(1.5),
        serde_json::json!("5"),
    ] {
        let stored = serde_json::json!({
            "version": CURRENT_SESSION_FILE_VERSION,
            "auto_fetch_enabled": true,
            "auto_fetch_interval_minutes": invalid,
            "fetch_prune_deleted_remote_branches": false,
            "theme_mode": "light"
        });
        fs::write(&path, serde_json::to_vec(&stored).expect("encode fixture"))
            .expect("write session fixture");
        let loaded = load_from_path(&path);
        assert_eq!(loaded.auto_fetch_enabled, Some(true));
        assert_eq!(loaded.auto_fetch_interval_minutes, None);
        assert_eq!(loaded.fetch_prune_deleted_remote_branches, Some(false));
        assert_eq!(loaded.theme_mode.as_deref(), Some("light"));
    }
}

#[test]
fn v3_repo_prune_preferences_migrate_to_a_conservative_global_preference() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");
    let legacy_session = serde_json::json!({
        "version": SESSION_FILE_VERSION_V3,
        "open_repos": [],
        "active_repo": null,
        "repo_fetch_prune_deleted_remote_tracking_branches": {
            "/repos/pruning-enabled": true,
            "/repos/pruning-disabled": false
        }
    });
    fs::write(
        &path,
        serde_json::to_vec(&legacy_session).expect("serialize legacy session"),
    )
    .expect("write legacy session");

    let loaded = load_from_path(&path);
    assert_eq!(
        loaded.fetch_prune_deleted_remote_branches,
        Some(false),
        "one saved opt-out must keep pruning disabled after the setting becomes global"
    );

    persist_ui_settings_to_path(
        UiSettings {
            sidebar_collapsed: Some(true),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist an unrelated UI setting");

    let persisted: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).expect("read migrated session"))
            .expect("parse migrated session");
    assert_eq!(
        persisted
            .get("fetch_prune_deleted_remote_branches")
            .and_then(serde_json::Value::as_bool),
        Some(false),
        "the migrated global choice must survive the next session save"
    );
}

#[test]
fn persist_repo_history_scope_round_trips() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let session_path = dir.join("session.json");

    let repo_a = dir.join("repo-a");
    let _ = fs::create_dir_all(&repo_a);

    persist_to_path(
        &session_path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            open_repos: Vec::new(),
            active_repo: None,
            ..UiSessionFile::default()
        },
    )
    .expect("seed session file");

    persist_repo_history_scope_to_path(&repo_a, LogScope::AllBranches, &session_path)
        .expect("persist repo history scope");

    let loaded = load_repo_history_scope_from_path(&repo_a, &session_path);
    assert_eq!(loaded, Some(LogScope::AllBranches));
}

#[test]
fn persist_repo_history_scope_skips_rewriting_unchanged_value() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let session_path = dir.join("session.json");
    let repo_a = dir.join("repo-a");
    let _ = fs::create_dir_all(&repo_a);

    persist_repo_history_scope_to_path(&repo_a, LogScope::AllBranches, &session_path)
        .expect("persist repo history scope");

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;

        let metadata_before = fs::metadata(&session_path).expect("session metadata before");
        let inode_before = metadata_before.ino();

        persist_repo_history_scope_to_path(&repo_a, LogScope::AllBranches, &session_path)
            .expect("persist unchanged repo history scope");

        let metadata_after = fs::metadata(&session_path).expect("session metadata after");
        assert_eq!(
            metadata_after.ino(),
            inode_before,
            "unchanged history scope should not rewrite the session file"
        );
    }

    #[cfg(not(unix))]
    {
        let contents_before = fs::read(&session_path).expect("session bytes before");

        persist_repo_history_scope_to_path(&repo_a, LogScope::AllBranches, &session_path)
            .expect("persist unchanged repo history scope");

        let contents_after = fs::read(&session_path).expect("session bytes after");
        assert_eq!(
            contents_after, contents_before,
            "unchanged history scope should not rewrite the session file"
        );
    }
}

#[test]
fn persist_ui_settings_round_trips_window_controls_mode() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let path = dir.join("session.json");

    persist_ui_settings_to_path(
        UiSettings {
            window_controls_mode: Some("hide".to_string()),
            browser_open_target: Some("new_window".to_string()),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist window controls mode");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.window_controls_mode.as_deref(), Some("hide"));
    assert_eq!(loaded.browser_open_target.as_deref(), Some("new_window"));
}

#[test]
fn windows_renderer_fallback_survives_other_settings_and_workspace_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    persist_ui_settings_to_path(
        UiSettings {
            windows_renderer: Some("auto".into()),
            theme_mode: Some("dark".into()),
            ..Default::default()
        },
        &path,
    )
    .unwrap();
    persist_ui_settings_to_path(
        UiSettings {
            windows_renderer: Some("dx11".into()),
            ..Default::default()
        },
        &path,
    )
    .unwrap();
    persist_ui_settings_to_path(
        UiSettings {
            ui_scale_percent: Some(150),
            ..Default::default()
        },
        &path,
    )
    .unwrap();
    persist_workspaces_to_path(&[Workspace::new(vec![dir.path().to_path_buf()])], &path).unwrap();
    let loaded = load_from_path(&path);
    assert_eq!(loaded.workspaces.len(), 1);
    assert_eq!(loaded.windows_renderer.as_deref(), Some("dx11"));
    assert_eq!(loaded.theme_mode.as_deref(), Some("dark"));
    assert_eq!(loaded.ui_scale_percent, Some(150));
    persist_ui_settings_to_path(
        UiSettings {
            windows_renderer: Some("auto".into()),
            ..Default::default()
        },
        &path,
    )
    .unwrap();
    assert_eq!(
        load_from_path(&path).windows_renderer.as_deref(),
        Some("auto")
    );
}

#[test]
fn windows_renderer_update_preserves_extension_namespaces_and_reports_io_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    persist_extension_namespace_to_path(
        "example",
        Some(serde_json::json!({"draft":"keep"})),
        &path,
    )
    .unwrap();
    persist_ui_settings_to_path(
        UiSettings {
            windows_renderer: Some("dx11".into()),
            ..Default::default()
        },
        &path,
    )
    .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(json["extensions"]["example"]["draft"], "keep");
    assert!(
        persist_ui_settings_to_path(
            UiSettings {
                windows_renderer: Some("dx11".into()),
                ..Default::default()
            },
            dir.path()
        )
        .is_err()
    );
}

#[test]
fn saved_workspace_automatic_name_uses_the_first_repository_and_count() {
    let mut workspace = Workspace::new(vec![
        PathBuf::from("/work/alpha"),
        PathBuf::from("/work/beta"),
        PathBuf::from("/work/gamma"),
    ]);
    assert_eq!(workspace.display_name(), "alpha +2");

    // Switching tabs must not rename the workspace: the name sets the width
    // of its title-bar chip, and the repository tabs sit beside it.
    workspace.active_repository = Some(PathBuf::from("/work/beta"));
    assert_eq!(workspace.display_name(), "alpha +2");

    workspace.custom_name = Some("  Client work  ".to_string());
    assert_eq!(workspace.display_name(), "Client work");
}

#[test]
fn v3_open_repositories_migrate_to_one_restorable_workspace() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    persist_to_path(
        &path,
        &UiSessionFile {
            version: SESSION_FILE_VERSION_V3,
            open_repos: vec!["/work/alpha".to_string(), "/work/beta".to_string()],
            active_repo: Some("/work/beta".to_string()),
            sidebar_width: Some(280),
            details_width: Some(360),
            sidebar_collapsed: Some(true),
            change_tracking_height: Some(180),
            ..UiSessionFile::default()
        },
    )
    .expect("seed v3 session");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.workspaces.len(), 1);
    let group = &loaded.workspaces[0];
    assert_eq!(group.id, LEGACY_WORKSPACE_ID);
    assert_eq!(
        group.repositories,
        vec![PathBuf::from("/work/alpha"), PathBuf::from("/work/beta")]
    );
    assert_eq!(group.active_repository, Some(PathBuf::from("/work/beta")));
    assert!(group.restore_on_launch);
    assert_eq!(group.layout.sidebar_width, Some(280));
    assert_eq!(group.layout.details_width, Some(360));
    assert!(group.layout.sidebar_collapsed);
    assert_eq!(group.layout.change_tracking_height, Some(180));
}

#[test]
fn legacy_fetch_prune_and_workspaces_migrate_together() {
    for version in [SESSION_FILE_VERSION_V2, SESSION_FILE_VERSION_V3] {
        let dir_guard = tempfile::tempdir().expect("create tempdir");
        let path = dir_guard.path().join("session.json");
        persist_to_path(
            &path,
            &serde_json::json!({
                "version": version,
                "open_repos": ["/work/alpha", "/work/beta"],
                "active_repo": "/work/beta",
                "ui_density": "comfortable",
                "repo_fetch_prune_deleted_remote_tracking_branches": {
                    "/work/alpha": true,
                    "/work/beta": false
                }
            }),
        )
        .expect("seed legacy session");

        let loaded = load_from_path(&path);
        assert_eq!(loaded.workspaces.len(), 1);
        assert_eq!(loaded.workspaces[0].id, LEGACY_WORKSPACE_ID);
        assert_eq!(loaded.active_repo, Some(PathBuf::from("/work/beta")));
        assert_eq!(loaded.fetch_prune_deleted_remote_branches, Some(false));
        assert_eq!(loaded.ui_density.as_deref(), Some("comfortable"));

        persist_workspaces_to_path(&loaded.workspaces, &path).expect("persist v4 session");
        assert_eq!(load_from_path(&path), loaded);
    }
}

#[test]
fn multiple_workspaces_round_trip_without_last_writer_loss() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let mut group_a = Workspace::new(vec![PathBuf::from("/work/a"), PathBuf::from("/work/b")]);
    group_a.id = WorkspaceId::from_u128(10);
    group_a.custom_name = Some("  Backend  ".to_string());
    group_a.color = Some(WorkspaceColor::Blue);
    group_a.last_activation_order = 7;
    group_a.layout.sidebar_width = Some(260);
    group_a.placement.normal_frame = Some(SavedWindowFrame {
        x: 20,
        y: 30,
        width: 1200,
        height: 800,
    });

    let mut group_b = Workspace::new(vec![PathBuf::from("/work/c")]);
    group_b.id = WorkspaceId::from_u128(11);
    group_b.restore_on_launch = false;
    group_b.last_activation_order = 9;

    persist_workspaces_to_path(&[group_a.clone(), group_b.clone()], &path).expect("persist groups");
    let loaded = load_from_path(&path);

    assert_eq!(loaded.workspaces.len(), 2);
    assert_eq!(loaded.workspaces[0].custom_name.as_deref(), Some("Backend"));
    assert_eq!(loaded.workspaces[0].color, Some(WorkspaceColor::Blue));
    assert_eq!(loaded.workspaces[0].placement, group_a.placement);
    assert_eq!(loaded.workspaces[1], group_b);
    assert_eq!(loaded.open_repos, group_a.repositories);

    persist_ui_settings_to_path(
        UiSettings {
            theme_mode: Some("dark".to_string()),
            ui_density: Some("comfortable".to_string()),
            ui_font_size_px: Some(18),
            editor_font_size_px: Some(15),
            markdown_preview_font_size_px: Some(22),
            window_controls_mode: Some("hide".to_string()),
            browser_open_target: Some("new_window".to_string()),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist unrelated global preference");
    assert_eq!(load_from_path(&path).workspaces, loaded.workspaces);

    persist_repos_snapshot_to_path(
        &SessionReposSnapshot {
            open_repos: Arc::from([Arc::<str>::from("/work/legacy-writer")]),
            active_repo_index: None,
        },
        &path,
    )
    .expect("persist legacy repository projection");
    assert_eq!(load_from_path(&path).workspaces, loaded.workspaces);

    persist_workspaces_to_path(&loaded.workspaces, &path).expect("persist groups again");
    let loaded = load_from_path(&path);
    assert_eq!(loaded.ui_density.as_deref(), Some("comfortable"));
    assert_eq!(loaded.ui_font_size_px, Some(18));
    assert_eq!(loaded.editor_font_size_px, Some(15));
    assert_eq!(loaded.markdown_preview_font_size_px, Some(22));
    assert_eq!(loaded.window_controls_mode.as_deref(), Some("hide"));
    assert_eq!(loaded.browser_open_target.as_deref(), Some("new_window"));
}

#[test]
fn overlapping_workspaces_preserve_independent_membership_and_active_repositories() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let shared = PathBuf::from("/work/shared");
    let other = PathBuf::from("/work/other");
    let mut first = Workspace::new(vec![shared.clone(), other.clone()]);
    first.active_repository = Some(shared.clone());
    first.layout.sidebar_width = Some(240);
    let mut second = Workspace::new(vec![other.clone(), shared.clone()]);
    second.active_repository = Some(other.clone());
    second.layout.sidebar_width = Some(360);

    persist_workspaces_to_path(&[first.clone(), second.clone()], &path).unwrap();
    assert_eq!(
        load_from_path(&path).workspaces,
        vec![first.clone(), second.clone()]
    );

    first.repositories = vec![other.clone()];
    first.active_repository = Some(other);
    persist_workspaces_to_path(&[first.clone(), second.clone()], &path).unwrap();
    assert_eq!(load_from_path(&path).workspaces, vec![first, second]);
}

#[test]
fn closed_groups_remain_saved_but_do_not_project_as_open_repositories() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let mut group = Workspace::new(vec![PathBuf::from("/work/closed")]);
    group.restore_on_launch = false;
    persist_workspaces_to_path(&[group.clone()], &path).expect("persist closed group");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.workspaces, vec![group]);
    assert!(loaded.open_repos.is_empty());
    assert!(loaded.active_repo.is_none());
}

/// A session written by a newer build, or one that is not JSON, loads as
/// empty, and the next write used to replace it outright: every open
/// repository, workspace and setting in it was gone, with no copy.
#[test]
fn first_write_over_an_unreadable_session_keeps_a_backup() {
    for (name, contents, suffix) in [
        (
            "session-newer-version",
            r#"{"version":7,"open_repos":["/work/newer"],"active_repo":"/work/newer"}"#,
            ".v7.bak",
        ),
        ("session-not-json", "{not json", ".unreadable.bak"),
    ] {
        let dir_guard = tempfile::tempdir().expect("create tempdir");
        let path = dir_guard.path().join("session.json");
        fs::write(&path, contents).expect("seed session");
        assert!(
            load_from_path(&path).open_repos.is_empty(),
            "{name} is unreadable here"
        );

        let group = Workspace::new(vec![PathBuf::from("/work/replacement")]);
        persist_workspaces_to_path(&[group], &path).expect("persist workspaces");

        let mut backup_name = path.as_os_str().to_os_string();
        backup_name.push(suffix);
        assert_eq!(
            fs::read_to_string(PathBuf::from(backup_name)).expect("read backup"),
            contents,
            "{name}"
        );
    }
}

/// A session file that exists but cannot be read (left root-owned by a `sudo`
/// run, or a transient NFS error) read as absent, so the next write replaced
/// it with an empty session and no backup.
#[cfg(unix)]
#[test]
fn a_session_file_that_cannot_be_read_is_never_replaced() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let contents = r#"{"version":6,"open_repos":["/work/kept"]}"#;
    fs::write(&path, contents).expect("seed session");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).expect("make unreadable");
    if fs::read(&path).is_ok() {
        // Root reads it regardless; nothing to prove there.
        return;
    }

    let group = Workspace::new(vec![PathBuf::from("/work/replacement")]);
    let result = persist_workspaces_to_path(&[group], &path);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("make readable");

    assert!(
        result.is_err(),
        "the write must not replace an unreadable file"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), contents);
}

/// One value this build cannot parse (a newer build's setting variant, say)
/// used to make the whole session unreadable, so the next write dropped every
/// repository and setting. Each field now resets on its own; a field added
/// without that fails here.
#[test]
fn a_value_this_build_cannot_parse_resets_only_that_value() {
    let fields = serde_json::to_value(UiSessionFile::default()).expect("serialize session");
    let serde_json::Value::Object(fields) = fields else {
        panic!("a session serializes as an object");
    };
    for key in fields.keys() {
        if matches!(key.as_str(), "version" | "open_repos") {
            continue;
        }
        let dir_guard = tempfile::tempdir().expect("create tempdir");
        let path = dir_guard.path().join("session.json");
        let contents = serde_json::json!({
            "version": CURRENT_SESSION_FILE_VERSION,
            "open_repos": ["/work/kept"],
            key.as_str(): [{"from": "a newer build"}],
        });
        fs::write(&path, contents.to_string()).expect("seed session");

        assert_eq!(
            load_from_path(&path).open_repos,
            vec![PathBuf::from("/work/kept")],
            "{key}"
        );
    }
}

#[test]
fn first_current_write_preserves_one_v3_backup() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    persist_to_path(
        &path,
        &UiSessionFile {
            version: SESSION_FILE_VERSION_V3,
            open_repos: vec!["/work/legacy".to_string()],
            active_repo: Some("/work/legacy".to_string()),
            ..UiSessionFile::default()
        },
    )
    .expect("seed v3 session");
    let original = fs::read(&path).expect("read v3 session");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))
            .expect("simulate a legacy session with public permissions");
    }

    let group = Workspace::new(vec![PathBuf::from("/work/legacy")]);
    persist_workspaces_to_path(&[group], &path).expect("persist workspaces");

    let mut backup_name = path.as_os_str().to_os_string();
    backup_name.push(".v3.bak");
    let backup_path = PathBuf::from(backup_name);
    assert_eq!(fs::read(&backup_path).expect("read v3 backup"), original);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        for private_path in [&path, &backup_path] {
            assert_eq!(
                fs::metadata(private_path)
                    .expect("private session file")
                    .permissions()
                    .mode()
                    & 0o777,
                0o600,
            );
        }
    }
}

#[test]
fn empty_customized_workspace_round_trips() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let mut named = Workspace::new(Vec::new());
    named.custom_name = Some("Client work".to_string());
    let mut colored = Workspace::new(Vec::new());
    colored.color = Some(WorkspaceColor::Green);
    let mut themed = Workspace::new(Vec::new());
    themed.theme_mode = Some("tokyo_night".to_string());

    persist_workspaces_to_path(&[named.clone(), colored.clone(), themed.clone()], &path)
        .expect("persist workspaces");
    let loaded = load_from_path(&path);

    assert_eq!(loaded.workspaces, vec![named, colored, themed]);
    assert!(loaded.workspaces.iter().all(Workspace::is_customized));
}

#[test]
fn workspace_tab_group_names_round_trip_independently_and_tolerate_invalid_entries() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    let session = serde_json::json!({
        "version": CURRENT_SESSION_FILE_VERSION,
        "workspaces": [
            {
                "id": WorkspaceId::from_u128(1),
                "repositories": ["/work/a", "/work/b"],
                "tab_group_names": {
                    "/work/a/.git": "  Engine  ",
                    "/work/b/.git": " ",
                    "/broken": 42,
                    "": "Missing key"
                }
            },
            {
                "id": WorkspaceId::from_u128(2),
                "tab_group_names": {"/work/a/.git": "Release"}
            },
            {
                "id": WorkspaceId::from_u128(3),
                "repositories": ["/work/a"],
                "tab_group_names": true
            },
            {
                "id": WorkspaceId::from_u128(4),
                "tab_group_names": {"/work/a/.git": "   "}
            }
        ]
    });
    fs::write(&path, serde_json::to_vec(&session).unwrap()).unwrap();
    let loaded = load_from_path(&path).workspaces;
    assert_eq!(loaded.len(), 3);
    assert_eq!(loaded[0].display_name(), "a +1");
    assert!(loaded[1].is_customized());
    assert!(!loaded[2].is_customized());
    persist_workspaces_to_path(&loaded, &path).unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let workspaces = &saved["workspaces"];
    assert_eq!(
        workspaces[0]["tab_group_names"],
        serde_json::json!({"/work/a/.git": "Engine"})
    );
    assert_eq!(workspaces[1]["tab_group_names"]["/work/a/.git"], "Release");
    assert!(workspaces[2].get("tab_group_names").is_none());
    assert_eq!(load_from_path(&path).workspaces, loaded);
}

#[cfg(unix)]
#[test]
fn workspace_tab_group_names_preserve_non_utf8_common_directories() {
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    let key = PathBuf::from(OsStr::from_bytes(b"/work/\xff/.git"));
    let mut workspace = Workspace::new(Vec::new());
    workspace.tab_group_names.insert(key, "Comet".into());
    persist_workspaces_to_path(std::slice::from_ref(&workspace), &path).unwrap();
    assert_eq!(load_from_path(&path).workspaces, [workspace]);
}

#[test]
fn empty_anonymous_workspace_is_dropped_on_persist() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let mut blank_name = Workspace::new(Vec::new());
    blank_name.custom_name = Some("   ".to_string());
    assert!(
        !blank_name.is_customized(),
        "a blank name is not a customization"
    );
    let kept = Workspace::new(vec![PathBuf::from("/work/a")]);

    persist_workspaces_to_path(
        &[Workspace::new(Vec::new()), blank_name, kept.clone()],
        &path,
    )
    .expect("persist workspaces");

    assert_eq!(load_from_path(&path).workspaces, vec![kept]);
}

#[test]
fn legacy_projection_skips_empty_workspaces() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let mut with_repos = Workspace::new(vec![PathBuf::from("/work/a")]);
    with_repos.last_activation_order = 1;
    with_repos.layout.sidebar_width = Some(300);
    let mut empty = Workspace::new(Vec::new());
    empty.custom_name = Some("Later".to_string());
    // Most recently activated, so it would win the election without the filter.
    empty.last_activation_order = 2;

    persist_workspaces_to_path(&[with_repos.clone(), empty], &path).expect("persist workspaces");
    let written: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).expect("read session")).expect("parse session");
    assert_eq!(written["open_repos"], serde_json::json!(["/work/a"]));

    let loaded = load_from_path(&path);
    assert_eq!(loaded.open_repos, with_repos.repositories);
    assert_eq!(loaded.sidebar_width, Some(300));
}

#[test]
fn theme_mode_and_timestamps_round_trip() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let mut workspace = Workspace::new(vec![PathBuf::from("/work/a")]);
    assert!(
        workspace.created_at.is_some(),
        "new workspaces record creation time"
    );
    workspace.theme_mode = Some("  sunset_veil  ".to_string());
    workspace.last_opened_at = Some(1_800_000_000);
    workspace.placement.tiled = Some(SavedWindowTiling {
        left: true,
        top: true,
        bottom: true,
        right: false,
    });

    persist_workspaces_to_path(std::slice::from_ref(&workspace), &path)
        .expect("persist workspaces");
    let loaded = load_from_path(&path).workspaces.remove(0);

    assert_eq!(loaded.theme_mode.as_deref(), Some("sunset_veil"));
    assert_eq!(loaded.created_at, workspace.created_at);
    assert_eq!(loaded.last_opened_at, Some(1_800_000_000));
    assert_eq!(loaded.placement.tiled, workspace.placement.tiled);
}

#[test]
fn v4_window_groups_key_loads_as_workspaces_and_rewrites_as_v5() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    fs::create_dir_all(path.parent().expect("session dir")).expect("create session dir");
    let id = WorkspaceId::new();
    let v4 = serde_json::json!({
        "version": 4,
        "window_groups": [{
            "id": id,
            "custom_name": "Client work",
            "color": "blue",
            "repositories": ["/work/alpha"],
            "active_repository": "/work/alpha",
            "restore_on_launch": true,
            "last_activation_order": 3,
            "layout": {"sidebar_width": null, "details_width": null, "sidebar_collapsed": false,
                       "change_tracking_height": null, "untracked_height": null},
            "placement": {"normal_frame": null, "captured_visible_frame": null,
                          "display_id": null, "state": "windowed"}
        }],
        "open_repos": ["/work/alpha"],
        "active_repo": "/work/alpha"
    });
    let original = serde_json::to_vec(&v4).expect("encode v4");
    fs::write(&path, &original).expect("seed v4 session");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.workspaces.len(), 1, "the old key must still load");
    let workspace = loaded.workspaces[0].clone();
    assert_eq!(workspace.id, id);
    assert_eq!(workspace.display_name(), "Client work");
    assert_eq!(workspace.color, Some(WorkspaceColor::Blue));

    persist_workspaces_to_path(&[workspace], &path).expect("persist workspaces");
    let written: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).expect("read v5")).expect("parse v5");
    assert_eq!(written["version"], CURRENT_SESSION_FILE_VERSION);
    assert!(written.get("window_groups").is_none());
    assert_eq!(written["workspaces"][0]["custom_name"], "Client work");

    let mut backup_name = path.as_os_str().to_os_string();
    backup_name.push(".v4.bak");
    assert_eq!(
        fs::read(PathBuf::from(backup_name)).expect("v4 backup"),
        original
    );
}

#[test]
fn persist_ui_settings_round_trips_file_browser_follow_selected_commit() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("session.json");

    // Absent from the file means "not chosen yet", which the UI reads as on.
    assert_eq!(
        load_from_path(&path).file_browser_follow_selected_commit,
        None
    );

    persist_ui_settings_to_path(
        UiSettings {
            file_browser_follow_selected_commit: Some(false),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist ui settings");
    assert_eq!(
        load_from_path(&path).file_browser_follow_selected_commit,
        Some(false)
    );

    // A later write that says nothing about the toggle must not clear it.
    persist_ui_settings_to_path(
        UiSettings {
            diff_word_wrap: Some(true),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("persist unrelated ui settings");
    assert_eq!(
        load_from_path(&path).file_browser_follow_selected_commit,
        Some(false)
    );
}

/// The layer stores density as an opaque string, so a value this build has never
/// heard of must survive a write/read cycle intact rather than being dropped or
/// normalised — that is what lets a newer build's choice come back.
#[test]
fn an_unknown_density_survives_the_session_round_trip() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");

    for density in ["compact", "comfortable", "spacious", "something-newer"] {
        persist_ui_settings_to_path(
            UiSettings {
                ui_density: Some(density.into()),
                ..UiSettings::default()
            },
            &path,
        )
        .unwrap();

        assert_eq!(load_from_path(&path).ui_density.as_deref(), Some(density));
    }
}

#[test]
fn appearance_settings_round_trip_and_partial_writes_preserve_independent_sizes() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let default = load_from_path(&path);
    assert_eq!(default.ui_density, None);
    assert_eq!(default.ui_font_size_px, None);
    persist_ui_settings_to_path(
        UiSettings {
            ui_density: Some("comfortable".into()),
            ui_font_size_px: Some(18),
            editor_font_size_px: Some(15),
            markdown_preview_font_size_px: Some(22),
            ..UiSettings::default()
        },
        &path,
    )
    .unwrap();
    persist_ui_settings_to_path(
        UiSettings {
            editor_font_size_px: Some(17),
            ..UiSettings::default()
        },
        &path,
    )
    .unwrap();
    let loaded = load_from_path(&path);
    assert_eq!(loaded.ui_density.as_deref(), Some("comfortable"));
    assert_eq!(loaded.ui_font_size_px, Some(18));
    assert_eq!(loaded.editor_font_size_px, Some(17));
    assert_eq!(loaded.markdown_preview_font_size_px, Some(22));
}

/// A pre-v5 build discards a v5 file and saves its own Compact default, which
/// must not read back as the user's choice.
#[test]
fn pre_v5_compact_density_is_the_old_default_not_a_choice() {
    let seed = |version: u32, density: &str| {
        let dir_guard = tempfile::tempdir().expect("create tempdir");
        let path = dir_guard.path().join("session.json");
        persist_to_path(
            &path,
            &UiSessionFile {
                version,
                ui_density: Some(density.to_string()),
                ..UiSessionFile::default()
            },
        )
        .unwrap();
        (dir_guard, path)
    };

    let (_v3_dir, v3_compact) = seed(SESSION_FILE_VERSION_V3, "compact");
    assert_eq!(load_from_path(&v3_compact).ui_density, None);
    persist_ui_settings_to_path(
        UiSettings {
            ui_font_size_px: Some(15),
            ..UiSettings::default()
        },
        &v3_compact,
    )
    .unwrap();
    assert_eq!(
        load_from_path(&v3_compact).ui_density,
        None,
        "an unrelated write must not carry the old default into a v5 file"
    );

    for (version, density) in [
        (SESSION_FILE_VERSION_V3, "comfortable"),
        (SESSION_FILE_VERSION_V4, "spacious"),
        (SESSION_FILE_VERSION_V5, "compact"),
    ] {
        let (_dir, path) = seed(version, density);
        assert_eq!(load_from_path(&path).ui_density.as_deref(), Some(density));
    }
}

/// A v3 session file in a scratch directory that lives as long as the guard.
fn seed_v3_session(open_repos: &[&str]) -> (tempfile::TempDir, PathBuf) {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    persist_to_path(
        &path,
        &UiSessionFile {
            version: SESSION_FILE_VERSION_V3,
            open_repos: open_repos.iter().map(|repo| repo.to_string()).collect(),
            active_repo: open_repos.first().map(|repo| repo.to_string()),
            ..UiSessionFile::default()
        },
    )
    .expect("seed v3 session");
    (dir_guard, path)
}

fn repos_snapshot(open_repos: &[&str]) -> SessionReposSnapshot {
    SessionReposSnapshot {
        open_repos: open_repos
            .iter()
            .map(|repo| Arc::<str>::from(*repo))
            .collect(),
        active_repo_index: (!open_repos.is_empty()).then_some(0),
    }
}

// A store persisting its now-empty repo list after the UI saved a renamed,
// emptied workspace must not drop that workspace from disk.
#[test]
fn store_repo_snapshot_keeps_an_empty_customized_legacy_workspace() {
    let (_dir, path) = seed_v3_session(&["/work/alpha"]);
    let mut workspace = load_from_path(&path).workspaces.remove(0);
    assert_eq!(workspace.id, LEGACY_WORKSPACE_ID);
    workspace.custom_name = Some("Client work".to_string());
    workspace.repositories.clear();
    workspace.active_repository = None;
    persist_workspaces_to_path(std::slice::from_ref(&workspace), &path).expect("UI persist");

    persist_repos_snapshot_to_path(&repos_snapshot(&[]), &path).expect("store persist");

    assert_eq!(load_from_path(&path).workspaces, vec![workspace]);
}

// Once the UI has saved workspaces, another store (a second window, or a
// mergetool process) must not rewrite their repositories.
#[test]
fn store_repo_snapshot_does_not_rewrite_workspaces_the_ui_saved() {
    let (_dir, path) = seed_v3_session(&["/work/alpha", "/work/beta"]);
    let workspaces = load_from_path(&path).workspaces;
    persist_workspaces_to_path(&workspaces, &path).expect("UI persist");

    persist_repos_snapshot_to_path(&repos_snapshot(&["/work/gamma"]), &path)
        .expect("second store persist");

    assert_eq!(load_from_path(&path).workspaces, workspaces);
}

// What the old legacy sync was for: until the UI saves workspaces, the
// store's repo list is what loads, even after an unrelated writer.
#[test]
fn store_repo_snapshot_is_what_loads_until_the_ui_saves_workspaces() {
    let (_dir, path) = seed_v3_session(&["/work/alpha", "/work/beta"]);
    persist_ui_settings_to_path(
        UiSettings {
            theme_mode: Some("dark".to_string()),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("unrelated writer");

    persist_repos_snapshot_to_path(&repos_snapshot(&["/work/gamma"]), &path)
        .expect("store persist");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.open_repos, vec![PathBuf::from("/work/gamma")]);
    assert_eq!(loaded.workspaces.len(), 1);
    assert_eq!(loaded.workspaces[0].id, LEGACY_WORKSPACE_ID);
    assert_eq!(
        loaded.workspaces[0].repositories,
        vec![PathBuf::from("/work/gamma")]
    );
    assert_eq!(loaded.theme_mode.as_deref(), Some("dark"));
}

// One unknown or broken workspace entry must not reset the whole session:
// unknown values degrade and an unparseable entry is dropped on its own.
#[test]
fn unknown_or_broken_workspace_entries_do_not_reset_the_session() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let kept_id = WorkspaceId::from_u128(21);
    let sparse_id = WorkspaceId::from_u128(22);
    let session = serde_json::json!({
        "version": CURRENT_SESSION_FILE_VERSION,
        "ui_density": "comfortable",
        "theme_mode": "dark",
        "open_repos": ["/work/alpha"],
        "active_repo": "/work/alpha",
        "workspaces": [
            {
                "id": kept_id,
                "custom_name": "Client work",
                "color": "chartreuse",
                "repositories": ["/work/alpha"],
                "active_repository": "/work/alpha",
                "restore_on_launch": true,
                "last_activation_order": 3,
                "placement": {
                    "normal_frame": {"x": 1, "y": 2, "width": 900, "height": 700},
                    "captured_visible_frame": {"x": 0},
                    "state": "minimized",
                    "added_later": 1
                },
                "added_later": true
            },
            {"id": "not-a-uuid", "repositories": ["/work/broken"]},
            {"id": sparse_id, "repositories": ["/work/beta"]}
        ]
    });
    fs::write(&path, serde_json::to_vec(&session).expect("encode")).expect("seed session");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.ui_density.as_deref(), Some("comfortable"));
    assert_eq!(loaded.theme_mode.as_deref(), Some("dark"));
    assert_eq!(
        loaded
            .workspaces
            .iter()
            .map(|workspace| workspace.id)
            .collect::<Vec<_>>(),
        vec![kept_id, sparse_id]
    );
    let kept = &loaded.workspaces[0];
    assert_eq!(kept.custom_name.as_deref(), Some("Client work"));
    assert_eq!(kept.color, None);
    assert_eq!(kept.last_activation_order, 3);
    assert_eq!(kept.layout, WorkspaceLayout::default());
    assert_eq!(kept.placement.state, SavedWindowState::Windowed);
    assert_eq!(kept.placement.captured_visible_frame, None);
    assert_eq!(
        kept.placement.normal_frame,
        Some(SavedWindowFrame {
            x: 1,
            y: 2,
            width: 900,
            height: 700,
        })
    );
    let sparse = &loaded.workspaces[1];
    assert_eq!(sparse.repositories, vec![PathBuf::from("/work/beta")]);
    assert!(
        sparse.restore_on_launch,
        "a sparse entry restores like a new one"
    );
}

// The backup check trusts the version each write just loaded, so a file an
// older build rewrote after this process went current still gets backed up.
#[test]
fn older_build_rewrite_after_a_current_write_is_still_backed_up() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    persist_ui_settings_to_path(
        UiSettings {
            theme_mode: Some("dark".to_string()),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("current write");
    let older = br#"{"version":3,"open_repos":["/work/legacy"],"active_repo":null}"#;
    fs::write(&path, older).expect("older build write");

    persist_ui_settings_to_path(
        UiSettings {
            theme_mode: Some("light".to_string()),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("current write");

    let mut backup_name = path.as_os_str().to_os_string();
    backup_name.push(".v3.bak");
    assert_eq!(
        fs::read(PathBuf::from(backup_name)).expect("v3 backup"),
        older
    );
}

/// Per-write session persist cost on a typical and a heavy session file.
/// `cargo test -p gitcomet-state --lib timing_session_persist -- --ignored --nocapture`
#[test]
#[ignore = "timing probe"]
fn timing_session_persist_cost_by_file_size() {
    const ITERATIONS: u32 = 400;
    for repo_count in [10_usize, 300] {
        let dir_guard = tempfile::tempdir().expect("create tempdir");
        let path = dir_guard.path().join("session.json");
        let repos: Vec<String> = (0..repo_count)
            .map(|ix| format!("/home/user/src/team-{:02}/repository-{ix:04}", ix % 17))
            .collect();
        let per_repo_sets = || {
            repos
                .iter()
                .map(|repo| {
                    let items = (0..8).map(|ix| format!("refs/heads/feature/item-{ix}"));
                    (repo.clone(), items.collect::<BTreeSet<_>>())
                })
                .collect::<BTreeMap<_, _>>()
        };
        let workspaces = repos
            .chunks(5)
            .take(20)
            .enumerate()
            .map(|(ix, chunk)| WorkspaceFile {
                id: WorkspaceId::from_u128(ix as u128 + 1),
                custom_name: Some(format!("Workspace {ix}")),
                tab_group_names: BTreeMap::new(),
                color: Some(WorkspaceColor::Blue),
                repositories: chunk.to_vec(),
                active_repository: chunk.first().cloned(),
                restore_on_launch: ix % 3 == 0,
                last_activation_order: ix as u64,
                layout: WorkspaceLayout::default(),
                placement: PortableWindowPlacement {
                    normal_frame: Some(SavedWindowFrame {
                        x: 10,
                        y: 20,
                        width: 1400,
                        height: 900,
                    }),
                    ..PortableWindowPlacement::default()
                },
                theme_mode: None,
                created_at: Some(1_800_000_000),
                last_opened_at: Some(1_800_000_000),
                extensions: ExtensionNamespaces::default(),
            })
            .collect();
        persist_to_path(
            &path,
            &UiSessionFile {
                version: CURRENT_SESSION_FILE_VERSION,
                workspaces: Some(workspaces),
                open_repos: repos.iter().take(5).cloned().collect(),
                recent_repos: Some(repos.iter().take(MAX_RECENT_REPOS).cloned().collect()),
                pinned_repos: Some(repos.iter().take(20).cloned().collect()),
                repo_sidebar_collapsed_items: Some(per_repo_sets()),
                repo_sidebar_pinned_branches: Some(per_repo_sets()),
                repo_history_modes: Some(
                    repos
                        .iter()
                        .map(|repo| (repo.clone(), HistoryModeSetting::FirstParent))
                        .collect(),
                ),
                repo_history_scopes: Some(
                    repos
                        .iter()
                        .map(|repo| (repo.clone(), HistoryScopeSetting::AllBranches))
                        .collect(),
                ),
                ..UiSessionFile::default()
            },
        )
        .expect("seed session");
        let bytes = fs::metadata(&path).expect("session metadata").len();

        let started = std::time::Instant::now();
        for ix in 0..ITERATIONS {
            persist_ui_settings_to_path(
                UiSettings {
                    sidebar_width: Some(200 + ix),
                    ..UiSettings::default()
                },
                &path,
            )
            .expect("persist settings");
        }
        let settings_write = started.elapsed() / ITERATIONS;

        let snapshot = repos_snapshot(&["/home/user/src/a", "/home/user/src/b"]);
        let started = std::time::Instant::now();
        for _ in 0..ITERATIONS {
            persist_repos_snapshot_to_path(&snapshot, &path).expect("persist snapshot");
        }
        let snapshot_write = started.elapsed() / ITERATIONS;

        println!(
            "session persist: repos={repo_count} bytes={bytes} settings_write={settings_write:?} \
             snapshot_write={snapshot_write:?}"
        );
    }
}

// The focused mergetool reads back its own size: neither a workspace frame
// nor a running main app's workspace or settings writes may replace it.
#[test]
fn mergetool_window_size_survives_workspace_frames_and_main_app_writes() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let mut workspace = Workspace::new(vec![PathBuf::from("/work/alpha")]);
    workspace.placement.normal_frame = Some(SavedWindowFrame {
        x: 0,
        y: 0,
        width: 1200,
        height: 800,
    });
    persist_workspaces_to_path(std::slice::from_ref(&workspace), &path).expect("UI persist");
    persist_mergetool_window_size_to_path(700, 500, &path).expect("mergetool persist");
    persist_workspaces_to_path(std::slice::from_ref(&workspace), &path).expect("UI persist");
    persist_ui_settings_to_path(
        UiSettings {
            window_width: Some(1300),
            window_height: Some(850),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("main window settings persist");

    let loaded = load_from_path(&path);
    assert_eq!(
        (
            loaded.mergetool_window_width,
            loaded.mergetool_window_height
        ),
        (Some(700), Some(500))
    );
    assert_eq!(
        (loaded.window_width, loaded.window_height),
        (Some(1200), Some(800)),
        "normal windows keep the workspace frame"
    );
}

// Before the mergetool saves its own size it opens at the shared legacy one.
#[test]
fn mergetool_window_size_falls_back_to_the_legacy_size() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    persist_ui_settings_to_path(
        UiSettings {
            window_width: Some(900),
            window_height: Some(600),
            ..UiSettings::default()
        },
        &path,
    )
    .expect("legacy size persist");

    let loaded = load_from_path(&path);
    assert_eq!(
        (
            loaded.mergetool_window_width,
            loaded.mergetool_window_height
        ),
        (Some(900), Some(600))
    );
}

#[test]
fn repo_maintenance_check_is_claimed_once_a_day() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let repo = Path::new("/work/alpha/.git");
    let day = MAINTENANCE_CHECK_INTERVAL_SECONDS;

    assert!(claim_repo_maintenance_check_to_path(&path, repo, 1_000).unwrap());
    assert!(!claim_repo_maintenance_check_to_path(&path, repo, 1_000 + day - 1).unwrap());
    // Another repository keeps its own day.
    assert!(
        claim_repo_maintenance_check_to_path(&path, Path::new("/work/beta/.git"), 1_001).unwrap()
    );
    assert!(claim_repo_maintenance_check_to_path(&path, repo, 1_000 + day).unwrap());
}

#[test]
fn repo_maintenance_snooze_holds_off_the_next_check() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let repo = Path::new("/work/alpha/.git");
    let day = MAINTENANCE_CHECK_INTERVAL_SECONDS;
    assert!(claim_repo_maintenance_check_to_path(&path, repo, 1_000).unwrap());

    // Snoozed half a day after the check: the next check waits for the snooze.
    persist_repo_maintenance_snooze_to_path(&path, repo, 1_000 + day / 2).unwrap();
    assert!(!claim_repo_maintenance_check_to_path(&path, repo, 1_000 + day).unwrap());
    assert!(
        claim_repo_maintenance_check_to_path(
            &path,
            repo,
            1_000 + day / 2 + MAINTENANCE_SNOOZE_SECONDS
        )
        .unwrap()
    );
}

#[test]
fn malformed_repo_maintenance_entry_keeps_the_session() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let session = serde_json::json!({
        "version": CURRENT_SESSION_FILE_VERSION,
        "theme_mode": "dark",
        "open_repos": ["/work/alpha"],
        "repo_maintenance": {
            "/work/alpha/.git": {"last_checked_unix_seconds": "yesterday"},
            "/work/beta/.git": {"last_checked_unix_seconds": 1000}
        }
    });
    fs::write(&path, serde_json::to_vec(&session).expect("encode")).expect("seed session");

    assert_eq!(load_from_path(&path).theme_mode.as_deref(), Some("dark"));
    assert!(
        claim_repo_maintenance_check_to_path(&path, Path::new("/work/alpha/.git"), 1_500).unwrap()
    );
    assert!(
        !claim_repo_maintenance_check_to_path(&path, Path::new("/work/beta/.git"), 1_500).unwrap()
    );
    assert_eq!(load_from_path(&path).theme_mode.as_deref(), Some("dark"));
}

#[test]
fn repo_maintenance_entries_are_pruned_oldest_first() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    for index in 0..300u64 {
        let repo = PathBuf::from(format!("/work/repo-{index:03}/.git"));
        claim_repo_maintenance_check_to_path(&path, &repo, 1_000 + index).unwrap();
    }
    let file = load_file(&path).expect("session");
    let entries = file.repo_maintenance.expect("entries");
    assert_eq!(entries.len(), 256);
    assert!(!entries.contains_key("/work/repo-000/.git"));
    assert!(entries.contains_key("/work/repo-299/.git"));
}

#[test]
fn repo_history_focus_round_trips_and_clears() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let session_file = dir.join("session.json");
    let repo = dir.join("repo");
    let _ = fs::create_dir_all(&repo);
    let key = path_storage_key(&repo);

    for focus in [
        HistoryFocusSet::from_iter([HistoryFocus::local_branch("feature")]),
        HistoryFocusSet::from_iter([HistoryFocus::remote_branch("origin", "feature")]),
        HistoryFocusSet::from_iter([HistoryFocus::remote("origin")]),
        HistoryFocusSet::from_iter([HistoryFocus::tag("v1.0")]),
        // A whole set round-trips, not just its first entry.
        HistoryFocusSet::from_iter([
            HistoryFocus::local_branch("feature"),
            HistoryFocus::local_branch("main"),
            HistoryFocus::remote("origin"),
            HistoryFocus::tag("v1.0"),
        ]),
    ] {
        persist_repo_history_focus_to_path(&repo, &focus, &session_file)
            .expect("persist history focus");
        assert_eq!(
            load_repo_session_preferences_from_path(&session_file)
                .repo_history_focus
                .get(&key),
            Some(&focus),
        );
    }

    persist_repo_history_focus_to_path(&repo, &HistoryFocusSet::default(), &session_file)
        .expect("clear history focus");
    assert!(
        !load_repo_session_preferences_from_path(&session_file)
            .repo_history_focus
            .contains_key(&key),
        "clearing the focus must remove the stored entry, not keep a stale one"
    );
}

/// The focus map shares a file with the list of open repositories. A value that
/// will not parse -- the single-object form an earlier build wrote, or outright
/// garbage -- must cost at most that one entry, never the whole session.
#[test]
fn an_unreadable_history_focus_entry_does_not_discard_the_session() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let session_file = dir.join("session.json");
    let _ = fs::create_dir_all(&dir);

    fs::write(
        &session_file,
        serde_json::json!({
            "version": 3,
            "open_repos": ["/tmp/kept-repo"],
            "repo_history_focus": {
                // The shape an earlier build wrote: one object, not a list.
                "/tmp/legacy": {"kind": "local_branch", "name": "feature"},
                // A list, as written now.
                "/tmp/current": [{"kind": "remote", "name": "origin"}],
                "/tmp/tagged": [{"kind": "tag", "name": "v1.0"}],
                // Neither: this entry is dropped, the file is not.
                "/tmp/garbage": 7,
            },
        })
        .to_string(),
    )
    .expect("write session file");

    let loaded = load_repo_session_preferences_from_path(&session_file);
    assert_eq!(
        loaded.repo_history_focus.get("/tmp/legacy"),
        Some(&HistoryFocusSet::from_iter([HistoryFocus::local_branch(
            "feature"
        )])),
        "a single stored ref still reads back as a one-element set"
    );
    assert_eq!(
        loaded.repo_history_focus.get("/tmp/current"),
        Some(&HistoryFocusSet::from_iter([HistoryFocus::remote(
            "origin"
        )]))
    );
    assert_eq!(
        loaded.repo_history_focus.get("/tmp/tagged"),
        Some(&HistoryFocusSet::from_iter([HistoryFocus::tag("v1.0")]))
    );
    assert!(!loaded.repo_history_focus.contains_key("/tmp/garbage"));

    clear_session_repos_snapshot_cache();
    assert_eq!(
        load_from_path(&session_file).open_repos,
        vec![PathBuf::from("/tmp/kept-repo")],
        "the open repositories must survive an unreadable focus entry"
    );
}

/// Focus was stored under `repo_history_solos` while the feature was called
/// "solo"; a session written then must still restore its focus.
#[test]
fn a_session_written_under_the_solo_key_still_restores_its_focus() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let dir = dir_guard.path().to_path_buf();
    let session_file = dir.join("session.json");
    let _ = fs::create_dir_all(&dir);

    fs::write(
        &session_file,
        serde_json::json!({
            "version": 3,
            "repo_history_solos": {
                "/tmp/repo": [{"kind": "local_branch", "name": "feature"}],
            },
        })
        .to_string(),
    )
    .expect("write session file");

    assert_eq!(
        load_repo_session_preferences_from_path(&session_file)
            .repo_history_focus
            .get("/tmp/repo"),
        Some(&HistoryFocusSet::from_iter([HistoryFocus::local_branch(
            "feature"
        )])),
    );
}

fn split_workspace(layout: WorkspaceLayout) -> WorkspaceFile {
    WorkspaceFile {
        id: WorkspaceId::from_u128(7),
        custom_name: None,
        tab_group_names: BTreeMap::new(),
        color: None,
        repositories: vec!["/work/alpha".to_string()],
        active_repository: Some("/work/alpha".to_string()),
        restore_on_launch: true,
        last_activation_order: 1,
        layout,
        placement: PortableWindowPlacement::default(),
        theme_mode: None,
        created_at: None,
        last_opened_at: None,
        extensions: ExtensionNamespaces::default(),
    }
}

#[test]
fn each_workspace_preserves_four_widths_per_side_panel() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    let mut workspace = serde_json::to_value(split_workspace(WorkspaceLayout::default())).unwrap();
    let panels = serde_json::json!({
        "com.example/unreadable": null,
        "history_diff": { "split_left": 310, "split_right": 500, "left_edge": 620, "right_edge": 390 },
        "com.example/notes": { "placement": "right_edge", "right_edge": 430, "split_left": "bad" }
    });
    workspace["layout"]["side_panels"] = panels;
    persist_to_path(
        &path,
        &serde_json::json!({
            "version": CURRENT_SESSION_FILE_VERSION,
            "workspaces": [workspace]
        }),
    )
    .unwrap();
    let loaded = load_from_path(&path);
    assert_eq!(loaded.side_panels, loaded.workspaces[0].layout.side_panels);
    assert_eq!(loaded.side_panels.len(), 2);
    let mut sizes = loaded.side_panels["history_diff"];
    for (placement, expected) in SidePanelPlacement::ALL
        .into_iter()
        .zip([310, 500, 620, 390])
    {
        assert_eq!(sizes.width(placement), Some(expected));
        sizes.set_width(placement, expected + 10);
    }
    for (placement, expected) in SidePanelPlacement::ALL
        .into_iter()
        .zip([320, 510, 630, 400])
    {
        assert_eq!(sizes.width(placement), Some(expected));
    }
    let layout = serde_json::to_value(&loaded.workspaces[0].layout).unwrap();
    let saved = &layout["side_panels"];
    assert_eq!(saved["history_diff"]["split_left"], 310);
    assert_eq!(saved["history_diff"]["split_right"], 500);
    assert_eq!(saved["history_diff"]["left_edge"], 620);
    assert_eq!(saved["history_diff"]["right_edge"], 390);
    assert_eq!(saved["com.example/notes"]["placement"], "right_edge");
    assert_eq!(saved["com.example/notes"]["right_edge"], 430);
    assert!(saved["com.example/notes"]["split_left"].is_null());
}

#[test]
fn a_workspace_keeps_its_diff_placement() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let layout = WorkspaceLayout {
        diff_placement: Some("split_below".into()),
        history_split_height: Some(300),
        external_diff_window: Some(PortableWindowPlacement {
            wslg_position: Some(WslgWindowPosition { x: -940, y: 125 }),
            normal_frame: Some(SavedWindowFrame {
                x: 65,
                y: 42,
                width: 740,
                height: 420,
            }),
            ..Default::default()
        }),
        ..WorkspaceLayout::default()
    };
    let mut workspace = split_workspace(layout.clone());
    let main_position = WslgWindowPosition { x: 725, y: -430 };
    workspace.placement.wslg_position = Some(main_position);
    persist_to_path(
        &path,
        &UiSessionFile {
            version: CURRENT_SESSION_FILE_VERSION,
            workspaces: Some(vec![workspace]),
            ..UiSessionFile::default()
        },
    )
    .expect("seed session");

    let loaded = load_from_path(&path);
    assert_eq!(
        loaded.workspaces[0].placement.wslg_position,
        Some(main_position)
    );
    assert_eq!(loaded.workspaces[0].layout, layout);
    assert_eq!(loaded.diff_placement.as_deref(), Some("split_below"));
    assert_eq!(loaded.history_split_height, Some(300));
    assert_eq!(loaded.external_diff_window, layout.external_diff_window);
}

#[test]
fn missing_or_invalid_wslg_positions_preserve_the_portable_frame() {
    let placement = PortableWindowPlacement {
        normal_frame: Some(SavedWindowFrame {
            x: 15,
            y: 10,
            width: 900,
            height: 640,
        }),
        ..Default::default()
    };
    let mut json = serde_json::to_value(&placement).unwrap();
    assert!(json.get("wslg_position").is_none());
    assert_eq!(
        serde_json::from_value::<PortableWindowPlacement>(json.clone()).unwrap(),
        placement
    );
    json["wslg_position"] = serde_json::json!({ "x": "bad", "y": 123 });
    assert_eq!(
        serde_json::from_value::<PortableWindowPlacement>(json).unwrap(),
        placement
    );
}

#[test]
fn a_workspace_saved_before_the_placement_opens_without_it() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let mut workspace =
        serde_json::to_value(split_workspace(WorkspaceLayout::default())).expect("serialize");
    let layout = workspace["layout"].as_object_mut().expect("layout object");
    layout.remove("diff_placement");
    layout.remove("history_split_height");
    layout.remove("external_diff_window");
    persist_to_path(
        &path,
        &serde_json::json!({
            "version": CURRENT_SESSION_FILE_VERSION,
            "workspaces": [workspace],
        }),
    )
    .expect("seed session");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.workspaces.len(), 1, "the old workspace still loads");
    assert_eq!(loaded.diff_placement, None);
    assert_eq!(loaded.history_split_height, None);
    assert_eq!(loaded.external_diff_window, None);
}

/// A placement of the wrong type resets only itself, not the layout.
#[test]
fn a_malformed_diff_placement_keeps_the_rest_of_the_layout() {
    let dir_guard = tempfile::tempdir().expect("create tempdir");
    let path = dir_guard.path().join("session.json");
    let mut workspace = serde_json::to_value(split_workspace(WorkspaceLayout {
        history_split_height: Some(300),
        ..WorkspaceLayout::default()
    }))
    .expect("serialize");
    workspace["layout"]["diff_placement"] = serde_json::json!(7);
    persist_to_path(
        &path,
        &serde_json::json!({
            "version": CURRENT_SESSION_FILE_VERSION,
            "workspaces": [workspace],
        }),
    )
    .expect("seed session");

    let loaded = load_from_path(&path);
    assert_eq!(loaded.diff_placement, None);
    assert_eq!(loaded.history_split_height, Some(300));
}
