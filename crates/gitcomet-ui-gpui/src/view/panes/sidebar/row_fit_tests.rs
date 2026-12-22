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
/// The narrowest of [`WIDTHS`] where the fixture's submodule state, "head
/// mismatch" in the test text system's wide glyphs, is drawn whole.
const NARROWEST_WHOLE_STATE_PX: f32 = 280.0;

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
        nested: false,
        sync: None,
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
        Self::open_with(cx, Vec::new())
    }

    /// [`Self::open`] with `extensions` adding to the sidebar.
    fn open_with(
        cx: &mut gpui::TestAppContext,
        extensions: Vec<Box<dyn gitcomet_extension_api::Extension>>,
    ) -> Fit<'_> {
        if !extensions.is_empty() {
            cx.update(|cx| {
                crate::view::extension_host::install(
                    gitcomet_extension_api::Registry::build(extensions).unwrap(),
                    cx,
                )
            });
        }
        Self::open_state(cx, fit_fixture())
    }

    fn open_state(cx: &mut gpui::TestAppContext, state: Arc<AppState>) -> Fit<'_> {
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
            });
            crate::view::extension_host::window_opened(&view, app);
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

    fn on_line(&mut self, selector: String, row: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        self.part(selector).filter(|part| part.top() < row.bottom())
    }

    fn whole(&mut self, selector: String) -> Bounds<Pixels> {
        self.part(selector.clone())
            .unwrap_or_else(|| panic!("{selector} is not drawn"))
    }

    /// Fails unless `parts` sit left to right inside the one-line `row`.
    fn assert_one_line(&self, width: f32, row: Bounds<Pixels>, parts: &[Bounds<Pixels>]) {
        assert_eq!(row.size.height, self.line, "one line at {width}px");
        Self::assert_parts_fit(width, row, parts);
    }

    fn assert_parts_fit(width: f32, row: Bounds<Pixels>, parts: &[Bounds<Pixels>]) {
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

#[gpui::test]
fn sidebar_titles_counts_and_nested_labels_follow_the_same_columns(cx: &mut gpui::TestAppContext) {
    let mut fit = Fit::open(cx);
    let header = fit.row(|row| matches!(row, BranchSidebarRow::WorktreesHeader { .. }));
    let worktree = fit.row(|row| matches!(row, BranchSidebarRow::WorktreeItem { .. }));
    let local = fit.row(|row| {
        matches!(
            row,
            BranchSidebarRow::GroupHeader {
                section: BranchSection::Local,
                ..
            }
        )
    });
    let origin = fit.row(|row| matches!(row, BranchSidebarRow::RemoteHeader { .. }));
    let remote = fit.row(|row| {
        matches!(
            row,
            BranchSidebarRow::GroupHeader {
                section: BranchSection::Remote,
                ..
            }
        )
    });
    for width in [501.0, 280.0] {
        fit.at(width);
        let panel = fit.whole("sidebar_pane".into());
        let title = fit.whole(format!("sidebar_section_title_{header}"));
        let badge = fit.whole(format!("sidebar_section_count_{header}"));
        let section = fit.whole(format!("worktrees_section_{header}"));
        let item = fit.whole(format!("worktree_row_81_{worktree}"));
        let add = fit.whole("sidebar_add_worktree".into());
        let sort = fit.whole("sidebar_worktree_sort".into());
        let actions = fit.whole(format!("sidebar_section_{header}_actions"));
        assert_eq!(section.right() - add.right(), px(6.0));
        assert_eq!(add.left() - sort.right(), px(4.0));
        assert_eq!(sort.left() - actions.right(), px(4.0));
        assert_eq!(sort.size, add.size);
        assert_eq!(add.size, gpui::size(px(26.0), px(26.0)));
        assert_eq!(actions.size, add.size);
        assert_eq!(section.size.height, px(36.0));
        assert_eq!(item.size.height, px(30.0));
        assert_eq!(item.top(), section.bottom());
        assert_eq!(title.left() - panel.left(), px(17.0));
        assert_eq!(badge.left() - title.right(), px(7.0));
        assert_eq!(badge.size.height, px(18.0));
        assert_eq!(
            fit.whole(format!("worktree_path_label_{worktree}")).left() - panel.left(),
            px(41.0)
        );
        for (ix, indent) in [(local, 41.), (origin, 41.), (remote, 53.)] {
            let folder = fit.whole(format!("sidebar_folder_label_{ix}"));
            let count = fit.whole(format!("sidebar_folder_count_{ix}"));
            assert_eq!(folder.left() - panel.left(), px(indent));
            assert_eq!(count.left() - folder.right(), px(7.0));
        }
        for (ix, indent) in [(local + 1, 53.), (remote + 1, 65.)] {
            let label = fit.whole(format!("sidebar_branch_label_{ix}"));
            assert_eq!(label.left() - panel.left(), px(indent));
        }
    }
}

#[gpui::test]
fn worktree_sort_stays_visible_on_a_busy_compact_header(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::{HistoryFocus, HistoryFocusSet};
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let mut state = fit_fixture();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.worktrees_in_flight = 1;
    repo.history_state.history_focus =
        HistoryFocusSet::from_iter([HistoryFocus::local_branch(LONG_BRANCH)]);
    let mut fit = Fit::open_state(cx, state);
    let ix = fit.row(|row| matches!(row, BranchSidebarRow::WorktreesHeader { .. }));
    for width in [200., 220., 240., 244., 280., 501.] {
        fit.at(width);
        let row = fit.whole(format!("worktrees_section_{ix}"));
        let mut parts = vec![
            fit.whole(format!("sidebar_section_title_{ix}")),
            fit.whole(format!("sidebar_section_count_{ix}")),
            fit.whole(format!("sidebar_header_toggle_{ix}")),
            fit.whole("worktrees_spinner_81".into()),
            fit.whole(format!("sidebar_section_{ix}_actions")),
            fit.whole("sidebar_worktree_sort".into()),
        ];
        let add = fit.part("sidebar_add_worktree".into());
        assert_eq!(add.is_some(), width > 240., "at {width}px");
        parts.extend(add);
        Fit::assert_parts_fit(width, row, &parts);
    }
}

#[gpui::test]
fn an_adjusted_branch_summary_gives_way_to_the_annex_title_count_and_chevron(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::{HistoryFocus, HistoryFocusSet};
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let mut state = fit_fixture();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.head_branch = Loadable::Ready("adjusted/main(unlocked)".into());
    let mut support = gitcomet_core::large_files::LargeFileSupport::default();
    support.annex.has_annex_dir = true;
    support.annex.uuid = Some("here".into());
    repo.large_file_support = Loadable::Ready(Arc::new(support));
    repo.history_state.history_focus =
        HistoryFocusSet::from_iter([HistoryFocus::local_branch(LONG_BRANCH)]);
    let mut fit = Fit::open_state(cx, state);
    fit.at(WIDE);
    let ix = fit.row(|row| {
        matches!(
            row,
            BranchSidebarRow::AnnexHeader {
                summary: Some(_),
                ..
            }
        )
    });
    let title_width = fit.whole(format!("sidebar_section_title_{ix}")).size.width;
    let summary = format!("sidebar_annex_summary_{ix}");
    assert!(fit.whole(summary.clone()).size.width > px(0.0));
    for width in WIDTHS {
        fit.at(width);
        let row = fit.whole(format!("annex_section_{ix}"));
        let title = fit.whole(format!("sidebar_section_title_{ix}"));
        assert_eq!(title.size.width, title_width, "at {width}px");
        let mut parts = vec![
            title,
            fit.whole(format!("sidebar_section_count_{ix}")),
            fit.whole(format!("sidebar_header_toggle_{ix}")),
        ];
        if let Some(summary) = fit.on_line(summary.clone(), row) {
            parts.push(summary);
        }
        parts.push(fit.whole(format!("sidebar_section_{ix}_actions")));
        let section = fit.cx.update(|_, app| {
            crate::view::rows::sidebar::sidebar_section_height(
                AppTheme::current(app),
                crate::ui_scale::current(app).percent,
            )
        });
        assert_eq!(row.size.height, section);
        Fit::assert_parts_fit(width, row, &parts);
    }
}

#[gpui::test]
fn a_clipped_state_note_cannot_intercept_the_next_worktrees_menu(cx: &mut gpui::TestAppContext) {
    let mut fit = Fit::open(cx);
    fit.at(220.0);
    let first = fit.row(|row| matches!(row, BranchSidebarRow::WorktreeItem { .. }));
    let hidden = format!("worktree_state_note_{first}");
    let next = fit.whole(format!("worktree_row_81_{}", first + 1));
    assert!(next.contains(&fit.whole(hidden.clone()).center()));
    assert_eq!(
        test_support::right_click_menu(fit.cx, &fit.view, hidden.leak()),
        Some(PopoverKind::worktree(
            RepoId(81),
            WorktreePopoverKind::Menu {
                path: "/tmp/elsewhere".into(),
                branch: Some("fix".into()),
            },
        )),
    );
}

#[gpui::test]
fn wide_worktrees_align_changes_across_rows_with_and_without_sync_counts(
    cx: &mut gpui::TestAppContext,
) {
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let mut state = fit_fixture();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    let Loadable::Ready(dirty) = &mut repo.worktree_dirty else {
        unreachable!()
    };
    Arc::make_mut(dirty).push(WorktreeDirtySummary {
        path: "/tmp/elsewhere".into(),
        modified: 13,
        ..Default::default()
    });
    let mut fit = Fit::open_state(cx, state);
    fit.at(501.0);
    let first = fit.row(|row| matches!(row, BranchSidebarRow::WorktreeItem { .. }));
    let second = first + 1;
    let changes = |fit: &mut Fit<'_>, ix| fit.whole(format!("worktree_dirty_counts_{ix}")).right();
    assert_eq!(changes(&mut fit, first), changes(&mut fit, second));
    let pull = fit.whole(format!("worktree_pull_badge_{first}"));
    assert!(pull.left() >= changes(&mut fit, first) + px(12.0));

    fit.at(220.0);
    let time = fit.whole(format!("worktree_activity_{second}"));
    assert!(time.left() - changes(&mut fit, second) < px(24.0));
    fit.at(501.0);
    assert_eq!(changes(&mut fit, first), changes(&mut fit, second));
}

#[gpui::test]
fn large_sync_counts_fit_open_worktrees_and_nested_branches(cx: &mut gpui::TestAppContext) {
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let mut state = fit_fixture();
    let Loadable::Ready(branches) = &mut Arc::make_mut(&mut state).repos[0].branches else {
        unreachable!()
    };
    let branches = Arc::make_mut(branches);
    branches[0].divergence = Some(UpstreamDivergence {
        ahead: 12345,
        behind: 67890,
    });
    branches.push(Branch {
        name: "nested/feature/sync".into(),
        divergence: Some(UpstreamDivergence {
            ahead: 123,
            behind: 678,
        }),
        ..branches[0].clone()
    });
    let mut fit = Fit::open_state(cx, state);
    fit.at(200.0);
    for kind in ["worktree", "branch"] {
        let ix = fit.row(|row| match row {
            BranchSidebarRow::WorktreeItem { .. } => kind == "worktree",
            BranchSidebarRow::Branch {
                section: BranchSection::Local,
                depth: 2,
                ..
            } => kind == "branch",
            _ => false,
        });
        let header = fit.whole(format!("{kind}_row_81_{ix}"));
        fit.cx
            .simulate_click(header.center(), gpui::Modifiers::default());
        test_support::redraw(fit.cx);
        let details = ix + 1;
        let content = fit.whole(format!("sidebar_details_{details}_line_0"));
        let pull = fit.whole(format!("sidebar_details_pull_badge_{details}"));
        let push = fit.whole(format!("sidebar_details_push_badge_{details}"));
        let name = fit.whole(format!("sidebar_details_{details}_tracked_branch"));
        let prefix = format!("sidebar_details_{details}_tracks");
        assert!(name.size.width > px(0.0) && name.right() <= pull.left());
        assert!(fit.on_line(prefix.clone(), pull).is_none());
        assert!(pull.right() <= push.left());
        assert!(
            push.right() <= content.right(),
            "{kind} clips {push:?} at {:?}",
            content.right()
        );
        fit.at(280.0);
        let name = fit.whole(format!("sidebar_details_{details}_tracked_branch"));
        assert!(fit.on_line(prefix, name).unwrap().right() <= name.left());
        fit.at(200.0);
    }
}

#[gpui::test]
fn opening_a_worktree_moves_its_status_under_the_name(cx: &mut gpui::TestAppContext) {
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let mut fit = Fit::open(cx);
    fit.at(WIDE);
    let ix = fit.row(|row| matches!(row, BranchSidebarRow::WorktreeItem { .. }));
    let header = format!("worktree_row_81_{ix}");
    let inline = [
        format!("worktree_dirty_counts_{ix}"),
        format!("worktree_pull_badge_{ix}"),
        format!("worktree_push_badge_{ix}"),
        format!("worktree_activity_{ix}"),
    ];
    let closed = fit.whole(header.clone());
    for selector in &inline {
        assert!(closed.contains(&fit.whole(selector.clone()).center()));
    }

    fit.cx
        .simulate_click(closed.center(), gpui::Modifiers::default());
    test_support::redraw(fit.cx);
    assert_eq!(fit.whole(header.clone()), closed);
    for selector in &inline {
        assert!(
            fit.part(selector.clone()).is_none(),
            "{selector} repeated in the header"
        );
    }
    let details = ix + 1;
    for width in [WIDE, 280.0, 200.0] {
        fit.at(width);
        let body = fit.whole(format!("sidebar_item_details_{details}"));
        let content = fit.whole(format!("sidebar_details_{details}_line_0"));
        let pull = fit.whole(format!("sidebar_details_pull_badge_{details}"));
        let push = fit.whole(format!("sidebar_details_push_badge_{details}"));
        let changes = fit.whole(format!("sidebar_details_{details}_changes"));
        let activity = fit.whole(format!("sidebar_details_{details}_activity"));
        for part in [pull, push, changes, activity] {
            assert!(body.contains(&part.center()), "{part:?} outside {body:?}");
            assert!(
                part.right() <= content.right(),
                "{part:?} clipped at {width}px"
            );
        }
        assert!(pull.right() <= push.left());
        assert!(push.bottom() <= changes.top());
        assert!(changes.bottom() <= activity.top());
        let actions = fit.whole(format!("worktree_activity_{ix}_actions"));
        assert!(fit.whole(header.clone()).contains(&actions.center()));
    }
    fit.at(WIDE);
    fit.cx
        .simulate_click(closed.center(), gpui::Modifiers::default());
    test_support::redraw(fit.cx);
    assert!(
        fit.part(format!("sidebar_item_details_{details}"))
            .is_none()
    );
    for selector in inline {
        assert!(closed.contains(&fit.whole(selector).center()));
    }
}

#[gpui::test]
fn a_worktree_loses_its_folder_then_state_then_shortens_its_name_before_folding_changes(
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

    let mut seen = [false; 5];
    for width in (50..=225).map(|step| step as f32 * 4.0) {
        fit.at(width);
        let row = fit.whole(format!("worktree_row_81_{long}"));
        let name_bounds = fit.whole(name(long));
        let time_bounds = fit.whole(time(long));
        let [state, breakdown, pull, push] = status.clone().map(|part| fit.on_line(part, row));
        let total_bounds = fit.on_line(total.clone(), row);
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
        let folder_bounds = fit.on_line(folder.clone(), row);
        let steps = [
            folder_bounds.is_none(),
            state.is_none(),
            name_cut,
            breakdown.is_none(),
            push.is_none(),
            pull.is_none(),
            breakdown.is_none() && total_bounds.is_none(),
        ];
        assert!(
            steps.is_sorted_by(|earlier, later| *earlier || !*later),
            "status gave way out of order at {width}px: {steps:?}"
        );
        if breakdown.is_some() || total_bounds.is_some() {
            assert!(
                name_bounds.size.width >= px(60.0),
                "the row keeps both ends of its name at {width}px: {name_bounds:?}"
            );
        }

        let mut parts = vec![name_bounds];
        parts.extend(state);
        parts.extend(folder_bounds);
        parts.extend([breakdown, total_bounds, pull, push].into_iter().flatten());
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

        seen[0] |= folder_bounds.is_none() && state.is_some();
        seen[1] |= state.is_none() && !name_cut;
        seen[2] |= name_cut && breakdown.is_some();
        seen[3] |= total_bounds.is_some() && push.is_some();
        seen[4] |= total_bounds.is_some() && push.is_none();
    }
    assert_eq!(
        seen, [true; 5],
        "state without folder, whole name without state, cut name beside breakdown, \
         total beside both arrows, then total after an arrow went"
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
    let badge = format!("branch_worktree_badge_{branch}");
    let icon = format!("branch_worktree_badge_icon_{branch}");

    fit.at(WIDE);
    let row = fit.whole(row_selector.clone());
    let natural = fit.whole(badge.clone());
    let inset = row.right() - natural.right();
    assert_eq!(fit.part(icon.clone()), None);

    let (mut cut_beside_whole, mut folded) = (false, false);
    for width in sweep() {
        fit.at(width);
        let row = fit.whole(row_selector.clone());
        let label = fit.whole(format!("sidebar_branch_label_{branch}"));
        let Some(visible) = fit.on_line(badge.clone(), row) else {
            continue;
        };
        if let Some(icon) = fit.on_line(icon.clone(), row) {
            assert!(visible.contains(&icon.center()));
            assert!(
                visible.size.width < natural.size.width,
                "the badge must fold at {width}px"
            );
            folded = true;
        } else {
            assert_eq!(
                visible.size.width, natural.size.width,
                "badge cut at {width}px"
            );
            assert!(
                label.size.width >= px(80.0),
                "a whole badge beside {label:?} at {width}px"
            );
            cut_beside_whole |= label.size.width < px(120.0);
        }
        assert_eq!(
            row.right() - visible.right(),
            inset,
            "badge moved at {width}px"
        );
        fit.assert_one_line(width, row, &[label, visible]);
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
    let state = format!("submodule_state_note_{submodule}");
    let parent = format!("submodule_parent_{submodule}");
    let branch_note = format!("submodule_branch_{submodule}");
    for note in ["stash_branch_0", &state, &parent, &branch_note] {
        let bounds = fit.whole(note.to_owned());
        let dot = fit.whole(format!("{note}_dot"));
        assert!(bounds.left() <= dot.left() && dot.right() < bounds.right());
    }
    let state_width = fit.whole(state.clone()).size.width;
    let name_width = fit.whole(format!("submodule_label_{submodule}")).size.width;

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
        let local_icon = fit.whole(format!(
            "sidebar_branch_glyph_icons/git_branch.svg_{branch}"
        ));
        let local_actions = fit.whole(format!("branch_end_{branch}_actions"));
        fit.assert_one_line(width, row, &[local_icon, label, local_actions]);
        assert!(label.size.width > px(0.0));

        let row = fit.whole(format!("branch_row_81_{remote}"));
        let label = fit.whole(format!("sidebar_branch_label_{remote}"));
        let cloud = fit.whole(format!("sidebar_branch_glyph_icons/cloud.svg_{remote}"));
        let remote_actions = fit.whole(format!("branch_end_{remote}_actions"));
        fit.assert_one_line(width, row, &[cloud, label, remote_actions]);
        assert_eq!(local_actions.right(), remote_actions.right());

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
            label.size.width >= px(30.0).min(name_width),
            "the submodule keeps a name at {width}px"
        );
        let warning = fit.whole(format!("submodule_glyph_icons/warning.svg_{submodule}"));
        let status = fit.on_line(state.clone(), row);
        let folder = fit.on_line(parent.clone(), row);
        let branch = fit.on_line(branch_note.clone(), row);
        // The state says what the warning glyph warns of: the name is cut
        // before it goes, and the notes go before the name is cut.
        let status = status.unwrap_or_else(|| panic!("state went at {width}px"));
        assert_eq!(
            status.size.width, state_width,
            "state was laid out cut at {width}px"
        );
        assert!(
            label.size.width == name_width || (folder.is_none() && branch.is_none()),
            "name was cut before the notes went at {width}px"
        );
        assert!(
            branch.is_none() || folder.is_some(),
            "folder went first at {width}px"
        );
        // Below that the row clips the state at the SHA.
        let fits = width >= NARROWEST_WHOLE_STATE_PX;
        let parts: Vec<_> = [
            Some(warning),
            Some(label),
            fits.then_some(status),
            folder,
            branch,
            Some(sha),
        ]
        .into_iter()
        .flatten()
        .collect();
        fit.assert_one_line(width, row, &parts);
    }

    // The narrowest pane has no room for the notes that give way.
    fit.at(WIDTHS[0]);
    assert_eq!(fit.part("stash_branch_0".to_string()), None);
    let row = fit.whole(format!("submodule_row_{submodule}"));
    assert_eq!(fit.on_line(parent, row), None);
    assert_eq!(fit.on_line(branch_note, row), None);
    assert!(fit.on_line(state, row).is_some());
}

/// What a coding-agent and a pull-request extension add to the fixture: an
/// agent session row before the local branches, and on every built-in row a
/// detail and a pull request number.
#[derive(Default)]
struct Extended(Rc<Cell<usize>>);

const AGENT: &str = "sidebar_contribution_0_0";

impl gitcomet_extension_api::Extension for Extended {
    fn id(&self) -> gitcomet_extension_api::ExtensionId {
        gitcomet_extension_api::ExtensionId::new("com.example.extended").unwrap()
    }

    fn register(&self, r: &mut gitcomet_extension_api::Registrar) {
        use gitcomet_extension_api::*;
        let text = |text: &str| SidebarSpan::text(text.to_owned(), SidebarTone::Secondary);
        let noop = || HostedAction::new("Open", |_| {});
        let clicks = self.0.clone();
        r.sidebar_provider(
            "agents",
            SidebarProvider::new(SlotSignal::default(), move |_, _| {
                let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3_600);
                let clicks = clicks.clone();
                let copy = HostedAction::new("Copy", move |_| clicks.set(clicks.get() + 1));
                let session = SidebarRow::new("session", "fix-the-sidebar-row-layout", noop())
                    .with_icon("icons/box.svg")
                    .with_icon_tone(SidebarTone::Success)
                    .with_detail(
                        SidebarLine::new()
                            .with(text("Stopped"))
                            .with(SidebarSpan::time(hour_ago))
                            .with(text("· Claude Code · ~/git/a-long-project-folder")),
                    )
                    .with_trailing(SidebarSpan::text("#1234", SidebarTone::Success))
                    .with_trailing(SidebarSpan::button("icons/copy.svg", "Copy", copy))
                    .with_menu(move |_| vec![HostedMenuItem::action(noop())]);
                vec![
                    SidebarSectionRows::new("agents", "Agents", vec![session])
                        .with_placement(SidebarPlacement::Before(BuiltinSection::LocalBranches)),
                ]
            }),
        );
        r.sidebar_decorator(
            "pulls",
            SidebarDecorator::new(SlotSignal::default(), move |_, _| {
                let pull = || SidebarSpan::text("#1234", SidebarTone::Success);
                let patch = || {
                    SidebarRowOverride::Decorate(
                        SidebarRowPatch::new()
                            .with_detail(SidebarLine::new().with(text("merged (squash)")))
                            .with_trailing(pull()),
                    )
                };
                SidebarOverrides::new()
                    .with_row(
                        BuiltinRowKey::Worktree("/tmp/an-unrelated-folder-name".into()),
                        patch(),
                    )
                    .with_row(BuiltinRowKey::Stash(CommitId("c0ffee".into())), patch())
                    .with_row(
                        BuiltinRowKey::Submodule("third_party/vendored/parser-library".into()),
                        patch(),
                    )
                    .with_row(
                        BuiltinRowKey::Tag(
                            "release-candidate-2026-12-15-with-a-very-long-descriptive-name".into(),
                        ),
                        patch(),
                    )
                    .with_branch(
                        BranchRowKey::Local(LONG_BRANCH.into()),
                        BranchRowOverride::Decorate(BranchRowPatch::new().with_trailing(pull())),
                    )
            }),
        );
    }
}

