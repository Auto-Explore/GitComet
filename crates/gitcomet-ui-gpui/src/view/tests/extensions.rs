//! Extension hosting: the example product's extension against the real host.

use super::*;
use crate::view::extension_host;
use gitcomet_extension_api::{HostError, Registry};
use gitcomet_extension_example::review::{self, ReviewExtension};
use gitcomet_ui_kit::test_support::{TestWindows as _, VisualTestContext};

const MARK_REVIEWED: &str = "com.example.review/mark-reviewed";
const SHOW_SUMMARY: &str = "com.example.review/show-summary";

fn install_example(app: &mut gpui::App) {
    let registry = Registry::build(vec![Box::new(ReviewExtension)]).expect("valid registration");
    extension_host::install(registry, app);
}

fn state_with_repo(repo_id: RepoId, workdir: &Path) -> Arc<AppState> {
    let mut state = AppState {
        active_repo: Some(repo_id),
        git_runtime: available_git_runtime_state(),
        ..AppState::test_default()
    };
    state.repos.push(RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: workdir.to_path_buf(),
        },
    ));
    Arc::new(state)
}

fn empty_state() -> Arc<AppState> {
    Arc::new(AppState {
        git_runtime: available_git_runtime_state(),
        ..AppState::test_default()
    })
}

/// Named, so the empty window keeps it until its repository arrives.
fn named_workspace(name: &str) -> gitcomet_state::session::Workspace {
    let mut workspace = gitcomet_state::session::Workspace::new(Vec::new());
    workspace.custom_name = Some(name.into());
    workspace
}

fn open_window_with_repo(
    cx: &mut gpui::TestAppContext,
    workspace: gitcomet_state::session::Workspace,
    workdir: &Path,
) -> gpui::WindowHandle<GitCometView> {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let handle = cx.add_window(|window, cx| GitCometView::new(store, events, None, window, cx));
    handle
        .update(cx, |view, _window, cx| {
            view.adopt_workspace(workspace, cx);
            test_support::push_test_state(view, state_with_repo(RepoId(1), workdir), cx);
        })
        .expect("window is open");
    let view = handle.root(cx).expect("root view");
    cx.update(|app| extension_host::window_opened(&view, app));
    cx.run_until_parked();
    // Drawn through the untyped handle: a typed update leases the root view.
    cx.update_window(handle.into(), |_, window, app| {
        let _ = window.draw(app);
    })
    .expect("window is open");
    handle
}

/// A view config for each window kind the host opens.
fn config_for(mode: GitCometViewMode) -> GitCometViewConfig {
    match mode {
        GitCometViewMode::FocusedDiff => GitCometViewConfig {
            view_mode: mode,
            focused_diff: Some(crate::FocusedDiffConfig {
                label_left: "before".into(),
                label_right: "after".into(),
                display_path: Some("example.rs".into()),
                input: crate::FocusedDiffInput::Patch("diff --git a/example.rs b/example.rs\n--- a/example.rs\n+++ b/example.rs\n@@ -1 +1 @@\n-old\n+new\n".into()),
            }),
            workspace: WorkspaceBootstrap::Empty,
            ..Default::default()
        },
        GitCometViewMode::FocusedMergetool => GitCometViewConfig {
            view_mode: mode,
            focused_mergetool: Some(FocusedMergetoolViewConfig {
                repo_path: PathBuf::from("/tmp/without-extensions-mergetool"),
                conflicted_file_path: PathBuf::from("conflicted.txt"),
                labels: FocusedMergetoolLabels {
                    local: "LOCAL".into(),
                    remote: "REMOTE".into(),
                    base: "BASE".into(),
                },
            }),
            ..Default::default()
        },
        GitCometViewMode::Normal => GitCometViewConfig::default(),
    }
}

#[gpui::test]
fn commit_messages_are_unsupported_without_a_commit_box(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    for mode in [
        GitCometViewMode::FocusedDiff,
        GitCometViewMode::FocusedMergetool,
    ] {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = cx.open_view(|window, cx| {
            GitCometView::new_with_config(store, events, config_for(mode), window, cx)
        });
        cx.update(|_, app| {
            view.update(app, |this, cx| {
                test_support::push_test_state(
                    this,
                    state_with_repo(RepoId(1), Path::new("/tmp/no-commit-box")),
                    cx,
                )
            });
            extension_host::window_opened(&view, app);
        });
        test_support::redraw(cx);
        cx.update(|_, app| {
            let host = view.read(app).extension_window.as_ref().unwrap().host();
            let repository = host.active_repository(app).unwrap().unwrap();
            assert_eq!(
                host.set_commit_message(&repository, "message".into(), app),
                Err(HostError::Unsupported)
            );
        });
    }
}

#[gpui::test]
fn an_extensions_git_credential_provider_answers_git_once_the_registry_is_installed(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::auth::provided::{
        GitCredentialAnswer, GitCredentialRequest, GitCredentialTarget, git_credential_source,
    };
    use gitcomet_extension_api::{Extension, ExtensionId, Registrar};

    struct SignsGitIn;
    impl Extension for SignsGitIn {
        fn id(&self) -> ExtensionId {
            ExtensionId::new("com.example.git").expect("a valid extension id")
        }

        fn register(&self, registrar: &mut Registrar) {
            registrar.git_credential_provider(
                "sign-in",
                Arc::new(|_| {
                    GitCredentialAnswer::default()
                        .with_unavailable(vec!["The example connection is signed out.".into()])
                }),
            );
        }
    }
    let mut fetch = std::process::Command::new("git");
    fetch.args(["-C", "/work/api", "fetch"]);
    let _installed = gitcomet_core::test_support::git_credentials::install(None);
    assert!(git_credential_source(&fetch, || false).is_none());

    cx.update(|app| {
        let registry = Registry::build(vec![Box::new(SignsGitIn)]).expect("valid registration");
        extension_host::install_registry(registry, app);
    });

    let provided = git_credential_source(&fetch, || false)
        .expect("the extension's provider answers network commands")
        .provide(
            &mut fetch,
            &GitCredentialRequest::new(
                GitCredentialTarget::Repository(Path::new("/work/api")),
                &|| false,
            ),
            None,
        )
        .expect("nothing to configure")
        .expect("the provider's reason is kept");
    let mut stderr = Vec::new();
    provided.finish(
        gitcomet_core::auth::AuthOutcome::NotRequested,
        b"",
        &mut stderr,
        false,
    );
    assert_eq!(
        String::from_utf8_lossy(&stderr),
        "The example connection is signed out.\n"
    );
}

