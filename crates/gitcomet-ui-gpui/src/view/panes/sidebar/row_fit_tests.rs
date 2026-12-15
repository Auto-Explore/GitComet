//! How one-line item rows fit a narrow sidebar: what gives way, in which
//! order, and what stays whole.

use super::*;
use crate::view::test_support::{self, TestBackend};
use gitcomet_core::domain::{
    Branch, RemoteBranch, StashEntry, Submodule, SubmoduleStatus, Tag, Upstream,
    UpstreamDivergence, Worktree, WorktreeDirtySummary,
};
use std::path::PathBuf;

const LONG_BRANCH: &str = "feat/keyboard-navigation-for-collapsed-sidebar-sections";
const WIDE: f32 = 900.0;
const WIDTHS: [f32; 7] = [200.0, 220.0, 250.0, 280.0, 340.0, 420.0, 560.0];

/// Every pane width from the narrowest the window allows to wide, four
/// pixels apart.
fn sweep() -> impl Iterator<Item = f32> {
    (50..=175).map(|step| step as f32 * 4.0)
}

/// Long names in every section: a missing worktree with changes of three
/// kinds on a long branch in an unrelated folder beside a short one, and a branch, a tag, a stash and a
/// flagged submodule that cannot fit a narrow pane.
fn fit_fixture() -> Arc<AppState> {
    let mut state = long_list_tests::branch_fixture(0);
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3_600);
    let worktree = |path: &str, branch: &str, missing: bool| Worktree {
        bare: false,
        path: PathBuf::from(path),
        head: None,
        branch: Some(branch.to_string()),
        detached: false,
        last_activity: Some(hour_ago),
        missing,
    };
    repo.worktrees = Loadable::Ready(Arc::new(vec![
        worktree("/tmp/an-unrelated-folder-name", LONG_BRANCH, true),
        worktree("/tmp/elsewhere", "fix", false),
    ]));
    repo.worktree_dirty = Loadable::Ready(Arc::new(vec![WorktreeDirtySummary {
        path: PathBuf::from("/tmp/an-unrelated-folder-name"),
        added: 3,
        modified: 1,
        deleted: 1,
        ..Default::default()
    }]));
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: LONG_BRANCH.to_string(),
        target: CommitId("a".into()),
        upstream: Some(Upstream {
            remote: "origin".into(),
            branch: LONG_BRANCH.into(),
        }),
        divergence: Some(UpstreamDivergence {
            ahead: 2,
            behind: 1,
        }),
        publication: Default::default(),
        committed_at: None,
    }]));
    repo.remote_branches = Loadable::Ready(Arc::new(vec![RemoteBranch {
        remote: "origin".to_string(),
        name: LONG_BRANCH.to_string(),
        target: CommitId("a".into()),
    }]));
    repo.tags = Loadable::Ready(Arc::new(vec![Tag {
        name: "release-candidate-2026-12-15-with-a-very-long-descriptive-name".into(),
        target: CommitId("abc123".into()),
        created: Some(hour_ago),
    }]));
    repo.stashes = Loadable::Ready(Arc::new(vec![StashEntry {
        index: 0,
        id: CommitId("c0ffee".into()),
        message: "On main: half-done parser rewrite with the tokenizer split in three".into(),
        created_at: Some(hour_ago),
    }]));
    repo.submodules = Loadable::Ready(Arc::new(vec![Submodule {
        path: "third_party/vendored/parser-library".into(),
        recorded_head: CommitId("1111111111".into()),
        checked_out_head: Some(CommitId("2222222222".into())),
        status: SubmoduleStatus::HeadMismatch,
        branch: Some("main".into()),
        url: None,
    }]));
    state
}

struct Fit<'a> {
    view: gpui::Entity<GitCometView>,
    cx: &'a mut gpui::VisualTestContext,
    line: Pixels,
}

