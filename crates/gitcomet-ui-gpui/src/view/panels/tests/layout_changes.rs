//! Ignore layout changes (#883) in the diff viewer: the reporter's rewrap
//! marks only its real edit, a line break that may change meaning marks the
//! text it moved, and every write takes the whole compared block.

use super::file_diff::push_regular_diff_content_mode_state;
use super::shortcuts::{app_state_with_active_repo, apply_state};
use super::*;
use crate::view::panes::diff::diff_text::DiffLineAction;
use crate::view::rows::DiffStageSlot;
use gitcomet_core::domain::DiffLineKind;
use gitcomet_core::file_diff::FileDiffRowKind;
use palette::IntoColor;

const REWRAP_PATH: &str = "queries/report.sql";
const REWRAP_OLD: &str = "-- report\nSELECT Id, Status FROM Messages;\n-- end\n";
const REWRAP_NEW: &str = "-- report\nSELECT Id, State\nFROM Messages;\n-- end\n";
const REWRAP_UNIFIED: &str = "\
diff --git a/queries/report.sql b/queries/report.sql
--- a/queries/report.sql
+++ b/queries/report.sql
@@ -1,3 +1,4 @@
 -- report
-SELECT Id, Status FROM Messages;
+SELECT Id, State
+FROM Messages;
 -- end
";

/// A file's change as the backend reports it.
struct Change {
    path: &'static str,
    old: &'static str,
    new: &'static str,
    unified: &'static str,
}

const REWRAP: Change = Change {
    path: REWRAP_PATH,
    old: REWRAP_OLD,
    new: REWRAP_NEW,
    unified: REWRAP_UNIFIED,
};

/// A Python function whose call is rewrapped inside its parentheses (layout)
/// and whose `return` is split from its value (moved: it now returns None).
const MOVED: Change = Change {
    path: "app/report.py",
    old: "def total(items):\n    result = compute(alpha, beta, gamma)\n    log(result)\n    return result\n",
    new: "def total(items):\n    result = compute(alpha,\n                     beta, gamma)\n    log(result)\n    return\n    result\n",
    unified: "\
diff --git a/app/report.py b/app/report.py
--- a/app/report.py
+++ b/app/report.py
@@ -1,4 +1,6 @@
 def total(items):
-    result = compute(alpha, beta, gamma)
+    result = compute(alpha,
+                     beta, gamma)
     log(result)
-    return result
+    return
+    result
",
};

/// A JavaScript block body split onto lines: its braces do not join them.
const MOVED_SCRIPT: Change = Change {
    path: "web/pick.js",
    old: "function pick(a, value) {\n  if (a) { return value }\n  return null\n}\n",
    new: "function pick(a, value) {\n  if (a) {\n    return value\n  }\n  return null\n}\n",
    unified: "\
diff --git a/web/pick.js b/web/pick.js
--- a/web/pick.js
+++ b/web/pick.js
@@ -1,4 +1,6 @@
 function pick(a, value) {
-  if (a) { return value }
+  if (a) {
+    return value
+  }
   return null
 }
",
};

/// Markdown: a paragraph rewrap (layout), a paragraph break removed (moved)
/// and a list item joined to the one above (moved).
const MOVED_PROSE: Change = Change {
    path: "docs/notes.md",
    old: "# Notes\n\nFirst paragraph wraps\nacross two lines.\n\nSecond paragraph here.\n\n- one\n- two\n",
    new: "# Notes\n\nFirst paragraph wraps across two lines.\nSecond paragraph there.\n\n- one - two\n",
    unified: "\
diff --git a/docs/notes.md b/docs/notes.md
--- a/docs/notes.md
+++ b/docs/notes.md
@@ -1,9 +1,6 @@
 # Notes
\x20
-First paragraph wraps
-across two lines.
-
-Second paragraph here.
+First paragraph wraps across two lines.
+Second paragraph there.
\x20
-- one
-- two
+- one - two
",
};

