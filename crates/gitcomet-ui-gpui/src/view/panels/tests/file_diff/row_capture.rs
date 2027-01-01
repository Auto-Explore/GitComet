//! GPU captures of the diff rows (tints, line-number cells, word
//! fills and the split filler), for looking at rather than asserting.

use super::capture_support::{capture, wait_for_pane};
use super::*;

const OLD: &str = "\
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct DiffWrapVisibleCacheKey {
    pub(in crate::view) source_len: usize,
    pub(in crate::view) diff_view: DiffViewMode,
    pub(in crate::view) is_file_view: bool,
    pub(in crate::view) collapsed_projection_active: bool,
    pub(in crate::view) projection_rev: u64,
    pub(in crate::view) diff_cache_rev: u64,
    pub(in crate::view) file_diff_cache_seq: u64,
    pub(in crate::view) inline_columns: usize,
    pub(in crate::view) split_columns: usize,
    pub(in crate::view) tab_width: usize,
    /// Columns a file preview row wraps at. The preview is a single column
    /// with its own gutter, so neither of the diff's two widths describes it.
    pub(in crate::view) preview_columns: usize,
    /// Bumped when the previewed file's content changes, so the rows are
    /// rebuilt for the new text rather than kept from the old.
    pub(in crate::view) preview_content_rev: u64,
    pub(in crate::view) reveal_whitespace_chars: bool,
}