impl Fit<'_> {
    fn open(cx: &mut gpui::TestAppContext) -> Fit<'_> {
        let state = fit_fixture();
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        store.replace_snapshot_for_test(state.clone());
        let (view, cx) = cx.add_window_view(|window, cx| {
            GitCometView::new(store.clone(), events, None, window, cx)
        });
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                test_support::push_test_state(view, state.clone(), cx);
                view.set_sidebar_collapsed(false, cx);
                view.sidebar_pane.update(cx, |pane, cx| {
                    pane.toggle_active_repo_collapse_key(
                        crate::view::branch_sidebar::submodules_section_storage_key().into(),
                        cx,
                    );
                });
            })
        });
        cx.simulate_resize(gpui::size(px(1800.0), px(1800.0)));
        let line = cx.update(|_window, app| {
            let percent = crate::ui_scale::current(app).percent;
            crate::view::rows::sidebar::sidebar_list_row_height(AppTheme::current(app), percent)
        });
        Fit { view, cx, line }
    }

    /// Draws the sidebar `width` wide.
    fn at(&mut self, width: f32) {
        self.cx.update(|_, app| {
            self.view.update(app, |view, cx| {
                view.set_sidebar_width_from_pixels(px(width));
                cx.notify();
            })
        });
        test_support::redraw(self.cx);
    }

    fn row(&mut self, matches_row: impl Fn(&BranchSidebarRow) -> bool) -> usize {
        self.cx.update(|_, app| {
            let pane = self.view.read(app).sidebar_pane.clone();
            pane.update(app, |pane, _| {
                pane.branch_sidebar_presentation_cached()
                    .unwrap()
                    .rows
                    .iter()
                    .position(matches_row)
                    .expect("the sidebar row")
            })
        })
    }

    fn part(&mut self, selector: String) -> Option<Bounds<Pixels>> {
        self.cx.debug_bounds(selector.leak())
    }

    /// A status part of `row`, unless the row left it out: one that does
    /// not fit wraps onto a second line, below what the row shows.
    fn status(&mut self, selector: String, row: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        self.part(selector).filter(|part| part.top() < row.bottom())
    }

    fn whole(&mut self, selector: String) -> Bounds<Pixels> {
        self.part(selector.clone())
            .unwrap_or_else(|| panic!("{selector} is not drawn"))
    }

    /// Fails unless `parts` sit left to right inside the one-line `row`.
    fn assert_one_line(&self, width: f32, row: Bounds<Pixels>, parts: &[Bounds<Pixels>]) {
        assert_eq!(row.size.height, self.line, "one line at {width}px");
        let mut left = row.left();
        for part in parts {
            assert!(
                part.left() >= left && part.right() <= row.right(),
                "at {width}px {part:?} overlaps its neighbour or leaves {row:?}"
            );
            assert!(
                part.top() >= row.top() && part.bottom() <= row.bottom(),
                "at {width}px {part:?} is off the line of {row:?}"
            );
            left = part.right();
        }
    }
}