fn change_repo(
    repo_id: RepoId,
    workdir: &Path,
    change: &Change,
) -> gitcomet_state::model::RepoState {
    let path = std::path::PathBuf::from(change.path);
    let target = DiffTarget::working_tree(path.clone(), DiffArea::Unstaged);
    let mut repo = opening_repo_state(repo_id, workdir);
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.head_branch = Loadable::Ready("main".into());
    set_test_file_status(
        &mut repo,
        path.clone(),
        gitcomet_core::domain::FileStatusKind::Modified,
        DiffArea::Unstaged,
    );
    repo.diff_state.diff_target = Some(target.clone());
    repo.diff_state.diff_state_rev = 1;
    repo.diff_state.diff_rev = 1;
    repo.diff_state.diff = Loadable::Ready(Arc::new(gitcomet_core::domain::Diff::from_unified(
        target,
        change.unified,
    )));
    repo.diff_state.diff_file_rev = 1;
    repo.diff_state.diff_file =
        Loadable::Ready(Some(Arc::new(gitcomet_core::domain::FileDiffText::new(
            path,
            Some(change.old.to_string()),
            Some(change.new.to_string()),
        ))));
    repo
}

/// A change's whole-file diff in `diff_view`, compared under `layout`.
fn open_change<'a>(
    cx: &'a mut gpui::TestAppContext,
    change: &Change,
    diff_view: DiffViewMode,
    layout: DiffLayoutMode,
) -> (
    gpui::Entity<super::super::GitCometView>,
    &'a mut gpui::VisualTestContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_layout_changes",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&workdir);
    apply_state(
        cx,
        &view,
        app_state_with_active_repo(change_repo(RepoId(70960), &workdir, change)),
    );
    cx.update(|_window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.diff_view = diff_view;
            pane.set_diff_layout_mode(layout, cx);
            cx.notify();
        });
    });
    wait_for_main_pane_condition(
        cx,
        &view,
        "the change's file diff under the chosen comparison",
        |pane| {
            pane.is_file_diff_view_active()
                && pane.file_diff_cache_inflight.is_none()
                && pane.file_diff_cache_comparison.layout == layout
                && pane.diff_visible_len() > 0
                && !pane.diff_nav_entries().is_empty()
        },
        |pane| {
            format!(
                "file_diff_active={} inflight={:?} comparison={:?} stops={:?}",
                pane.is_file_diff_view_active(),
                pane.file_diff_cache_inflight,
                pane.file_diff_cache_comparison,
                pane.diff_nav_entries(),
            )
        },
    );
    (view, cx)
}

/// The visible row showing `text` on the new side, else the old.
fn visible_ix_for_line(pane: &DiffRenderer, text: &str) -> usize {
    (0..pane.diff_visible_len())
        .find(|&visible_ix| {
            pane.diff_mapped_ix_for_visible_ix(visible_ix)
                .is_some_and(|row| match pane.diff_view {
                    DiffViewMode::Split => pane.file_diff_split_row(row).is_some_and(|row| {
                        row.new.as_deref() == Some(text) || row.old.as_deref() == Some(text)
                    }),
                    DiffViewMode::Inline => pane
                        .file_diff_inline_render_data(row)
                        .is_some_and(|line| line.text.as_ref() == text),
                })
        })
        .unwrap_or_else(|| panic!("expected a row showing {text:?}"))
}

fn marked(line: &str, ranges: &[Range<usize>]) -> Vec<String> {
    ranges
        .iter()
        .map(|range| line[range.clone()].to_string())
        .collect()
}

fn patch_text(patch: Option<gitcomet_state::msg::ContentBytes>) -> String {
    patch
        .map(|patch| String::from_utf8(patch.as_bytes().to_vec()).expect("UTF-8 patch"))
        .unwrap_or_default()
}

const WHOLE_BLOCK: [&str; 3] = [
    "-SELECT Id, Status FROM Messages;\n",
    "+SELECT Id, State\n",
    "+FROM Messages;\n",
];

