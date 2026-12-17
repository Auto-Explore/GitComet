//! Git Flow's Setup and Settings dialogs, their menu entry and palette rows.

use super::*;
use crate::view::command_palette::{COMMANDS, Needs, PaletteContext, unavailable_reason};
use crate::view::commands::Command;
use crate::view::panels::popover::git_flow::form::FormMode;
use crate::view::panels::popover::git_flow::setup::SetupPreset;
use gitcomet_core::domain::{Branch, CommitId, RepoSpec, RepositoryMode};
use gitcomet_core::git_flow::config::{FlowConfig, MergeStrategy};
use gitcomet_core::git_flow::defaults::FlowDefaults;
use gitcomet_core::git_flow::inputs::{ConfigEntry, GitFlowInputs};
use gitcomet_core::git_flow::plan::FlowOptions;
use gitcomet_core::git_flow::preflight::{FlowPrediction, plan_checks};
use gitcomet_core::git_flow::settings::FlowPreset;
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use gitcomet_state::model::{AppState, Loadable, RepoState};

pub(super) const REPO: RepoId = RepoId(4712);

pub(super) fn branch(name: &str) -> Branch {
    Branch {
        name: name.to_owned(),
        target: CommitId(Arc::from("1".repeat(40))),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }
}

pub(super) fn repo_with(workdir: std::path::PathBuf, branches: &[&str]) -> RepoState {
    let mut repo = RepoState::new_opening(REPO, RepoSpec { workdir });
    repo.open = Loadable::Ready(());
    repo.head_branch = Loadable::Ready("main".to_owned());
    repo.branches = Loadable::Ready(Arc::new(branches.iter().map(|name| branch(name)).collect()));
    repo.remote_branches = Loadable::Ready(Arc::new(Vec::new()));
    repo
}

pub(super) fn snapshot(pairs: &[(&str, &str)]) -> Loadable<Arc<GitFlowSnapshot>> {
    let config = pairs
        .iter()
        .map(|(key, value)| ConfigEntry::new(*key, Some(value)))
        .collect();
    Loadable::Ready(Arc::new(GitFlowSnapshot::from_inputs(&GitFlowInputs {
        config,
        ..GitFlowInputs::default()
    })))
}

/// A window over `repo`, whose commands run against `tracking`.
pub(super) fn window_with(
    cx: &mut gpui::TestAppContext,
    repo: RepoState,
    tracking: Arc<super::branch::TrackingRepo>,
) -> (gpui::Entity<GitCometView>, &mut gpui::VisualTestContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|_window, app| crate::app::bind_text_input_keys_for_test(app));
    apply_repo(&view, repo, cx);
    cx.update(|window, app| {
        view.read(app).store.insert_repo_for_test(REPO, tracking);
        let _ = window.draw(app);
    });
    (view, cx)
}

/// Makes `repo` the window's only, active repository, in the store and the
/// view, and draws.
pub(super) fn apply_repo(
    view: &gpui::Entity<GitCometView>,
    repo: RepoState,
    cx: &mut gpui::VisualTestContext,
) {
    let state = Arc::new(AppState {
        repos: vec![repo],
        active_repo: Some(REPO),
        ..AppState::test_default()
    });
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.store.replace_snapshot_for_test(Arc::clone(&state));
            crate::view::test_support::push_test_state(this, state, cx);
        });
        let _ = window.draw(app);
    });
}

pub(super) fn open(
    view: &gpui::Entity<GitCometView>,
    kind: GitFlowPopoverKind,
    cx: &mut gpui::VisualTestContext,
) {
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_centered(PopoverKind::git_flow(REPO, kind), window, cx);
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
}

pub(super) fn complete_preflight(
    view: &gpui::Entity<GitCometView>,
    options: FlowOptions,
    prediction: FlowPrediction,
    cx: &mut gpui::VisualTestContext,
) {
    let mut repo = cx.update(|_, app| view.read(app).popover_host.read(app).state.repos[0].clone());
    let config = repo.git_flow.ready().unwrap().config.as_ref().unwrap();
    let facts = repo.git_flow_facts.as_ref().unwrap().facts.ready().unwrap();
    let plan = options.plan(config, facts).unwrap();
    let checks = plan_checks(&plan);
    assert!(!checks.is_empty());
    repo.git_flow_preflight = gitcomet_state::model::FlowPreflight::Ready {
        result: Ok(vec![prediction; checks.len()].into()),
        checks: checks.into(),
    };
    repo.git_flow_facts_rev += 1;
    apply_repo(view, repo, cx);
    cx.run_until_parked();
}

