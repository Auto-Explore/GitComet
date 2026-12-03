//! Edit keeps the reader's place: the preview and the editor are two widgets,
//! so the top visible line is handed from one to the other in both directions.

use super::*;

const LINES: usize = 400;

fn unique_workdir(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_{label}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// One long working-tree file, shown read-only, with an Edit toggle.
struct Harness {
    view: gpui::Entity<super::super::GitCometView>,
    renderer: gpui::Entity<DiffRenderer>,
    workdir: std::path::PathBuf,
    state: Arc<AppState>,
}

impl Harness {
    fn open<'a>(
        cx: &'a mut gpui::TestAppContext,
        label: &str,
        repo_id: u64,
    ) -> (Self, &'a mut gpui::VisualTestContext) {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = cx.add_window_view(|window, cx| {
            super::super::GitCometView::new(store, events, None, window, cx)
        });
        let repo_id = gitcomet_state::model::RepoId(repo_id);
        let workdir = unique_workdir(label);
        let file_rel = std::path::PathBuf::from("main.rs");
        // Every seventh line is long enough to wrap when word wrap is on.
        let contents: String = (0..LINES)
            .map(|line| match line % 7 {
                0 => format!("// line {line} {}\n", "wraps and wraps ".repeat(40)),
                _ => format!("fn line_{line}() {{}}\n"),
            })
            .collect();
        std::fs::write(workdir.join(&file_rel), &contents).expect("write fixture");
        std::fs::write(workdir.join("other.rs"), &contents).expect("write fixture");

        let mut repo = opening_repo_state(repo_id, &workdir);
        repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
        repo.diff_state.diff_target = Some(gitcomet_core::domain::DiffTarget::working_tree(
            file_rel,
            gitcomet_core::domain::DiffArea::Unstaged,
        ));
        repo.diff_state.content_preview = true;
        let state = app_state_with_repo(repo, repo_id);
        let renderer = diff_renderer(cx, &view);
        let harness = Self {
            view,
            renderer,
            workdir,
            state,
        };
        harness.show(cx, false);
        (harness, cx)
    }

    /// Publish the repo with the editor on or off — the Edit toggle, as far as
    /// the pane can tell — and draw until the surface settles.
    fn show(&self, cx: &mut gpui::VisualTestContext, edit: bool) {
        self.show_file(cx, "main.rs", edit);
    }

    fn show_file(&self, cx: &mut gpui::VisualTestContext, file: &str, edit: bool) {
        self.show_surface(cx, file, true, edit);
    }

    /// The file's diff rather than its whole content.
    fn show_diff(&self, cx: &mut gpui::VisualTestContext, file: &str) {
        self.show_surface(cx, file, false, false);
    }

    fn show_surface(
        &self,
        cx: &mut gpui::VisualTestContext,
        file: &str,
        content_preview: bool,
        edit: bool,
    ) {
        let mut next = AppState::clone(&self.state);
        next.repos[0].diff_state.content_preview = content_preview;
        next.repos[0].diff_state.diff_target =
            Some(gitcomet_core::domain::DiffTarget::working_tree(
                std::path::PathBuf::from(file),
                gitcomet_core::domain::DiffArea::Unstaged,
            ));
        next.repos[0].diff_state.edit_mode = edit;
        cx.update(|_window, app| {
            self.view.update(app, |this, cx| {
                push_test_state(this, Arc::new(next), cx);
                this.diff_renderer.update(cx, |pane, cx| {
                    if edit {
                        pane.ensure_file_editor_loaded(cx);
                    } else if content_preview {
                        pane.ensure_selected_file_preview_loaded(cx);
                    }
                });
            });
        });
        self.settle(cx);
    }

    fn settle(&self, cx: &mut gpui::VisualTestContext) {
        cx.run_until_parked();
        for _ in 0..4 {
            draw_and_drain_test_window(cx);
        }
    }

    fn row_height(&self, cx: &mut gpui::VisualTestContext) -> Pixels {
        cx.update(|_window, app| self.renderer.read(app).file_editor_gutter_row_height)
    }

    /// The preview's top line, with `past` pixels of it scrolled away.
    fn scroll_preview_to(&self, cx: &mut gpui::VisualTestContext, line: usize, past: Pixels) {
        let y = self.row_height(cx) * line as f32 + past;
        cx.update(|_window, app| {
            self.renderer.update(app, |pane, cx| {
                pane.worktree_preview_scroll
                    .0
                    .borrow()
                    .base_handle
                    .set_offset(point(px(0.0), -y));
                cx.notify();
            });
        });
        self.settle(cx);
    }

    fn scroll_editor_to(&self, cx: &mut gpui::VisualTestContext, line: usize, past: Pixels) {
        let y = self.row_height(cx) * line as f32 + past;
        cx.update(|_window, app| {
            self.renderer.update(app, |pane, cx| {
                pane.file_editor_scroll.set_offset(point(px(0.0), -y));
                cx.notify();
            });
        });
        self.settle(cx);
    }

    fn preview_scroll_y(&self, cx: &mut gpui::VisualTestContext) -> Pixels {
        cx.update(|_window, app| {
            let pane = self.renderer.read(app);
            assert!(!pane.is_file_editor_active());
            assert!(matches!(pane.worktree_preview, Loadable::Ready(_)));
            -pane
                .worktree_preview_scroll
                .0
                .borrow()
                .base_handle
                .offset()
                .y
        })
    }

    fn editor_scroll_y(&self, cx: &mut gpui::VisualTestContext) -> Pixels {
        cx.update(|_window, app| {
            let pane = self.renderer.read(app);
            assert!(pane.is_file_editor_active());
            assert!(!pane.file_editor_loading());
            -pane.file_editor_scroll.offset().y
        })
    }

    /// Type `text` at the caret, as a keystroke does.
    fn type_at_caret(&self, cx: &mut gpui::VisualTestContext, text: &str) {
        cx.update(|_window, app| {
            self.renderer.update(app, |pane, cx| {
                pane.file_editor_input.update(cx, |input, cx| {
                    let caret = input.cursor_offset();
                    input.replace_utf8_range(caret..caret, text, cx);
                });
            });
        });
        self.settle(cx);
    }

    fn assert_preview_has(&self, cx: &mut gpui::VisualTestContext, text: &str) {
        cx.update(|_window, app| {
            let pane = self.renderer.read(app);
            assert!(
                pane.worktree_preview_text.contains(text),
                "the preview must show the saved text"
            );
        });
    }

    fn set_caret_line(&self, cx: &mut gpui::VisualTestContext, line: usize) {
        cx.update(|_window, app| {
            self.renderer.update(app, |pane, cx| {
                pane.file_editor_input.update(cx, |input, cx| {
                    let offset = input
                        .text()
                        .match_indices('\n')
                        .nth(line - 1)
                        .map_or(0, |(ix, _)| ix + 1);
                    input.set_caret(offset, cx);
                });
            });
        });
        self.settle(cx);
    }

    /// The line the caret is on.
    fn caret_line(&self, cx: &mut gpui::VisualTestContext) -> usize {
        cx.update(|_window, app| {
            let input = self.renderer.read(app).file_editor_input.read(app);
            let caret = input.cursor_offset();
            input.text()[..caret].matches('\n').count()
        })
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.workdir);
    }
}

