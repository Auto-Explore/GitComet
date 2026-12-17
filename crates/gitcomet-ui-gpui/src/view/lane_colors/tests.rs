use super::*;
use gitcomet_core::domain::CommitId;

fn branch(name: &str, target: &str) -> Branch {
    Branch {
        name: name.into(),
        target: CommitId(target.into()),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }
}

fn remote(name: &str, target: &str) -> RemoteBranch {
    RemoteBranch {
        remote: "origin".into(),
        name: name.into(),
        target: CommitId(target.into()),
    }
}

#[test]
fn the_current_branch_and_its_remote_take_the_head_colour() {
    let colors = BranchLaneColors::new(
        &[branch("main", "a"), branch("side", "b")],
        &[remote("main", "c")],
        Some("main"),
    );
    assert_eq!(colors.local("main"), Some(HEAD_LANE_COLOR));
    assert_eq!(colors.remote("main"), Some(HEAD_LANE_COLOR));
    assert_ne!(colors.local("side"), Some(HEAD_LANE_COLOR));
}

#[test]
fn branches_keep_distinct_colours_while_the_palette_lasts() {
    let branches: Vec<_> = (0..GRAPH_LANE_PALETTE_SIZE - 1)
        .map(|ix| branch(&format!("feature/{ix}"), "a"))
        .collect();
    let colors = BranchLaneColors::new(&branches, &[], Some("main"));
    let mut seen: Vec<_> = branches
        .iter()
        .map(|branch| colors.local(&branch.name).unwrap())
        .collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), branches.len());
    assert!(!seen.contains(&HEAD_LANE_COLOR));
}

/// A branch's colour does not move when unrelated branches come and go, unless
/// one of them holds its hashed colour first.
#[test]
fn a_branch_colour_is_its_names_hash_not_its_position() {
    let alone = BranchLaneColors::new(&[branch("topic", "a")], &[], Some("main"));
    let among = BranchLaneColors::new(
        &[branch("zzz-later", "b"), branch("topic", "a")],
        &[remote("elsewhere", "c")],
        Some("main"),
    );
    assert_eq!(alone.local("topic"), among.local("topic"));
}

#[test]
fn a_remote_branch_shares_its_local_branchs_colour() {
    let colors = BranchLaneColors::new(
        &[branch("topic", "a")],
        &[remote("topic", "b"), remote("remote-only", "c")],
        Some("main"),
    );
    assert_eq!(colors.remote("topic"), colors.local("topic"));
    assert!(colors.remote("remote-only").is_some());
    assert_ne!(colors.remote("remote-only"), colors.local("topic"));
}

#[test]
fn a_shared_tip_goes_to_the_current_branch_then_local_then_by_name() {
    let branches = [
        branch("b-local", "x"),
        branch("main", "y"),
        branch("a-local", "y"),
    ];
    let remotes = [remote("a-remote", "x"), remote("zz", "z")];
    let colors = BranchLaneColors::new(&branches, &remotes, Some("main"));
    let tips = colors.tip_colors(&branches, &remotes, Some("main"));
    assert_eq!(tips["x"], colors.local("b-local").unwrap());
    assert_eq!(tips["y"], HEAD_LANE_COLOR);
    assert_eq!(tips["z"], colors.remote("zz").unwrap());
}

#[test]
fn a_lane_washes_beside_another_selected_lane_or_an_unknown_one() {
    assert_eq!(
        LaneTone::beside("curved-log", &LaneFocus::Nothing),
        LaneTone::Full
    );
    assert_eq!(
        LaneTone::beside("curved-log", &LaneFocus::Lane(Some("curved-log".into()))),
        LaneTone::Full
    );
    assert_eq!(
        LaneTone::beside("git-flow", &LaneFocus::Lane(Some("curved-log".into()))),
        LaneTone::Washed
    );
    assert_eq!(
        LaneTone::beside("curved-log", &LaneFocus::Unknown),
        LaneTone::Washed
    );
    let theme = AppTheme::gitcomet_dark();
    assert_ne!(
        lane_rgba(theme, 3, LaneTone::Washed),
        lane_rgba(theme, 3, LaneTone::Full)
    );
}

fn commit(id: &str, parents: &[&str]) -> gitcomet_core::domain::Commit {
    gitcomet_core::domain::Commit {
        id: CommitId(id.into()),
        parent_ids: parents
            .iter()
            .map(|parent| CommitId((*parent).into()))
            .collect(),
        summary: id.into(),
        author: "a".into(),
        time: std::time::SystemTime::UNIX_EPOCH,
    }
}

/// The log draws each branch's lane in the colour the sidebar gives its badges,
/// even where the walk would have picked another.
#[test]
fn the_graph_draws_each_branch_tip_in_its_assigned_colour() {
    // main: m2 - m1 - base; topic: t1 - base; other: o1 - base.
    let commits = [
        commit("m2", &["m1"]),
        commit("t1", &["base"]),
        commit("o1", &["base"]),
        commit("m1", &["base"]),
        commit("base", &[]),
    ];
    let branches = [
        branch("main", "m2"),
        branch("topic", "t1"),
        branch("other", "o1"),
    ];
    let colors = BranchLaneColors::new(&branches, &[], Some("main"));
    let tips = colors.tip_colors(&branches, &[], Some("main"));
    let (rows, _) = crate::view::history_graph::compute_graph_lanes_styled(
        &commits,
        ["m2", "t1", "o1"],
        Some("m2"),
        &[],
        &tips,
    );
    assert_eq!(rows[0].node_color_ix, HEAD_LANE_COLOR);
    assert_eq!(rows[1].node_color_ix, colors.local("topic").unwrap());
    assert_eq!(rows[2].node_color_ix, colors.local("other").unwrap());
}

/// Each repository keeps its own highlighted lane: another tab's log clearing
/// its selection leaves the active repository's badges faded.
#[test]
fn each_repository_keeps_its_own_selected_lane() {
    use gitcomet_state::model::RepoId;
    let mut selected = SelectedLaneColors::default();
    assert!(selected.set(RepoId(1), LaneFocus::Lane(Some("topic".into()))));
    assert!(!selected.set(RepoId(1), LaneFocus::Lane(Some("topic".into()))));
    assert_eq!(selected.for_repo(RepoId(2)), LaneFocus::Nothing);
    assert!(!selected.is_settled(RepoId(2)));
    assert!(selected.set(RepoId(2), LaneFocus::Unknown));
    assert!(
        !selected.is_settled(RepoId(2)),
        "a tab still waiting on its log"
    );
    assert!(
        selected.set(RepoId(2), LaneFocus::Nothing),
        "repo 2's log now says it highlights nothing"
    );
    assert!(selected.is_settled(RepoId(2)) && selected.holds(RepoId(2), &LaneFocus::Nothing));
    assert!(!selected.set(RepoId(2), LaneFocus::Nothing));
    assert_eq!(
        selected.for_repo(RepoId(1)),
        LaneFocus::Lane(Some("topic".into()))
    );
    assert!(selected.set(RepoId(1), LaneFocus::Nothing));
    assert_eq!(selected.for_repo(RepoId(1)), LaneFocus::Nothing);
}

#[test]
fn a_washed_lanes_label_greys_out() {
    let theme = AppTheme::gitcomet_dark();
    let full = theme.colors.foreground.emphasis;
    assert_eq!(label_rgba(theme, full, LaneTone::Full), full);
    assert_eq!(
        label_rgba(theme, full, LaneTone::Washed),
        theme.colors.foreground.secondary
    );
}