fn form_config(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext) -> FlowConfig {
    cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        host.git_flow
            .settings
            .as_ref()
            .expect("an open form")
            .config(app)
    })
}

fn form_mode(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext) -> FormMode {
    cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        host.git_flow.settings.as_ref().expect("an open form").mode
    })
}

pub(super) fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    let center = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("expected {selector}"))
        .center();
    cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.run_until_parked();
}

pub(super) fn is_open(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext) -> bool {
    cx.update(|_window, app| view.read(app).popover_host.read(app).is_open())
}

fn base_names(config: &FlowConfig) -> Vec<&str> {
    config.bases.iter().map(|base| base.name.as_str()).collect()
}

fn topic_ids(config: &FlowConfig) -> Vec<&str> {
    config
        .topics
        .iter()
        .map(|topic| topic.id.as_str())
        .collect()
}

#[gpui::test]
fn setup_starts_from_the_classic_preset_on_the_repository_production_branch(
    cx: &mut gpui::TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let (view, cx) = window_with(cx, repo_with(temp.path().into(), &["master"]), tracking);

    open(&view, GitFlowPopoverKind::Setup, cx);

    assert_eq!(
        form_mode(&view, cx),
        FormMode::Setup {
            preset: SetupPreset::Fixed(FlowPreset::Classic)
        }
    );
    let config = form_config(&view, cx);
    assert_eq!(config, FlowPreset::Classic.config("master"));
    cx.debug_bounds("git_flow_creations")
        .expect("the dialog names the develop branch it creates");
    assert!(cx.debug_bounds("git_flow_errors").is_none());
}

#[gpui::test]
fn choosing_a_preset_replaces_the_rows(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let (view, cx) = window_with(cx, repo_with(temp.path().into(), &["main"]), tracking);
    open(&view, GitFlowPopoverKind::Setup, cx);

    click(cx, "git_flow_preset_github");

    let config = form_config(&view, cx);
    assert_eq!(base_names(&config), ["main"]);
    assert_eq!(topic_ids(&config), ["feature"]);
    assert_eq!(
        form_mode(&view, cx),
        FormMode::Setup {
            preset: SetupPreset::Fixed(FlowPreset::GitHubFlow)
        }
    );
}

#[gpui::test]
fn an_empty_prefix_blocks_saving_and_says_why(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let (view, cx) = window_with(
        cx,
        repo_with(temp.path().into(), &["main"]),
        tracking.clone(),
    );
    open(&view, GitFlowPopoverKind::Setup, cx);

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                let form = host.git_flow.settings.as_ref().unwrap();
                form.topics[0]
                    .prefix
                    .update(cx, |input, cx| input.set_text("", cx));
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.debug_bounds("git_flow_errors")
        .expect("the dialog lists what stops the save");

    click(cx, "git_flow_setup_submit");
    // Enter in a field submits without the button.
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host
                .update(cx, |host, cx| host.submit_git_flow_settings(window, cx));
        });
    });
    cx.run_until_parked();
    assert!(is_open(&view, cx), "a refused save keeps the dialog open");
    assert_eq!(tracking.actions(), Vec::<String>::new());
}

fn set_prefix(
    view: &gpui::Entity<GitCometView>,
    row: usize,
    prefix: &'static str,
    cx: &mut gpui::VisualTestContext,
) {
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                let form = host.git_flow.settings.as_ref().unwrap();
                form.topics[row]
                    .prefix
                    .update(cx, |input, cx| input.set_text(prefix, cx));
            });
        });
    });
    cx.run_until_parked();
}

/// Whether each type row's prefix field is marked invalid.
fn invalid_prefixes(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> Vec<bool> {
    cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        let form = host.git_flow.settings.as_ref().unwrap();
        form.topics
            .iter()
            .map(|row| row.prefix.read(app).is_invalid())
            .collect()
    })
}

#[gpui::test]
fn a_field_that_stops_the_save_is_marked_until_fixed(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let (view, cx) = window_with(cx, repo_with(temp.path().into(), &["main"]), tracking);
    open(&view, GitFlowPopoverKind::Setup, cx);
    assert!(!invalid_prefixes(&view, cx).contains(&true));

    set_prefix(&view, 1, "feature/", cx);
    let marked = invalid_prefixes(&view, cx);
    assert_eq!(
        &marked[..3],
        [true, true, false],
        "both copies of a duplicate prefix"
    );

    set_prefix(&view, 1, "bugfix/", cx);
    assert!(!invalid_prefixes(&view, cx).contains(&true));
}

