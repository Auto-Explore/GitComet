use super::*;
use crate::view::lane_colors::HEAD_LANE_COLOR;
use gitcomet_core::domain::{Branch, RemoteBranch};

/// A branch badge on the commit card wears its lane, as the log's chip and
/// the sidebar's worktree badge for that branch do; the checked-out branch
/// is told apart by owning the head colour, not by an accent tint.
#[test]
fn commit_card_branch_badges_take_their_lane_colours() {
    let branch = |name: &str| Branch {
        name: name.into(),
        target: CommitId("a".repeat(40).into()),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    };
    let lanes = BranchLaneColors::new(
        &[branch("main"), branch("feature")],
        &[RemoteBranch {
            remote: "origin".into(),
            name: "feature".into(),
            target: CommitId("a".repeat(40).into()),
        }],
        Some("main"),
    );
    for theme in [AppTheme::gitcomet_dark(), AppTheme::gitcomet_light()] {
        let lane_chip = |color| {
            let lane = LaneChipColors::new(theme, lane_rgba(theme, color, LaneTone::Full));
            (
                lane.icon,
                ChipColors {
                    bg: lane.bg,
                    border: lane.border,
                },
            )
        };
        let style = |kind| RefPillStyle::of(&kind, &lanes, theme);

        let head = style(RefPillKind::Branch(BranchMenuTarget::local("main")));
        assert_eq!((head.icon_color, head.chip), lane_chip(HEAD_LANE_COLOR));
        assert_eq!(head.icon, "icons/git_branch.svg");

        let feature = lanes.local("feature").expect("feature owns a lane");
        assert_ne!(feature, HEAD_LANE_COLOR);
        let local = style(RefPillKind::Branch(BranchMenuTarget::local("feature")));
        assert_eq!((local.icon_color, local.chip), lane_chip(feature));

        let remote = style(RefPillKind::Branch(BranchMenuTarget::remote(
            "origin", "feature",
        )));
        assert_eq!(
            (remote.icon_color, remote.chip),
            lane_chip(feature),
            "a remote branch shares its local branch's lane"
        );
        assert_eq!(remote.icon, "icons/cloud.svg");

        let unknown = style(RefPillKind::Branch(BranchMenuTarget::local("unlisted")));
        assert_eq!(
            unknown.chip,
            ChipColors {
                bg: theme.colors.surface.raised,
                border: theme.colors.stroke.default,
            },
            "without a lane the badge stays a neutral chip"
        );
    }
}

const ON: &str = "1111111111111111111111111111111111111111";
const ELSEWHERE: &str = "2222222222222222222222222222222222222222";

fn local(name: &str, upstream: Option<&str>, target: &str) -> Branch {
    Branch {
        name: name.into(),
        target: CommitId(target.into()),
        upstream: upstream.map(|branch| gitcomet_core::domain::Upstream {
            remote: "origin".into(),
            branch: branch.into(),
        }),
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

/// A repository on `head` whose `origin` names `default` its default branch.
fn repo(
    head: &str,
    branches: Vec<Branch>,
    remote_branches: Vec<RemoteBranch>,
    default: Option<&str>,
) -> RepoState {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        gitcomet_core::domain::RepoSpec {
            workdir: "/tmp/commit-card-groups".into(),
        },
    );
    repo.head_branch = Loadable::Ready(head.into());
    repo.branches = Loadable::Ready(Arc::new(branches));
    repo.remote_branches = Loadable::Ready(Arc::new(remote_branches));
    repo.remotes = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Remote {
        name: "origin".into(),
        url: None,
        default_branch: default.map(str::to_owned),
    }]));
    repo
}

fn paired(name: &str, upstream: &str) -> RefGroup {
    RefGroup::Local {
        name: name.into(),
        companion: Companion::Upstream(BranchMenuTarget::remote("origin", upstream)),
    }
}

fn alone(name: &str) -> RefGroup {
    RefGroup::Local {
        name: name.into(),
        companion: Companion::Nothing,
    }
}

/// The owner's report: four local branches filled the badges and pushed
/// `origin/main`, the remote's default branch, behind "+1". The checked-out
/// branch now leads, followed by the upstream it tracks.
#[test]
fn the_checked_out_branch_leads_followed_by_its_upstream() {
    let repo = repo(
        "main",
        vec![
            local("alpha", None, ON),
            local("beta", None, ON),
            local("feature", None, ON),
            local("main", Some("main"), ON),
        ],
        vec![remote("main", ON)],
        Some("main"),
    );
    let groups = commit_ref_groups(&repo, &CommitId(ON.into()));
    assert_eq!(
        groups,
        vec![
            paired("main", "main"),
            alone("alpha"),
            alone("beta"),
            alone("feature"),
        ]
    );
    assert_eq!(
        fit_ref_groups(groups),
        (
            vec![paired("main", "main"), alone("alpha"), alone("beta")],
            1
        )
    );
}

/// On a feature branch, the default branch's pair still comes before the
/// other local branches.
#[test]
fn a_remotes_default_branch_comes_right_after_the_checked_out_branch() {
    let repo = repo(
        "topic",
        vec![
            local("alpha", None, ON),
            local("dev", Some("dev"), ON),
            local("topic", None, ON),
        ],
        vec![remote("dev", ON)],
        Some("dev"),
    );
    assert_eq!(
        commit_ref_groups(&repo, &CommitId(ON.into())),
        vec![alone("topic"), paired("dev", "dev"), alone("alpha")]
    );
}

/// A remote branch no local branch here tracks stands alone: the default
/// branch before the local branches, any other after them, and tags last.
#[test]
fn unpaired_remote_branches_stand_alone_by_rank() {
    let mut repo = repo(
        "elsewhere",
        vec![local("a", None, ON), local("b", None, ON)],
        vec![remote("main", ON), remote("zzz", ON)],
        Some("main"),
    );
    repo.tags = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Tag {
        name: "v1".into(),
        target: CommitId(ON.into()),
        created: None,
    }]));
    assert_eq!(
        commit_ref_groups(&repo, &CommitId(ON.into())),
        vec![
            RefGroup::Remote(BranchMenuTarget::remote("origin", "main")),
            alone("a"),
            alone("b"),
            RefGroup::Remote(BranchMenuTarget::remote("origin", "zzz")),
            RefGroup::Tag("v1".into()),
        ]
    );
}

/// An upstream on another commit is not a ref on this one, and an upstream
/// already shown after the checked-out branch is not shown twice.
#[test]
fn a_branch_shows_its_upstream_only_when_it_is_here_and_not_yet_shown() {
    let repo = repo(
        "main",
        vec![
            local("feature", Some("feature"), ON),
            local("main", Some("main"), ON),
            local("mirror", Some("main"), ON),
        ],
        vec![remote("feature", ELSEWHERE), remote("main", ON)],
        None,
    );
    assert_eq!(
        commit_ref_groups(&repo, &CommitId(ON.into())),
        vec![paired("main", "main"), alone("feature"), alone("mirror")]
    );
}

/// Groups show whole and in order: the first that does not fit hides with
/// everything after it, and "+N" counts the refs they name.
#[test]
fn the_cap_stops_at_the_first_group_that_does_not_fit() {
    let (shown, hidden) = fit_ref_groups(vec![
        alone("a"),
        paired("b", "b"),
        paired("c", "c"),
        RefGroup::Tag("t".into()),
    ]);
    assert_eq!(shown, vec![alone("a"), paired("b", "b")]);
    assert_eq!(hidden, 3, "c, origin/c and t");
}
