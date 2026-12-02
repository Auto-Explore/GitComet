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
