use super::*;
use gitcomet_core::domain::{DiffArea, DiffTarget};

fn open_diff<'a>(
    cx: &'a mut gpui::TestAppContext,
    name: &str,
    view_mode: DiffViewMode,
    area: DiffArea,
    (patch, old, new): (String, String, String),
) -> (gpui::Entity<GitCometView>, &'a mut gpui::VisualTestContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let target = DiffTarget::working_tree("query.sql".into(), area);
    push_commit_file_diff_state(
        cx,
        &view,
        gitcomet_state::model::RepoId(871),
        name,
        target,
        1,
        patch,
        old,
        new,
    );
    cx.update(|_, app| {
        view.read(app)
            .diff_renderer
            .clone()
            .update(app, |pane, cx| {
                pane.set_diff_view_mode(view_mode, cx);
                pane.set_diff_case_mode(DiffCaseMode::Ignore, cx);
            });
    });
    wait_for_main_pane_condition(
        cx,
        &view,
        "line comparison with case ignored",
        |pane| {
            pane.is_file_diff_view_active()
                && pane.file_diff_cache_inflight.is_none()
                && pane.rendered_patch_diff_cache_is_current()
        },
        |pane| {
            (
                pane.diff_case_mode,
                pane.file_diff_row_len(),
                pane.patch_diff_row_len(),
            )
        },
    );
    draw_and_drain_test_window(cx);
    (view, cx)
}

fn sql_diff(hunk: &str, old: &str, new: &str) -> (String, String, String) {
    (
        format!("diff --git a/query.sql b/query.sql\n--- a/query.sql\n+++ b/query.sql\n{hunk}"),
        old.into(),
        new.into(),
    )
}

fn mixed_query() -> (String, String, String) {
    sql_diff(
        "@@ -1,4 +1,4 @@\n-SELECT name\n-FROM users\n-WHERE active = 1\n+select name\n+from accounts\n+where active = 1\n ORDER BY name;\n",
        "SELECT name\nFROM users\nWHERE active = 1\nORDER BY name;\n",
        "select name\nfrom accounts\nwhere active = 1\nORDER BY name;\n",
    )
}

fn inline_text(pane: &DiffRenderer) -> Vec<String> {
    (0..pane.diff_visible_len())
        .map(|ix| {
            pane.diff_text_line_for_region(ix, DiffTextRegion::Inline)
                .to_string()
        })
        .collect()
}

#[gpui::test]
fn full_inline_shows_the_new_spelling_once_and_keeps_real_edits(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_diff(
        cx,
        "ignore_case_mixed",
        DiffViewMode::Inline,
        DiffArea::Unstaged,
        mixed_query(),
    );
    cx.update(|_, app| {
        view.read(app).diff_renderer.clone().update(app, |pane, _| {
            assert_eq!(
                inline_text(pane),
                [
                    "select name",
                    "FROM users",
                    "from accounts",
                    "where active = 1",
                    "ORDER BY name;",
                ]
            );
            assert_eq!(pane.hosted_line_numbers(0), (Some(1), Some(1)));
            assert_eq!(pane.hosted_line_numbers(3), (Some(3), Some(3)));
            assert_eq!(pane.diff_nav_entries(), [1]);
            pane.diff_search_active = true;
            pane.diff_search_query = "SELECT".into();
            pane.diff_search_options.match_case = true;
            pane.diff_search_recompute_matches();
            assert!(pane.diff_search_matches.is_empty());
            pane.diff_search_options.match_case = false;
            pane.diff_search_recompute_matches();
            assert_eq!(pane.diff_search_matches, [0]);
        });
    });
}

#[gpui::test]
fn full_split_keeps_both_spellings_without_marking_case_only_changes(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_diff(
        cx,
        "ignore_case_split",
        DiffViewMode::Split,
        DiffArea::Unstaged,
        mixed_query(),
    );
    cx.update(|_, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert_eq!(pane.diff_visible_len(), 4);
        assert_eq!(
            pane.diff_text_line_for_region(0, DiffTextRegion::SplitLeft),
            "SELECT name"
        );
        assert_eq!(
            pane.diff_text_line_for_region(0, DiffTextRegion::SplitRight),
            "select name"
        );
        assert_eq!(pane.hosted_line_numbers(0), (Some(1), Some(1)));
        assert_eq!(pane.diff_nav_entries(), [1]);
    });
}