#[gpui::test]
fn without_extensions_the_host_adds_nothing(cx: &mut gpui::TestAppContext) {
    for mode in [
        GitCometViewMode::Normal,
        GitCometViewMode::FocusedDiff,
        GitCometViewMode::FocusedMergetool,
    ] {
        crate::view::perf::take_extension_dispatch_calls();
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = cx.open_view(|window, cx| {
            GitCometView::new_with_config(store, events, config_for(mode), window, cx)
        });
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                test_support::push_test_state(
                    this,
                    state_with_repo(RepoId(1), Path::new("/tmp/x")),
                    cx,
                )
            });
            extension_host::window_opened(&view, app);
        });
        cx.run_until_parked();
        test_support::redraw(cx);
        assert!(
            cx.debug_bounds("repository_view_tabs").is_none(),
            "{mode:?}"
        );
        cx.update(|_window, app| {
            let view = view.read(app);
            assert_eq!(
                crate::view::perf::take_extension_dispatch_calls(),
                0,
                "{mode:?}"
            );
            assert!(extension_host::registry(app).is_none());
            // Only the focused difftool has a host: it builds its own pane.
            assert_eq!(
                view.extension_window.is_some(),
                mode == GitCometViewMode::FocusedDiff,
                "{mode:?}"
            );
            assert!(view.repository_views.is_none());
            assert!(view.details_tabs.is_none());
            assert!(view.window_gates.is_none());
            assert!(extension_host::palette_entries(app).is_empty());
            assert_eq!(view.bottom_status_bar.read(app).extension_item_count(), 0);
        });
    }
}

/// The example's chrome and rows come from the registry: its edition strip
/// replaces the default product row, its brand sits in the title bar, its
/// sidebar rows render, and its window gate covers the window until lifted.
#[gpui::test]
fn the_examples_chrome_rows_and_gate_reach_a_main_window(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let workdir = tempfile::tempdir().unwrap();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(this, state_with_repo(RepoId(1), workdir.path()), cx)
        });
        extension_host::window_opened(&view, app);
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    assert!(cx.debug_bounds("example_edition_strip").is_some());
    assert!(cx.debug_bounds("bottom_status_bar_brand").is_none());
    assert!(cx.debug_bounds("bottom_status_bar_version").is_none());
    assert!(cx.debug_bounds("bottom_status_bar_pro_link").is_none());
    assert!(cx.debug_bounds("example_title_brand").is_some());
    assert!(cx.debug_bounds("sidebar_contribution_0_0").is_some());
    assert!(cx.debug_bounds("example_gate").is_none());

    cx.update(|_window, app| review::set_gated(true, app));
    cx.run_until_parked();
    test_support::redraw(cx);
    assert!(cx.debug_bounds("example_gate").is_some());
    let external_diff_blocked = |cx: &mut VisualTestContext| {
        cx.update(|_window, app| view.read(app).main_pane.read(app).external_diff_blocked())
    };
    cx.update(|_window, app| assert!(view.read(app).window_gated));
    assert!(external_diff_blocked(cx), "a gate holds the diff's window");
    let add_repository_blocked = |cx: &mut VisualTestContext| {
        cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            host.repository_entry_blocked_reason().is_some()
        })
    };
    assert!(add_repository_blocked(cx), "the app menu outlives the gate");

    cx.update(|_window, app| review::set_gated(false, app));
    cx.run_until_parked();
    test_support::redraw(cx);
    assert!(cx.debug_bounds("example_gate").is_none());
    assert!(!external_diff_blocked(cx), "and lets go when it lifts");
    assert!(!add_repository_blocked(cx));
}

const TEAM_API: &str = "https://example.com/team/api.git";

#[gpui::test]
fn a_focused_diff_or_merge_window_opens_no_clone_dialog(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    for mode in [
        GitCometViewMode::FocusedDiff,
        GitCometViewMode::FocusedMergetool,
    ] {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = cx.open_view(|window, cx| {
            GitCometView::new_with_config(store, events, config_for(mode), window, cx)
        });
        let host = cx.update(|_, app| {
            extension_host::window_opened(&view, app);
            view.read(app).extension_window.as_ref().unwrap().host()
        });

        let asked = cx.update(|_, app| host.open_clone_dialog(TEAM_API, app));

        assert_eq!(asked, Err(HostError::Unsupported), "{mode:?}");
        assert_eq!(clone_dialog(&view, cx), (false, String::new()), "{mode:?}");
    }
}

#[gpui::test]
fn a_gated_main_window_opens_no_clone_dialog_until_its_gate_lifts(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let workdir = tempfile::tempdir().unwrap();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let host = cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(this, state_with_repo(RepoId(1), workdir.path()), cx)
        });
        extension_host::window_opened(&view, app);
        view.read(app).extension_window.as_ref().unwrap().host()
    });
    cx.update(|_window, app| review::set_gated(true, app));
    cx.run_until_parked();

    cx.update(|_window, app| host.open_clone_dialog(TEAM_API, app))
        .expect("a main window has a Clone dialog");
    assert_eq!(
        clone_dialog(&view, cx),
        (false, String::new()),
        "the gate holds the dialog and the address it would have shown"
    );

    cx.update(|_window, app| review::set_gated(false, app));
    cx.run_until_parked();
    cx.update(|_window, app| host.open_clone_dialog(TEAM_API, app))
        .expect("a main window has a Clone dialog");
    assert_eq!(clone_dialog(&view, cx), (true, TEAM_API.to_owned()));
}

/// The example's "Mark reviewed" row is one line: its count is a note after
/// the label, its copy button follows, and its menu's "⋮" ends the row.
#[gpui::test]
fn the_examples_sidebar_row_shows_its_count_as_a_note_on_one_line(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let workdir = tempfile::tempdir().unwrap();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(this, state_with_repo(RepoId(1), workdir.path()), cx);
            // Room for the note beside the label.
            test_support::set_sidebar_width_for_test(this, px(400.0), cx);
        });
        extension_host::window_opened(&view, app);
    });
    cx.simulate_resize(gpui::size(px(1400.0), px(900.0)));
    cx.run_until_parked();
    test_support::redraw(cx);
    let header = cx.debug_bounds("sidebar_contribution_header_0").unwrap();
    let row = cx.debug_bounds("sidebar_contribution_0_0").unwrap();
    let label = cx.debug_bounds("sidebar_contribution_0_0_label").unwrap();
    let note = cx
        .debug_bounds("sidebar_contribution_0_0_detail")
        .expect("the count as a note");
    let copy = cx
        .debug_bounds("sidebar_contribution_0_0_spans_button_0")
        .expect("the copy button");
    let actions = cx
        .debug_bounds("sidebar_contribution_0_0_time_actions")
        .expect("the menu's slot ends the row");
    assert_eq!(row.size.height, px(30.0));
    assert_eq!(header.size.height, px(36.0));
    assert!(label.right() <= note.left() && note.right() <= copy.left());
    // The "⋮" fits its slot, so it never reaches over the copy button.
    assert!(copy.right() <= actions.left(), "{copy:?} under {actions:?}");
    for part in [label, note, copy, actions] {
        assert!(row.top() <= part.top() && part.bottom() <= row.bottom());
    }
    cx.simulate_click(copy.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, app| {
        assert_eq!(
            app.read_clipboard(gpui::ClipboardKind::Standard)
                .and_then(|item| item.text()),
            Some(workdir.path().to_string_lossy().into_owned())
        );
        assert_eq!(
            view.read(app).toast_host.read(app).toasts_for_tests(app),
            [(
                components::ToastKind::Success,
                "Repository path copied to clipboard".to_owned()
            )]
        );
    });
}