fn assert_whole_block(patch: &str, case: &str) {
    for line in WHOLE_BLOCK {
        assert!(
            patch.contains(line),
            "{case}: the patch must take {line:?}: {patch}"
        );
    }
}

#[gpui::test]
fn the_rewrap_marks_only_the_renamed_column_in_split(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_change(cx, &REWRAP, DiffViewMode::Split, DiffLayoutMode::Ignore);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, _cx| {
                let select = visible_ix_for_line(pane, "SELECT Id, State");
                let from = visible_ix_for_line(pane, "FROM Messages;");
                let (select_row, from_row) = (
                    pane.diff_mapped_ix_for_visible_ix(select).unwrap(),
                    pane.diff_mapped_ix_for_visible_ix(from).unwrap(),
                );
                assert_eq!(
                    pane.file_diff_split_visual_kind(select_row),
                    FileDiffRowKind::Modify
                );
                assert_eq!(
                    pane.file_diff_split_visual_kind(from_row),
                    FileDiffRowKind::Context,
                    "the wrapped half is layout only"
                );
                assert_eq!(
                    marked(
                        "SELECT Id, Status FROM Messages;",
                        &pane.file_diff_split_word_ranges(select_row, DiffTextRegion::SplitLeft)
                    ),
                    vec!["Status"]
                );
                assert_eq!(
                    marked(
                        "SELECT Id, State",
                        &pane.file_diff_split_word_ranges(select_row, DiffTextRegion::SplitRight)
                    ),
                    vec!["State"]
                );
                assert_eq!(pane.diff_nav_entries(), vec![select], "one stop");
            });
        });
    });
}

#[gpui::test]
fn the_rewrap_marks_only_the_renamed_column_in_inline(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_change(cx, &REWRAP, DiffViewMode::Inline, DiffLayoutMode::Ignore);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, _cx| {
                let kind_and_marks = |pane: &mut DiffRenderer, text: &str| {
                    let row = pane
                        .diff_mapped_ix_for_visible_ix(visible_ix_for_line(pane, text))
                        .unwrap();
                    (
                        pane.file_diff_inline_visual_kind(row),
                        marked(text, &pane.file_diff_inline_word_ranges(row)),
                    )
                };
                assert_eq!(
                    kind_and_marks(pane, "SELECT Id, Status FROM Messages;"),
                    (DiffLineKind::Remove, vec!["Status".to_string()])
                );
                assert_eq!(
                    kind_and_marks(pane, "SELECT Id, State"),
                    (DiffLineKind::Add, vec!["State".to_string()])
                );
                assert_eq!(
                    kind_and_marks(pane, "FROM Messages;"),
                    (DiffLineKind::Context, Vec::new())
                );
            });
        });
    });
}

/// The ordinary comparison marks the rewrap's whole tail, which the mode
/// leaves out.
#[gpui::test]
fn the_ordinary_comparison_marks_the_wrap_too(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_change(cx, &REWRAP, DiffViewMode::Split, DiffLayoutMode::Exact);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, _cx| {
                let from = visible_ix_for_line(pane, "FROM Messages;");
                let from_row = pane.diff_mapped_ix_for_visible_ix(from).unwrap();
                assert_eq!(
                    pane.file_diff_split_visual_kind(from_row),
                    FileDiffRowKind::Add
                );
            });
        });
    });
}

