//! The Diff Lens under the split diff (#872): shown only when chosen and in
//! Split, and following the row clicks and change navigation land on.

use super::navigation::{
    activate_full_diff_nav_fixture, build_full_diff_multi_block_fixture_texts,
};
use super::*;
use crate::view::rows::{DiffLensLine, DiffLensLines};
use palette::IntoColor;

/// A lens side as `(line number, text, changed spans)`.
type LensSide = (Option<u32>, String, Vec<Range<usize>>);

/// A side whose one changed span is `changed`.
fn side(line: u32, text: &str, changed: Range<usize>) -> LensSide {
    (Some(line), text.to_owned(), vec![changed])
}

fn lens_side(line: &DiffLensLine) -> LensSide {
    (
        line.line,
        line.text.as_ref().to_owned(),
        line.marks.changed.to_vec(),
    )
}

/// The lens's sides as `(old, new)`.
fn lens_sides(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::super::GitCometView>,
) -> Option<(Option<LensSide>, Option<LensSide>)> {
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_pane().update(cx, |pane, _cx| {
                pane.diff_lens().map(|lines| match lines {
                    DiffLensLines::Old(old) => (Some(lens_side(&old)), None),
                    DiffLensLines::New(new) => (None, Some(lens_side(&new))),
                    DiffLensLines::Both { old, new } => {
                        (Some(lens_side(&old)), Some(lens_side(&new)))
                    }
                })
            })
        })
    })
}

fn set_lens(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::super::GitCometView>,
    enabled: bool,
) {
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_pane()
                .update(cx, |pane, cx| pane.set_diff_lens(enabled, cx));
        });
    });
    draw_and_drain_test_window(cx);
}

fn land_on(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::super::GitCometView>,
    visible_ix: usize,
) {
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_pane().update(cx, |pane, cx| {
                pane.handle_patch_row_click(visible_ix, DiffClickKind::Line, false);
                cx.notify();
            });
        });
    });
    // Let a change in scrollbar visibility settle without forcing a redraw.
    cx.update(|window, app| window.simulate_next_frame(app));
    cx.run_until_parked();
}

#[gpui::test]
fn the_diff_lens_shows_only_when_chosen_and_in_split(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    activate_full_diff_nav_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(940),
        "lens_visibility",
        DiffViewMode::Split,
        build_full_diff_multi_block_fixture_texts(),
        3,
    );

    assert!(cx.debug_bounds("diff_lens").is_none(), "off until chosen");
    set_lens(cx, &view, true);
    let strip = cx.debug_bounds("diff_lens").expect("on in Split");
    // The text area scrolls, so it clips: it must hold both lines whole.
    let row_height = cx.update(|_window, app| {
        let percent = crate::ui_scale::UiScale::current(app).percent();
        view.read(app)
            .diff_pane()
            .read(app)
            .theme
            .editor_row_height(percent)
    });
    let text = cx
        .debug_bounds("diff_lens_text")
        .expect("the lens text area");
    assert_eq!(text.size.height, row_height * 2.0);
    assert_eq!(
        text.top() - strip.top() - px(1.0),
        strip.bottom() - text.bottom(),
        "short lines have equal padding inside the top border"
    );
    land_on(cx, &view, 0);
    assert_eq!(lens_sides(cx, &view), None);
    assert_eq!(cx.debug_bounds("diff_lens"), Some(strip), "empty lens");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_pane().update(cx, |pane, cx| {
                pane.diff_view = DiffViewMode::Inline;
                cx.notify();
            });
        });
    });
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("diff_lens").is_none(),
        "Inline already stacks old over new"
    );
}