/// A host opens URLs and files once the calling update has ended, off the
/// UI thread (tests record the launch instead of starting a browser), and
/// refuses what must never reach the OS opener.
#[gpui::test]
fn hosts_open_urls_and_paths_after_the_update(cx: &mut gpui::TestAppContext) {
    use crate::view::platform_open::{Launch, take_recorded_launches};
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.run_until_parked();
    take_recorded_launches();
    let host = cx.update(|_, app| view.read(app).extension_window.as_ref().unwrap().host());
    cx.update(|_, app| {
        host.open_url("https://example.com/docs", app).unwrap();
        host.open_path(Path::new("/tmp/report.txt"), app).unwrap();
        assert!(
            take_recorded_launches().is_empty(),
            "nothing launches inside the calling update"
        );
        assert!(matches!(
            host.open_url("javascript:alert(1)", app),
            Err(HostError::InvalidRequest(_))
        ));
        assert!(matches!(
            host.open_url("file:///etc/passwd", app),
            Err(HostError::InvalidRequest(_))
        ));
        assert!(matches!(
            host.open_path(Path::new(""), app),
            Err(HostError::InvalidRequest(_))
        ));
    });
    cx.run_until_parked();
    assert_eq!(
        take_recorded_launches(),
        vec![
            Launch::Url("https://example.com/docs".into()),
            Launch::Path("/tmp/report.txt".into()),
        ]
    );
}

/// An extension's restart quits through the window's own quit and starts
/// the executable it names; a relative path is refused and nothing quits.
#[gpui::test]
async fn hosts_restart_into_the_executable_an_extension_names(cx: &mut gpui::TestAppContext) {
    let installed = std::env::temp_dir().join("example-app");
    let restart = cx.platform().expect_restart();
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.run_until_parked();
    let host = cx.update(|_, app| view.read(app).extension_window.as_ref().unwrap().host());
    cx.update(|_, app| {
        assert!(matches!(
            host.request_restart(PathBuf::from("example-app"), app),
            Err(HostError::InvalidRequest(_))
        ));
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        assert!(
            !app.try_global::<crate::app::PendingRestart>()
                .is_some_and(crate::app::PendingRestart::is_pending),
            "a refused restart asks for nothing"
        );
        host.request_restart(installed.clone(), app).unwrap();
        assert!(
            !app.try_global::<crate::app::PendingRestart>()
                .is_some_and(crate::app::PendingRestart::is_pending),
            "nothing quits inside the calling update"
        );
    });
    cx.run_until_parked();
    let (path, arguments) = restart.await.unwrap();
    assert_eq!(path, Some(installed));
    assert!(arguments.is_empty());
}

/// The product's own links go through the same deferred opener.
#[gpui::test]
fn status_bar_links_open_after_the_click(cx: &mut gpui::TestAppContext) {
    use crate::view::platform_open::{Launch, take_recorded_launches};
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(this, state_with_repo(RepoId(1), Path::new("/tmp/x")), cx)
        });
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    take_recorded_launches();
    click_debug_selector(cx, "bottom_status_bar_version");
    cx.run_until_parked();
    let launches = take_recorded_launches();
    assert!(
        matches!(launches.as_slice(), [Launch::Url(url)] if url.starts_with("https://")),
        "{launches:?}"
    );
}

#[gpui::test]
fn contributions_run_per_window_persist_and_forget_closed_windows(cx: &mut gpui::TestAppContext) {
    let first_workspace = named_workspace("First");
    let second_workspace = named_workspace("Second");
    cx.update(|app| {
        crate::workspaces::initialize_for_test(
            app,
            vec![first_workspace.clone(), second_workspace.clone()],
        );
        install_example(app);
    });
    let first_repo = PathBuf::from("/tmp/extension-review-first");
    let second_repo = PathBuf::from("/tmp/extension-review-second");
    let first = open_window_with_repo(cx, first_workspace.clone(), &first_repo);
    let second = open_window_with_repo(cx, second_workspace.clone(), &second_repo);

    for handle in [first, second] {
        handle
            .update(cx, |view, _, cx| {
                assert_eq!(
                    view.bottom_status_bar.read(cx).extension_item_count(),
                    1,
                    "each window builds its own status item"
                );
            })
            .unwrap();
    }

    let first_host = first
        .update(cx, |view, _, _| {
            view.extension_window.as_ref().unwrap().host()
        })
        .unwrap();
    first
        .update(cx, |view, _, cx| {
            assert!(view.run_extension_command(MARK_REVIEWED, cx));
        })
        .unwrap();
    cx.run_until_parked();

    let first_id = first_host.id();
    let second_id = second.update(cx, |_, window, _| window.window_handle().window_id());
    let second_id = second_id.unwrap();
    cx.update(|app| {
        let reviews = review::reviews(app);
        let reviews = reviews.read(app);
        assert_eq!(reviews.count(first_id, &first_repo), 1);
        assert_eq!(reviews.count(second_id, &second_repo), 0);
        assert_eq!(reviews.windows(), 2);
        let saved = crate::workspaces::workspace(app, first_workspace.id)
            .and_then(|workspace| workspace.extensions.get(review::EXTENSION_ID).cloned());
        assert_eq!(
            saved,
            Some(serde_json::json!({ "reviews": { first_repo.to_str().unwrap(): 1 } })),
            "the count is saved in the window's workspace"
        );
    });
    first
        .update(cx, |view, _, cx| {
            let toasts = view.toast_host.read(cx).toasts_for_tests(cx);
            assert!(
                toasts
                    .iter()
                    .any(|(_, text)| text == "Marked extension-review-first reviewed"),
                "{toasts:?}"
            );
        })
        .unwrap();

    first
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    cx.update(|app| {
        assert_eq!(review::reviews(app).read(app).windows(), 1);
        assert!(!first_host.is_open(app));
        assert_eq!(
            first_host.active_repository(app),
            Err(HostError::WindowClosed)
        );
    });
}

#[gpui::test]
fn saved_workspace_state_is_restored_when_a_window_opens(cx: &mut gpui::TestAppContext) {
    let repo = PathBuf::from("/tmp/extension-review-restored");
    let mut workspace = named_workspace("Restored");
    workspace
        .extensions
        .set(
            review::EXTENSION_ID,
            Some(serde_json::json!({ "reviews": { repo.to_str().unwrap(): 3 } })),
        )
        .unwrap();
    cx.update(|app| {
        crate::workspaces::initialize_for_test(app, vec![workspace.clone()]);
        install_example(app);
    });
    let window = open_window_with_repo(cx, workspace, &repo);
    let window_id = window
        .update(cx, |_, window, _| window.window_handle().window_id())
        .unwrap();
    cx.update(|app| assert_eq!(review::reviews(app).read(app).count(window_id, &repo), 3));
}