/// Every write touching the block takes all of it, so the rewrap is never
/// staged halfway: the changed row alone would leave `FROM Messages;` out.
#[gpui::test]
fn writes_take_the_whole_compared_block(cx: &mut gpui::TestAppContext) {
    for diff_view in [DiffViewMode::Split, DiffViewMode::Inline] {
        let (view, cx) = open_change(cx, &REWRAP, diff_view, DiffLayoutMode::Ignore);
        let case = format!("{diff_view:?}");
        let (focused, selected, gutter, discard) = cx.update(|_window, app| {
            view.update(app, |this, cx| {
                this.diff_renderer.update(cx, |pane, _cx| {
                    let changed = visible_ix_for_line(pane, "SELECT Id, State");
                    // The focused change block, as F7 leaves it.
                    pane.focus_review_change(pane.diff_nav_entries()[0]);
                    let focused = pane.selected_diff_lines_patch(DiffLineAction::Stage);
                    pane.diff_selection_anchor = Some(changed);
                    pane.diff_selection_range = Some((changed, changed));
                    let selected = pane.selected_diff_lines_patch(DiffLineAction::Stage);
                    let discard = pane.selected_diff_lines_patch(DiffLineAction::Discard);
                    let gutter = pane.diff_stage_gutter_patch(changed, DiffLineKind::Add);
                    (focused, selected, gutter, discard)
                })
            })
        });
        assert_whole_block(&patch_text(focused), &format!("{case} focused block"));
        assert_whole_block(&patch_text(selected), &format!("{case} one-row selection"));
        assert_whole_block(&patch_text(gutter), &format!("{case} gutter button"));
        assert_whole_block(&patch_text(discard), &format!("{case} discard"));
    }
}

#[gpui::test]
fn the_stage_gutter_says_it_stages_the_block(cx: &mut gpui::TestAppContext) {
    for (layout, expected) in [
        (DiffLayoutMode::Exact, "Stage line"),
        (DiffLayoutMode::Ignore, "Stage block"),
    ] {
        let (view, cx) = open_change(cx, &REWRAP, DiffViewMode::Inline, layout);
        let cell = cx.update(|_window, app| {
            let pane = view.read(app).diff_renderer.read(app);
            let visible_ix = visible_ix_for_line(pane, "SELECT Id, State");
            *pane
                .diff_stage_gutter_cells
                .get(&(visible_ix, DiffStageSlot::Inline))
                .expect("the changed row paints a stage gutter cell")
        });
        cx.simulate_mouse_move(cell.center(), None, Modifiers::default());
        draw_and_drain_test_window(cx);
        assert_eq!(
            crate::view::test_support::tooltip_text(cx, &view).as_deref(),
            Some(expected),
            "{layout:?}"
        );
    }
}

#[gpui::test]
fn the_cog_sets_ignore_layout_changes(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_change(cx, &REWRAP, DiffViewMode::Split, DiffLayoutMode::Exact);
    cx.simulate_resize(gpui::size(px(1000.0), px(640.0)));
    draw_and_drain_test_window(cx);
    let modes = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let view = view.read(app);
            (
                crate::view::test_support::diff_layout_mode(view, app),
                view.diff_renderer.read(app).diff_layout_mode,
            )
        })
    };
    let menu = cx
        .debug_bounds("diff_action_menu")
        .expect("the diff action menu button");
    focus_diff_panel(cx, &view);
    cx.simulate_click(menu.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    let entry = cx
        .debug_bounds("context_menu_ignore_layout_changes")
        .expect("the Ignore layout changes entry");
    cx.simulate_click(entry.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert_eq!(modes(cx), (DiffLayoutMode::Ignore, DiffLayoutMode::Ignore));
}

/// A directory's diff has only Git's hunks, so the mode cannot know where a
/// block starts; the cog says so instead of offering it.
#[gpui::test]
fn a_view_of_hunks_alone_disables_ignore_layout_changes(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_layout_changes_directory",
        std::process::id()
    ));
    let directory = std::path::PathBuf::from("queries");
    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(workdir.join(&directory)).expect("create the directory target");
    let mut repo = change_repo(RepoId(70961), &workdir, &REWRAP);
    set_test_file_status(
        &mut repo,
        directory,
        gitcomet_core::domain::FileStatusKind::Modified,
        DiffArea::Unstaged,
    );
    let target = repo
        .diff_state
        .diff_target
        .clone()
        .expect("the status selects the directory");
    repo.diff_state.diff = Loadable::Ready(Arc::new(gitcomet_core::domain::Diff::from_unified(
        target,
        REWRAP_UNIFIED,
    )));
    repo.diff_state.diff_file = Loadable::NotLoaded;
    apply_state(cx, &view, app_state_with_active_repo(repo));
    cx.simulate_resize(gpui::size(px(1000.0), px(640.0)));
    wait_for_main_pane_condition(
        cx,
        &view,
        "the directory's hunks drawn as patch rows",
        |pane| {
            pane.is_worktree_target_directory()
                && !pane.is_file_diff_view_active()
                && !pane.is_collapsed_diff_projection_active()
        },
        |pane| {
            format!(
                "dir={} file_view={}",
                pane.is_worktree_target_directory(),
                pane.is_file_diff_view_active()
            )
        },
    );
    draw_and_drain_test_window(cx);
    let menu = cx
        .debug_bounds("diff_action_menu")
        .expect("the diff action menu button");
    focus_diff_panel(cx, &view);
    cx.simulate_click(menu.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("context_menu_layout_comparison_needs_the_whole_file")
            .is_some(),
        "the cog says why the mode is unavailable"
    );
    assert!(
        cx.debug_bounds("context_menu_ignore_layout_changes")
            .is_none()
    );
    std::fs::remove_dir_all(&workdir).expect("cleanup the directory target");
}