#[gpui::test]
fn the_diff_lens_follows_change_navigation_and_clicks(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let stops = activate_full_diff_nav_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(941),
        "lens_navigation",
        DiffViewMode::Split,
        build_full_diff_multi_block_fixture_texts(),
        3,
    );
    set_lens(cx, &view, true);
    let first_block = Some((
        Some(side(2, "old one", 0..3)),
        Some(side(2, "new one", 0..3)),
    ));
    assert_eq!(
        lens_sides(cx, &view),
        first_block,
        "before any click or key, the lens shows the change block the diff opened on"
    );

    focus_diff_panel(cx, &view);
    cx.simulate_keystrokes("f3");
    draw_and_drain_test_window(cx);
    assert_eq!(
        lens_sides(cx, &view),
        first_block,
        "F3 lands on the first change block's first row"
    );

    let second_block = Some((
        Some(side(5, "old three", 0..3)),
        Some(side(5, "new three", 0..3)),
    ));
    let third_block = Some((
        Some(side(7, "old four", 0..3)),
        Some(side(7, "new four", 0..3)),
    ));
    for (keystroke, expected) in [
        ("f3", &second_block),
        ("down", &third_block),
        ("up", &second_block),
        ("shift-f7", &first_block),
        ("f7", &second_block),
    ] {
        cx.simulate_keystrokes(keystroke);
        draw_and_drain_test_window(cx);
        assert_eq!(&lens_sides(cx, &view), expected, "after {keystroke}");
    }

    // A click on the second row of the first block.
    land_on(cx, &view, stops[0] + 1);
    assert_eq!(
        lens_sides(cx, &view),
        Some((
            Some(side(3, "old two", 0..3)),
            Some(side(3, "new two", 0..3)),
        ))
    );

    // An unchanged row leaves nothing to compare.
    land_on(cx, &view, 0);
    assert_eq!(lens_sides(cx, &view), None);
}

#[gpui::test]
fn the_diff_lens_shows_one_line_for_a_pure_insertion(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let unified = "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,2 +1,3 @@
 alpha
+added
 omega
"
    .to_string();
    let stops = activate_full_diff_nav_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(942),
        "lens_insertion",
        DiffViewMode::Split,
        (
            unified,
            "alpha\nomega\n".to_string(),
            "alpha\nadded\nomega\n".to_string(),
        ),
        1,
    );
    set_lens(cx, &view, true);
    land_on(cx, &view, stops[0]);
    assert_eq!(
        lens_sides(cx, &view),
        Some((None, Some((Some(2), "added".to_string(), vec![])))),
    );
}

#[gpui::test]
fn the_diff_lens_maps_collapsed_rows(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let (unified, old_text, new_text) = build_collapsed_diff_fixture_texts();
    let target = push_regular_diff_content_mode_state(
        cx,
        &view,
        gitcomet_state::model::RepoId(943),
        "lens_collapsed",
        PathBuf::from("src/lib.rs"),
        unified,
        old_text,
        new_text,
    );
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_pane().update(cx, |pane, cx| {
                pane.diff_view = DiffViewMode::Split;
                cx.notify();
            });
        });
    });
    set_diff_content_mode_for_test(cx, &view, DiffContentMode::Collapsed);
    wait_for_main_pane_condition(
        cx,
        &view,
        "a collapsed split diff with one change",
        |pane| {
            pane.is_collapsed_diff_projection_active()
                && pane.file_diff_cache_target == Some(target.clone())
                && pane.diff_nav_entries().len() == 1
        },
        |pane| {
            format!(
                "rows={} stops={:?}",
                pane.diff_visible_len(),
                pane.diff_nav_entries()
            )
        },
    );
    set_lens(cx, &view, true);
    let stop = cx.update(|_window, app| view.read(app).diff_pane().read(app).diff_nav_entries()[0]);
    land_on(cx, &view, stop);
    assert_eq!(
        lens_sides(cx, &view),
        Some((
            Some(side(35, "old value 35", 0..3)),
            Some(side(35, "new value 35", 0..3)),
        )),
        "the collapsed row maps back to its file row"
    );
}

/// Directory targets draw Git's patch, not a file diff; the lens reads the
/// patch's split rows the same way.
#[gpui::test]
fn the_diff_lens_reads_patch_rows(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = gitcomet_state::model::RepoId(944);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_lens_patch",
        std::process::id()
    ));
    let directory = PathBuf::from("src");
    let _ = std::fs::remove_dir_all(&workdir);
    std::fs::create_dir_all(workdir.join(&directory)).expect("create the directory target");
    let unified = "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 alpha
-old value
+new value
 omega