#[gpui::test]
fn contributed_header_chevrons_align_like_builtin_ones(cx: &mut gpui::TestAppContext) {
    let mut fit = Fit::open_with(cx, vec![Box::new(Extended::default())]);
    let worktrees = fit.row(|row| matches!(row, BranchSidebarRow::WorktreesHeader { .. }));
    let agents = fit.row(|row| matches!(row, BranchSidebarRow::ContributionHeader { .. }));
    for width in [501.0, 280.0] {
        fit.at(width);
        let mut placement = |ix| {
            let count = fit.whole(format!("sidebar_section_count_{ix}"));
            let toggle = fit.whole(format!("sidebar_header_toggle_{ix}"));
            (toggle.top() - count.top(), toggle.size)
        };
        assert_eq!(placement(agents), placement(worktrees));
    }
}

#[gpui::test]
fn wrapped_extension_buttons_leave_the_tab_order(cx: &mut gpui::TestAppContext) {
    let count = Rc::new(Cell::new(0));
    let mut fit = Fit::open_with(cx, vec![Box::new(Extended(count.clone()))]);
    // Give the row its own window. Its copy button is the only tab stop.
    struct SingleRow(Entity<SidebarPaneView>, usize, Pixels);
    impl Render for SingleRow {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            let at = self.1;
            let row = self.0.update(cx, |pane, cx| {
                SidebarPaneView::render_branch_sidebar_rows(pane, at..at + 1, window, cx)
            });
            div().w_full().h(self.2).children(row)
        }
    }
    fit.at(WIDE);
    let at = fit.row(|row| matches!(row, BranchSidebarRow::ContributionItem { .. }));
    let pane = fit
        .cx
        .update(|_, app| fit.view.read(app).sidebar_pane.clone());
    let (_, cx) = fit.cx.add_window_view(|_, _| SingleRow(pane, at, fit.line));
    for (width, visible) in [(WIDE, true), (200., false), (WIDE, true)] {
        cx.simulate_resize(gpui::size(px(width), px(100.)));
        test_support::redraw(cx);
        let row = cx.debug_bounds(AGENT).expect("row");
        let button = cx.debug_bounds("sidebar_contribution_0_0_spans_button_1");
        assert_eq!(button.is_some_and(|b| b.top() < row.bottom()), visible);
        cx.update(|window, app| {
            window.blur(app);
            window.focus_next(app);
            assert_eq!(window.focused(app).is_some(), visible, "Tab at {width}px");
        });
        test_support::redraw(cx);
        let before = count.get();
        cx.simulate_keystrokes("enter");
        cx.update(|window, cx| {
            window.dispatch_event(
                gpui::PlatformInput::KeyUp(gpui::KeyUpEvent {
                    keystroke: gpui::Keystroke::parse("enter").unwrap(),
                }),
                cx,
            );
        });
        test_support::redraw(cx);
        assert_eq!(count.get(), before + usize::from(visible));
    }
}