/// A structural result has no lines to compare whitespace, case or layout
/// on, so the cog names why each is unavailable.
#[gpui::test]
fn difftastic_disables_the_comparison_options(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::diff_engine::DiffEngine;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, cx| {
                pane.set_diff_engine_default(DiffEngine::Difftastic, cx)
            });
        });
    });
    let target = push_regular_diff_content_mode_state(
        cx,
        &view,
        RepoId(70962),
        "layout_changes_difftastic",
        std::path::PathBuf::from("src/lib.rs"),
        "\
diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 fn main() {
-    let a = 1;
+    let a = 2;
 }
"
        .to_string(),
        "fn main() {\n    let a = 1;\n}\n".to_string(),
        "fn main() {\n    let a = 2;\n}\n".to_string(),
    );
    cx.simulate_resize(gpui::size(px(1000.0), px(640.0)));
    wait_for_main_pane_condition(
        cx,
        &view,
        "a structural result on screen",
        |pane| pane.structural_diff_active() && pane.file_diff_cache_target == Some(target.clone()),
        |pane| {
            format!(
                "structural={} target={:?}",
                pane.structural_diff_active(),
                pane.file_diff_cache_target
            )
        },
    );
    draw_and_drain_test_window(cx);
    let menu = cx
        .debug_bounds("diff_action_menu")
        .expect("the diff action menu button");
    focus_diff_panel(cx, &view);
    cx.simulate_click(menu.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    for selector in [
        "context_menu_whitespace_comparison_is_syntax_based",
        "context_menu_case_comparison_is_syntax_based",
        "context_menu_layout_comparison_is_syntax_based",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector}");
    }
}

/// The row showing `text` on either side, as a row index.
fn row_for_line(pane: &DiffRenderer, text: &str) -> usize {
    pane.diff_mapped_ix_for_visible_ix(visible_ix_for_line(pane, text))
        .expect("a mapped row")
}