";
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                directory.clone(),
                gitcomet_core::domain::FileStatusKind::Modified,
                gitcomet_core::domain::DiffArea::Unstaged,
            );
            let target = repo
                .diff_state
                .diff_target
                .clone()
                .expect("the status selects the directory");
            repo.diff_state.diff_rev = 1;
            repo.diff_state.diff = gitcomet_state::model::Loadable::Ready(Arc::new(
                gitcomet_core::domain::Diff::from_unified(target, unified),
            ));
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
            this.diff_pane().update(cx, |pane, cx| {
                pane.diff_view = DiffViewMode::Split;
                cx.notify();
            });
        });
    });
    wait_for_main_pane_condition(
        cx,
        &view,
        "the directory's patch drawn as split rows",
        |pane| {
            pane.is_worktree_target_directory()
                && !pane.is_file_diff_view_active()
                && !pane.is_collapsed_diff_projection_active()
                && pane.diff_view == DiffViewMode::Split
                && pane.patch_diff_split_row_len() > 0
        },
        |pane| {
            format!(
                "dir={} file_view={} collapsed={} rows={}",
                pane.is_worktree_target_directory(),
                pane.is_file_diff_view_active(),
                pane.is_collapsed_diff_projection_active(),
                pane.patch_diff_split_row_len()
            )
        },
    );
    set_lens(cx, &view, true);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_pane().update(cx, |pane, cx| {
                pane.ensure_diff_visible_indices();
                cx.notify();
            });
        });
    });
    draw_and_drain_test_window(cx);
    let changed_row = cx.update(|_window, app| {
        let pane = view.read(app).diff_pane().read(app);
        (0..pane.diff_visible_len()).find(|&ix| {
            pane.diff_mapped_ix_for_visible_ix(ix)
                .and_then(|row| pane.patch_diff_split_row(row))
                .is_some_and(|row| {
                    pane.patch_split_visual_row_kind(&row)
                        == gitcomet_core::file_diff::FileDiffRowKind::Modify
                })
        })
    });
    land_on(cx, &view, changed_row.expect("a modified patch row"));
    assert_eq!(
        lens_sides(cx, &view),
        Some((
            Some(side(2, "old value", 0..3)),
            Some(side(2, "new value", 0..3)),
        )),
    );
    std::fs::remove_dir_all(&workdir).expect("cleanup the directory target");
}

/// The lens marks what its row marks under the comparison in effect: with
/// Ignore case on, a case-only row has nothing to compare and a mixed row
/// marks only its real edit.
#[gpui::test]
fn the_diff_lens_follows_ignore_case(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let old_text = "alpha\nSELECT id\nmiddle\nSELECT name FROM users\nomega\n".to_string();
    let new_text = "alpha\nselect id\nmiddle\nselect email FROM users\nomega\n".to_string();
    let unified = "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,5 +1,5 @@
 alpha
-SELECT id
+select id
 middle
-SELECT name FROM users
+select email FROM users
 omega
"
    .to_string();
    let shown = activate_full_diff_nav_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(946),
        "lens_ignore_case",
        DiffViewMode::Split,
        (unified, old_text, new_text),
        2,
    );
    let (case_only_row, mixed_row) = (shown[0], shown[1]);
    set_lens(cx, &view, true);
    land_on(cx, &view, mixed_row);
    assert_eq!(
        lens_sides(cx, &view),
        Some((
            Some((
                Some(4),
                "SELECT name FROM users".to_string(),
                vec![0..6, 7..11]
            )),
            Some((
                Some(4),
                "select email FROM users".to_string(),
                vec![0..6, 7..12]
            )),
        )),
        "case counts until the option is on"
    );

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_pane().update(cx, |pane, cx| {
                pane.set_diff_case_mode(DiffCaseMode::Ignore, cx);
            });
        });
    });
    draw_and_drain_test_window(cx);
    wait_for_main_pane_condition(
        cx,
        &view,
        "ignore-case drops the case-only block",
        |pane| {
            pane.file_diff_cache_inflight.is_none()
                && pane.diff_nav_entries().as_ref() == [mixed_row]
        },
        |pane| (pane.diff_comparison.case, pane.diff_nav_entries()),
    );
    assert_eq!(
        lens_sides(cx, &view),
        None,
        "a comparison change clears the selection, and the lens with it"
    );
    land_on(cx, &view, mixed_row);
    assert_eq!(
        lens_sides(cx, &view),
        Some((
            Some(side(4, "SELECT name FROM users", 7..11)),
            Some(side(4, "select email FROM users", 7..12)),
        )),
        "SELECT's case change is not marked"
    );
    land_on(cx, &view, case_only_row);
    assert_eq!(
        lens_sides(cx, &view),
        None,
        "a case-only row reads as unchanged"
    );
}