#[gpui::test]
fn finish_by_lists_the_four_methods_and_takes_the_one_picked(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let (view, cx) = window_with(cx, repo_with(temp.path().into(), &["main"]), tracking);
    open(&view, GitFlowPopoverKind::Setup, cx);
    let key = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        host.git_flow.settings.as_ref().expect("a form").topics[0].key
    });
    let list = format!("git_flow_type_merge_{key}_list");
    assert!(cx.debug_bounds(list.clone().leak()).is_none());

    click(cx, format!("git_flow_type_merge_{key}").leak());
    for method in ["merge", "rebase", "squash", "none"] {
        let choice = format!("git_flow_type_merge_{key}_{method}");
        assert!(cx.debug_bounds(choice.leak()).is_some(), "{method}");
    }
    click(cx, format!("git_flow_type_merge_{key}_squash").leak());

    assert!(cx.debug_bounds(list.leak()).is_none(), "the list closes");
    assert_eq!(
        form_config(&view, cx).topics[0].upstream_strategy,
        MergeStrategy::Squash
    );
}

#[gpui::test]
fn setting_up_writes_the_settings_and_closes(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let (view, cx) = window_with(
        cx,
        repo_with(temp.path().into(), &["main"]),
        tracking.clone(),
    );
    open(&view, GitFlowPopoverKind::Setup, cx);

    click(cx, "git_flow_setup_submit");

    assert!(!is_open(&view, cx));
    super::branch::wait_until("the settings to be written", || {
        tracking
            .actions()
            .contains(&"config:gitflow.branch.develop.parent=main".to_owned())
    });
    let actions = tracking.actions();
    assert!(actions.contains(&"config:gitflow.branch.master=main".to_owned()));
    assert!(actions.contains(&"config:gitflow.prefix.feature=feature/".to_owned()));
}

#[gpui::test]
fn settings_list_problems_and_offer_to_make_the_keys_match(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = repo_with(temp.path().into(), &["main", "develop"]);
    repo.git_flow = snapshot(&[
        ("gitflow.version", "1.0"),
        ("gitflow.branch.main.type", "base"),
        ("gitflow.branch.develop.type", "base"),
        ("gitflow.branch.develop.parent", "main"),
        ("gitflow.branch.feature.type", "topic"),
        ("gitflow.branch.feature.parent", "develop"),
        ("gitflow.branch.feature.prefix", "feat/"),
        ("gitflow.prefix.feature", "feature/"),
    ]);
    let (view, cx) = window_with(cx, repo, tracking.clone());
    open(&view, GitFlowPopoverKind::Settings, cx);

    assert_eq!(form_mode(&view, cx), FormMode::Settings);
    let config = form_config(&view, cx);
    assert_eq!(base_names(&config), ["main", "develop"]);
    assert_eq!(config.topics[0].prefix, "feat/");
    cx.debug_bounds("git_flow_problems")
        .expect("the AVH key that disagrees is listed");

    click(cx, "git_flow_make_match");

    assert!(is_open(&view, cx), "the form's edits stay");
    super::branch::wait_until("the settings to be rewritten", || {
        tracking
            .actions()
            .contains(&"config:gitflow.branch.feature.prefix=feat/".to_owned())
    });
}

#[gpui::test]
fn an_existing_base_relationship_keeps_both_never_strategies(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = repo_with(temp.path().into(), &["main", "develop"]);
    repo.git_flow = classic_snapshot();
    let Loadable::Ready(snapshot) = &mut repo.git_flow else {
        unreachable!()
    };
    let bases = &mut Arc::make_mut(snapshot).config.as_mut().unwrap().bases;
    let base = bases.iter_mut().find(|base| base.parent.is_some()).unwrap();
    base.upstream_strategy = MergeStrategy::None;
    base.downstream_strategy = MergeStrategy::None;
    let expected = bases.clone();
    let (view, cx) = window_with(cx, repo, tracking);
    open(&view, GitFlowPopoverKind::Settings, cx);
    assert_eq!(form_config(&view, cx).bases, expected);
}

#[gpui::test]
fn escape_closes_the_setup_dialog(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let (view, cx) = window_with(cx, repo_with(temp.path().into(), &["main"]), tracking);
    open(&view, GitFlowPopoverKind::Setup, cx);
    assert!(is_open(&view, cx));

    simulate_key_press(cx, "escape");

    assert!(!is_open(&view, cx));
}