/// A window on `workdir`, opened and loaded, drawn once before the example
/// has made its window state, as a restored window is.
fn open_loaded_window(
    cx: &mut gpui::TestAppContext,
    workspace: gitcomet_state::session::Workspace,
    workdir: &Path,
) -> gpui::WindowHandle<GitCometView> {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let handle = cx.add_window(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state = (*state_with_repo(RepoId(1), workdir)).clone();
    state.repos[0].open = Loadable::Ready(());
    handle
        .update(cx, |view, _window, cx| {
            view.adopt_workspace(workspace, cx);
            test_support::push_test_state(view, Arc::new(state), cx);
        })
        .expect("window is open");
    cx.update_window(handle.into(), |_, window, app| {
        let _ = window.draw(app);
    })
    .expect("window is open");
    let view = handle.root(cx).expect("root view");
    cx.update(|app| extension_host::window_opened(&view, app));
    cx.run_until_parked();
    handle
}

/// Whether repository 1's tab shows the example's flag.
fn tab_is_flagged(handle: gpui::WindowHandle<GitCometView>, cx: &mut gpui::TestAppContext) -> bool {
    let cx = &mut VisualTestContext::from_window(handle.into(), cx);
    test_support::redraw(cx);
    cx.debug_bounds("repo_tab_status_1").is_some()
}

#[gpui::test]
fn a_review_restored_with_the_window_flags_its_repositorys_tab(cx: &mut gpui::TestAppContext) {
    let repo = PathBuf::from("/tmp/extension-review-tab-restored");
    let mut workspace = named_workspace("Tab restored");
    workspace
        .extensions
        .set(
            review::EXTENSION_ID,
            Some(serde_json::json!({ "reviews": { repo.to_str().unwrap(): 1 } })),
        )
        .unwrap();
    cx.update(|app| {
        crate::workspaces::initialize_for_test(app, vec![workspace.clone()]);
        install_example(app);
    });
    let window = open_loaded_window(cx, workspace, &repo);
    assert!(
        tab_is_flagged(window, cx),
        "the tab was drawn before the counts came back, and still learns of them"
    );
}

#[gpui::test]
fn marking_a_repository_reviewed_flags_its_tab(cx: &mut gpui::TestAppContext) {
    let repo = PathBuf::from("/tmp/extension-review-tab-marked");
    cx.update(install_example);
    let window = open_loaded_window(cx, named_workspace("Tab marked"), &repo);
    assert!(!tab_is_flagged(window, cx));

    let host = window
        .update(cx, |view, _, _| {
            view.extension_window.as_ref().unwrap().host()
        })
        .unwrap();
    cx.update(|app| review::mark_reviewed(&host, &repo, app));
    cx.run_until_parked();
    assert!(tab_is_flagged(window, cx));
}

/// The action bar's view tabs and the details strip show an icon on every
/// tab: the built-in one's own and each contribution's.
#[gpui::test]
fn view_and_details_tabs_show_their_icons(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(
                this,
                state_with_repo(RepoId(1), Path::new("/tmp/extension-tab-icons")),
                cx,
            )
        });
    });
    test_support::redraw(cx);
    for selector in [
        "repository_view_history_icon",
        "repository_view_0_icon",
        "repository_view_1_icon",
        "details_tab_details_icon",
        "details_tab_0_icon",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector}");
    }
}

/// An extension's menu opens as a menu in the main window, with its own
/// icons (`extensions/<id>/…`), and runs its entries.
#[gpui::test]
fn extension_menus_draw_the_extensions_icons(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(
                this,
                state_with_repo(RepoId(1), Path::new("/tmp/extension-menu-icons")),
                cx,
            )
        });
    });
    test_support::redraw(cx);
    click_debug_selector(cx, "repository_view_0");
    test_support::redraw(cx);
    click_debug_selector(cx, "example_review_more");
    cx.run_until_parked();
    test_support::redraw(cx);
    assert!(
        cx.debug_bounds("context_menu_entry_icon_Mark reviewed")
            .is_some()
    );
    // The entry runs its action.
    click_debug_selector(cx, "context_menu_mark_reviewed");
    cx.run_until_parked();
    let window_id = cx.update(|window, _| window.window_handle().window_id());
    cx.update(|_, app| {
        let workdir = Path::new("/tmp/extension-menu-icons");
        assert_eq!(review::reviews(app).read(app).count(window_id, workdir), 1);
    });
}

#[gpui::test]
fn repository_views_switch_with_history_and_are_kept(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(
                this,
                state_with_repo(RepoId(1), Path::new("/tmp/extension-review-router")),
                cx,
            )
        });
    });
    test_support::redraw(cx);
    assert!(cx.debug_bounds("repository_view_tabs").is_some());
    assert!(cx.debug_bounds("example_review_view").is_none());

    click_debug_selector(cx, "repository_view_0");
    test_support::redraw(cx);
    assert!(
        cx.debug_bounds("example_review_view").is_some(),
        "the extension view replaces History"
    );
    let built = cx.update(|_window, app| {
        let router = view.read(app).repository_views.as_ref().unwrap();
        let repo = view.read(app).active_repo().unwrap();
        router.active_view(repo).unwrap().entity_id()
    });

    click_debug_selector(cx, "repository_view_history");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("example_review_view").is_none());

    click_debug_selector(cx, "repository_view_0");
    test_support::redraw(cx);
    let again = cx.update(|_window, app| {
        let router = view.read(app).repository_views.as_ref().unwrap();
        let repo = view.read(app).active_repo().unwrap();
        router.active_view(repo).unwrap().entity_id()
    });
    assert_eq!(built, again, "the view is built once and kept");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(this, empty_state(), cx)
        });
    });
    test_support::redraw(cx);
    cx.update(|_window, app| {
        let router = view.read(app).repository_views.as_ref().unwrap();
        let repo = RepoState::new_opening(
            RepoId(1),
            RepoSpec {
                workdir: PathBuf::from("/tmp/extension-review-router"),
            },
        );
        assert!(
            router.active_view(&repo).is_none(),
            "a closed repository's view is dropped"
        );
    });
}

#[gpui::test]
fn commands_reach_the_palette_key_bindings_and_menus(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo = PathBuf::from("/tmp/extension-review-commands");
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(this, state_with_repo(RepoId(1), &repo), cx)
        });
        window.activate_window();
    });
    test_support::redraw(cx);

    cx.update(|_window, app| {
        let ids: Vec<&str> = extension_host::palette_entries(app)
            .iter()
            .map(|entry| entry.id)
            .collect();
        assert_eq!(
            ids,
            vec![
                "extension:com.example.review/mark-reviewed",
                "extension:com.example.review/show-summary",
                "extension:com.example.review/toggle-review-log",
                "extension:com.example.review/toggle-review-overlay"
            ]
        );
        let app_menu =
            extension_host::menu_entries(gitcomet_extension_api::MenuLocation::Application, app);
        assert_eq!(app_menu.len(), 1);
        assert_eq!(app_menu[0].id.as_ref(), SHOW_SUMMARY);
    });

    // The palette row runs the command in this window.
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.execute_command(
                "extension:com.example.review/mark-reviewed",
                Some(window),
                cx,
            )
        });
    });
    cx.run_until_parked();
    let window_id = cx.update(|window, _| window.window_handle().window_id());
    cx.update(|_window, app| assert_eq!(review::reviews(app).read(app).count(window_id, &repo), 1));

    // So does its key binding, with nothing focused in the window.
    cx.simulate_keystrokes("secondary-alt-r");
    cx.run_until_parked();
    cx.update(|_window, app| assert_eq!(review::reviews(app).read(app).count(window_id, &repo), 2));

    // A stale explicit target must never turn into the active repository.
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            assert!(this.run_extension_command_for(MARK_REVIEWED, Some(RepoId(999)), cx));
        });
    });
    cx.run_until_parked();
    cx.update(|_window, app| assert_eq!(review::reviews(app).read(app).count(window_id, &repo), 2));
}