/// With word wrap on, a click lands on a wrapped visual row; the lens maps it
/// back to its file row.
#[gpui::test]
fn the_diff_lens_maps_wrapped_rows(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    cx.simulate_resize(gpui::size(px(1000.0), px(520.0)));
    let long = format!("context {}", "wrapping words ".repeat(40));
    let unified = format!(
        "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 {long}
-old value
+new value
 omega
"
    );
    activate_full_diff_nav_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(947),
        "lens_wrapped",
        DiffViewMode::Split,
        (
            unified,
            format!("{long}\nold value\nomega\n"),
            format!("{long}\nnew value\nomega\n"),
        ),
        1,
    );
    set_lens(cx, &view, true);
    cx.update(|_window, app| {
        view.update(app, |this, cx| this.set_diff_word_wrap(true, cx));
    });
    draw_and_drain_test_window(cx);
    let changed_visible_ix = cx.update(|_window, app| {
        let pane = view.read(app).diff_pane().read(app);
        pane.diff_wrap_visible_rows
            .iter()
            .enumerate()
            .find(|(visible_ix, visual)| {
                visual.wrap_ix == 0 && pane.diff_mapped_ix_for_visible_ix(*visible_ix) == Some(1)
            })
            .map(|(visible_ix, _)| visible_ix)
    });
    let changed_visible_ix = changed_visible_ix.expect("the changed row's first visual row");
    assert!(
        changed_visible_ix > 1,
        "the long line above wraps, so the changed row's visual index passes its file row"
    );
    land_on(cx, &view, changed_visible_ix);
    assert_eq!(
        lens_sides(cx, &view),
        Some((
            Some(side(2, "old value", 0..3)),
            Some(side(2, "new value", 0..3)),
        )),
    );
}

/// The lens builds a line's text as its row does, from the side's syntax
/// document: the same `let` line is a keyword in code and a comment inside a
/// block comment, which no single line shows on its own.
#[gpui::test]
fn the_diff_lens_colours_lines_from_the_syntax_document(cx: &mut gpui::TestAppContext) {
    let old_text = "fn main() {\n    let code = \"before\";\n}\n/*\nlet note = \"before\";\n*/\n";
    let new_text = old_text.replace("before", "after");
    let directory = tempfile::tempdir().unwrap();
    let workdir = directory.path().canonicalize().unwrap();
    let path = std::path::Path::new("src/lib.rs");
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    cx.update(|_, app| {
        view.read(app).diff_pane().clone().update(app, |pane, _| {
            pane.set_full_document_syntax_budget_override_for_tests(rows::DiffSyntaxBudget {
                foreground_parse: std::time::Duration::from_secs(1),
            });
        });
    });
    seed_file_diff_state(
        cx,
        &view,
        gitcomet_state::model::RepoId(948),
        &workdir,
        path,
        old_text,
        &new_text,
    );
    wait_for_main_pane_condition(
        cx,
        &view,
        "both sides' syntax documents are prepared",
        |pane| {
            pane.file_diff_cache_inflight.is_none()
                && pane.file_diff_cache_path == Some(workdir.join(path))
                && pane.diff_nav_entries().len() == 2
                && [DiffTextRegion::SplitLeft, DiffTextRegion::SplitRight]
                    .into_iter()
                    .all(|side| {
                        pane.file_diff_split_prepared_syntax_document(side)
                            .is_some_and(|document| {
                                !rows::has_pending_prepared_diff_syntax_chunk_builds_for_document(
                                    document,
                                )
                            })
                    })
        },
        |pane| {
            format!(
                "language={:?} stops={:?}",
                pane.file_diff_cache_language,
                pane.diff_nav_entries()
            )
        },
    );

    let lens_colors_of_let = |cx: &mut gpui::VisualTestContext, anchor_stop: usize| {
        cx.update(|_, app| {
            view.read(app).diff_pane().clone().update(app, |pane, cx| {
                pane.diff_view = DiffViewMode::Split;
                pane.set_diff_lens(true, cx);
                pane.diff_selection_anchor = Some(pane.diff_nav_entries()[anchor_stop]);
                pane.clear_diff_text_style_caches();
                let Some(DiffLensLines::Both { old, new }) = pane.diff_lens() else {
                    panic!("a changed line on both sides");
                };
                [
                    pane.diff_lens_styled_text(&old, crate::theme::DiffColorKind::Removed, cx),
                    pane.diff_lens_styled_text(&new, crate::theme::DiffColorKind::Added, cx),
                ]
                .map(|styled| {
                    let offset = styled.text.find("let").expect("the line's `let`");
                    styled
                        .highlights
                        .iter()
                        .find(|(range, _)| range.contains(&offset))
                        .and_then(|(_, style)| style.color)
                })
            })
        })
    };
    let syntax = cx.update(|_, app| view.read(app).diff_pane().read(app).theme.syntax);
    let keyword = Some(syntax.keyword.into_color());
    let comment = Some(syntax.comment.into_color());
    assert_eq!(lens_colors_of_let(cx, 0), [keyword, keyword], "code");
    assert_eq!(
        lens_colors_of_let(cx, 1),
        [comment, comment],
        "inside the block comment"
    );
}