#[gpui::test]
async fn edit_opens_the_editor_where_the_preview_was_scrolled(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll", 9701);
    let row = harness.row_height(cx);
    harness.scroll_preview_to(cx, 250, px(7.0));
    let preview_y = harness.preview_scroll_y(cx);
    assert_eq!(preview_y, row * 250.0 + px(7.0), "the fixture must scroll");

    harness.show(cx, true);

    assert_eq!(
        harness.editor_scroll_y(cx),
        preview_y,
        "the text must not move when editing is switched on"
    );
    assert_eq!(
        harness.caret_line(cx),
        251,
        "the caret starts on a line in view, not on line 1"
    );
}

/// Leaving the editor without saving keeps its buffer, so coming back takes
/// the path that seats no text. It must still follow the preview.
#[gpui::test]
async fn edit_follows_the_preview_when_the_same_file_is_reopened(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_reopen", 9702);
    let row = harness.row_height(cx);
    harness.scroll_preview_to(cx, 40, px(0.0));
    harness.show(cx, true);
    harness.show(cx, false);
    harness.scroll_preview_to(cx, 300, px(0.0));

    harness.show(cx, true);

    assert_eq!(harness.editor_scroll_y(cx), row * 300.0);
    // The caret was left near line 40: typing there would scroll back to it.
    harness.type_at_caret(cx, "x");
    assert_eq!(harness.caret_line(cx), 301);
    assert_eq!(harness.editor_scroll_y(cx), row * 300.0);
}

