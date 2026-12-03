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

        let neutral = ChipColors {
            bg: chip_surface(theme),
            border: theme.colors.stroke.default,
        };

        // An upstream wears the colours of the branch it follows, not those
        // its own name would give it, so the pair reads as one.
        let upstream = |place| {
            style(RefPillKind::Upstream {
                branch: "main".into(),
                target: BranchMenuTarget::remote("origin", "feature"),
                place,
            })
        };
        let here = upstream(UpstreamPlace::Here);
        assert_eq!((here.icon_color, here.chip), lane_chip(HEAD_LANE_COLOR));
        assert_eq!(here.icon, "icons/cloud.svg");
        assert_eq!(
            upstream(UpstreamPlace::Elsewhere(None)).chip,
            neutral,
            "an upstream on another commit is not one of this commit's coloured refs"
        );
        let unknown = style(RefPillKind::Branch(BranchMenuTarget::local("unlisted")));
        assert_eq!(
            unknown.chip, neutral,
            "without a lane the badge stays a neutral chip"
        );

        let no_upstream = style(RefPillKind::NoUpstream {
            branch: "feature".into(),
        });
        assert_eq!(no_upstream.chip, neutral);
        assert_eq!(
            no_upstream.icon,
            gitcomet_ui_kit::icons::NO_UPSTREAM_ICON_PATH
        );
    }
}

/// Every chip on the card sits on one surface, lane chip or not: in a light
/// theme a raised fill beside the card-white lane chips reads as a second
/// kind of chip.
#[test]
fn every_commit_card_chip_shares_one_fill() {
    let lanes = BranchLaneColors::new(&[], &[], Some("main"));
    for theme in [AppTheme::gitcomet_dark(), AppTheme::gitcomet_light()] {
        let fill = |kind| RefPillStyle::of(&kind, &lanes, theme).chip.bg;
        let fills = [
            fill(RefPillKind::Branch(BranchMenuTarget::local("main"))),
            fill(RefPillKind::NoUpstream {
                branch: "feature".into(),
            }),
            fill(RefPillKind::Stash {
                index: 0,
                message: String::new(),
            }),
            ShaChip::Commit {
                find_matched: false,
            }
            .colors(theme)
            .bg,
            ShaChip::Parent { number: 1 }.colors(theme).bg,
        ];
        assert!(
            fills.iter().all(|bg| *bg == fills[0]),
            "one fill per card, got {fills:?}"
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

/// `name` tracking `origin/<upstream>`, which points at another commit.
fn elsewhere(name: &str, upstream: &str, divergence: Option<UpstreamDivergence>) -> RefGroup {
    RefGroup::Local {
        name: name.into(),
        companion: Companion::Elsewhere {
            target: BranchMenuTarget::remote("origin", upstream),
            divergence,
        },
    }
}

fn alone(name: &str) -> RefGroup {
    RefGroup::Local {
        name: name.into(),
        companion: Companion::Nothing,
    }
}

fn no_upstream(name: &str) -> RefGroup {
    RefGroup::Local {
        name: name.into(),
        companion: Companion::NoUpstream,
    }
}

/// The owner's report: four local branches filled the badges and pushed
/// `origin/main`, the remote's default branch, behind "+1". The checked-out
/// branch now leads, followed by the upstream it tracks, and each branch
/// without an upstream says so.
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
            no_upstream("alpha"),
            no_upstream("beta"),
            no_upstream("feature"),
        ]
    );
    let (shown, hidden) = fit_ref_groups(groups);
    assert_eq!(shown, vec![paired("main", "main"), no_upstream("alpha")]);
    assert_eq!(hidden, vec![no_upstream("beta"), no_upstream("feature")]);
    assert_eq!(
        ref_count(&hidden),
        2,
        "beta and feature hide, not their No upstream chips"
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
        vec![
            no_upstream("topic"),
            paired("dev", "dev"),
            no_upstream("alpha")
        ]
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
            no_upstream("a"),
            no_upstream("b"),
            RefGroup::Remote(BranchMenuTarget::remote("origin", "zzz")),
            RefGroup::Tag("v1".into()),
        ]
    );
}

