//! Git Flow Update and Integrate: their dialogs' defaults, the menus that
//! open them, the controls of a paused update, and their palette rows.

use super::git_flow::{
    REPO, classic_snapshot, click, complete_preflight, is_open, menu_labels, open, repo_with,
    window_with,
};
use super::git_flow_finish::{FEATURE, facts, feature_repo, local};
use super::*;
use crate::view::command_palette::{COMMANDS, Needs, PaletteContext, unavailable_reason};
use crate::view::commands::Command;
use crate::view::panels::popover::git_flow::availability;
use gitcomet_core::domain::UpstreamDivergence;
use gitcomet_core::git_flow::facts::{
    FactsRequest, FlowFacts, LocalBranch, NamedTip, RemoteCopy, TopicFacts, WorktreeFacts,
};
use gitcomet_core::git_flow::integrate::IntegrateOptions;
use gitcomet_core::git_flow::plan::{FlowCommand, FlowOptions};
use gitcomet_core::git_flow::preflight::FlowPrediction;
use gitcomet_core::git_flow::record::{FlowPause, PausedOperation};
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use gitcomet_core::git_flow::update::{UpdateMethod, UpdateOptions};
use gitcomet_state::model::{FlowFetchState, GitFlowFacts, Loadable, RepoState};

fn update_options(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> UpdateOptions {
    cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        host.git_flow
            .update
            .as_ref()
            .expect("an Update form")
            .options
            .clone()
    })
}

fn integrate_options(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> IntegrateOptions {
    cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        host.git_flow
            .integrate
            .as_ref()
            .expect("an Integrate form")
            .current_options(app)
    })
}

/// `feature/login` lacking a commit of `develop`, with `develop` behind its
/// remote copy when `stale`.
fn behind_develop(published: bool, stale: bool) -> FlowFacts {
    let mut facts = facts(published, true);
    if let Some(topic) = facts.topic.as_mut() {
        topic.against = vec![(
            "develop".to_owned(),
            UpstreamDivergence {
                ahead: 2,
                behind: 1,
            },
        )];
    }
    if stale {
        facts.branches[1].remote = Some(RemoteCopy {
            tip: local("develop", 'd').tip,
            divergence: UpstreamDivergence {
                ahead: 0,
                behind: 1,
            },
        });
    }
    facts
}

fn open_update(
    facts: FlowFacts,
    cx: &mut gpui::TestAppContext,
) -> (
    tempfile::TempDir,
    gpui::Entity<GitCometView>,
    &mut gpui::VisualTestContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = feature_repo(temp.path().into(), facts, None);
    if let Some(asked) = repo.git_flow_facts.as_mut() {
        asked.request = FactsRequest::for_branch(FEATURE);
    }
    let (view, cx) = window_with(cx, repo, tracking);
    open(
        &view,
        GitFlowPopoverKind::Update {
            branch: FEATURE.to_owned(),
        },
        cx,
    );
    (temp, view, cx)
}

#[gpui::test]
fn update_starts_from_the_type_strategy_and_warns_before_rebasing_a_published_branch(
    cx: &mut gpui::TestAppContext,
) {
    let (_temp, view, cx) = open_update(behind_develop(true, false), cx);
    let options = update_options(&view, cx);
    assert_eq!(options.method, UpdateMethod::Rebase, "feature rebases");
    assert!(options.fast_forward_stale);
    assert!(cx.debug_bounds("git_flow_update_force_warning").is_some());
    assert!(cx.debug_bounds("git_flow_update_steps").is_some());
    assert!(cx.debug_bounds("git_flow_update_fast_forward").is_none());

    click(cx, "git_flow_update_method_merge");

    assert_eq!(update_options(&view, cx).method, UpdateMethod::Merge);
    assert!(cx.debug_bounds("git_flow_update_force_warning").is_none());
}

#[gpui::test]
fn an_unpublished_branch_rebases_without_a_warning(cx: &mut gpui::TestAppContext) {
    let (_temp, _view, cx) = open_update(behind_develop(false, false), cx);
    assert!(cx.debug_bounds("git_flow_update_force_warning").is_none());
}

#[gpui::test]
fn a_stale_parent_offers_its_fast_forward_and_updating_closes(cx: &mut gpui::TestAppContext) {
    let (_temp, view, cx) = open_update(behind_develop(false, true), cx);
    assert!(cx.debug_bounds("git_flow_update_fast_forward").is_some());

    click(cx, "git_flow_update_fast_forward");
    assert!(!update_options(&view, cx).fast_forward_stale);
    complete_preflight(
        &view,
        FlowOptions::Update(update_options(&view, cx)),
        FlowPrediction::Clean,
        cx,
    );
    click(cx, "git_flow_update_submit");
    assert!(is_open(&view, cx), "warn before using the outdated parent");
    click(cx, "git_flow_preflight_proceed");
    assert!(!is_open(&view, cx));
}