/// The Local branches menu's Git Flow entry: its label, whether it is off and
/// why.
fn section_entry(
    cx: &mut gpui::TestAppContext,
    edit: impl FnOnce(&mut RepoState),
) -> (String, bool, Option<String>) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = repo_with(temp.path().into(), &["main"]);
    edit(&mut repo);
    let (view, cx) = window_with(cx, repo, tracking);
    let model = cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.context_menu_model(
                    &PopoverKind::BranchSectionMenu {
                        repo_id: REPO,
                        section: BranchSection::Local,
                    },
                    cx,
                )
            })
        })
        .expect("a menu")
    });
    model
        .items
        .iter()
        .enumerate()
        .find_map(|(ix, item)| match item {
            ContextMenuItem::Entry {
                label,
                disabled,
                action,
                ..
            } if matches!(
                action.as_ref(),
                ContextMenuAction::OpenPopover {
                    kind: PopoverKind::Repo {
                        kind: RepoPopoverKind::GitFlow(_),
                        ..
                    }
                }
            ) =>
            {
                Some((
                    label.to_string(),
                    *disabled,
                    model.entry_tooltips.get(&ix).map(ToString::to_string),
                ))
            }
            _ => None,
        })
        .expect("a Git Flow entry")
}

#[gpui::test]
fn the_local_branches_menu_offers_setup_then_settings(cx: &mut gpui::TestAppContext) {
    assert_eq!(
        section_entry(cx, |_| {}),
        ("Set up Git Flow".to_owned(), false, None)
    );
}

#[gpui::test]
fn setup_waits_for_the_first_commit(cx: &mut gpui::TestAppContext) {
    assert_eq!(
        section_entry(cx, |repo| repo.branches =
            Loadable::Ready(Arc::new(Vec::new()))),
        (
            "Set up Git Flow".to_owned(),
            true,
            Some("Make the first commit, then set up Git Flow.".to_owned())
        )
    );
}

#[gpui::test]
fn a_set_up_repository_offers_its_settings(cx: &mut gpui::TestAppContext) {
    assert_eq!(
        section_entry(cx, |repo| repo.git_flow =
            snapshot(&[("gitflow.branch.master", "main")])),
        ("Git Flow settings".to_owned(), false, None)
    );
}

#[gpui::test]
fn a_bare_repository_refuses_git_flow(cx: &mut gpui::TestAppContext) {
    assert_eq!(
        section_entry(cx, |repo| repo.repository_mode = Some(RepositoryMode::Bare)),
        (
            "Set up Git Flow".to_owned(),
            true,
            Some(gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE.to_owned())
        )
    );
}

#[test]
fn the_palette_rows_follow_commits_and_setup() {
    let entry = |command: Command| {
        COMMANDS
            .iter()
            .find(|entry| entry.id == command.id())
            .unwrap()
    };
    assert_eq!(entry(Command::SetUpGitFlow).needs, Needs::FirstCommit);
    assert_eq!(entry(Command::GitFlowSettings).needs, Needs::GitFlow);
    let ready = PaletteContext {
        has_active_repo: true,
        has_commits: true,
        uses_git_flow: true,
        ..PaletteContext::default()
    };
    assert_eq!(unavailable_reason(Needs::FirstCommit, &ready), None);
    assert_eq!(unavailable_reason(Needs::GitFlow, &ready), None);
    let empty = PaletteContext {
        has_active_repo: true,
        ..PaletteContext::default()
    };
    assert_eq!(
        unavailable_reason(Needs::FirstCommit, &empty),
        Some("Make the first commit, then set up Git Flow.")
    );
    assert_eq!(
        unavailable_reason(Needs::GitFlow, &empty),
        Some("Set up Git Flow first.")
    );
}

pub(super) fn classic_snapshot() -> Loadable<Arc<GitFlowSnapshot>> {
    snapshot(&[
        ("gitflow.branch.master", "main"),
        ("gitflow.branch.develop", "develop"),
    ])
}

pub(super) fn menu_labels(
    view: &gpui::Entity<GitCometView>,
    kind: PopoverKind,
    cx: &mut gpui::VisualTestContext,
) -> Vec<String> {
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.context_menu_model(&kind, cx)
                    .expect("a menu")
                    .entry_labels()
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
            })
        })
    })
}