#[gpui::test]
fn retained_panes_bottom_panels_and_overlays_do_not_keep_a_closed_windows_store_alive(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_extension_api::{ChangeSource, DiffPaneOptions};
    let workspace = named_workspace("Store lifetime");
    cx.update(|app| {
        crate::workspaces::initialize_for_test(app, vec![workspace.clone()]);
        install_example(app);
    });
    let window = open_window_with_repo(cx, workspace, Path::new("/tmp/host-store-lifetime"));
    let (host, weak_store, panels, overlays, key) = window
        .update(cx, |view, _, _| {
            let extensions = view.extension_window.as_ref().unwrap();
            (
                extensions.host(),
                Arc::downgrade(&view.store),
                extensions.bottom_panels(),
                extensions.canvas_overlays(),
                crate::view::extension_panels::repo_key(view.active_repo().unwrap()),
            )
        })
        .unwrap();
    let (pane, list) = cx.update(|app| {
        let repository = host.active_repository(app).unwrap().unwrap();
        let pane = host
            .create_diff_pane(
                &repository,
                DiffTarget::working_tree("a.rs".into(), DiffArea::Unstaged),
                DiffPaneOptions::default(),
                app,
            )
            .unwrap();
        let list = host
            .create_file_list(
                &repository,
                ChangeSource::Commit(CommitId("HEAD".into())),
                |_, _, _| {},
                app,
            )
            .unwrap();
        host.open_bottom_panel(
            &repository,
            &review::extension_id()
                .contribution(review::REVIEW_LOG_PANEL)
                .unwrap(),
            app,
        )
        .unwrap();
        host.show_canvas_overlay(
            &repository,
            &review::extension_id()
                .contribution(review::REVIEW_OVERLAY)
                .unwrap(),
            app,
        )
        .unwrap();
        (pane, list)
    });
    cx.run_until_parked();
    assert!(!panels.borrow().shown(key).is_empty());
    assert!(overlays.borrow().view(key, 0).is_some());
    // The app keeps a store that is busy as its window closes.
    let root = window.root(cx).unwrap();
    let mut window_cx = VisualTestContext::from_window(window.into(), cx);
    test_support::drain_store_worker(&root, &mut window_cx);
    drop(root);
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(
        weak_store.upgrade().is_none(),
        "retained panes must own only a weak store"
    );
    assert!(
        panels.borrow().shown(key).is_empty(),
        "closing breaks the panel/host cycle"
    );
    assert!(
        overlays.borrow().view(key, 0).is_none(),
        "closing breaks the overlay/host cycle"
    );
    cx.update(|app| {
        assert!(!host.is_open(app));
        pane.set_target(
            DiffTarget::working_tree("b.rs".into(), DiffArea::Unstaged),
            app,
        );
        list.set_source(ChangeSource::Commit(CommitId("other".into())), app);
    });
}

#[gpui::test]
fn different_close_requests_replace_pending_and_visible_confirmations(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut state = (*state_with_repo(RepoId(1), Path::new("/tmp/busy"))).clone();
    state.repos[0].push_in_flight = 1;
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(this, Arc::new(state), cx);
        });
    });
    test_support::redraw(cx);
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            assert!(this.request_late_close_guards(
                &TerminalShutdownAction::CloseRepo { repo_id: RepoId(1) },
                cx
            ));
            assert!(this.request_late_close_guards(&TerminalShutdownAction::CloseWindow, cx));
            assert_eq!(
                this.pending_close_guard_prompt.as_ref().unwrap().action,
                TerminalShutdownAction::CloseWindow
            );
        })
    });
    test_support::redraw(cx);
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            assert_eq!(
                this.popover_host.read(cx).close_guard_action(),
                Some(&TerminalShutdownAction::CloseWindow)
            );
            assert!(this.request_late_close_guards(&TerminalShutdownAction::QuitApp, cx));
            assert_eq!(
                this.pending_close_guard_prompt.as_ref().unwrap().action,
                TerminalShutdownAction::QuitApp
            );
        })
    });
    test_support::redraw(cx);
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            assert_eq!(
                this.popover_host.read(cx).close_guard_action(),
                Some(&TerminalShutdownAction::QuitApp)
            );
            assert!(this.request_late_close_guards(&TerminalShutdownAction::QuitApp, cx));
            assert!(
                this.pending_close_guard_prompt.is_none(),
                "the identical action is deduplicated"
            );
        })
    });
}

#[gpui::test]
fn extension_bottom_panels_share_the_strip_with_the_reflog(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(1);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(
                this,
                state_with_repo(repo_id, Path::new("/tmp/extension-bottom-panels")),
                cx,
            )
        });
    });
    test_support::redraw(cx);
    let host = cx.update(|_window, app| view.read(app).extension_window.as_ref().unwrap().host());
    let repository = cx.update(|_window, app| host.active_repository(app).unwrap().unwrap());
    let panel = review::extension_id()
        .contribution(review::REVIEW_LOG_PANEL)
        .unwrap();
    let is_open = |cx: &mut VisualTestContext| {
        cx.update(|_window, app| host.is_bottom_panel_open(&repository, &panel, app))
    };

    // Opened through its command; alone, it needs no strip.
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.execute_command(
                "extension:com.example.review/toggle-review-log",
                Some(window),
                cx,
            )
        });
    });
    assert!(is_open(cx), "the open is recorded at once");
    cx.run_until_parked();
    test_support::redraw(cx);
    assert!(cx.debug_bounds("example_review_log").is_some());
    assert!(cx.debug_bounds("bottom_panel_tab_extension_0").is_none());

    // With the reflog open both get tabs; the reflog opened last is in front.
    cx.update(|_window, app| view.update(app, |this, cx| this.open_reflog_panel(repo_id, cx)));
    test_support::redraw(cx);
    assert!(cx.debug_bounds("bottom_panel_tab_reflog").is_some());
    assert!(cx.debug_bounds("example_review_log").is_none());
    click_debug_selector(cx, "bottom_panel_tab_extension_0");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("example_review_log").is_some());

    // Its tab's close button closes it; the reflog shows alone again.
    click_debug_selector(cx, "bottom_panel_tab_extension_0_close");
    cx.run_until_parked();
    test_support::redraw(cx);
    assert!(!is_open(cx));
    assert!(cx.debug_bounds("example_review_log").is_none());
    assert!(cx.debug_bounds("bottom_panel_tab_reflog").is_none());

    // Closing the repository forgets its panels.
    cx.update(|_window, app| {
        host.open_bottom_panel(&repository, &panel, app).unwrap();
    });
    cx.run_until_parked();
    assert!(is_open(cx));
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(this, empty_state(), cx)
        });
    });
    test_support::redraw(cx);
    assert!(!is_open(cx));
    let unknown = review::extension_id().contribution("nope").unwrap();
    cx.update(|_window, app| {
        assert_eq!(
            host.open_bottom_panel(&repository, &unknown, app),
            Err(HostError::RepositoryClosed)
        );
    });
}