/// Toggling without scrolling is not a reason to move a caret still in view.
#[gpui::test]
async fn edit_keeps_a_caret_that_is_still_in_view(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_caret", 9708);
    harness.scroll_preview_to(cx, 40, px(0.0));
    harness.show(cx, true);
    harness.set_caret_line(cx, 45);
    harness.show(cx, false);

    harness.show(cx, true);

    assert_eq!(harness.caret_line(cx), 45);
}

#[gpui::test]
async fn leaving_the_editor_opens_the_preview_where_the_editor_was_scrolled(
    cx: &mut gpui::TestAppContext,
) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_back", 9703);
    let row = harness.row_height(cx);
    harness.show(cx, true);
    harness.scroll_editor_to(cx, 180, px(5.0));

    harness.show(cx, false);

    assert_eq!(harness.preview_scroll_y(cx), row * 180.0 + px(5.0));
}

/// The top line almost scrolled away puts the next line inside the caret's
/// reveal margin as well.
#[gpui::test]
async fn typing_after_edit_does_not_scroll_from_a_nearly_hidden_top_line(
    cx: &mut gpui::TestAppContext,
) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_typing_past", 9711);
    let past = harness.row_height(cx) - px(3.0);
    harness.scroll_preview_to(cx, 120, past);
    harness.show(cx, true);
    let before = harness.editor_scroll_y(cx);
    assert_eq!(before, harness.row_height(cx) * 120.0 + past);

    harness.type_at_caret(cx, "x");

    assert_eq!(harness.caret_line(cx), 122);
    assert_eq!(harness.editor_scroll_y(cx), before);
}

/// Typing right after Edit acts on the line in view and does not scroll.
#[gpui::test]
async fn typing_after_edit_does_not_scroll(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_typing", 9704);
    harness.scroll_preview_to(cx, 120, px(0.0));
    harness.show(cx, true);
    let before = harness.editor_scroll_y(cx);

    harness.type_at_caret(cx, "x");

    assert_eq!(harness.caret_line(cx), 121);
    assert_eq!(harness.editor_scroll_y(cx), before);
}

/// Unsaved edits to a file left for another one are stashed and restored.
/// The scroll still follows the preview, and the caret comes along.
#[gpui::test]
async fn edit_follows_the_preview_when_stashed_edits_are_restored(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_stash", 9705);
    let row = harness.row_height(cx);
    harness.scroll_preview_to(cx, 10, px(0.0));
    harness.show(cx, true);
    harness.type_at_caret(cx, "x");
    harness.show_file(cx, "other.rs", true);
    harness.show(cx, false);
    harness.scroll_preview_to(cx, 220, px(0.0));

    harness.show(cx, true);

    assert_eq!(harness.editor_scroll_y(cx), row * 220.0);
    harness.type_at_caret(cx, "y");
    assert_eq!(harness.caret_line(cx), 221);
    assert_eq!(harness.editor_scroll_y(cx), row * 220.0);
}