/// A contributed row is one line at every width: its label, its detail as a
/// note, its trailing spans, then its time in the short form at the row's
/// end. Short of room the note is cut, then left out, before the label loses
/// a letter; then the spans go to keep the label's floor. Nothing wraps.
#[gpui::test]
fn a_narrow_contributed_row_cuts_then_drops_its_note_before_its_label(
    cx: &mut gpui::TestAppContext,
) {
    let mut fit = Fit::open_with(cx, vec![Box::new(Extended::default())]);
    let part = |name: &str| format!("{AGENT}_{name}");
    let note_text = part("detail_text_0");

    fit.at(WIDE);
    let natural_label = fit.whole(part("label")).size.width;
    let natural_note = fit.whole(note_text.clone()).size.width;
    let natural_spans = fit.whole(part("spans")).size.width;
    let natural_time = fit.whole(part("time")).size.width;
    let row = fit.whole(AGENT.to_string());
    let inset = row.right() - fit.whole(part("time")).right();

    let mut seen = [false; 4];
    for width in sweep() {
        fit.at(width);
        let row = fit.whole(AGENT.to_string());
        let label = fit.whole(part("label"));
        let note = fit.part(part("detail"));
        let text = fit.part(note_text.clone());
        let spans = fit.on_line(part("spans"), row);
        let time = fit.whole(part("time"));
        let label_cut = label.size.width < natural_label;
        let note_cut = text.is_some_and(|text| text.size.width < natural_note);

        assert_eq!(
            time.size.width, natural_time,
            "the time is whole at {width}px"
        );
        assert_eq!(
            row.right() - time.right(),
            inset,
            "the time moved at {width}px"
        );
        if let Some(spans) = spans {
            assert_eq!(spans.size.width, natural_spans, "spans cut at {width}px");
            assert!(
                label.size.width >= px(60.0).min(natural_label),
                "spans beside a label under its floor at {width}px"
            );
        }
        if label_cut {
            assert_eq!(note, None, "a cut label beside a note at {width}px");
        }
        let mut parts = vec![label];
        parts.extend(note);
        parts.extend(spans);
        parts.push(time);
        fit.assert_one_line(width, row, &parts);

        seen[0] |= note_cut && !label_cut;
        seen[1] |= note.is_none() && !label_cut;
        seen[2] |= label_cut && spans.is_some();
        seen[3] |= spans.is_none();
    }
    assert_eq!(
        seen, [true; 4],
        "the sweep must show: a cut note beside the whole label, no note beside it, \
         a cut label beside the spans, and the spans gone"
    );
}