#[gpui::test]
fn details_tabs_and_sidebar_rows_sit_beside_the_built_ins(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(
                this,
                state_with_repo(RepoId(1), Path::new("/tmp/extension-details-sidebar")),
                cx,
            )
        });
    });
    test_support::redraw(cx);

    // The example's sidebar section is rows in the sidebar's own list.
    assert!(cx.debug_bounds("sidebar_pane").is_some());
    assert!(cx.debug_bounds("sidebar_contribution_header_0").is_some());

    // The details tab replaces the details pane's content until Details.
    assert!(cx.debug_bounds("details_tab_strip").is_some());
    assert!(cx.debug_bounds("example_review_details").is_none());
    click_debug_selector(cx, "details_tab_0");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("example_review_details").is_some());
    click_debug_selector(cx, "details_tab_details");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("example_review_details").is_none());

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(this, empty_state(), cx)
        });
    });
    test_support::redraw(cx);
    cx.update(|_window, app| {
        let this = view.read(app);
        let repo = RepoState::new_opening(
            RepoId(1),
            RepoSpec {
                workdir: PathBuf::from("/tmp/extension-details-sidebar"),
            },
        );
        let details = this.details_tabs.as_ref().unwrap();
        assert!(
            details.built(&repo, 0).is_none(),
            "a closed repository's tab is dropped"
        );
    });
}

#[gpui::test]
fn hosted_dialogs_open_in_the_popover_host_and_close(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    test_support::redraw(cx);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            assert!(this.run_extension_command(SHOW_SUMMARY, cx))
        })
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    assert!(cx.debug_bounds("extension_dialog_content").is_some());
    assert!(cx.update(|_window, app| test_support::popover_is_open(view.read(app), app)));

    click_debug_selector(cx, "extension_dialog_close");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("extension_dialog_content").is_none());
    assert!(!cx.update(|_window, app| test_support::popover_is_open(view.read(app), app)));
}

#[gpui::test]
fn an_anchored_menu_gets_the_click_over_a_recent_copy_notice(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.simulate_resize(gpui::size(px(1040.0), px(720.0)));
    let host = cx.update(|_, app| view.read(app).extension_window.as_ref().unwrap().host());
    test_support::assert_hosted_menu_over_copy_notice(cx, host, "context_menu_copy_path");
}

#[gpui::test]
fn hosted_menu_entries_show_their_tooltips_on_hover(cx: &mut gpui::TestAppContext) {
    use gitcomet_extension_api::{HostedAction, HostedMenuItem};
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    test_support::redraw(cx);
    let host = cx.update(|_window, app| view.read(app).extension_window.as_ref().unwrap().host());
    cx.update(|_window, app| {
        host.open_menu(
            gpui::point(px(100.0), px(100.0)),
            vec![
                HostedMenuItem::Header("CI".into()),
                HostedMenuItem::action(HostedAction::new("Re-run failed jobs", |_| {}))
                    .with_tooltip("Runs the failed jobs again"),
                HostedMenuItem::action(HostedAction::new("Open run", |_| {})),
                HostedMenuItem::action(HostedAction::new("Cancel run", |_| {}))
                    .disabled(true)
                    .with_tooltip("The run has finished"),
            ],
            app,
        )
        .expect("the window is open");
    });
    cx.run_until_parked();
    test_support::redraw(cx);

    for (selector, expected) in [
        (
            "context_menu_re_run_failed_jobs",
            Some("Runs the failed jobs again"),
        ),
        ("context_menu_open_run", None),
        ("context_menu_cancel_run", Some("The run has finished")),
    ] {
        let center = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("expected {selector} to be rendered"))
            .center();
        cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
        test_support::wait_for_native_tooltip(cx);
        assert_eq!(
            test_support::tooltip_text(cx, &view).as_deref(),
            expected,
            "{selector}"
        );
    }
}