/// A save re-reads the preview, which used to start it at the top.
#[gpui::test]
async fn saving_and_leaving_keeps_the_place(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_save", 9706);
    let row = harness.row_height(cx);
    harness.show(cx, true);
    harness.type_at_caret(cx, "x");
    harness.scroll_editor_to(cx, 150, px(0.0));
    cx.update(|_window, app| {
        harness.renderer.update(app, |pane, cx| {
            assert!(pane.save_file_editor_buffer(cx));
        });
    });
    finish_editor_saves(&harness.view, cx);

    harness.show(cx, false);

    assert_eq!(harness.preview_scroll_y(cx), row * 150.0);
    harness.assert_preview_has(cx, "x// line 0 ");
}

/// Save-and-exit closes the editor before the write lands, so the re-read
/// happens under a preview that is already back on screen.
#[gpui::test]
async fn a_save_landing_under_the_preview_keeps_its_place(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_late_save", 9707);
    let row = harness.row_height(cx);
    harness.scroll_preview_to(cx, 150, px(0.0));
    let file = harness.workdir.join("main.rs");
    let saved = format!("// saved\n{}", std::fs::read_to_string(&file).unwrap());
    std::fs::write(&file, saved).expect("write fixture");

    cx.update(|_window, app| {
        harness.renderer.update(app, |pane, cx| {
            pane.invalidate_worktree_preview_for_saved_path(Path::new("main.rs"));
            cx.notify();
        });
    });
    harness.settle(cx);

    assert_eq!(harness.preview_scroll_y(cx), row * 150.0);
    harness.assert_preview_has(cx, "// saved\n");
}

/// A place kept for one file's re-read must not open another file there.
#[gpui::test]
async fn a_save_landing_under_the_diff_view_does_not_scroll_the_next_preview(
    cx: &mut gpui::TestAppContext,
) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_leak", 9709);
    harness.scroll_preview_to(cx, 250, px(0.0));
    harness.show_diff(cx, "main.rs");
    cx.update(|_window, app| {
        harness.renderer.update(app, |pane, cx| {
            pane.invalidate_worktree_preview_for_saved_path(Path::new("main.rs"));
            cx.notify();
        });
    });
    harness.settle(cx);

    harness.show_file(cx, "other.rs", false);

    assert_eq!(harness.preview_scroll_y(cx), px(0.0));
}

/// Wrapped, a line's row is not its number, and the two views wrap
/// differently, so the line is what is handed over.
#[gpui::test]
async fn the_place_is_a_line_when_word_wrap_is_on(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_wrap", 9710);
    cx.update(|_window, app| {
        harness
            .renderer
            .update(app, |pane, cx| pane.set_diff_word_wrap(true, cx));
    });
    harness.settle(cx);
    let row = harness.row_height(cx);
    // The row each view starts a line on.
    let preview_row = |cx: &mut gpui::VisualTestContext, line: usize| {
        cx.update(|_window, app| {
            harness
                .renderer
                .read(app)
                .diff_visual_ix_for_source_visible_ix(line)
        })
    };
    let editor_row = |cx: &mut gpui::VisualTestContext, line: usize| {
        cx.update(|_window, app| harness.renderer.read(app).file_editor_wrap_row_starts[line])
    };
    let preview_150 = preview_row(cx, 150);
    assert!(preview_150 > 150, "the fixture must wrap in the preview");

    harness.show(cx, true);
    let editor_150 = editor_row(cx, 150);
    assert_ne!(
        editor_150, preview_150,
        "the two views must wrap differently"
    );
    harness.scroll_editor_to(cx, editor_150, px(0.0));
    harness.show(cx, false);
    assert_eq!(harness.preview_scroll_y(cx), row * preview_150 as f32);

    let preview_60 = preview_row(cx, 60);
    harness.scroll_preview_to(cx, preview_60, px(0.0));
    harness.show(cx, true);
    let editor_60 = editor_row(cx, 60);
    assert_eq!(harness.editor_scroll_y(cx), row * editor_60 as f32);
}