/// A decoration on a worktree or branch row: its detail is a note right
/// after the name that outlasts the row's own, and its spans follow the
/// row's own status and go before the push and pull marks.
#[gpui::test]
fn a_decorations_note_and_spans_give_way_in_order_on_worktree_and_branch_rows(
    cx: &mut gpui::TestAppContext,
) {
    let mut fit = Fit::open_with(cx, vec![Box::new(Extended::default())]);
    let worktree = fit.row(|row| matches!(row, BranchSidebarRow::WorktreeItem { .. }));
    let branch = fit.row(|row| {
        matches!(
            row,
            BranchSidebarRow::Branch {
                section: BranchSection::Local,
                ..
            }
        )
    });
    let name = format!("worktree_path_label_{worktree}");
    let folder = format!("worktree_folder_note_{worktree}");
    let note = format!("worktree_extension_detail_{worktree}");
    let note_text = format!("{note}_text_0");
    let spans = format!("worktree_extension_spans_{worktree}");
    let arrows = [
        format!("worktree_pull_badge_{worktree}"),
        format!("worktree_push_badge_{worktree}"),
    ];
    let branch_spans = format!("branch_extension_spans_{branch}");
    let branch_arrows = [
        format!("branch_pull_badge_{branch}"),
        format!("branch_push_badge_{branch}"),
    ];
    let branch_badge = format!("branch_worktree_badge_{branch}");

    // Wide enough for the long branch, both notes and all the status.
    fit.at(1300.0);
    let natural_note = fit.whole(note_text.clone()).size.width;
    let wide_note = fit.whole(note.clone());
    let wide_spans = fit.whole(spans.clone());
    let time = fit.whole(format!("worktree_activity_{worktree}"));
    assert!(fit.whole(name.clone()).right() <= wide_note.left());
    assert!(wide_note.right() <= fit.whole(folder.clone()).left());
    for arrow in arrows.clone() {
        assert!(fit.whole(arrow).right() <= wide_spans.left());
    }
    assert!(wide_spans.right() <= time.left());
    let label = fit.whole(format!("sidebar_branch_label_{branch}"));
    let wide_branch_spans = fit.whole(branch_spans.clone());
    for arrow in branch_arrows.clone() {
        let arrow = fit.whole(arrow);
        assert!(label.right() <= arrow.left() && arrow.right() <= wide_branch_spans.left());
    }
    assert!(wide_branch_spans.right() <= fit.whole(branch_badge.clone()).left());

    let mut seen = [false; 4];
    // On up to the wide pane, where the long branch leaves room for notes.
    for width in (50..=325).map(|step| step as f32 * 4.0) {
        fit.at(width);
        let row = fit.whole(format!("worktree_row_81_{worktree}"));
        let folder_bounds = fit.on_line(folder.clone(), row);
        let note_bounds = fit.on_line(note.clone(), row);
        let note_whole = fit
            .on_line(note_text.clone(), row)
            .is_some_and(|text| text.size.width >= natural_note);
        let spans_bounds = fit.on_line(spans.clone(), row);
        let [pull, push] = arrows.clone().map(|arrow| fit.on_line(arrow, row));
        if !note_whole {
            assert_eq!(
                folder_bounds, None,
                "the folder outlasted the note at {width}px"
            );
        }
        if pull.is_none() || push.is_none() {
            assert_eq!(spans_bounds, None, "an arrow went first at {width}px");
        }
        let mut parts = vec![fit.whole(name.clone())];
        parts.extend(note_bounds);
        parts.extend(folder_bounds);
        fit.assert_one_line(width, row, &parts);
        if let Some(spans) = spans_bounds {
            assert_eq!(
                spans.size.width, wide_spans.size.width,
                "spans cut at {width}px"
            );
            let end = fit.whole(format!("worktree_activity_{worktree}"));
            fit.assert_one_line(width, row, &[spans, end]);
        }
        seen[0] |= note_whole && folder_bounds.is_none();
        seen[1] |= spans_bounds.is_none() && pull.is_some();

        let row = fit.whole(format!("branch_row_81_{branch}"));
        let spans_bounds = fit.on_line(branch_spans.clone(), row);
        let [pull, push] = branch_arrows.clone().map(|arrow| fit.on_line(arrow, row));
        let badge = fit.on_line(branch_badge.clone(), row);
        if spans_bounds.is_none() {
            assert_eq!(badge, None, "the worktree badge went first at {width}px");
        }
        if pull.is_none() || push.is_none() {
            assert_eq!(spans_bounds, None, "an arrow went first at {width}px");
        }
        let label = fit.whole(format!("sidebar_branch_label_{branch}"));
        let parts: Vec<_> = [Some(label), pull, push, spans_bounds, badge]
            .into_iter()
            .flatten()
            .collect();
        fit.assert_one_line(width, row, &parts);
        seen[2] |= spans_bounds.is_some() && badge.is_none();
        seen[3] |= spans_bounds.is_none() && pull.is_some();
    }
    assert_eq!(
        seen, [true; 4],
        "the sweep must show: the note without the folder, the arrows without the \
         spans, on both rows"
    );
}