/// A close confirmation is modal: an extension's dialog or menu asked for
/// under it is not shown and nothing is kept for it, and a menu's extension
/// is told it closed, as when another popover displaces it.
#[gpui::test]
fn a_close_confirmation_refuses_an_extensions_dialog_and_menu(cx: &mut gpui::TestAppContext) {
    use gitcomet_extension_api::{HostedAction, HostedMenuItem};
    use std::cell::Cell;
    use std::rc::Rc;
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    test_support::redraw(cx);
    let guard = CloseGuardPrompt {
        action: TerminalShutdownAction::CloseWindow,
        reasons: vec!["A task is still running.".into()],
    };
    let confirmation = Some(PopoverKind::CloseGuardConfirm(guard.clone()));
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.pending_close_guard_prompt = Some(guard);
            cx.notify();
        })
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    let shown = |cx: &mut VisualTestContext| {
        cx.update(|_window, app| {
            let view = view.read(app);
            (
                test_support::popover_kind(view, app),
                view.popover_host
                    .read(app)
                    .holds_extension_dialog_for_tests(),
            )
        })
    };
    assert_eq!(shown(cx), (confirmation.clone(), false));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            assert!(this.run_extension_command(SHOW_SUMMARY, cx))
        })
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    assert_eq!(shown(cx), (confirmation.clone(), false), "dialog refused");
    assert!(cx.debug_bounds("extension_dialog_content").is_none());

    let host = cx.update(|_window, app| view.read(app).extension_window.as_ref().unwrap().host());
    let closed = Rc::new(Cell::new(0));
    let told = closed.clone();
    cx.update(|_window, app| {
        host.open_menu_with_on_closed(
            gpui::point(px(100.0), px(100.0)),
            vec![HostedMenuItem::action(HostedAction::new("Do it", |_| {}))],
            move |_| told.set(told.get() + 1),
            app,
        )
        .expect("the window is open");
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    assert_eq!(shown(cx), (confirmation, false), "menu refused");
    assert_eq!(closed.get(), 1, "its extension is told it closed");
}

/// An extension is told once its menu has closed, however it closed, on a
/// later turn: dismissed, chosen from, or replaced by another popover.
#[gpui::test]
fn a_hosted_menu_tells_its_extension_once_it_closes(cx: &mut gpui::TestAppContext) {
    use gitcomet_extension_api::{HostedAction, HostedMenuItem};
    use std::cell::Cell;
    use std::rc::Rc;
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    test_support::redraw(cx);
    let host = cx.update(|_window, app| view.read(app).extension_window.as_ref().unwrap().host());
    let closed = Rc::new(Cell::new(0));
    let chosen = Rc::new(Cell::new(0));
    let open = |cx: &mut VisualTestContext| {
        let (closed, chosen) = (closed.clone(), chosen.clone());
        cx.update(|_window, app| {
            host.open_menu_with_on_closed(
                gpui::point(px(100.0), px(100.0)),
                vec![HostedMenuItem::action(HostedAction::new(
                    "Do it",
                    move |_| chosen.set(chosen.get() + 1),
                ))],
                move |_| closed.set(closed.get() + 1),
                app,
            )
            .expect("the window is open");
        });
        cx.run_until_parked();
        test_support::redraw(cx);
    };
    let is_open = |cx: &mut VisualTestContext| {
        cx.update(|_window, app| test_support::popover_is_open(view.read(app), app))
    };

    // Dismissed.
    open(cx);
    assert!(is_open(cx));
    assert_eq!(closed.get(), 0, "told nothing while open");
    cx.update(|_window, app| {
        let popover_host = view.read(app).popover_host.clone();
        popover_host.update(app, |host, cx| host.close_popover(cx));
    });
    cx.run_until_parked();
    assert_eq!(closed.get(), 1);

    // Chosen from.
    open(cx);
    click_debug_selector(cx, "context_menu_do_it");
    cx.run_until_parked();
    assert_eq!((chosen.get(), closed.get()), (1, 2));

    // Replaced by another menu: only the first is told.
    open(cx);
    open(cx);
    assert!(is_open(cx));
    assert_eq!(closed.get(), 3);

    // Replaced by one of the host's own popovers.
    cx.update(|window, app| {
        let popover_host = view.read(app).popover_host.clone();
        popover_host.update(app, |host, cx| {
            host.open_popover_at(
                PopoverKind::CloneRepo,
                gpui::point(px(100.0), px(100.0)),
                window,
                cx,
            )
        });
    });
    cx.run_until_parked();
    assert_eq!(closed.get(), 4);
}

#[gpui::test]
fn entry_gates_refuse_marked_repositories_with_a_notice(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let marked = tempfile::tempdir().unwrap();
    std::fs::write(marked.path().join(review::DENY_MARKER), "").unwrap();
    let plain = tempfile::tempdir().unwrap();
    cx.update(|app| {
        use gitcomet_extension_api::{EntryOrigin, GateDecision};
        assert!(matches!(
            extension_host::entry_decision(marked.path(), EntryOrigin::Chooser, app),
            GateDecision::Deny { .. }
        ));
        assert_eq!(
            extension_host::entry_decision(plain.path(), EntryOrigin::Chooser, app),
            GateDecision::Allow
        );
        let (allowed, denied) = extension_host::filter_entries(
            vec![marked.path().to_path_buf(), plain.path().to_path_buf()],
            EntryOrigin::CommandLine,
            app,
        );
        assert_eq!(allowed, vec![plain.path().to_path_buf()]);
        assert_eq!(denied.len(), 1);
    });

    // A window asked to open the marked repository opens nothing and says why.
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let store_for_assert = store.clone();
    let marked_path = marked.path().to_path_buf();
    let (view, cx) =
        cx.open_view(|window, cx| GitCometView::new(store, events, Some(marked_path), window, cx));
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(50));
    assert!(store_for_assert.snapshot().repos.is_empty());
    cx.update(|_window, app| {
        let toasts = view.read(app).toast_host.read(app).toasts_for_tests(app);
        assert!(
            toasts
                .iter()
                .any(|(kind, text)| *kind == components::ToastKind::Warning
                    && text.contains(review::DENY_MARKER)),
            "{toasts:?}"
        );
    });
}

/// Opening a submodule's diff in its own tab is an entry like any other: a
/// gate that refuses the submodule stops it before a tab opens.
#[gpui::test]
fn opening_a_submodule_tab_passes_the_entry_gates(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let parent = tempfile::tempdir().unwrap();
    let submodule = parent.path().join("vendored");
    std::fs::create_dir_all(&submodule).unwrap();
    std::fs::write(submodule.join(review::DENY_MARKER), "").unwrap();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(this, state_with_repo(RepoId(1), parent.path()), cx);
        });
    });
    let diff_renderer = cx.update(|_window, app| view.read(app).diff_renderer.clone());
    cx.update(|_window, app| {
        diff_renderer.update(app, |pane, cx| {
            pane.open_submodule_inner_diff(
                submodule.clone(),
                DiffTarget::working_tree("a.rs".into(), DiffArea::Unstaged),
                cx,
            )
        });
    });
    cx.run_until_parked();
    cx.update(|_window, app| {
        let view = view.read(app);
        assert!(view.pending_submodule.is_none());
        let toasts = view.toast_host.read(app).toasts_for_tests(app);
        assert!(
            toasts
                .iter()
                .any(|(kind, text)| *kind == components::ToastKind::Warning
                    && text.contains(review::DENY_MARKER)),
            "{toasts:?}"
        );
    });
}

#[gpui::test]
fn close_guards_ask_once_after_the_host_guards(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo = PathBuf::from("/tmp/extension-review-close");
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(this, state_with_repo(RepoId(1), &repo), cx)
        });
        review::reviews(app).update(app, |reviews, _| reviews.confirm_close_unreviewed = true);
    });
    test_support::redraw(cx);

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.request_close_repos(vec![RepoId(1)], None, cx);
            let prompt = this
                .pending_close_guard_prompt
                .clone()
                .expect("the extension asks before closing an unreviewed repository");
            assert_eq!(
                prompt.action,
                TerminalShutdownAction::CloseRepo { repo_id: RepoId(1) }
            );
            assert_eq!(prompt.reasons.len(), 1);
            assert!(prompt.reasons[0].contains("has not been reviewed"));
        });
    });
    test_support::redraw(cx);
    assert!(cx.debug_bounds("close_guard_reasons").is_some());

    // Asking again while the prompt is up keeps the one prompt.
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.request_close_repos(vec![RepoId(1)], None, cx);
            assert!(this.pending_close_guard_prompt.is_none());
        });
    });
    test_support::redraw(cx);
    assert!(cx.debug_bounds("close_guard_reasons").is_some());

    // Confirming closes without asking again.
    click_debug_selector(cx, "close_guard_confirm");
    test_support::redraw(cx);
    cx.update(|_window, app| {
        assert!(view.read(app).pending_close_guard_prompt.is_none());
        assert!(!test_support::popover_is_open(view.read(app), app));
    });
}