#[gpui::test]
fn an_up_to_date_branch_says_so_and_does_not_update(cx: &mut gpui::TestAppContext) {
    let (_temp, view, cx) = open_update(facts(false, true), cx);
    assert!(cx.debug_bounds("git_flow_update_steps").is_none());

    click(cx, "git_flow_update_submit");

    assert!(is_open(&view, cx));
}

/// `develop` checked out, one commit ahead of `main`, both published where
/// they are.
fn develop_facts() -> FlowFacts {
    FlowFacts {
        head: Some("develop".to_owned()),
        branches: vec![level("main", 'a'), level("develop", 'b')],
        remote_branches: Some(vec![
            NamedTip {
                name: "main".to_owned(),
                tip: local("main", 'a').tip,
            },
            NamedTip {
                name: "develop".to_owned(),
                tip: local("develop", 'b').tip,
            },
        ]),
        tags: Vec::new(),
        worktrees: Vec::new(),
        main_worktree: "/repo".into(),
        home: None,
        revisions: Vec::new(),
        topic: Some(TopicFacts {
            branch: "develop".to_owned(),
            base: None,
            against: vec![(
                "main".to_owned(),
                UpstreamDivergence {
                    ahead: 1,
                    behind: 0,
                },
            )],
            worktree: None,
        }),
        worktree: Some(WorktreeFacts {
            clean: true,
            operation: None,
        }),
        defaults: None,
    }
}

/// A local branch level with its remote copy.
fn level(name: &str, fill: char) -> LocalBranch {
    let branch = local(name, fill);
    LocalBranch {
        remote: Some(RemoteCopy {
            tip: branch.tip.clone(),
            divergence: UpstreamDivergence::default(),
        }),
        ..branch
    }
}

fn develop_repo(workdir: std::path::PathBuf) -> RepoState {
    let mut repo = feature_repo(workdir, develop_facts(), None);
    repo.head_branch = Loadable::Ready("develop".to_owned());
    repo.git_flow_facts = Some(GitFlowFacts {
        request: FactsRequest::for_branch("develop"),
        fetch: FlowFetchState::Succeeded,
        facts: Loadable::Ready(Arc::new(develop_facts())),
    });
    repo
}

#[gpui::test]
fn integrate_starts_without_a_tag_or_push_and_a_typed_tag_joins_the_plan(
    cx: &mut gpui::TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let (view, cx) = window_with(cx, develop_repo(temp.path().into()), tracking);
    open(
        &view,
        GitFlowPopoverKind::Integrate {
            branch: "develop".to_owned(),
        },
        cx,
    );
    assert_eq!(
        integrate_options(&view, cx),
        IntegrateOptions::new("develop")
    );
    assert!(cx.debug_bounds("git_flow_integrate_steps").is_some());
    assert!(cx.debug_bounds("git_flow_integrate_push").is_some());

    cx.update(|_window, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| {
            let input = host.git_flow.integrate.as_ref().unwrap().tag_name.clone();
            input.update(cx, |input, cx| input.set_text(" 2.0 ", cx));
        });
    });
    click(cx, "git_flow_integrate_push");

    let options = integrate_options(&view, cx);
    assert_eq!(options.tag.as_deref(), Some("2.0"));
    assert!(options.push);

    complete_preflight(
        &view,
        FlowOptions::Integrate(options),
        FlowPrediction::Clean,
        cx,
    );
    click(cx, "git_flow_integrate_submit");
    assert!(!is_open(&view, cx));
}

fn branch_menu(name: &str) -> PopoverKind {
    PopoverKind::BranchMenu {
        repo_id: REPO,
        target: BranchMenuTarget::Local {
            name: name.to_owned(),
        },
    }
}

#[gpui::test]
fn update_names_the_same_recorded_base_that_the_dialog_fetches(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let mut tracking = super::branch::TrackingRepo::new(temp.path().into());
    tracking.add_branch("team/base");
    tracking.remotes.push(gitcomet_core::domain::Remote {
        name: "origin".into(),
        url: None,
        default_branch: None,
    });
    let tracking = Arc::new(tracking);
    let mut repo = feature_repo(temp.path().into(), facts(false, true), None);
    repo.git_flow = super::git_flow::snapshot(&[
        ("gitflow.branch.master", "main"),
        ("gitflow.branch.develop", "develop"),
        ("gitflow.branch.feature/login.base", "team/base"),
    ]);
    let Loadable::Ready(branches) = &mut repo.branches else {
        unreachable!()
    };
    Arc::make_mut(branches).push(super::git_flow::branch("team/base"));
    let (view, cx) = window_with(cx, repo, tracking.clone());
    assert!(
        menu_labels(&view, branch_menu(FEATURE), cx).contains(&"Update from team/base".to_owned())
    );
    open(
        &view,
        GitFlowPopoverKind::Update {
            branch: FEATURE.to_owned(),
        },
        cx,
    );
    super::branch::wait_until("the recorded base fetch", || {
        tracking
            .actions()
            .iter()
            .any(|entry| entry.contains("refs/heads/team/base"))
    });
}

