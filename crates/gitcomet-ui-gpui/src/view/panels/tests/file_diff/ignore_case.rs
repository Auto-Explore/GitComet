use super::*;
use crate::view::panes::diff::diff_text::DiffLineAction;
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

fn apply_sql_patch(
    before: &str,
    patch: &gitcomet_state::msg::ContentBytes,
    action: DiffLineAction,
) -> String {
    use crate::test_support::git;
    use gitcomet_core::services::GitBackend as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    git(path, &["init", "-q"]);
    git(path, &["config", "core.autocrlf", "false"]);
    std::fs::write(path.join("query.sql"), before).unwrap();
    git(path, &["add", "query.sql"]);
    let repo = gitcomet_git_gix::GixBackend.open(path).unwrap();
    if action == DiffLineAction::Discard {
        repo.apply_unified_patch_to_worktree_with_output(patch.as_bytes(), true)
            .unwrap();
        std::fs::read_to_string(path.join("query.sql")).unwrap()
    } else {
        repo.apply_unified_patch_to_index_with_output(
            patch.as_bytes(),
            action == DiffLineAction::Unstage,
        )
        .unwrap();
        String::from_utf8(git(path, &["show", ":query.sql"])).unwrap()
    }
}

#[gpui::test]
fn line_actions_move_only_visible_edits_and_hunk_actions_keep_both_spellings(
    cx: &mut gpui::TestAppContext,
) {
    for mode in [DiffViewMode::Inline, DiffViewMode::Split] {
        for area in [DiffArea::Unstaged, DiffArea::Staged] {
            let (_, old, new) = mixed_query();
            let (action, before, expected) = match area {
                DiffArea::Unstaged => (
                    DiffLineAction::Stage,
                    &old,
                    old.replace("FROM users", "from accounts"),
                ),
                DiffArea::Staged => (
                    DiffLineAction::Unstage,
                    &new,
                    new.replace("from accounts", "FROM users"),
                ),
            };
            let (view, cx) = open_diff(cx, "ignore_case_lines", mode, area, mixed_query());
            let keyed = cx.update(|window, app| {
                view.read(app)
                    .diff_renderer
                    .clone()
                    .update(app, |pane, cx| {
                        let end = pane.diff_visible_len() - 1;
                        pane.diff_selection_range = Some((0, end));
                        let keyed = pane.selected_diff_lines_patch(action).unwrap();
                        let region = match mode {
                            DiffViewMode::Inline => DiffTextRegion::Inline,
                            DiffViewMode::Split => DiffTextRegion::SplitRight,
                        };
                        pane.open_diff_editor_context_menu(
                            1,
                            region,
                            point(px(40.), px(40.)),
                            window,
                            cx,
                        );
                        keyed
                    })
            });
            assert_eq!(
                apply_sql_patch(before, &keyed, action),
                expected,
                "{mode:?} {area:?}"
            );
            let (hunk, lines, discard) = cx.update(|_, app| {
                match view
                    .read(app)
                    .popover_host
                    .read(app)
                    .popover_kind_for_tests()
                {
                    Some(PopoverKind::DiffEditorMenu {
                        hunk_patch,
                        lines_patch,
                        discard_lines_patch,
                        ..
                    }) => (
                        hunk_patch.unwrap(),
                        lines_patch.unwrap(),
                        discard_lines_patch,
                    ),
                    other => panic!("expected editor menu, got {other:?}"),
                }
            });
            assert_eq!(keyed.as_bytes(), lines.as_bytes());
            assert_eq!(
                apply_sql_patch(before, &hunk, action),
                if area == DiffArea::Unstaged {
                    new.as_str()
                } else {
                    old.as_str()
                }
            );
            if area == DiffArea::Unstaged {
                assert_eq!(
                    apply_sql_patch(&new, &discard.unwrap(), DiffLineAction::Discard),
                    new.replace("from accounts", "FROM users")
                );
                assert_eq!(apply_sql_patch(&new, &hunk, DiffLineAction::Discard), old);
            }
        }
    }
}