pub(super) fn open_kind(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> Option<PopoverKind> {
    cx.update(|_window, app| crate::view::test_support::popover_kind(view.read(app), app))
}

#[gpui::test]
fn the_badge_shows_only_once_git_flow_is_set_up(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let repo = repo_with(temp.path().into(), &["main", "develop"]);
    let (view, cx) = window_with(cx, repo.clone(), tracking);
    assert!(cx.debug_bounds("git_flow_badge").is_none());

    let mut configured = repo;
    configured.git_flow = classic_snapshot();
    configured.git_flow_rev += 1;
    apply_repo(&view, configured, cx);

    cx.debug_bounds("git_flow_badge")
        .expect("the badge shows once Git Flow is set up");
}

#[gpui::test]
fn the_shortcut_opens_the_next_action_menu_with_nothing_focused(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = repo_with(temp.path().into(), &["main", "develop"]);
    repo.git_flow = classic_snapshot();
    let (view, cx) = window_with(cx, repo, tracking);
    cx.update(|window, app| {
        app.clear_key_bindings();
        crate::app::install_app_shortcuts_for_test(app, Arc::new(TestBackend));
        window.activate();
    });

    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-alt-f"
    } else {
        "shift-alt-f"
    });
    cx.run_until_parked();

    let menu = PopoverKind::git_flow(REPO, GitFlowPopoverKind::NextActionMenu);
    assert_eq!(open_kind(&view, cx), Some(menu.clone()));
    assert_eq!(
        menu_labels(&view, menu, cx),
        [
            "Start hotfix",
            "Start feature",
            "Start bugfix",
            "Start release",
            "Start support",
            "Git Flow settings",
        ],
        "main recommends a hotfix first"
    );
}

#[gpui::test]
fn a_type_folder_menu_offers_to_start_that_type(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = repo_with(temp.path().into(), &["main", "develop", "feature/a"]);
    repo.git_flow = classic_snapshot();
    let (view, cx) = window_with(cx, repo, tracking);
    let folder = |path: &str| PopoverKind::BranchGroupMenu {
        repo_id: REPO,
        section: BranchSection::Local,
        collapsed: false,
        remote: None,
        path: path.to_owned(),
    };

    let labels = menu_labels(&view, folder("feature"), cx);
    assert!(labels.contains(&"Start feature".to_owned()), "{labels:?}");
    let labels = menu_labels(&view, folder("wip"), cx);
    assert!(
        !labels.iter().any(|label| label.starts_with("Start ")),
        "{labels:?}"
    );
}

#[gpui::test]
fn the_create_branch_row_switches_to_start_with_the_typed_name(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = repo_with(temp.path().into(), &["main", "develop"]);
    repo.git_flow = classic_snapshot();
    let (view, cx) = window_with(cx, repo, tracking);
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_centered(
                    PopoverKind::CreateBranchFromRefPrompt {
                        repo_id: REPO,
                        target: "main".to_owned(),
                        source_selectable: false,
                        name_prefix: String::new(),
                    },
                    window,
                    cx,
                );
                host.create_branch_input
                    .update(cx, |input, cx| input.set_text("feature/login form", cx));
            });
        });
        let _ = window.draw(app);
    });

    click(cx, "create_branch_git_flow_feature");

    assert_eq!(
        open_kind(&view, cx),
        Some(PopoverKind::git_flow(
            REPO,
            GitFlowPopoverKind::Start {
                type_id: "feature".to_owned(),
                start_point: "develop".to_owned(),
                name: "login form".to_owned(),
            }
        ))
    );
    let (name, start_point) = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        let form = host.git_flow.start.as_ref().expect("a Start form");
        (
            form.name.read(app).text().to_owned(),
            form.start_point.read(app).text().to_owned(),
        )
    });
    assert_eq!(
        (name.as_str(), start_point.as_str()),
        ("login form", "develop")
    );
}