#[gpui::test]
fn the_branch_menus_offer_update_on_topics_and_integrate_on_bases_with_a_parent(
    cx: &mut gpui::TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let repo = feature_repo(temp.path().into(), facts(true, true), None);
    let (view, cx) = window_with(cx, repo, tracking);
    assert_eq!(
        git_flow_entries(menu_labels(&view, branch_menu(FEATURE), cx)),
        [
            "Finish feature \u{201c}login\u{201d}",
            "Update from develop"
        ]
    );
    assert_eq!(
        git_flow_entries(menu_labels(&view, branch_menu("develop"), cx)),
        ["Integrate into main"]
    );
    assert!(git_flow_entries(menu_labels(&view, branch_menu("main"), cx)).is_empty());
    assert_eq!(
        git_flow_entries(menu_labels(&view, branch_menu("support/1.x"), cx)),
        ["Update from main"]
    );
}

fn paused_update() -> Loadable<Arc<GitFlowSnapshot>> {
    let Loadable::Ready(snapshot) = classic_snapshot() else {
        unreachable!("classic_snapshot is loaded")
    };
    Loadable::Ready(Arc::new(GitFlowSnapshot {
        paused: Some(PausedOperation::Own {
            command: FlowCommand::Update {
                type_id: "feature".to_owned(),
                branch: FEATURE.to_owned(),
            },
            pause: Some(FlowPause::Rebase),
            moved: Vec::new(),
            tag: None,
        }),
        ..(*snapshot).clone()
    }))
}

#[gpui::test]
fn a_paused_update_names_itself_in_the_menu_and_the_controls(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = feature_repo(temp.path().into(), facts(true, true), None);
    repo.git_flow = paused_update();
    let (view, cx) = window_with(cx, repo, tracking);

    let labels = menu_labels(
        &view,
        PopoverKind::git_flow(REPO, GitFlowPopoverKind::NextActionMenu),
        cx,
    );
    assert_eq!(labels[..2], ["Continue update", "Abort update"]);
    assert!(
        git_flow_entries(menu_labels(&view, branch_menu(FEATURE), cx)).is_empty(),
        "no new command starts while one is paused"
    );
    assert!(cx.debug_bounds("git_flow_pause_controls").is_some());

    open(&view, GitFlowPopoverKind::AbortConfirm, cx);
    assert!(cx.debug_bounds("git_flow_abort_go").is_some());
}

/// The Git Flow entries of a branch menu.
fn git_flow_entries(labels: Vec<String>) -> Vec<String> {
    labels
        .into_iter()
        .filter(|label| {
            ["Finish", "Update from", "Integrate into"]
                .iter()
                .any(|start| label.starts_with(start))
        })
        .collect()
}

#[test]
fn the_palette_rows_open_update_on_topics_and_integrate_on_bases() {
    let entry = |command: Command| {
        COMMANDS
            .iter()
            .find(|entry| entry.id == command.id())
            .unwrap()
    };
    assert_eq!(
        entry(Command::UpdateGitFlowBranch).needs,
        Needs::GitFlowUpdate
    );
    assert_eq!(
        entry(Command::IntegrateGitFlowBranch).needs,
        Needs::GitFlowIntegrate
    );
    let context = |repo: &RepoState| PaletteContext {
        has_active_repo: true,
        git_flow_finish_unavailable: availability::finish_unavailable(repo),
        git_flow_update_unavailable: availability::update_unavailable(repo),
        git_flow_integrate_unavailable: availability::integrate_unavailable(repo),
        ..PaletteContext::default()
    };
    let workdir = std::path::PathBuf::from("/tmp/repo");
    let feature = context(&feature_repo(workdir.clone(), facts(true, true), None));
    assert_eq!(unavailable_reason(Needs::GitFlowFinish, &feature), None);
    assert_eq!(
        unavailable_reason(Needs::GitFlowIntegrate, &feature),
        Some("Check out a base branch that has a parent first.")
    );

    let mut support = repo_with(workdir.clone(), &["main", "support/1.x"]);
    support.git_flow = classic_snapshot();
    support.head_branch = Loadable::Ready("support/1.x".into());
    assert_eq!(
        unavailable_reason(Needs::GitFlowUpdate, &context(&support)),
        None
    );
    assert!(unavailable_reason(Needs::GitFlowFinish, &context(&support)).is_some());
    let develop = context(&develop_repo(workdir.clone()));
    assert!(unavailable_reason(Needs::GitFlowUpdate, &develop).is_some());
    assert_eq!(unavailable_reason(Needs::GitFlowIntegrate, &develop), None);
    assert!(unavailable_reason(Needs::GitFlowFinish, &develop).is_some());

    let mut main = repo_with(workdir.clone(), &["main", "develop"]);
    main.git_flow = classic_snapshot();
    assert!(unavailable_reason(Needs::GitFlowIntegrate, &context(&main)).is_some());

    let mut paused = develop_repo(workdir);
    paused.git_flow = paused_update();
    assert_eq!(
        unavailable_reason(Needs::GitFlowIntegrate, &context(&paused)),
        Some("Continue or abort the paused Git Flow command first.")
    );
}