impl DiffHorizontalScrollColumn {
    pub(in crate::view) const fn index(self) -> usize {
        match self {
";

const NEW: &str = "\
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct DiffWrapVisibleCacheKey {
    pub(in crate::view) source_len: usize,
    pub(in crate::view) diff_view: DiffViewMode,
    pub(in crate::view) is_file_view: bool,
    pub(in crate::view) collapsed_projection_active: bool,
    pub(in crate::view) projection_rev: u64,
    pub(in crate::view) diff_cache_rev: u64,
    pub(in crate::view) file_diff_cache_seq: u64,
    pub(in crate::view) text_width: Pixels,
    pub(in crate::view) metrics: rows::DiffWrapMetrics,
    /// Bumped when the previewed file's content changes, so the rows are
    /// rebuilt for the new text rather than kept from the old.
    pub(in crate::view) preview_content_rev: u64,
    pub(in crate::view) reveal_whitespace_chars: bool,
}

#[cfg(test)]
impl DiffWrapVisibleCacheKey {
    pub(in crate::view) fn columns(self) -> usize {
        self.metrics.columns(self.text_width)
    }
}

impl DiffHorizontalScrollColumn {
    pub(in crate::view) const fn index(self) -> usize {
        match self {
";

const PATCH: &str = "\
diff --git a/state.rs b/state.rs
--- a/state.rs
+++ b/state.rs
@@ -7,18 +7,21 @@
     pub(in crate::view) projection_rev: u64,
     pub(in crate::view) diff_cache_rev: u64,
     pub(in crate::view) file_diff_cache_seq: u64,
-    pub(in crate::view) inline_columns: usize,
-    pub(in crate::view) split_columns: usize,
-    pub(in crate::view) tab_width: usize,
-    /// Columns a file preview row wraps at. The preview is a single column
-    /// with its own gutter, so neither of the diff's two widths describes it.
-    pub(in crate::view) preview_columns: usize,
+    pub(in crate::view) text_width: Pixels,
+    pub(in crate::view) metrics: rows::DiffWrapMetrics,
     /// Bumped when the previewed file's content changes, so the rows are
     /// rebuilt for the new text rather than kept from the old.
     pub(in crate::view) preview_content_rev: u64,
     pub(in crate::view) reveal_whitespace_chars: bool,
 }

+#[cfg(test)]
+impl DiffWrapVisibleCacheKey {
+    pub(in crate::view) fn columns(self) -> usize {
+        self.metrics.columns(self.text_width)
+    }
+}
+
 impl DiffHorizontalScrollColumn {
     pub(in crate::view) const fn index(self) -> usize {
         match self {
";

#[test]
#[ignore = "renders the diff rows using the native text backend and a GPU"]
fn diff_rows_visual_capture() {
    use crate::appearance::{Appearance, DiffPalette};

    let directory =
        PathBuf::from(std::env::var_os("GITCOMET_DIFF_UI_CAPTURE_DIR").expect("capture directory"));
    std::fs::create_dir_all(&directory).unwrap();
    let workdir =
        std::env::temp_dir().join(format!("gitcomet_diff_rows_capture_{}", std::process::id()));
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
        .open_window(gpui::size(px(1440.0), px(760.0)), |window, app| {
            app.new(|cx| {
                super::super::super::GitCometView::new(store.clone(), events, None, window, cx)
            })
        })
        .unwrap();

    let repo_id = gitcomet_state::model::RepoId(941);
    let target = gitcomet_core::domain::DiffTarget::commit(
        gitcomet_core::domain::CommitId("deadbeef".into()),
        PathBuf::from("state.rs"),
    );
    let mut repo = opening_repo_state(repo_id, &workdir);
    repo.diff_state.diff_target = Some(target.clone());
    repo.diff_state.diff_state_rev = 1;
    repo.diff_state.diff_rev = 1;
    repo.diff_state.diff = gitcomet_state::model::Loadable::Ready(Arc::new(
        gitcomet_core::domain::Diff::from_unified(target.clone(), PATCH),
    ));
    repo.diff_state.diff_file_rev = 1;
    repo.diff_state.diff_file = gitcomet_state::model::Loadable::Ready(Some(Arc::new(
        gitcomet_core::domain::FileDiffText::new(
            PathBuf::from("state.rs"),
            Some(OLD.to_string()),
            Some(NEW.to_string()),
        ),
    )));
    let state = app_state_with_repo(repo, repo_id);
    handle
        .update(&mut cx, |view, _, cx| push_test_state(view, state, cx))
        .unwrap();
    wait_for_pane(&mut cx, handle, "the diff rows", |pane| {
        pane.file_diff_cache_target == Some(target.clone()) && pane.diff_visible_len() > 0
    });

    let themes = [
        ("gitcomet-dark", AppTheme::gitcomet_dark()),
        ("gitcomet-light", AppTheme::gitcomet_light()),
        ("nord", AppTheme::from_key("nord").unwrap()),
        (
            "solarized-dark",
            AppTheme::from_key("solarized_dark").unwrap(),
        ),
        (
            "solarized-light",
            AppTheme::from_key("solarized_light").unwrap(),
        ),
    ];
    let scales: &[u32] = &[100, 125, 150];
    for (theme_name, theme) in themes {
        for palette in DiffPalette::ALL {
            for (view_name, mode) in [
                ("split", DiffViewMode::Split),
                ("inline", DiffViewMode::Inline),
            ] {
                for &scale in scales {
                    // The other scales are shown once, on the house dark theme.
                    if scale != 100
                        && (theme_name != "gitcomet-dark" || palette != DiffPalette::RedGreen)
                    {
                        continue;
                    }
                    handle
                        .update(&mut cx, |view, _, cx| {
                            crate::kit::globals::set(
                                cx,
                                Appearance {
                                    diff_palette: palette,
                                    ..Appearance::default()
                                },
                            );
                            crate::ui_scale::set_default(cx, scale);
                            view.set_theme(theme, cx);
                            view.diff_pane().update(cx, |pane, cx| {
                                pane.set_diff_view_mode(mode, cx);
                                pane.clear_diff_text_style_caches();
                                cx.notify();
                            });
                        })
                        .unwrap();
                    capture(
                        &mut cx,
                        handle,
                        &directory.join(format!(
                            "{theme_name}-{}-{view_name}-{scale}.png",
                            palette.key()
                        )),
                    );
                }
            }
        }
    }

    // States drawn over the rows, on the house themes.
    let first_change = |pane: &DiffRenderer| {
        pane.diff_nav_entries()
            .first()
            .copied()
            .expect("a change to navigate to")
    };
    for (theme_name, theme) in [
        ("gitcomet-dark", AppTheme::gitcomet_dark()),
        ("gitcomet-light", AppTheme::gitcomet_light()),
    ] {
        for (view_name, mode) in [
            ("split", DiffViewMode::Split),
            ("inline", DiffViewMode::Inline),
        ] {
            let region = match mode {
                DiffViewMode::Split => DiffTextRegion::SplitLeft,
                DiffViewMode::Inline => DiffTextRegion::Inline,
            };
            for state in ["selected", "block", "search", "selection", "wrap"] {
                handle
                    .update(&mut cx, |view, window, cx| {
                        crate::kit::globals::set(cx, Appearance::default());
                        crate::ui_scale::set_default(cx, 100);
                        view.set_theme(theme, cx);
                        view.diff_pane().update(cx, |pane, cx| {
                            pane.set_diff_view_mode(mode, cx);
                            pane.set_diff_word_wrap(state == "wrap", cx);
                            pane.diff_selection_anchor = None;
                            pane.diff_selection_range = None;
                            pane.diff_text_anchor = None;
                            pane.diff_text_head = None;
                            pane.diff_search_active = false;
                            pane.diff_search_query = "".into();
                            let row = first_change(pane);
                            match state {
                                "selected" => {
                                    pane.diff_selection_anchor = Some(row);
                                    pane.diff_selection_range = Some((row, row));
                                }
                                "block" => {
                                    // The block's marks follow the panel's focus.
                                    let focus = pane.diff_panel_focus_handle.clone();
                                    window.focus(&focus, cx);
                                    pane.diff_jump_next();
                                }
                                "search" => {
                                    pane.diff_search_active = true;
                                    pane.diff_search_query = "columns".into();
                                    pane.diff_search_input
                                        .update(cx, |input, cx| input.set_text("columns", cx));
                                    pane.diff_search_recompute_matches_and_scroll_to_first();
                                }
                                "selection" => {
                                    let pos = |offset| DiffTextPos {
                                        source_visible_ix: row,
                                        region,
                                        offset,
                                    };
                                    pane.diff_text_anchor = Some(pos(8));
                                    pane.diff_text_head = Some(pos(40));
                                    pane.diff_text_selection_owner.adopt(window, cx);
                                }
                                _ => {}
                            }
                            pane.clear_diff_text_style_caches();
                            cx.notify();
                        });
                    })
                    .unwrap();
                capture(
                    &mut cx,
                    handle,
                    &directory.join(format!("state-{theme_name}-{view_name}-{state}.png")),
                );
            }
        }
    }
    let _ = std::fs::remove_dir_all(&workdir);
}