/// Short of room, a worktree row loses its folder note before its name is
/// cut, and its status stays whole while the name shortens to its floor. Then
/// the status gives way to keep that much name: the state note, which the
/// row's icon repeats, then the changes fold to their total, then the arrows
/// go, then the total. The time never goes, and every row's time ends at one
/// edge.
#[gpui::test]
fn a_narrow_worktree_row_gives_up_its_folder_then_its_name_then_its_status_in_order(
    cx: &mut gpui::TestAppContext,
) {
    let mut fit = Fit::open(cx);
    let long = fit.row(|row| matches!(row, BranchSidebarRow::WorktreeItem { .. }));
    let short = long + 1;
    let name = |ix: usize| format!("worktree_path_label_{ix}");
    let folder = format!("worktree_folder_note_{long}");
    let time = |ix: usize| format!("worktree_activity_{ix}");
    // The status that is whole or left out, in the order it is drawn.
    let status = [
        format!("worktree_state_note_{long}"),
        format!("worktree_dirty_counts_{long}"),
        format!("worktree_pull_badge_{long}"),
        format!("worktree_push_badge_{long}"),
    ];
    let total = format!("worktree_dirty_total_{long}");

    fit.at(WIDE);
    let natural_name = fit.whole(name(long)).size.width;
    let natural_time = fit.whole(time(long)).size.width;
    let natural_status = status.clone().map(|part| fit.whole(part).size.width);
    assert!(
        fit.part(folder.clone()).is_some(),
        "a wide row names its folder"
    );
    assert_eq!(
        fit.part(total.clone()),
        None,
        "a wide row shows the breakdown"
    );

    // What the sweep must pass through, or the order is not proven.
    let mut seen = [false; 4];
    for width in sweep() {
        fit.at(width);
        let row = fit.whole(format!("worktree_row_81_{long}"));
        let name_bounds = fit.whole(name(long));
        let time_bounds = fit.whole(time(long));
        let [state, breakdown, pull, push] = status.clone().map(|part| fit.status(part, row));
        let total_bounds = fit.status(total.clone(), row);
        let name_cut = name_bounds.size.width < natural_name;

        // A part of the status is whole or left out, never cut.
        for (part, natural) in [state, breakdown, pull, push].iter().zip(natural_status) {
            if let Some(part) = part {
                assert_eq!(part.size.width, natural, "status is cut at {width}px");
            }
        }
        assert_eq!(
            time_bounds.size.width, natural_time,
            "the time is whole at {width}px"
        );
        assert!(
            breakdown.is_none() || total_bounds.is_none(),
            "the changes and their total together at {width}px"
        );
        // Each step is taken only after the one before it.
        let steps = [
            state.is_none(),
            breakdown.is_none(),
            push.is_none(),
            pull.is_none(),
            breakdown.is_none() && total_bounds.is_none(),
        ];
        assert!(
            steps.is_sorted_by(|earlier, later| *earlier || !*later),
            "status gave way out of order at {width}px: {steps:?}"
        );
        // While any status is left, it is not the name that pays.
        if !steps[4] {
            assert!(
                name_bounds.size.width >= px(60.0),
                "the row keeps both ends of its name at {width}px: {name_bounds:?}"
            );
        }

        // The folder note goes before the name loses a letter.
        let folder_bounds = fit.part(folder.clone());
        if name_cut {
            assert_eq!(
                folder_bounds, None,
                "a cut name beside a folder at {width}px"
            );
        }

        let mut parts = vec![name_bounds];
        parts.extend(folder_bounds);
        parts.extend(
            [state, breakdown, total_bounds, pull, push]
                .into_iter()
                .flatten(),
        );
        parts.push(time_bounds);
        fit.assert_one_line(width, row, &parts);

        let other = fit.whole(time(short));
        assert_eq!(
            other.right(),
            time_bounds.right(),
            "every row's time ends at one edge at {width}px"
        );
        let other_row = fit.whole(format!("worktree_row_81_{short}"));
        assert_eq!(other_row.size.height, fit.line);
        assert_eq!(other_row.top(), row.bottom());

        seen[0] |= name_cut && !steps[0];
        seen[1] |= steps[0] && !steps[1];
        seen[2] |= total_bounds.is_some() && !steps[2];
        seen[3] |= total_bounds.is_some() && steps[2];
    }
    assert_eq!(
        seen, [true; 4],
        "the sweep must show: a cut name beside whole status, no state note beside the \
         breakdown, the total beside both arrows, the total after an arrow went"
    );
}

/// A branch row's name shortens to its floor beside a whole worktree badge;
/// in less room the badge folds to its icon and the name gets its room back.
#[gpui::test]
fn a_narrow_branch_row_folds_its_worktree_badge_to_its_icon_to_keep_its_name(
    cx: &mut gpui::TestAppContext,
) {
    let mut fit = Fit::open(cx);
    let branch = fit.row(|row| {
        matches!(
            row,
            BranchSidebarRow::Branch {
                section: BranchSection::Local,
                ..
            }
        )
    });
    let row_selector = format!("branch_row_81_{branch}");
    let whole = format!("branch_worktree_badge_{branch}");
    let icon = format!("branch_worktree_badge_icon_{branch}");

    fit.at(WIDE);
    let row = fit.whole(row_selector.clone());
    let natural = fit.whole(whole.clone());
    let inset = row.right() - natural.right();
    assert_eq!(fit.part(icon.clone()), None);

    let (mut cut_beside_whole, mut folded) = (false, false);
    for width in sweep() {
        fit.at(width);
        let row = fit.whole(row_selector.clone());
        let label = fit.whole(format!("sidebar_branch_label_{branch}"));
        let whole_bounds = fit.status(whole.clone(), row);
        let icon_bounds = fit.status(icon.clone(), row);
        assert!(
            whole_bounds.is_none() || icon_bounds.is_none(),
            "the badge and its icon together at {width}px"
        );
        if let Some(badge) = whole_bounds {
            assert_eq!(
                badge.size.width, natural.size.width,
                "badge cut at {width}px"
            );
            assert!(
                label.size.width >= px(80.0),
                "a whole badge beside {label:?} at {width}px"
            );
        }
        if let Some(badge) = whole_bounds.or(icon_bounds) {
            assert_eq!(
                row.right() - badge.right(),
                inset,
                "badge moved at {width}px"
            );
            fit.assert_one_line(width, row, &[label, badge]);
        }
        cut_beside_whole |= whole_bounds.is_some() && label.size.width < px(120.0);
        folded |= icon_bounds.is_some_and(|icon| icon.size.width < natural.size.width);
    }
    assert!(
        cut_beside_whole,
        "the name must shorten before the badge folds"
    );
    assert!(folded, "the narrow widths must fold the badge");
}