/// In Python a break outside brackets ends a statement: splitting `return`
/// from its value moves the value, while a break inside the call's
/// parentheses stays layout.
#[gpui::test]
fn a_risky_break_marks_its_text_moved_in_split(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_change(cx, &MOVED, DiffViewMode::Split, DiffLayoutMode::Ignore);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, _cx| {
                for wrapped in [
                    "    result = compute(alpha,",
                    "                     beta, gamma)",
                ] {
                    let row = row_for_line(pane, wrapped);
                    assert_eq!(
                        pane.file_diff_split_visual_kind(row),
                        FileDiffRowKind::Context,
                        "{wrapped:?} only rewraps the call"
                    );
                }
                let returned = row_for_line(pane, "    return");
                let value = row_for_line(pane, "    result");
                assert_eq!(
                    marked(
                        "    return result",
                        &pane.file_diff_split_moved_ranges(returned, DiffTextRegion::SplitLeft)
                    ),
                    vec!["result"]
                );
                assert!(
                    pane.file_diff_split_word_ranges(returned, DiffTextRegion::SplitLeft)
                        .is_empty(),
                    "nothing changed, it only moved"
                );
                assert_eq!(
                    marked(
                        "    result",
                        &pane.file_diff_split_moved_ranges(value, DiffTextRegion::SplitRight)
                    ),
                    vec!["result"]
                );
                assert_eq!(
                    pane.file_diff_split_visual_kind(returned),
                    FileDiffRowKind::Remove
                );
                assert_eq!(
                    pane.file_diff_split_visual_kind(value),
                    FileDiffRowKind::Add
                );
                assert_eq!(
                    pane.diff_nav_entries(),
                    vec![visible_ix_for_line(pane, "    return")],
                    "the moved text is the one stop"
                );
            });
        });
    });
}

/// The modified wash where the drawn inline row shows `text`'s byte
/// `offset`, if any.
fn inline_wash_at(pane: &DiffRenderer, text: &str, offset: usize) -> Option<gpui::Hsla> {
    let row = row_for_line(pane, text);
    let kind = pane
        .file_diff_inline_render_data(row)
        .expect("inline render data")
        .kind;
    let styled = pane
        .diff_text_segments_cache_get(row, pane.file_diff_style_cache_epochs.inline_epoch(kind))
        .expect("the drawn row's styled text");
    styled
        .highlights
        .iter()
        .find(|(range, _)| range.contains(&offset))
        .and_then(|(_, style)| style.background_color)
}

#[gpui::test]
fn a_risky_break_marks_its_text_moved_in_inline(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_change(cx, &MOVED, DiffViewMode::Inline, DiffLayoutMode::Ignore);
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, _cx| {
                // The drawn rows wear the moved wash, not just the lookup.
                let moved_wash: gpui::Hsla =
                    pane.theme.colors.diff.modified.word_background.into_color();
                assert_eq!(
                    inline_wash_at(pane, "    return result", "    return ".len()),
                    Some(moved_wash)
                );
                assert_eq!(inline_wash_at(pane, "    result", 4), Some(moved_wash));
                let kind_and_moved = |pane: &mut DiffRenderer, text: &str| {
                    let row = row_for_line(pane, text);
                    (
                        pane.file_diff_inline_visual_kind(row),
                        marked(text, &pane.file_diff_inline_moved_ranges(row)),
                    )
                };
                assert_eq!(
                    kind_and_moved(pane, "    return result"),
                    (DiffLineKind::Remove, vec!["result".to_string()])
                );
                assert_eq!(
                    kind_and_moved(pane, "    return"),
                    (DiffLineKind::Context, Vec::new())
                );
                assert_eq!(
                    kind_and_moved(pane, "    result"),
                    (DiffLineKind::Add, vec!["result".to_string()])
                );
            });
        });
    });
}

/// The lens shows exactly the row's marks, so moved text wears the moved
/// wash there too.
#[gpui::test]
fn the_lens_paints_moved_text_as_moved(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_change(cx, &MOVED, DiffViewMode::Split, DiffLayoutMode::Ignore);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, cx| {
                pane.set_diff_lens(true, cx);
                pane.diff_selection_anchor = Some(visible_ix_for_line(pane, "    return"));
                let Some(crate::view::panes::diff::lens::DiffLensLines::Old(line)) =
                    pane.diff_lens()
                else {
                    panic!("the moved row's old line");
                };
                assert_eq!(marked("    return result", &line.moved), vec!["result"]);
                let styled =
                    pane.diff_lens_styled_text(&line, crate::theme::DiffColorKind::Removed, cx);
                let wash = styled
                    .highlights
                    .iter()
                    .find(|(range, _)| range.contains(&"    return ".len()))
                    .and_then(|(_, style)| style.background_color);
                let moved_wash: gpui::Hsla =
                    pane.theme.colors.diff.modified.word_background.into_color();
                assert_eq!(wash, Some(moved_wash));
            });
        });
    });
}