#[gpui::test]
fn neutral_pair_offers_its_whole_hunk_without_a_line_action(cx: &mut gpui::TestAppContext) {
    for mode in [DiffViewMode::Inline, DiffViewMode::Split] {
        let (view, cx) = open_diff(
            cx,
            "ignore_case_hunk",
            mode,
            DiffArea::Unstaged,
            mixed_query(),
        );
        cx.update(|window, app| {
            view.read(app)
                .diff_renderer
                .clone()
                .update(app, |pane, cx| {
                    pane.diff_selection_range = Some((0, 0));
                    assert!(
                        pane.selected_diff_lines_patch(DiffLineAction::Stage)
                            .is_none()
                    );
                    let region = if mode == DiffViewMode::Inline {
                        DiffTextRegion::Inline
                    } else {
                        DiffTextRegion::SplitRight
                    };
                    pane.open_diff_editor_context_menu(
                        0,
                        region,
                        point(px(40.), px(40.)),
                        window,
                        cx,
                    );
                });
        });
        cx.update(|_, app| {
            assert!(matches!(
                view.read(app)
                    .popover_host
                    .read(app)
                    .popover_kind_for_tests(),
                Some(PopoverKind::DiffEditorMenu {
                    hunk_patch: Some(_),
                    lines_patch: None,
                    ..
                })
            ));
        });
    }
}

#[gpui::test]
fn the_gutter_adds_one_visible_line_before_the_ignored_following_line(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::DiffLineKind;
    let (view, cx) = open_diff(
        cx,
        "ignore_case_gutter",
        DiffViewMode::Inline,
        DiffArea::Unstaged,
        mixed_query(),
    );
    let patch = cx.update(|_, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert!(pane.diff_stage_gutter_patch(0, DiffLineKind::Add).is_none());
        pane.diff_stage_gutter_patch(2, DiffLineKind::Add).unwrap()
    });
    let (_, old, _) = mixed_query();
    assert_eq!(
        apply_sql_patch(&old, &patch, DiffLineAction::Stage),
        old.replace("FROM users", "FROM users\nfrom accounts")
    );
}

#[gpui::test]
fn same_target_reload_keeps_a_merged_row_out_of_line_actions(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_diff(
        cx,
        "ignore_case_reload",
        DiffViewMode::Inline,
        DiffArea::Unstaged,
        mixed_query(),
    );
    let mut repo = cx.update(|_, app| {
        view.read(app)
            .diff_renderer
            .read(app)
            .active_repo()
            .unwrap()
            .clone()
    });
    let ready = std::mem::replace(
        &mut repo.diff_state.diff,
        gitcomet_state::model::Loadable::Loading,
    );
    repo.diff_state.diff_rev += 1;
    repo.diff_state.diff_state_rev += 1;
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            push_test_state(view, app_state_with_repo(repo.clone(), repo.id), cx)
        })
    });
    draw_and_drain_test_window(cx);
    cx.update(|_, app| {
        view.read(app)
            .diff_renderer
            .clone()
            .update(app, |pane, cx| {
                assert!(pane.patch_diff_row_len() > 0);
                pane.set_diff_case_mode(DiffCaseMode::Sensitive, cx);
                pane.set_diff_case_mode(DiffCaseMode::Ignore, cx);
            });
    });
    repo.diff_state.diff = ready;
    repo.diff_state.diff_rev += 1;
    repo.diff_state.diff_state_rev += 1;
    let id = repo.id;
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            push_test_state(view, app_state_with_repo(repo, id), cx)
        })
    });
    wait_for_main_pane_condition(
        cx,
        &view,
        "same patch reloaded",
        |pane| pane.is_file_diff_view_active() && pane.file_diff_cache_inflight.is_none(),
        |pane| pane.diff_visible_len(),
    );
    draw_and_drain_test_window(cx);
    cx.update(|_, app| {
        view.read(app).diff_renderer.clone().update(app, |pane, _| {
            assert_eq!(pane.diff_visible_len(), 5);
            pane.diff_selection_range = Some((0, 0));
            assert!(
                pane.selected_diff_lines_patch(DiffLineAction::Stage)
                    .is_none()
            );
        });
    });
}

#[gpui::test]
fn case_and_crlf_edits_remain_visible_and_stageable(cx: &mut gpui::TestAppContext) {
    let (old, new) = ("SELECT name\r\n", "select name\n");
    let (view, cx) = open_diff(
        cx,
        "ignore_case_crlf",
        DiffViewMode::Inline,
        DiffArea::Unstaged,
        sql_diff("@@ -1 +1 @@\n-SELECT name\r\n+select name\n", old, new),
    );
    let patch = cx.update(|_, app| {
        view.read(app).diff_renderer.clone().update(app, |pane, _| {
            assert_eq!(pane.diff_visible_len(), 2);
            assert_eq!(pane.diff_nav_entries(), [0]);
            pane.diff_selection_range = Some((0, 1));
            pane.selected_diff_lines_patch(DiffLineAction::Stage)
                .unwrap()
        })
    });
    assert_eq!(apply_sql_patch(old, &patch, DiffLineAction::Stage), new);
}