#[gpui::test]
fn the_diff_lens_stays_out_of_image_diffs(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let workdir = tempfile::tempdir().unwrap();
    seed_file_image_diff_state_with_rev(
        cx,
        &view,
        gitcomet_state::model::RepoId(949),
        workdir.path(),
        std::path::Path::new("logo.svg"),
        1,
        Some(&image_diff_svg_fixture(20, 20, "#ff0000")),
        Some(&image_diff_svg_fixture(20, 20, "#0000ff")),
    );
    cx.update(|_, app| {
        view.read(app).diff_pane().clone().update(app, |pane, cx| {
            pane.diff_view = DiffViewMode::Split;
            pane.set_diff_lens(true, cx);
            pane.ensure_file_image_diff_cache(cx);
        });
    });
    draw_and_drain_test_window(cx);
    cx.update(|_, app| {
        assert!(
            view.read(app)
                .diff_pane()
                .read(app)
                .is_file_image_diff_view_active()
        );
    });
    assert!(cx.debug_bounds("diff_lens").is_none());
}

#[gpui::test]
fn the_diff_lens_stays_out_of_markdown_previews(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = gitcomet_state::model::RepoId(950);
    let workdir = tempfile::tempdir().unwrap();
    let path = PathBuf::from("README.md");
    let (old_text, new_text) = ("# Guide\n\n- before\n", "# Guide\n\n- after\n");
    seed_file_diff_state(
        cx,
        &view,
        repo_id,
        workdir.path(),
        &path,
        old_text,
        new_text,
    );
    let target = gitcomet_core::domain::DiffTarget::working_tree(
        path,
        gitcomet_core::domain::DiffArea::Unstaged,
    );
    wait_for_main_pane_condition(
        cx,
        &view,
        "the Markdown diff target",
        |pane| {
            pane.active_repo()
                .and_then(|repo| repo.diff_state.diff_target.clone())
                == Some(target.clone())
        },
        |pane| {
            pane.active_repo()
                .and_then(|repo| repo.diff_state.diff_target.clone())
        },
    );
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            this.diff_pane().update(cx, |pane, cx| {
                pane.diff_view = DiffViewMode::Split;
                pane.set_diff_lens(true, cx);
                pane.diff_markdown.cache_repo_id = Some(repo_id.into());
                pane.diff_markdown.cache_rev = 1;
                pane.diff_markdown.cache_target = Some(target.clone());
                pane.diff_markdown.preview = gitcomet_state::model::Loadable::Ready(Arc::new(
                    crate::view::markdown_preview::build_markdown_diff_preview(old_text, new_text)
                        .expect("the Markdown diff preview parses"),
                ));
                pane.diff_markdown.inflight = None;
                cx.notify();
            });
        });
    });
    draw_and_drain_test_window(cx);
    cx.update(|_, app| {
        assert!(
            view.read(app)
                .diff_pane()
                .read(app)
                .is_markdown_preview_active()
        );
    });
    assert!(cx.debug_bounds("diff_lens").is_none());
}

#[gpui::test]
fn the_lens_reveals_tabs_only_within_the_visible_window(cx: &mut gpui::TestAppContext) {
    use crate::view::rows::{DiffLensSource, RowMarks};
    use gitcomet_core::file_diff::{FileDiffLineText, take_file_slice_bytes_read_for_tests};

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.txt");
    let prefix = "x".repeat(50_000);
    let text = format!("{prefix}\tCHANGED{prefix}");
    std::fs::write(&path, &text).unwrap();
    let start = prefix.len() + 1;
    let line = DiffLensLine {
        line: Some(1),
        text: FileDiffLineText::file_slice(path.into(), 0..text.len(), true, true),
        marks: RowMarks::changed(std::iter::once(start..start + 7).collect()),
        source: DiffLensSource::Patch { src_ix: 0 },
        unmarked: false,
    };
    cx.update(|_, app| {
        view.read(app).diff_pane().clone().update(app, |pane, cx| {
            pane.reveal_whitespace_chars = true;
            take_file_slice_bytes_read_for_tests();
            let styled =
                pane.diff_lens_styled_text(&line, crate::theme::DiffColorKind::Removed, cx);
            let read = take_file_slice_bytes_read_for_tests();
            assert!(read <= 8192, "read {read} bytes");
            assert!(styled.text.contains("→CHANGED"));
            assert!(
                styled.text.ends_with('…'),
                "the line continues beyond the window"
            );
        });
    });
}