/// Branch, tag, stash and submodule rows stay one line down to the narrowest
/// pane: the name shortens, and what ends the row keeps its width and place.
#[gpui::test]
fn branch_tag_stash_and_submodule_rows_stay_one_line_in_a_narrow_pane(
    cx: &mut gpui::TestAppContext,
) {
    let mut fit = Fit::open(cx);
    let branch = fit.row(|row| {
        matches!(
            row,
            BranchSidebarRow::Branch {
                section: BranchSection::Local,
                ..
            }
        )
    });
    let remote = fit.row(|row| {
        matches!(
            row,
            BranchSidebarRow::Branch {
                section: BranchSection::Remote,
                ..
            }
        )
    });
    let tag = fit.row(|row| matches!(row, BranchSidebarRow::TagItem { .. }));
    let submodule = fit.row(|row| matches!(row, BranchSidebarRow::SubmoduleItem { .. }));

    fit.at(WIDE);
    let end_of = |fit: &mut Fit<'_>, row: String, end: String| {
        let (row, end) = (fit.whole(row), fit.whole(end));
        (end.size.width, row.right() - end.right())
    };
    let ends = [
        (format!("tag_sidebar_row_{tag}"), format!("tag_age_{tag}")),
        ("stash_sidebar_row_0".to_string(), "stash_age_0".to_string()),
        (
            format!("submodule_row_{submodule}"),
            format!("submodule_sha_{submodule}"),
        ),
    ];
    let natural_ends: Vec<_> = ends
        .iter()
        .map(|(row, end)| end_of(&mut fit, row.clone(), end.clone()))
        .collect();
    assert!(fit.part("stash_branch_0".to_string()).is_some());
    assert!(fit.part(format!("submodule_parent_{submodule}")).is_some());
    assert!(fit.part(format!("submodule_branch_{submodule}")).is_some());
    assert!(fit.part(format!("submodule_status_{submodule}")).is_some());

    for width in WIDTHS {
        fit.at(width);
        // What ends a row is whole and where it was.
        for ((row, end), (natural_width, natural_inset)) in ends.iter().zip(&natural_ends) {
            let (end_width, inset) = end_of(&mut fit, row.clone(), end.clone());
            assert_eq!(inset, *natural_inset, "{end} moved at {width}px");
            assert_eq!(end_width, *natural_width, "{end} is cut at {width}px");
        }

        let row = fit.whole(format!("branch_row_81_{branch}"));
        let label = fit.whole(format!("sidebar_branch_label_{branch}"));
        fit.assert_one_line(width, row, &[label]);
        assert!(label.size.width > px(0.0));

        let row = fit.whole(format!("branch_row_81_{remote}"));
        let label = fit.whole(format!("sidebar_branch_label_{remote}"));
        fit.assert_one_line(width, row, &[label]);

        let row = fit.whole(format!("tag_sidebar_row_{tag}"));
        let label = fit.whole(format!("tag_label_{tag}"));
        let age = fit.whole(format!("tag_age_{tag}"));
        fit.assert_one_line(width, row, &[label, age]);

        let row = fit.whole("stash_sidebar_row_0".to_string());
        let title = fit.whole("stash_title_0".to_string());
        let age = fit.whole("stash_age_0".to_string());
        fit.assert_one_line(width, row, &[title, age]);
        if let Some(note) = fit.part("stash_branch_0".to_string()) {
            fit.assert_one_line(width, row, &[title, note, age]);
        }

        let row = fit.whole(format!("submodule_row_{submodule}"));
        let label = fit.whole(format!("submodule_label_{submodule}"));
        let sha = fit.whole(format!("submodule_sha_{submodule}"));
        fit.assert_one_line(width, row, &[label, sha]);
        assert!(
            label.size.width > px(0.0),
            "the submodule keeps a name at {width}px"
        );
        // The status is whole beside the name, or left out.
        if let Some(status) = fit.status(format!("submodule_status_{submodule}"), row) {
            fit.assert_one_line(width, row, &[label, status, sha]);
        }
    }

    // The narrowest pane has no room for the notes that give way.
    fit.at(WIDTHS[0]);
    assert_eq!(fit.part("stash_branch_0".to_string()), None);
    assert_eq!(fit.part(format!("submodule_parent_{submodule}")), None);
    assert_eq!(fit.part(format!("submodule_branch_{submodule}")), None);
}