#[gpui::test]
fn running_git_operations_ask_before_the_window_closes(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut state = (*state_with_repo(RepoId(1), Path::new("/tmp/pushing-repo"))).clone();
    state.repos[0].push_in_flight = 1;
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(this, Arc::new(state), cx);
        });
    });
    test_support::drain_store_worker(&view, cx);
    cx.update(|window, app| {
        let window_id = window.window_handle().window_id();
        view.update(app, |this, cx| {
            assert!(this.request_close_window_or_warn(window_id, cx));
            let prompt = this.pending_close_guard_prompt.clone().unwrap();
            assert_eq!(prompt.action, TerminalShutdownAction::CloseWindow);
            assert_eq!(
                prompt.reasons,
                vec![SharedString::from("pushing-repo is still running a push.")]
            );
        });
    });
}

/// Adding a submodule clones it; closing its repository mid-clone would kill
/// that clone, so it asks like a push does.
#[gpui::test]
fn a_running_submodule_clone_asks_before_its_repository_closes(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut state = (*state_with_repo(RepoId(1), Path::new("/tmp/parent-repo"))).clone();
    state.repos[0].submodule_add_in_flight =
        Some(gitcomet_state::model::SubmoduleAddProgressState {
            url: "https://example.com/lib.git".into(),
            path: "vendor/lib".into(),
        });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(this, Arc::new(state), cx);
        });
    });
    test_support::redraw(cx);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.request_close_repos(vec![RepoId(1)], None, cx);
            let prompt = this.pending_close_guard_prompt.clone().unwrap();
            assert_eq!(
                prompt.reasons,
                vec![SharedString::from(
                    "parent-repo is still running a submodule clone."
                )]
            );
        });
    });
}

#[gpui::test]
fn state_observers_are_notified_once_per_update_cycle(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    test_support::redraw(cx);
    let host = cx.update(|_window, app| view.read(app).extension_window.as_ref().unwrap().host());
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = std::rc::Rc::clone(&calls);
    let subscription = host
        .observe_state(move |_, _| seen.set(seen.get() + 1))
        .expect("the window is open");

    // Two snapshots applied in one update are one notification.
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            for repo in 1..=2 {
                let state = state_with_repo(RepoId(repo), Path::new("/tmp/observed"));
                test_support::apply_state_snapshot_for_test(this, state, cx);
            }
        });
    });
    cx.run_until_parked();
    assert_eq!(calls.get(), 1);

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::apply_state_snapshot_for_test(this, empty_state(), cx)
        });
    });
    cx.run_until_parked();
    assert_eq!(calls.get(), 2);

    drop(subscription);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let state = state_with_repo(RepoId(3), Path::new("/tmp/observed"));
            test_support::apply_state_snapshot_for_test(this, state, cx);
        });
    });
    cx.run_until_parked();
    assert_eq!(calls.get(), 2, "a dropped subscription is not called");
}

#[gpui::test]
fn selective_observers_hear_only_changes_to_their_selection(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    test_support::redraw(cx);
    let host = cx.update(|_window, app| view.read(app).extension_window.as_ref().unwrap().host());
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let record = std::rc::Rc::clone(&seen);
    let _subscription = cx
        .update(|_window, app| {
            host.observe_selected(
                |state| state.repos.len(),
                move |_, count, _| record.borrow_mut().push(*count),
                app,
            )
        })
        .expect("the window is open");
    let apply = |cx: &mut VisualTestContext, state: Arc<AppState>| {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                test_support::apply_state_snapshot_for_test(this, state, cx)
            });
        });
        cx.run_until_parked();
    };

    apply(cx, state_with_repo(RepoId(1), Path::new("/tmp/selected")));
    // Another repository, same count: the selection did not change.
    apply(cx, state_with_repo(RepoId(2), Path::new("/tmp/selected-2")));
    apply(cx, empty_state());
    assert_eq!(*seen.borrow(), vec![1, 0]);
}

#[gpui::test]
fn the_syntax_service_highlights_known_languages_only(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    test_support::redraw(cx);
    let host = cx.update(|_window, app| view.read(app).extension_window.as_ref().unwrap().host());
    cx.update(|_window, app| {
        let rust = host.highlight_line(Path::new("src/lib.rs"), "fn main() {}", app);
        assert!(
            rust.iter().any(|(range, _)| *range == (0..2)),
            "the keyword is highlighted: {rust:?}"
        );
        assert!(
            host.highlight_line(Path::new("notes.unknown-ext"), "fn main() {}", app)
                .is_empty()
        );
    });
}

#[gpui::test]
fn repository_watches_lease_the_watcher_until_dropped(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let store_for_assert = store.clone();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    store_for_assert.dispatch(Msg::OpenRepo(PathBuf::from("/tmp/extension-watched-repo")));
    wait_until("the repository to open", || {
        !store_for_assert.snapshot().repos.is_empty()
    });
    sync_view_snapshot(cx, &view);
    let (host, repository) = cx.update(|_window, app| {
        let host = view.read(app).extension_window.as_ref().unwrap().host();
        let repository = host
            .active_repository(app)
            .unwrap()
            .expect("an open repository");
        (host, repository)
    });

    let watch = cx.update(|_window, app| host.watch_repository(&repository, app).unwrap());
    let repo_id = repository.repo_id();
    wait_until("the lease to count", || {
        store_for_assert.snapshot().watch_leases.get(&repo_id) == Some(&1)
    });
    drop(watch);
    wait_until("the lease to be released", || {
        store_for_assert.snapshot().watch_leases.is_empty()
    });
}

#[gpui::test]
fn extension_branch_defaults_are_editable_and_scoped_to_one_window(cx: &mut gpui::TestAppContext) {
    cx.update(install_example);
    let first = open_window_with_repo(
        cx,
        named_workspace("first"),
        Path::new("/tmp/first-defaults"),
    );
    let second = open_window_with_repo(
        cx,
        named_workspace("second"),
        Path::new("/tmp/second-defaults"),
    );
    let host = first
        .update(cx, |view, _, _| {
            view.extension_window.as_ref().unwrap().host()
        })
        .unwrap();
    cx.update(|app| {
        host.set_branch_search(
            "^(main|release/[^/]+)$".into(),
            gitcomet_core::text_search::TextSearchOptions {
                regex: true,
                match_case: true,
                ..Default::default()
            },
            app,
        )
        .unwrap()
    });
    cx.run_until_parked();
    first
        .update(cx, |view, _, app| {
            let sidebar = view.sidebar_pane.read(app);
            assert_eq!(sidebar.branch_filter_query, "^(main|release/[^/]+)$");
        })
        .unwrap();
    second
        .update(cx, |view, _, app| {
            assert!(view.sidebar_pane.read(app).branch_filter_query.is_empty())
        })
        .unwrap();
    cx.update(|app| {
        assert!(matches!(
            host.set_external_editor(Some("not-an-installed-editor".into()), app),
            Err(HostError::InvalidRequest(_))
        ));
        host.set_external_editor(None, app).unwrap();
        host.set_branch_search(String::new(), Default::default(), app)
            .unwrap();
    });
    cx.run_until_parked();
    first
        .update(cx, |view, _, app| {
            assert!(view.sidebar_pane.read(app).branch_filter_query.is_empty())
        })
        .unwrap();
}