/// A decoration on a stash, submodule or tag row: its detail is a note right
/// after the name that outlasts the row's own notes and goes before the name
/// is cut, its spans stay whole before the row's end, and the row stays one
/// line.
#[gpui::test]
fn a_decorations_note_outlasts_the_rows_own_on_stash_submodule_and_tag_rows(
    cx: &mut gpui::TestAppContext,
) {
    let mut fit = Fit::open_with(cx, vec![Box::new(Extended::default())]);
    let tag = fit.row(|row| matches!(row, BranchSidebarRow::TagItem { .. }));
    let submodule = fit.row(|row| matches!(row, BranchSidebarRow::SubmoduleItem { .. }));
    // (row, name, the extension's note, the row's own notes, the extension's
    // spans, what ends the row)
    let rows = [
        (
            "stash_sidebar_row_0".to_string(),
            "stash_title_0".to_string(),
            "stash_extension_detail_0".to_string(),
            vec!["stash_branch_0".to_string()],
            "stash_extension_spans_0".to_string(),
            "stash_age_0".to_string(),
        ),
        (
            format!("submodule_row_{submodule}"),
            format!("submodule_label_{submodule}"),
            format!("submodule_extension_detail_{submodule}"),
            vec![
                format!("submodule_parent_{submodule}"),
                format!("submodule_branch_{submodule}"),
            ],
            format!("submodule_extension_spans_{submodule}"),
            format!("submodule_sha_{submodule}"),
        ),
        (
            format!("tag_sidebar_row_{tag}"),
            format!("tag_label_{tag}"),
            format!("tag_extension_detail_{tag}"),
            Vec::new(),
            format!("tag_extension_spans_{tag}"),
            format!("tag_age_{tag}"),
        ),
    ];

    fit.at(WIDE);
    let natural: Vec<_> = rows
        .iter()
        .map(|(_, name, note, own, spans, _)| {
            let name = fit.whole(name.clone());
            let note_bounds = fit.whole(note.clone());
            let spans = fit.whole(spans.clone());
            let mut left = note_bounds.right();
            for own in own {
                let own = fit.whole(own.clone());
                assert!(left <= own.left(), "{own:?} follows the note");
                left = own.right();
            }
            assert!(name.right() <= note_bounds.left() && left <= spans.left());
            (
                name.size.width,
                fit.whole(format!("{note}_text_0")).size.width,
                spans.size.width,
            )
        })
        .collect();

    let mut seen = [false; 3];
    for width in sweep() {
        fit.at(width);
        for ((row, name, note, own, spans, end), (natural_name, natural_note, natural_spans)) in
            rows.iter().zip(&natural)
        {
            let row_bounds = fit.whole(row.clone());
            let name_bounds = fit.whole(name.clone());
            let note_bounds = fit.on_line(note.clone(), row_bounds);
            let note_whole = fit
                .on_line(format!("{note}_text_0"), row_bounds)
                .is_some_and(|text| text.size.width >= *natural_note);
            let own_bounds: Vec<_> = own
                .iter()
                .filter_map(|own| fit.on_line(own.clone(), row_bounds))
                .collect();
            let spans_bounds = fit.on_line(spans.clone(), row_bounds);
            let end_bounds = fit.whole(end.clone());
            if !note_whole {
                assert!(
                    own_bounds.is_empty(),
                    "a row's own note outlasted {note} at {width}px"
                );
            }
            if name_bounds.size.width < *natural_name {
                assert_eq!(note_bounds, None, "{note} beside a cut name at {width}px");
            }
            if let Some(spans) = spans_bounds {
                assert_eq!(
                    spans.size.width, *natural_spans,
                    "{spans:?} cut at {width}px"
                );
            }
            let parts: Vec<_> = [name_bounds]
                .into_iter()
                .chain(note_bounds)
                .chain(own_bounds.iter().copied())
                .chain(spans_bounds)
                .chain([end_bounds])
                .collect();
            fit.assert_one_line(width, row_bounds, &parts);
            seen[0] |= note_whole && !own.is_empty() && own_bounds.len() < own.len();
            seen[1] |= note_bounds.is_some() && !note_whole;
            seen[2] |= spans_bounds.is_none();
        }
    }
    assert_eq!(
        seen, [true; 3],
        "the sweep must show: a whole note without the row's own, a cut note, and \
         spans left out"
    );
}
