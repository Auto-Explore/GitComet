//! The `.gitflow` parts of Git Flow's dialogs: Setup's "From .gitflow"
//! preset and the Settings section with its trust box.

use super::git_flow::{click, is_open, open, repo_with, window_with};
use super::*;
use crate::view::panels::popover::git_flow::form::FormMode;
use crate::view::panels::popover::git_flow::setup::SetupPreset;
use gitcomet_core::git_flow::inputs::{ConfigEntry, GitFlowInputs, SharedFlowFile};
use gitcomet_core::git_flow::snapshot::GitFlowSnapshot;
use gitcomet_state::model::Loadable;

const SAVED: [(&str, &str); 4] = [
    ("gitflow.version", "1.0"),
    ("gitflow.branch.main.type", "base"),
    ("gitflow.branch.feature.type", "topic"),
    ("gitflow.branch.feature.parent", "main"),
];

fn entries(pairs: &[(&str, &str)]) -> Vec<ConfigEntry> {
    pairs
        .iter()
        .map(|(key, value)| ConfigEntry::new(*key, Some(value)))
        .collect()
}

/// The team's file: GitHub flow's shape with its own prefix and a hooks path.
fn team_file() -> Vec<ConfigEntry> {
    let mut file = entries(&SAVED);
    file.extend(entries(&[
        ("gitflow.branch.feature.prefix", "feat/"),
        ("gitflow.path.hooks", ".githooks"),
    ]));
    file
}

fn snapshot(saved: &[(&str, &str)], file: Option<Vec<ConfigEntry>>) -> GitFlowSnapshot {
    GitFlowSnapshot::from_inputs(&GitFlowInputs {
        config: entries(saved),
        shared_file: file.map_or(SharedFlowFile::Absent, SharedFlowFile::Present),
        ..GitFlowInputs::default()
    })
}

fn open_with(
    snapshot: GitFlowSnapshot,
    kind: GitFlowPopoverKind,
    cx: &mut gpui::TestAppContext,
) -> (
    tempfile::TempDir,
    Arc<super::branch::TrackingRepo>,
    gpui::Entity<GitCometView>,
    &mut gpui::VisualTestContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    tracking.set_shared_file(SharedFlowFile::Present(team_file()));
    let mut repo = repo_with(temp.path().into(), &["main"]);
    repo.git_flow = Loadable::Ready(Arc::new(snapshot));
    let (view, cx) = window_with(cx, repo, tracking.clone());
    open(&view, kind, cx);
    (temp, tracking, view, cx)
}

fn form_mode(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext) -> FormMode {
    cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        host.git_flow.settings.as_ref().expect("an open form").mode
    })
}

fn left(cx: &mut gpui::VisualTestContext, selector: &'static str) -> gpui::Pixels {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("expected {selector}"))
        .left()
}

#[gpui::test]
fn setup_leads_with_the_gitflow_preset_when_the_file_exists(cx: &mut gpui::TestAppContext) {
    let (_temp, _tracking, view, cx) = open_with(
        snapshot(&[], Some(team_file())),
        GitFlowPopoverKind::Setup,
        cx,
    );

    assert_eq!(
        form_mode(&view, cx),
        FormMode::Setup {
            preset: SetupPreset::Shared
        }
    );
    assert!(left(cx, "git_flow_preset_shared") < left(cx, "git_flow_preset_classic"));
    let prefix = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        host.git_flow.settings.as_ref().unwrap().config(app).topics[0]
            .prefix
            .clone()
    });
    assert_eq!(prefix, "feat/");
}

#[gpui::test]
fn setup_without_the_file_offers_no_gitflow_preset(cx: &mut gpui::TestAppContext) {
    let (_temp, _tracking, _view, cx) =
        open_with(snapshot(&[], None), GitFlowPopoverKind::Setup, cx);
    assert!(cx.debug_bounds("git_flow_preset_shared").is_none());
    assert!(cx.debug_bounds("git_flow_preset_classic").is_some());
}

#[gpui::test]
fn settings_list_the_differences_and_copy_no_path_unless_trusted(cx: &mut gpui::TestAppContext) {
    let (_temp, tracking, view, cx) = open_with(
        snapshot(&SAVED, Some(team_file())),
        GitFlowPopoverKind::Settings,
        cx,
    );
    assert!(cx.debug_bounds("git_flow_shared_differences").is_some());
    assert!(cx.debug_bounds("git_flow_trust").is_some());

    click(cx, "git_flow_use_shared");

    assert!(
        !is_open(&view, cx),
        "the old form must not overwrite the imported settings"
    );
    super::branch::wait_until("the team's settings to be copied", || {
        tracking
            .actions()
            .contains(&"config:gitflow.branch.feature.prefix=feat/".to_owned())
    });
    assert!(
        !tracking
            .actions()
            .iter()
            .any(|action| action.contains("gitflow.path.hooks")),
        "{:?}",
        tracking.actions()
    );
}

#[gpui::test]
fn ticking_the_trust_box_copies_the_paths_and_trusts_them(cx: &mut gpui::TestAppContext) {
    let (_temp, tracking, _view, cx) = open_with(
        snapshot(&SAVED, Some(team_file())),
        GitFlowPopoverKind::Settings,
        cx,
    );

    click(cx, "git_flow_trust_paths");
    click(cx, "git_flow_use_shared");

    super::branch::wait_until("the paths to be copied", || {
        tracking
            .actions()
            .contains(&"config:gitflow.path.hooks=.githooks".to_owned())
    });
    assert!(
        tracking
            .actions()
            .contains(&"config:gitflow.shared.trusthooks=true".to_owned())
    );
}

#[gpui::test]
fn a_clone_matching_the_file_offers_only_saving(cx: &mut gpui::TestAppContext) {
    let (_temp, tracking, _view, cx) = open_with(
        snapshot(&SAVED, Some(entries(&SAVED))),
        GitFlowPopoverKind::Settings,
        cx,
    );
    assert!(cx.debug_bounds("git_flow_use_shared").is_none());
    assert!(cx.debug_bounds("git_flow_trust").is_none());

    click(cx, "git_flow_save_shared");

    super::branch::wait_until("the file to be saved", || {
        tracking
            .actions()
            .iter()
            .any(|action| action.starts_with("gitflow-file:"))
    });
}