#[gpui::test]
fn full_inline_wrap_and_copy_use_the_new_spelling(cx: &mut gpui::TestAppContext) {
    let old = format!("SELECT {}name", "id, ".repeat(128));
    let new = old.to_lowercase();
    let (view, cx) = open_diff(
        cx,
        "ignore_case_wrap",
        DiffViewMode::Inline,
        DiffArea::Unstaged,
        sql_diff(
            &format!("@@ -1,2 +1,2 @@\n-{old}\n+{new}\n FROM users;\n"),
            &format!("{old}\nFROM users;\n"),
            &format!("{new}\nFROM users;\n"),
        ),
    );
    cx.update(|_, app| view.update(app, |view, cx| view.set_diff_word_wrap(true, cx)));
    draw_and_drain_test_window(cx);
    cx.update(|window, app| {
        view.read(app)
            .diff_renderer
            .clone()
            .update(app, |pane, cx| {
                assert_eq!(pane.diff_source_visible_len(), 2);
                assert!(pane.diff_visible_len() > 2);
                pane.diff_text_anchor = Some(DiffTextPos {
                    source_visible_ix: 0,
                    region: DiffTextRegion::Inline,
                    offset: 0,
                });
                pane.diff_text_head = Some(DiffTextPos {
                    source_visible_ix: 1,
                    region: DiffTextRegion::Inline,
                    offset: "FROM users;".len(),
                });
                pane.diff_text_selection_owner.adopt(window, cx);
                pane.copy_selected_diff_text_to_clipboard(cx);
                pane.set_diff_case_mode(DiffCaseMode::Sensitive, cx);
                assert!(!pane.diff_text_has_selection());
            });
    });
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(format!("{new}\nFROM users;"))
    );
}

#[gpui::test]
fn full_inline_case_only_file_keeps_the_file_and_both_line_numbers(cx: &mut gpui::TestAppContext) {
    let prefix = "{\n  \"lsp\": {\n    \"rust\": {\n      \"command\": [\"rust-analyzer\"],\n      \"env\": {\n        \"other\": 0,\n";
    let old = format!("{prefix}        \"RUST_LOG\": \"debug\"\n      }}\n    }}\n  }}\n}}\n");
    let new = old.replace("debug", "DEBUG");
    let (view, cx) = open_diff(
        cx,
        "ignore_case_debug",
        DiffViewMode::Inline,
        DiffArea::Unstaged,
        sql_diff(
            "@@ -7 +7 @@\n-        \"RUST_LOG\": \"debug\"\n+        \"RUST_LOG\": \"DEBUG\"\n",
            &old,
            &new,
        ),
    );
    let ignored_layout = cx.update(|_, app| {
        view.read(app)
            .diff_renderer
            .clone()
            .update(app, |pane, cx| {
                assert_eq!(inline_text(pane), new.lines().collect::<Vec<_>>());
                assert_eq!(pane.hosted_line_numbers(6), (Some(7), Some(7)));
                assert!(pane.diff_nav_entries().is_empty());
                assert!(pane.zero_row_notice().is_none());
                let layout = pane.diff_visible_layout_key();
                pane.set_diff_case_mode(DiffCaseMode::Sensitive, cx);
                layout
            })
    });
    wait_for_main_pane_condition(
        cx,
        &view,
        "case sensitivity restored",
        |pane| pane.is_file_diff_view_active() && pane.file_diff_cache_inflight.is_none(),
        |pane| pane.diff_visible_len(),
    );
    draw_and_drain_test_window(cx);
    cx.update(|_, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert_ne!(pane.diff_visible_layout_key(), ignored_layout);
        assert_eq!(pane.diff_visible_len(), 12);
        assert_eq!(pane.diff_nav_entries(), [6]);
    });
}