/// A change past the strip's visible width scrolls into view even on the
/// strip's first frame, before it has been laid out.
#[gpui::test]
fn the_diff_lens_scrolls_a_far_change_into_view_when_it_first_shows(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let prefix = "a ".repeat(200);
    let unified = format!(
        "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,2 +1,2 @@
 alpha
-{prefix}old
+{prefix}new
"
    );
    let stops = activate_full_diff_nav_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(951),
        "lens_far_change",
        DiffViewMode::Split,
        (
            unified,
            format!("alpha\n{prefix}old\n"),
            format!("alpha\n{prefix}new\n"),
        ),
        1,
    );
    land_on(cx, &view, stops[0]);

    // This update's flush draws the strip's first frame; after it, only the
    // frames the app itself schedules.
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_pane()
                .update(cx, |pane, cx| pane.set_diff_lens(true, cx));
        });
    });
    let handle = cx.update(|window, _| window.window_handle());
    let platform = cx.cx.test_window(handle);
    for _ in 0..8 {
        if !platform.simulate_scheduled_frame() {
            break;
        }
        cx.run_until_parked();
    }
    let offset = cx.update(|_window, app| {
        view.read(app)
            .diff_pane()
            .read(app)
            .diff_lens
            .scroll
            .offset()
            .x
    });
    // Not `< 0`: Pixels orders -0 below 0, and an unscrolled lens is at -0.
    assert!(
        offset < px(-1.0),
        "the far change scrolls into view: {offset:?}"
    );
    let height = |cx: &mut gpui::VisualTestContext| {
        cx.debug_bounds("diff_lens").expect("the lens").size.height
    };
    let with_scrollbar = height(cx);
    land_on(cx, &view, 0);
    assert_eq!(
        with_scrollbar,
        height(cx) + crate::view::components::Scrollbar::gutter(),
        "leaving the long line releases the scrollbar space"
    );
    land_on(cx, &view, stops[0]);
    assert_eq!(height(cx), with_scrollbar);
}

/// The lens text starts where the rows' text does: past the line numbers
/// when the rows show them, and past only the rows' inset when they do not.
/// The inset sits outside the scroll, so a scrolled line keeps it.
#[gpui::test]
fn the_lens_text_starts_where_the_rows_text_does(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    activate_full_diff_nav_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(948),
        "lens_text_start",
        DiffViewMode::Split,
        build_full_diff_multi_block_fixture_texts(),
        3,
    );
    set_lens(cx, &view, true);
    let text_start = |cx: &mut gpui::VisualTestContext| {
        let strip = cx.debug_bounds("diff_lens").expect("the lens");
        let text = cx
            .debug_bounds("diff_lens_text")
            .expect("the lens text area");
        text.origin.x - strip.origin.x
    };
    let numbered = text_start(cx);

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_pane()
                .update(cx, |pane, cx| pane.set_diff_show_line_numbers(false, cx));
        });
    });
    draw_and_drain_test_window(cx);
    let unnumbered = text_start(cx);
    assert!(
        unnumbered > px(0.0),
        "the rows' inset stays outside the scroll"
    );
    assert!(
        numbered > unnumbered,
        "the gutter goes with the rows' line numbers: {numbered:?} vs {unnumbered:?}"
    );
}

/// The lens shows only under Split, so in Inline its cog entry says so.
#[gpui::test]
fn the_cog_says_the_lens_shows_in_split(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    activate_full_diff_nav_fixture(
        cx,
        &view,
        gitcomet_state::model::RepoId(949),
        "lens_cog_inline",
        DiffViewMode::Inline,
        build_full_diff_multi_block_fixture_texts(),
        3,
    );
    cx.simulate_resize(gpui::size(px(1000.0), px(640.0)));
    draw_and_drain_test_window(cx);
    let menu = cx
        .debug_bounds("diff_action_menu")
        .expect("the diff action menu button");
    focus_diff_panel(cx, &view);
    cx.simulate_click(menu.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("context_menu_diff_lens_shows_in_split_view")
            .is_some(),
        "the entry says why it does nothing in Inline"
    );
    assert!(cx.debug_bounds("context_menu_show_diff_lens").is_none());
}