/// Every branch names the upstream it tracks: one on another commit
/// follows it too, with how far the two diverged, and an upstream several
/// branches share follows each of them, so none looks untracked.
#[test]
fn every_branch_is_followed_by_its_upstream_here_or_elsewhere() {
    let mut feature = local("feature", Some("feature"), ON);
    let ahead = UpstreamDivergence {
        ahead: 2,
        behind: 0,
    };
    feature.divergence = Some(ahead);
    let repo = repo(
        "main",
        vec![
            feature,
            local("main", Some("main"), ON),
            local("mirror", Some("main"), ON),
        ],
        vec![remote("feature", ELSEWHERE), remote("main", ON)],
        None,
    );
    let groups = commit_ref_groups(&repo, &CommitId(ON.into()));
    assert_eq!(
        groups,
        vec![
            paired("main", "main"),
            elsewhere("feature", "feature", Some(ahead)),
            paired("mirror", "main"),
        ]
    );
    assert_eq!(
        ref_count(&groups),
        5,
        "main, feature and mirror, and origin/main after two of them; \
         origin/feature is not on this commit"
    );
}

/// The owner's report: `fix/edit-keeps-scroll`, checked out, and `dev` both
/// track `origin/dev`, the default branch. Each is followed by it, and it
/// does not stand alone as well.
#[test]
fn branches_sharing_an_upstream_each_show_it() {
    let repo = repo(
        "fix/edit-keeps-scroll",
        vec![
            local("dev", Some("dev"), ON),
            local("fix/edit-keeps-scroll", Some("dev"), ON),
        ],
        vec![remote("dev", ON)],
        Some("dev"),
    );
    assert_eq!(
        commit_ref_groups(&repo, &CommitId(ON.into())),
        vec![paired("fix/edit-keeps-scroll", "dev"), paired("dev", "dev")]
    );
}

/// A branch may track another local branch (`branch.<name>.remote = .`) or
/// a bare URL. Neither is a remote branch the repository lists, so it gets
/// no upstream badge: that badge's menu acts on a remote branch, and
/// "Delete remote branch" on `./main` would delete the local `main`.
#[test]
fn an_upstream_that_is_no_listed_remote_branch_gets_no_badge() {
    let tracking = |name: &str, remote: &str| {
        let mut branch = local(name, Some("main"), ON);
        branch.upstream.as_mut().expect("upstream").remote = remote.into();
        branch
    };
    let repo = repo(
        "main",
        vec![
            tracking("by-url", "https://example.com/repo.git"),
            local("main", Some("main"), ON),
            tracking("on-local", "."),
        ],
        vec![remote("main", ON)],
        None,
    );
    assert_eq!(
        commit_ref_groups(&repo, &CommitId(ON.into())),
        vec![paired("main", "main"), alone("by-url"), alone("on-local")]
    );
}

/// Groups show whole and in order: the first that does not fit hides with
/// everything after it, and "+N" counts the refs they name on this commit,
/// which a "No upstream" chip and an upstream elsewhere are not.
#[test]
fn the_cap_stops_at_the_first_group_that_does_not_fit() {
    let (shown, hidden) = fit_ref_groups(vec![
        alone("a"),
        paired("b", "b"),
        no_upstream("c"),
        paired("d", "d"),
        elsewhere("e", "e", None),
        RefGroup::Tag("t".into()),
    ]);
    assert_eq!(shown, vec![alone("a"), paired("b", "b")]);
    assert_eq!(
        hidden,
        vec![
            no_upstream("c"),
            paired("d", "d"),
            elsewhere("e", "e", None),
            RefGroup::Tag("t".into())
        ]
    );
    assert_eq!(ref_count(&hidden), 5, "c, d, origin/d, e and t");
}

/// A gone upstream reads as none, as the action bar's badge reads it: the
/// backend reports it as no upstream. With no remote to pick one from, a
/// branch gets no "No upstream" chip.
#[test]
fn a_branch_without_an_upstream_gets_the_chip_only_while_a_remote_exists() {
    let mut gone = local("gone", None, ON);
    gone.publication = gitcomet_core::domain::BranchPublication::UpstreamGone;
    let mut repo = repo("main", vec![gone], Vec::new(), None);
    let groups = |repo: &RepoState| commit_ref_groups(repo, &CommitId(ON.into()));
    assert_eq!(groups(&repo), vec![no_upstream("gone")]);

    repo.remotes = Loadable::Ready(Arc::new(Vec::new()));
    assert_eq!(groups(&repo), vec![alone("gone")]);
    repo.remotes = Loadable::Loading;
    assert_eq!(groups(&repo), vec![alone("gone")]);
}