#[gpui::test]
fn start_refreshes_when_switching_to_an_enabled_type_or_another_source(
    cx: &mut gpui::TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let mut tracking = super::branch::TrackingRepo::new(temp.path().to_path_buf());
    tracking.add_branch("develop");
    tracking.add_branch("team/base");
    let mut repo = repo_with(temp.path().into(), &["main", "develop", "team/base"]);
    repo.git_flow = snapshot(&[
        ("gitflow.branch.master", "main"),
        ("gitflow.branch.develop", "develop"),
        ("gitflow.feature.start.fetch", "false"),
    ]);
    tracking.remotes.push(gitcomet_core::domain::Remote {
        name: "origin".to_owned(),
        url: None,
        default_branch: None,
    });
    repo.remotes = Loadable::Ready(Arc::new(tracking.remotes.clone()));
    let tracking = Arc::new(tracking);
    let (view, cx) = window_with(cx, repo, tracking.clone());
    let store = cx.update(|_, app| view.read(app).store.clone());
    open(
        &view,
        GitFlowPopoverKind::Start {
            type_id: "feature".to_owned(),
            start_point: "develop".to_owned(),
            name: "test".to_owned(),
        },
        cx,
    );
    super::branch::wait_until("the local feature request", || {
        store.snapshot().repos[0].git_flow_facts.is_some()
    });
    assert!(tracking.actions().is_empty());
    click(cx, "git_flow_start_type_release");
    super::branch::wait_until("a fetch for release from the same start point", || {
        tracking
            .actions()
            .iter()
            .any(|entry| entry.contains("refs/heads/release/"))
    });
    let start_point = cx.update(|_, app| {
        view.read(app)
            .popover_host
            .read(app)
            .git_flow
            .start
            .as_ref()
            .unwrap()
            .start_point
            .clone()
    });
    for point in ["team/", "team/base"] {
        cx.update(|_, app| start_point.update(app, |input, cx| input.set_text(point, cx)));
        cx.run_until_parked();
    }
    super::branch::wait_until("a fetch for the selected local branch", || {
        tracking
            .actions()
            .iter()
            .any(|entry| entry.contains("refs/heads/team/base"))
    });
    assert_eq!(tracking.actions().len(), 2);
}

#[gpui::test]
fn opening_start_asks_for_the_facts_of_its_start_point(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = repo_with(temp.path().into(), &["main", "develop"]);
    repo.git_flow = classic_snapshot();
    let (view, cx) = window_with(cx, repo, tracking);

    open(
        &view,
        GitFlowPopoverKind::Start {
            type_id: "hotfix".to_owned(),
            start_point: "main".to_owned(),
            name: String::new(),
        },
        cx,
    );

    let asked = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let state = view.read(app).store.snapshot();
            state.repos[0].git_flow_facts.as_ref().is_some_and(|asked| {
                asked.request.revisions == ["main"]
                    && asked.fetch == gitcomet_state::model::FlowFetchState::Skipped
            })
        })
    };
    for _ in 0..300 {
        cx.run_until_parked();
        if asked(cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the Start dialog never asked for its facts");
}

/// git-flow-next settings whose feature type starts in a new worktree.
fn worktree_feature_snapshot() -> Loadable<Arc<GitFlowSnapshot>> {
    snapshot(&[
        ("gitflow.version", "1.0"),
        ("gitflow.branch.main.type", "base"),
        ("gitflow.branch.develop.type", "base"),
        ("gitflow.branch.develop.parent", "main"),
        ("gitflow.branch.feature.type", "topic"),
        ("gitflow.branch.feature.parent", "develop"),
        ("gitflow.branch.feature.prefix", "feature/"),
        ("gitflow.branch.feature.worktree", "true"),
        ("gitflow.branch.hotfix.type", "topic"),
        ("gitflow.branch.hotfix.parent", "main"),
        ("gitflow.branch.hotfix.prefix", "hotfix/"),
    ])
}

fn start_in_a_worktree(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> bool {
    cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        let form = host.git_flow.start.as_ref().expect("a Start form");
        assert_eq!(form.options(app).worktree, form.worktree);
        form.worktree
    })
}

#[gpui::test]
fn the_worktree_box_starts_from_the_type_and_toggles(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = repo_with(temp.path().into(), &["main", "develop"]);
    repo.git_flow = worktree_feature_snapshot();
    let (view, cx) = window_with(cx, repo, tracking);

    open(
        &view,
        GitFlowPopoverKind::Start {
            type_id: "feature".to_owned(),
            start_point: "develop".to_owned(),
            name: String::new(),
        },
        cx,
    );
    assert!(start_in_a_worktree(&view, cx));

    click(cx, "git_flow_start_type_hotfix");
    assert!(!start_in_a_worktree(&view, cx));

    click(cx, "git_flow_start_worktree");
    assert!(start_in_a_worktree(&view, cx));

    click(cx, "git_flow_start_type_feature");
    assert!(start_in_a_worktree(&view, cx));

    let (start_point, name, worktree_box) = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        let form = host.git_flow.start.as_ref().expect("a Start form");
        (
            form.start_point.read(app).focus_handle(),
            form.name.read(app).focus_handle(),
            form.worktree_focus.clone(),
        )
    });
    cx.update(|window, app| window.focus(&start_point, app));
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        assert_window_focus(window, app, name, "Tab from the start point");
    });
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.update(|window, app| {
        assert_window_focus(window, app, worktree_box, "Tab from the name");
    });
    cx.simulate_keystrokes("space");
    cx.update(|window, app| {
        window.dispatch_event(
            gpui::PlatformInput::KeyUp(gpui::KeyUpEvent {
                keystroke: gpui::Keystroke::parse("space").unwrap(),
            }),
            app,
        );
    });
    cx.run_until_parked();
    assert!(!start_in_a_worktree(&view, cx));
}