/// GPU captures of the reporter's rewrap with the mode off and on, and of the
/// cog menu offering it, for looking at rather than asserting.
#[test]
#[cfg(target_os = "linux")]
#[ignore = "renders the layout comparison using the native text backend and a GPU"]
fn layout_changes_visual_capture() {
    const CAPTURE_ROUNDS: usize = 50;
    let directory = std::path::PathBuf::from(
        std::env::var_os("GITCOMET_DIFF_UI_CAPTURE_DIR").expect("capture directory"),
    );
    std::fs::create_dir_all(&directory).unwrap();
    let workdir =
        std::env::temp_dir().join(format!("gitcomet_layout_capture_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();

    let text_system = gpui_platform::current_platform(true).text_system();
    let mut cx = gpui::HeadlessAppContext::with_platform(
        text_system,
        Arc::new(crate::assets::GitCometAssets::default()),
        || {
            Some(Box::new(
                gpui_wgpu::WgpuHeadlessRenderer::new().expect("headless GPU renderer"),
            ))
        },
    );
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let handle = cx
        .open_window(gpui::size(px(1600.0), px(440.0)), |window, app| {
            app.new(|cx| super::super::GitCometView::new(store.clone(), events, None, window, cx))
        })
        .unwrap();
    let state = app_state_with_active_repo(change_repo(RepoId(70963), &workdir, &REWRAP));
    handle
        .update(&mut cx, |view, _, cx| {
            view.set_theme(AppTheme::gitcomet_light(), cx);
            push_test_state(view, state, cx);
        })
        .unwrap();

    let capture = |cx: &mut gpui::HeadlessAppContext, name: &str| {
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update_window(handle.into(), |_, window, app| {
                window.refresh();
                let _ = window.draw(app);
            })
            .unwrap();
        }
        cx.capture_screenshot(handle.into())
            .unwrap()
            .save(directory.join(format!("layout-{name}.png")))
            .unwrap();
    };
    for diff_view in [DiffViewMode::Split, DiffViewMode::Inline] {
        for layout in [DiffLayoutMode::Exact, DiffLayoutMode::Ignore] {
            // Through the window, as the cog and Settings set it, so the
            // menu's check follows too.
            handle
                .update(&mut cx, |view, _, cx| {
                    view.diff_renderer.update(cx, |pane, cx| {
                        pane.set_diff_view_mode(diff_view, cx);
                    });
                    view.set_diff_layout_mode(layout, cx);
                })
                .unwrap();
            for _ in 0..CAPTURE_ROUNDS {
                cx.run_until_parked();
                let ready = handle
                    .read_with(&cx, |view, app| {
                        let pane = view.diff_renderer.read(app);
                        pane.file_diff_cache_inflight.is_none()
                            && pane.file_diff_cache_comparison.layout == layout
                            && pane.diff_visible_len() > 0
                    })
                    .unwrap();
                if ready {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            let mode = match layout {
                DiffLayoutMode::Exact => "exact",
                DiffLayoutMode::Ignore => "ignore",
            };
            capture(&mut cx, &format!("{diff_view:?}-{mode}").to_lowercase());
        }
    }
    handle
        .update(&mut cx, |view, window, cx| {
            view.open_popover_at(
                PopoverKind::DiffActionMenu.invoked_by("diff_action_menu".into()),
                point(px(1121.0), px(112.0)),
                window,
                cx,
            );
        })
        .unwrap();
    capture(&mut cx, "cog-menu");
    let _ = std::fs::remove_dir_all(&workdir);
}

/// GPU captures of text a line break moved (#883): Python, JavaScript and
/// Markdown, in both GitComet themes, for looking at rather than asserting.
#[test]
#[cfg(target_os = "linux")]
#[ignore = "renders moved text using the native text backend and a GPU"]
fn moved_text_visual_capture() {
    const CAPTURE_ROUNDS: usize = 50;
    let directory = std::path::PathBuf::from(
        std::env::var_os("GITCOMET_DIFF_UI_CAPTURE_DIR").expect("capture directory"),
    );
    std::fs::create_dir_all(&directory).unwrap();
    let workdir =
        std::env::temp_dir().join(format!("gitcomet_moved_capture_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();

    let text_system = gpui_platform::current_platform(true).text_system();
    let mut cx = gpui::HeadlessAppContext::with_platform(
        text_system,
        Arc::new(crate::assets::GitCometAssets::default()),
        || {
            Some(Box::new(
                gpui_wgpu::WgpuHeadlessRenderer::new().expect("headless GPU renderer"),
            ))
        },
    );
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let handle = cx
        .open_window(gpui::size(px(1600.0), px(440.0)), |window, app| {
            app.new(|cx| super::super::GitCometView::new(store.clone(), events, None, window, cx))
        })
        .unwrap();
    handle
        .update(&mut cx, |view, _, cx| {
            view.set_diff_layout_mode(DiffLayoutMode::Ignore, cx);
        })
        .unwrap();

    let capture = |cx: &mut gpui::HeadlessAppContext, name: &str| {
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update_window(handle.into(), |_, window, app| {
                window.refresh();
                let _ = window.draw(app);
            })
            .unwrap();
        }
        cx.capture_screenshot(handle.into())
            .unwrap()
            .save(directory.join(format!("moved-{name}.png")))
            .unwrap();
    };
    let scenarios = [
        ("python", &MOVED, RepoId(70964)),
        ("javascript", &MOVED_SCRIPT, RepoId(70965)),
        ("markdown", &MOVED_PROSE, RepoId(70966)),
    ];
    for (theme_name, theme) in [
        ("light", AppTheme::gitcomet_light()),
        ("dark", AppTheme::gitcomet_dark()),
    ] {
        for (name, change, repo_id) in scenarios {
            handle
                .update(&mut cx, |view, _, cx| {
                    view.set_theme(theme, cx);
                    push_test_state(
                        view,
                        app_state_with_active_repo(change_repo(repo_id, &workdir, change)),
                        cx,
                    );
                    // Markdown opens in its preview; the diff is its text.
                    view.diff_renderer.update(cx, |pane, cx| {
                        pane.rendered_preview_modes
                            .set(RenderedPreviewKind::Markdown, RenderedPreviewMode::Source);
                        cx.notify();
                    });
                })
                .unwrap();
            for diff_view in [DiffViewMode::Split, DiffViewMode::Inline] {
                handle
                    .update(&mut cx, |view, _, cx| {
                        view.diff_renderer.update(cx, |pane, cx| {
                            pane.set_diff_view_mode(diff_view, cx);
                        });
                    })
                    .unwrap();
                for _ in 0..CAPTURE_ROUNDS {
                    cx.run_until_parked();
                    let ready = handle
                        .read_with(&cx, |view, app| {
                            let pane = view.diff_renderer.read(app);
                            pane.file_diff_cache_inflight.is_none()
                                && pane.file_diff_cache_comparison.layout == DiffLayoutMode::Ignore
                                && pane.file_diff_cache_path.as_deref()
                                    == Some(std::path::Path::new(change.path))
                                && pane.diff_visible_len() > 0
                        })
                        .unwrap();
                    if ready {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                capture(
                    &mut cx,
                    &format!("{name}-{diff_view:?}-{theme_name}").to_lowercase(),
                );
            }
        }
    }
    let _ = std::fs::remove_dir_all(&workdir);
}