#[gpui::test]
fn a_bare_repository_badge_menu_says_why_start_is_off(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = repo_with(temp.path().into(), &["main", "develop"]);
    repo.git_flow = classic_snapshot();
    repo.repository_mode = Some(RepositoryMode::Bare);
    let (view, cx) = window_with(cx, repo, tracking);

    let model = cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.context_menu_model(
                    &PopoverKind::git_flow(REPO, GitFlowPopoverKind::NextActionMenu),
                    cx,
                )
            })
        })
        .expect("a menu")
    });
    let starts: Vec<_> = model
        .items
        .iter()
        .enumerate()
        .filter_map(|(ix, item)| match item {
            ContextMenuItem::Entry {
                label, disabled, ..
            } if label.starts_with("Start ") => Some((
                *disabled,
                model.entry_tooltips.get(&ix).map(ToString::to_string),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(starts.len(), 5);
    for (disabled, reason) in starts {
        assert!(disabled);
        assert_eq!(
            reason.as_deref(),
            Some("Requires a working tree; this repository is bare.")
        );
    }
}

/// Opens Start for `type_id` with nothing typed, then hands it facts whose
/// defaults offer `version`, as the store does once the dialog's filter ran.
fn start_offered(
    type_id: &str,
    start_point: &str,
    typed: &str,
    version: Option<&str>,
    cx: &mut gpui::TestAppContext,
) -> String {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = repo_with(temp.path().into(), &["main", "develop"]);
    repo.git_flow = classic_snapshot();
    let (view, cx) = window_with(cx, repo.clone(), tracking);
    open(
        &view,
        GitFlowPopoverKind::Start {
            type_id: type_id.to_owned(),
            start_point: start_point.to_owned(),
            name: typed.to_owned(),
        },
        cx,
    );
    let request = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        host.git_flow
            .start
            .as_ref()
            .expect("a Start form")
            .options(app)
            .dialog_facts_request()
    });
    let mut facts = super::git_flow_finish::facts(false, true);
    facts.topic = None;
    facts.defaults = Some(FlowDefaults::StartVersion(Some("0.1.0".to_owned())));
    repo.git_flow_facts = Some(gitcomet_state::model::GitFlowFacts {
        request: request.clone(),
        fetch: gitcomet_state::model::FlowFetchState::Running(fetch_origin()),
        facts: Loadable::Ready(Arc::new(facts.clone())),
    });
    repo.git_flow_facts_rev += 1;
    apply_repo(&view, repo.clone(), cx);
    cx.run_until_parked();
    let name = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let host = view.read(app).popover_host.read(app);
            let form = host.git_flow.start.as_ref().expect("a Start form");
            form.name.read(app).text().to_owned()
        })
    };
    assert_eq!(
        name(cx),
        typed,
        "the version should wait for refreshed tags"
    );
    facts.defaults = Some(FlowDefaults::StartVersion(version.map(str::to_owned)));
    repo.git_flow_facts = Some(gitcomet_state::model::GitFlowFacts {
        request,
        fetch: gitcomet_state::model::FlowFetchState::Succeeded,
        facts: Loadable::Ready(Arc::new(facts)),
    });
    repo.git_flow_facts_rev += 1;
    apply_repo(&view, repo, cx);
    cx.run_until_parked();
    name(cx)
}

#[gpui::test]
fn the_start_dialog_fills_the_name_with_the_offered_version(cx: &mut gpui::TestAppContext) {
    assert_eq!(
        start_offered("release", "develop", "", Some("1.5.0"), cx),
        "1.5.0"
    );
}

#[gpui::test]
fn the_start_dialog_keeps_a_typed_name_over_the_offered_version(cx: &mut gpui::TestAppContext) {
    assert_eq!(
        start_offered("release", "develop", "2.0", Some("1.5.0"), cx),
        "2.0"
    );
}

#[gpui::test]
fn the_start_dialog_stays_empty_when_no_version_is_offered(cx: &mut gpui::TestAppContext) {
    assert_eq!(start_offered("hotfix", "main", "", None, cx), "");
}

/// Where Start's steps, fetch slot and button sit with `name` typed and its
/// facts read, the dialog's fetch in `fetch`; and whether Start then runs.
fn start_layout(
    name: &str,
    fetch: gitcomet_state::model::FlowFetchState,
    cx: &mut gpui::TestAppContext,
) -> (
    gpui::Bounds<gpui::Pixels>,
    gpui::Bounds<gpui::Pixels>,
    gpui::Bounds<gpui::Pixels>,
    bool,
) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = repo_with(temp.path().into(), &["main", "develop"]);
    repo.git_flow = classic_snapshot();
    let (view, cx) = window_with(cx, repo.clone(), tracking);
    open(
        &view,
        GitFlowPopoverKind::Start {
            type_id: "feature".to_owned(),
            start_point: "develop".to_owned(),
            name: name.to_owned(),
        },
        cx,
    );
    let request = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        let form = host.git_flow.start.as_ref().expect("a Start form");
        form.options(app).dialog_facts_request()
    });
    let mut facts = super::git_flow_finish::facts(false, true);
    facts.topic = None;
    facts.head = Some("develop".to_owned());
    facts
        .branches
        .retain(|branch| !branch.name.starts_with("feature/"));
    facts.revisions = vec![("develop".to_owned(), Some(super::git_flow_finish::tip('b')))];
    facts.defaults = Some(FlowDefaults::StartVersion(None));
    let failed = matches!(fetch, gitcomet_state::model::FlowFetchState::Failed);
    repo.git_flow_facts = Some(gitcomet_state::model::GitFlowFacts {
        request,
        fetch,
        facts: Loadable::Ready(Arc::new(facts)),
    });
    repo.git_flow_facts_rev += 1;
    apply_repo(&view, repo, cx);
    cx.run_until_parked();
    let mut bounds = |selector: &'static str| cx.debug_bounds(selector).expect(selector);
    let layout = (
        bounds("git_flow_start_steps"),
        bounds("git_flow_fetch_slot"),
        bounds("git_flow_start_submit"),
    );
    cx.update(|window, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| host.submit_git_flow_start(window, cx));
        let _ = window.draw(app);
    });
    cx.run_until_parked();
    if failed {
        assert!(cx.debug_bounds("git_flow_preflight_proceed").is_some());
    }
    (layout.0, layout.1, layout.2, !is_open(&view, cx))
}

#[gpui::test]
fn start_keeps_its_height_as_a_name_is_typed_and_its_fetch_ends(cx: &mut gpui::TestAppContext) {
    use gitcomet_state::model::FlowFetchState;
    let (empty_steps, empty_slot, empty_submit, _) = start_layout("", FlowFetchState::Skipped, cx);
    let (steps, slot, submit, started) = start_layout("signup", FlowFetchState::Skipped, cx);
    assert!(started);
    assert_eq!(
        submit.top(),
        empty_submit.top(),
        "typing a name moves nothing"
    );
    assert_eq!(steps.top(), empty_steps.top());
    assert_eq!(steps.size.height, empty_steps.size.height);
    assert!(
        slot.bottom() <= steps.top(),
        "the fetch slot sits above the steps"
    );
    assert_eq!(slot.top(), empty_slot.top());

    let (fetching_steps, _, fetching_submit, started) =
        start_layout("signup", FlowFetchState::Running(fetch_origin()), cx);
    assert!(!started, "nothing runs while the dialog's fetch runs");
    assert_eq!(fetching_steps.top(), steps.top());
    assert_eq!(fetching_submit.top(), submit.top());
    let (_, _, _, started) = start_layout("signup", FlowFetchState::Failed, cx);
    assert!(
        !started,
        "a fetch failure requires confirmation even on Start"
    );
}

pub(super) fn fetch_origin() -> gitcomet_core::git_flow::plan::FlowFetch {
    gitcomet_core::git_flow::plan::FlowFetch {
        remote: "origin".to_owned(),
        refspecs: vec!["+refs/heads/develop:refs/remotes/origin/develop".to_owned()],
    }
}
