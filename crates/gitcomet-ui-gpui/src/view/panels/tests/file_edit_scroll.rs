//! Edit keeps the reader's place: the preview and the editor are two widgets,
//! so the top visible line is handed from one to the other in both directions.

use super::*;

const LINES: usize = 400;
/// Lines the diff's old side has and the file does not, and where.
const REMOVED: usize = 20;
const REMOVED_AT: usize = 100;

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

    /// The file's diff in the full view: what is on disk against a version
    /// with `REMOVED` more lines above line `REMOVED_AT`, so every later line
    /// sits that many rows further down than its number.
    fn show_full_diff(&self, cx: &mut gpui::VisualTestContext, rev: u64) {
        self.show_full_diff_with(
            cx,
            rev,
            gitcomet_core::domain::DiffArea::Unstaged,
            REMOVED,
            "main.rs",
        );
    }

    fn show_full_diff_with(
        &self,
        cx: &mut gpui::VisualTestContext,
        rev: u64,
        area: gitcomet_core::domain::DiffArea,
        removed: usize,
        path: &str,
    ) {
        let new_text = std::fs::read_to_string(self.workdir.join(path)).unwrap();
        let split = new_text
            .match_indices('\n')
            .nth(REMOVED_AT - 1)
            .map_or(0, |(ix, _)| ix + 1);
        let old_text = format!(
            "{}{}{}",
            &new_text[..split],
            "removed();\n".repeat(removed),
            &new_text[split..]
        );
        // The same change as a patch, which the collapsed view is built from.
        let lines: Vec<&str> = new_text.lines().collect();
        let context = |range: std::ops::Range<usize>| -> String {
            lines[range]
                .iter()
                .map(|line| format!(" {line}\n"))
                .collect()
        };
        let unified = format!(
            "diff --git a/{path} b/{path}\nindex 1111111..2222222 100644\n--- a/{path}\n+++ b/{path}\n@@ -{start},{old_count} +{start},6 @@\n{before}{removed}{after}",
            start = REMOVED_AT - 2,
            old_count = removed + 6,
            before = context(REMOVED_AT - 3..REMOVED_AT),
            removed = "-removed();\n".repeat(removed),
            after = context(REMOVED_AT..REMOVED_AT + 3),
        );
        let target =
            gitcomet_core::domain::DiffTarget::working_tree(std::path::PathBuf::from(path), area);
        let mut next = AppState::clone(&self.state);
        let repo = &mut next.repos[0];
        repo.diff_state.diff_rev = rev;
        repo.diff_state.diff = Loadable::Ready(Arc::new(
            gitcomet_core::domain::Diff::from_unified(target.clone(), &unified),
        ));
        set_test_file_status(
            repo,
            path,
            gitcomet_core::domain::FileStatusKind::Modified,
            area,
        );
        repo.diff_state.content_preview = false;
        repo.diff_state.edit_mode = false;
        repo.diff_state.diff_target = Some(target);
        repo.diff_state.diff_file_rev = rev;
        repo.diff_state.diff_file =
            Loadable::Ready(Some(Arc::new(gitcomet_core::domain::FileDiffText::new(
                std::path::PathBuf::from(path),
                Some(old_text),
                Some(new_text),
            ))));
        cx.update(|_window, app| {
            self.view.update(app, |this, cx| {
                push_test_state(this, Arc::new(next), cx);
            });
        });
        self.settle(cx);
        cx.update(|_window, app| {
            let pane = self.renderer.read(app);
            assert_eq!(
                pane.diff_surface().body,
                crate::view::panes::diff::DiffBody::FileDiff
            );
            assert!(pane.lists_file_diff_rows(), "the diff rows must be up");
        });
    }

    /// Scroll the list showing the file's side, and only that one: split
    /// shows it on the right, inline in the one list there is.
    fn scroll_diff_to(&self, cx: &mut gpui::VisualTestContext, row: usize, past: Pixels) {
        let y = self.row_height(cx) * row as f32 + past;
        cx.update(|_window, app| {
            self.renderer.update(app, |pane, cx| {
                let handle = match pane.diff_view {
                    DiffViewMode::Inline => &pane.diff_scroll,
                    DiffViewMode::Split => &pane.diff_split_right_scroll,
                };
                handle.0.borrow().base_handle.set_offset(point(px(0.0), -y));
                cx.notify();
            });
        });
        self.settle(cx);
    }

    /// Where the list showing the file's side is scrolled to.
    fn diff_scroll_y(&self, cx: &mut gpui::VisualTestContext) -> Pixels {
        cx.update(|_window, app| {
            let pane = self.renderer.read(app);
            assert!(!pane.is_file_editor_active());
            let handle = match pane.diff_view {
                DiffViewMode::Inline => &pane.diff_scroll,
                DiffViewMode::Split => &pane.diff_split_right_scroll,
            };
            -handle.0.borrow().base_handle.offset().y
        })
    }

    fn set_diff_view(&self, cx: &mut gpui::VisualTestContext, mode: DiffViewMode) {
        cx.update(|_window, app| {
            self.renderer.update(app, |pane, cx| {
                pane.diff_view = mode;
                cx.notify();
            });
        });
        self.settle(cx);
    }

    fn scroll_x(&self, cx: &mut gpui::VisualTestContext) -> Pixels {
        cx.update(|_window, app| {
            let pane = self.renderer.read(app);
            if pane.is_file_editor_active() {
                pane.file_editor_scroll.offset().x
            } else {
                pane.worktree_preview_scroll
                    .0
                    .borrow()
                    .base_handle
                    .offset()
                    .x
            }
        })
    }

    fn set_preview_x(&self, cx: &mut gpui::VisualTestContext, x: Pixels) {
        cx.update(|_window, app| {
            self.renderer.update(app, |pane, cx| {
                let y = uniform_list_offset(&pane.worktree_preview_scroll).y;
                set_uniform_list_offset(&pane.worktree_preview_scroll, point(x, y));
                cx.notify();
            });
        });
        self.settle(cx);
    }

    /// Write the file as `edit` turns its text and tell the preview, as a save
    /// landing does.
    fn save_landed(&self, cx: &mut gpui::VisualTestContext, edit: impl FnOnce(String) -> String) {
        let file = self.workdir.join("main.rs");
        let text = std::fs::read_to_string(&file).expect("read fixture");
        std::fs::write(&file, edit(text)).expect("write fixture");
        cx.update(|_window, app| {
            self.renderer.update(app, |pane, cx| {
                pane.invalidate_worktree_preview_for_saved_path(Path::new("main.rs"));
                cx.notify();
            });
        });
        self.settle(cx);
    }

    fn set_word_wrap(&self, cx: &mut gpui::VisualTestContext) {
        cx.update(|_window, app| {
            self.renderer
                .update(app, |pane, cx| pane.set_diff_word_wrap(true, cx));
        });
        self.settle(cx);
    }

    /// Add `lines` lines to the end of the editor's buffer, unsaved.
    fn append_lines(&self, cx: &mut gpui::VisualTestContext, lines: usize) {
        cx.update(|_window, app| {
            self.renderer.update(app, |pane, cx| {
                pane.file_editor_input.update(cx, |input, cx| {
                    let end = input.text().len();
                    input.replace_utf8_range(end..end, &"appended();\n".repeat(lines), cx);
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

    harness.save_landed(cx, |text| format!("// saved\n{text}"));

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
    harness.save_landed(cx, |text| text);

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
        cx.update(|_window, app| harness.renderer.read(app).file_editor_wrap.line_starts()[line])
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

/// Edit from the diff of an unstaged file, in the full view.
#[gpui::test]
async fn edit_from_the_full_diff_opens_the_editor_at_the_same_line(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_diff", 9712);
    let row = harness.row_height(cx);
    for (mode, line) in [(DiffViewMode::Inline, 250), (DiffViewMode::Split, 300)] {
        harness.show_full_diff(cx, 1);
        harness.set_diff_view(cx, mode);
        harness.scroll_diff_to(cx, line + REMOVED, px(7.0));

        harness.show(cx, true);

        assert_eq!(
            harness.editor_scroll_y(cx),
            row * line as f32 + px(7.0),
            "{mode:?}"
        );
        assert_eq!(harness.caret_line(cx), line + 1, "{mode:?}");
    }
}

#[gpui::test]
async fn leaving_the_editor_returns_the_diff_to_the_same_line(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_diff_back", 9713);
    let row = harness.row_height(cx);
    for (rev, mode, line) in [
        (1, DiffViewMode::Inline, 180),
        (3, DiffViewMode::Split, 230),
    ] {
        harness.show_full_diff(cx, rev);
        harness.set_diff_view(cx, mode);
        harness.show(cx, true);
        harness.scroll_editor_to(cx, line, px(5.0));

        harness.show_full_diff(cx, rev + 1);

        assert_eq!(
            harness.diff_scroll_y(cx),
            row * (line + REMOVED) as f32 + px(5.0),
            "{mode:?}"
        );
    }
}

/// Collapsed, the list is hunk headers and the rows around each change: a
/// row is not its number there either.
#[gpui::test]
async fn the_collapsed_diff_hands_over_the_line_its_rows_show(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_collapsed", 9724);
    let row = harness.row_height(cx);
    let collapse = |cx: &mut gpui::VisualTestContext| {
        set_diff_content_mode_for_test(cx, &harness.view, DiffContentMode::Collapsed);
        harness.settle(cx);
        cx.update(|_window, app| {
            let pane = harness.renderer.read(app);
            assert!(pane.is_collapsed_diff_projection_active());
            // The header, then the first line the hunk shows.
            pane.hosted_line_numbers(1).1.expect("a context row") as usize - 1
        })
    };
    harness.show_full_diff(cx, 1);
    let first_shown = collapse(cx);
    assert!(first_shown > 50, "the fixture must fold the lines above");

    // Topped by the hunk header: the editor opens at the first line below it.
    harness.show(cx, true);
    assert_eq!(harness.editor_scroll_y(cx), row * first_shown as f32);
}

/// Rows the file no longer has are not a place in it: the editor opens at the
/// first line below them.
#[gpui::test]
async fn edit_from_a_diff_topped_by_removed_rows_opens_at_the_next_line(
    cx: &mut gpui::TestAppContext,
) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_diff_removed", 9714);
    let row = harness.row_height(cx);
    harness.show_full_diff(cx, 1);
    harness.scroll_diff_to(cx, REMOVED_AT + 5, px(7.0));

    harness.show(cx, true);

    assert_eq!(harness.editor_scroll_y(cx), row * REMOVED_AT as f32);
}

/// Cancel blanks the buffer before the editor is left.
#[gpui::test]
async fn cancelling_keeps_the_place(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_cancel", 9715);
    let row = harness.row_height(cx);
    harness.show(cx, true);
    harness.type_at_caret(cx, "x");
    harness.scroll_editor_to(cx, 180, px(5.0));
    cx.update(|window, app| {
        harness.renderer.update(app, |pane, cx| {
            pane.discard_file_editor_buffer_and_exit(window, cx);
            assert!(pane.file_editor_loading(), "the reload must still be out");
        });
    });

    harness.show(cx, false);

    assert_eq!(harness.preview_scroll_y(cx), row * 180.0 + px(5.0));
}

/// An editor that could not read the file never showed a place of its own.
#[gpui::test]
async fn an_editor_that_failed_to_read_hands_the_place_back(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_read_error", 9716);
    let row = harness.row_height(cx);
    harness.scroll_preview_to(cx, 250, px(0.0));
    std::fs::remove_file(harness.workdir.join("main.rs")).expect("remove fixture");
    harness.show(cx, true);
    cx.update(|_window, app| {
        assert!(harness.renderer.read(app).file_editor_error().is_some());
    });
    // Asked again while the error is up, as every frame does.
    harness.show(cx, true);

    harness.show(cx, false);

    assert_eq!(harness.preview_scroll_y(cx), row * 250.0);
}

/// Unsaved lines the file on disk does not have: the wrapped preview opens at
/// its end, not at whatever row carries the missing line's number.
#[gpui::test]
async fn a_place_past_the_end_of_the_file_opens_the_wrapped_preview_at_its_end(
    cx: &mut gpui::TestAppContext,
) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_past_end", 9717);
    harness.set_word_wrap(cx);
    let row = harness.row_height(cx);
    harness.show(cx, true);
    harness.append_lines(cx, 100);
    // A line the file on disk lacks, whose number is a row of its preview.
    let editor_row = cx.update(|_window, app| {
        harness.renderer.read(app).file_editor_wrap.line_starts()[LINES + 80]
    });
    harness.scroll_editor_to(cx, editor_row, px(0.0));

    harness.show(cx, false);

    let (rows, max) = cx.update(|_window, app| {
        let pane = harness.renderer.read(app);
        (
            pane.diff_visible_len(),
            pane.worktree_preview_scroll
                .0
                .borrow()
                .base_handle
                .max_offset()
                .y,
        )
    });
    assert!(
        rows > LINES + 100,
        "the fixture must wrap in the preview: {rows}"
    );
    assert!(max > row * 300.0);
    assert_eq!(harness.preview_scroll_y(cx), max);
}

/// A line that takes fewer rows in the preview than in the editor: a place
/// on its last editor row is still a place in that line.
#[gpui::test]
async fn a_place_inside_a_wrapped_line_stays_in_that_line(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_wrap_rows", 9718);
    harness.set_word_wrap(cx);
    let row = harness.row_height(cx);
    let preview_starts: Vec<usize> = cx.update(|_window, app| {
        let pane = harness.renderer.read(app);
        (0..LINES)
            .map(|line| pane.diff_visual_ix_for_source_visible_ix(line))
            .collect()
    });
    harness.show(cx, true);
    let editor_starts: Vec<usize> = cx.update(|_window, app| {
        harness.renderer.read(app).file_editor_wrap.line_starts()[..LINES].to_vec()
    });
    let rows = |starts: &[usize], line: usize| starts[line + 1] - starts[line];
    let line = (0..LINES - 1)
        .find(|line| rows(&editor_starts, *line) != rows(&preview_starts, *line))
        .expect("the fixture needs a line the two views wrap differently");
    let (editor_rows, preview_rows) = (rows(&editor_starts, line), rows(&preview_starts, line));
    let top_line = if editor_rows > preview_rows {
        harness.scroll_editor_to(cx, editor_starts[line] + editor_rows - 1, px(0.0));
        harness.show(cx, false);
        cx.update(|_window, app| {
            let pane = harness.renderer.read(app);
            let y = -pane
                .worktree_preview_scroll
                .0
                .borrow()
                .base_handle
                .offset()
                .y;
            pane.diff_source_visible_ix_for_visible_ix((y / row).floor() as usize)
        })
    } else {
        harness.show(cx, false);
        harness.scroll_preview_to(cx, preview_starts[line] + preview_rows - 1, px(0.0));
        harness.show(cx, true);
        cx.update(|_window, app| {
            let pane = harness.renderer.read(app);
            let visual = (-pane.file_editor_scroll.offset().y / row).floor() as usize;
            let starts = pane.file_editor_wrap.line_starts();
            Some(starts.partition_point(|start| *start <= visual) - 1)
        })
    };
    assert_eq!(top_line, Some(line));
}

/// Save-and-exit shows the old file first. A place in lines the save adds is
/// cut short there, and comes back when the saved file is read.
#[gpui::test]
async fn a_save_landing_brings_back_a_place_the_old_file_cut_short(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_cut_short", 9719);
    let row = harness.row_height(cx);
    harness.show(cx, true);
    harness.append_lines(cx, 300);
    harness.scroll_editor_to(cx, 600, px(0.0));
    harness.show(cx, false);
    assert!(
        harness.preview_scroll_y(cx) < row * 420.0,
        "cut short at the old end"
    );

    harness.save_landed(cx, |text| text + &"appended();\n".repeat(300));

    assert_eq!(harness.preview_scroll_y(cx), row * 600.0);
}

/// Invalidating the preview can queue a jump to the top before the re-read.
#[gpui::test]
async fn a_queued_jump_to_the_top_does_not_beat_a_kept_place(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_deferred", 9720);
    let row = harness.row_height(cx);
    harness.scroll_preview_to(cx, 150, px(0.0));
    let path = harness.workdir.join("main.rs");

    cx.update(|_window, app| {
        harness.renderer.update(app, |pane, cx| {
            pane.invalidate_worktree_preview_for_saved_path(Path::new("main.rs"));
            pane.ensure_preview_loading(path);
            cx.notify();
        });
    });
    harness.settle(cx);

    assert_eq!(harness.preview_scroll_y(cx), row * 150.0);
}

/// A later re-read queues its jump while the preview already holds a line it
/// has put back once: the jump must not take that line away.
#[gpui::test]
async fn a_later_reread_does_not_jump_past_a_held_line(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_later_jump", 9737);
    let row = harness.row_height(cx);
    harness.scroll_preview_to(cx, 150, px(0.0));
    harness.save_landed(cx, |text| text);
    let path = harness.workdir.join("main.rs");

    cx.update(|_window, app| {
        harness.renderer.update(app, |pane, cx| {
            pane.invalidate_worktree_preview_for_saved_path(Path::new("main.rs"));
            pane.ensure_preview_loading(path);
            cx.notify();
        });
    });
    harness.settle(cx);

    assert_eq!(harness.preview_scroll_y(cx), row * 150.0);
}

/// Sideways too, both ways, with the caret in the columns on screen.
#[gpui::test]
async fn the_sideways_scroll_is_kept(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_sideways", 9721);
    harness.scroll_preview_to(cx, 252, px(0.0));
    harness.set_preview_x(cx, px(-100.0));
    assert_eq!(
        harness.scroll_x(cx),
        px(-100.0),
        "the fixture must scroll sideways"
    );

    harness.show(cx, true);

    assert_eq!(harness.scroll_x(cx), px(-100.0));
    let caret_x = cx.update(|_window, app| {
        let input = harness.renderer.read(app).file_editor_input.read(app);
        input.cursor_content_x(input.cursor_offset()).unwrap()
    });
    assert!(
        caret_x >= px(80.0),
        "the caret is off the left edge: {caret_x:?}"
    );

    cx.update(|_window, app| {
        harness.renderer.update(app, |pane, cx| {
            let y = pane.file_editor_scroll.offset().y;
            pane.file_editor_scroll.set_offset(point(px(-60.0), y));
            cx.notify();
        });
    });
    harness.settle(cx);
    harness.show(cx, false);

    assert_eq!(harness.scroll_x(cx), px(-60.0));
}

/// A saved file with shorter lines must not keep the old lines' width.
#[gpui::test]
async fn a_save_landing_forgets_the_old_lines_widths(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_widths", 9722);
    harness.scroll_preview_to(cx, 150, px(0.0));
    let width = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| harness.renderer.read(app).diff_horizontal_content_width())
    };
    let wide = width(cx);

    harness.save_landed(cx, |_| "short\n".repeat(LINES));

    assert!(width(cx) < wide, "{:?} is still {wide:?}", width(cx));
}

/// The preview list snaps its rows to device pixels, so at a fractional zoom
/// they are not the height asked for.
#[gpui::test]
async fn the_place_is_a_line_at_a_fractional_zoom(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_zoom", 9723);
    set_ui_scale_percent_for_test(cx, &harness.view, 115);
    harness.settle(cx);
    let (pitch, asked) = cx.update(|_window, app| {
        let pane = harness.renderer.read(app);
        let rows = pane.worktree_preview_visible_len().unwrap();
        (
            crate::view::panes::diff::list_row_pitch(&pane.worktree_preview_scroll, rows).unwrap(),
            pane.file_editor_gutter_row_height,
        )
    });
    assert_ne!(pitch, asked, "the fixture needs rows that snap");
    cx.update(|_window, app| {
        harness.renderer.update(app, |pane, cx| {
            let scroll = pane.worktree_preview_scroll.0.borrow();
            scroll
                .base_handle
                .set_offset(point(px(0.0), -pitch * 250.0));
            cx.notify();
        });
    });
    harness.settle(cx);

    harness.show(cx, true);

    assert_eq!(harness.editor_scroll_y(cx), harness.row_height(cx) * 250.0);
}

/// A place waiting for a diff that never got its rows is the diff's: the
/// preview of the same file, shown next, hands over its own.
#[gpui::test]
async fn a_place_waiting_for_the_diff_is_not_taken_from_the_preview(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_stuck_diff", 9725);
    let row = harness.row_height(cx);
    harness.show(cx, true);
    harness.scroll_editor_to(cx, 180, px(0.0));
    // The diff is still loading: its rows never arrive.
    harness.show_diff(cx, "main.rs");
    harness.show(cx, false);
    harness.scroll_preview_to(cx, 300, px(0.0));

    harness.show(cx, true);

    assert_eq!(harness.editor_scroll_y(cx), row * 300.0);
}

/// The re-read resets the row widths the sideways range is measured from, so
/// the list clamps the offset until the rows report theirs again.
#[gpui::test]
async fn a_save_landing_keeps_the_sideways_scroll(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_save_x", 9726);
    harness.scroll_preview_to(cx, 252, px(0.0));
    harness.set_preview_x(cx, px(-100.0));
    assert_eq!(harness.scroll_x(cx), px(-100.0), "the fixture must scroll");

    harness.save_landed(cx, |text| text);

    assert_eq!(harness.scroll_x(cx), px(-100.0));
}

/// A save under word wrap: a longer line above the top changes the rows
/// above it, not the line on top.
#[gpui::test]
async fn a_save_that_rewraps_the_preview_keeps_the_line(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_save_rewrap", 9727);
    harness.set_word_wrap(cx);
    harness.show(cx, true);
    let addition = "long line ".repeat(800);
    cx.update(|_window, app| {
        harness.renderer.update(app, |pane, cx| {
            pane.file_editor_input.update(cx, |input, cx| {
                input.replace_utf8_range(0..0, &addition, cx);
            });
        });
    });
    harness.settle(cx);
    let editor_row =
        cx.update(|_window, app| harness.renderer.read(app).file_editor_wrap.line_starts()[180]);
    harness.scroll_editor_to(cx, editor_row, px(0.0));
    harness.show(cx, false);

    harness.save_landed(cx, |text| format!("{addition}{text}"));

    let wanted = cx.update(|_window, app| {
        harness
            .renderer
            .read(app)
            .diff_visual_ix_for_source_visible_ix(180)
    });
    assert_eq!(
        harness.preview_scroll_y(cx),
        harness.row_height(cx) * wanted as f32
    );
}

/// The preview's row pitch must be the zoom it is drawn at, not the one it
/// was last drawn at before the editor took over.
#[gpui::test]
async fn leaving_the_editor_after_a_zoom_keeps_the_line(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_zoom_while_editing", 9728);
    harness.show(cx, true);
    set_ui_scale_percent_for_test(cx, &harness.view, 150);
    harness.settle(cx);
    harness.scroll_editor_to(cx, 145, px(0.0));

    harness.show(cx, false);

    let pitch = cx.update(|_window, app| {
        let pane = harness.renderer.read(app);
        crate::view::panes::diff::list_row_pitch(
            &pane.worktree_preview_scroll,
            pane.worktree_preview_visible_len().unwrap(),
        )
        .unwrap()
    });
    assert_eq!(harness.preview_scroll_y(cx), pitch * 145.0);
}

/// Save-and-exit shows the diff of the old file first, then the saved one: a
/// place in lines the save adds comes back with them.
#[gpui::test]
async fn a_save_landing_under_the_diff_brings_back_the_line(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_diff_save", 9729);
    harness.show_full_diff(cx, 1);
    harness.show(cx, true);
    harness.append_lines(cx, 300);
    harness.scroll_editor_to(cx, 600, px(0.0));
    harness.show_full_diff(cx, 2);
    let file = harness.workdir.join("main.rs");
    let saved = std::fs::read_to_string(&file).unwrap() + &"appended();\n".repeat(300);
    std::fs::write(&file, saved).expect("write fixture");

    harness.show_full_diff(cx, 3);

    assert_eq!(
        harness.diff_scroll_y(cx),
        harness.row_height(cx) * (600 + REMOVED) as f32
    );
}

/// With vertical sync off the two sides scroll on their own: only the file's
/// side takes the place.
#[gpui::test]
async fn an_unsynced_split_keeps_its_old_side(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_split_unsynced", 9730);
    let row = harness.row_height(cx);
    harness.show_full_diff(cx, 1);
    harness.set_diff_view(cx, DiffViewMode::Split);
    set_diff_scroll_sync_for_test(cx, &harness.view, DiffScrollSync::None);
    let old_side_y = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| uniform_list_offset(&harness.renderer.read(app).diff_scroll).y)
    };
    cx.update(|_window, app| {
        harness.renderer.update(app, |pane, cx| {
            set_uniform_list_offset(&pane.diff_scroll, point(px(0.0), -row * 80.0));
            cx.notify();
        });
    });
    harness.scroll_diff_to(cx, 220, px(0.0));
    assert_eq!(old_side_y(cx), -row * 80.0, "the fixture must scroll apart");
    harness.show(cx, true);

    harness.show_full_diff(cx, 2);

    assert_eq!(old_side_y(cx), -row * 80.0);
}

/// A place waits for the diff of the target it was left for: picking another
/// diff of the same file first gets that diff's own opening.
#[gpui::test]
async fn another_diff_of_the_file_does_not_take_a_waiting_place(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_other_area", 9731);
    harness.show(cx, true);
    harness.scroll_editor_to(cx, 280, px(0.0));
    // The unstaged diff is still loading: its rows never arrive.
    harness.show_diff(cx, "main.rs");

    harness.show_full_diff_with(
        cx,
        2,
        gitcomet_core::domain::DiffArea::Staged,
        REMOVED,
        "main.rs",
    );

    let y = harness.diff_scroll_y(cx);
    assert!(
        y < harness.row_height(cx) * 150.0,
        "opens at its change near line {REMOVED_AT}, not at {y:?}"
    );
}

/// Removed rows longer than any fixed search: the line below them is still
/// the place.
#[gpui::test]
async fn edit_from_a_long_removal_opens_at_the_next_line(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_long_removal", 9732);
    harness.show_full_diff_with(
        cx,
        1,
        gitcomet_core::domain::DiffArea::Unstaged,
        4500,
        "main.rs",
    );
    harness.scroll_diff_to(cx, REMOVED_AT + 5, px(0.0));

    harness.show(cx, true);

    assert_eq!(
        harness.editor_scroll_y(cx),
        harness.row_height(cx) * REMOVED_AT as f32
    );
}

/// A rendered diagram hides the diff's rows: their offset is no place in it.
#[gpui::test]
async fn edit_from_a_rendered_diagram_opens_at_the_top(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_diagram", 9733);
    std::fs::write(
        harness.workdir.join("flow.mmd"),
        format!("flowchart LR\n{}A-->B\n", "%% comment\n".repeat(400)),
    )
    .expect("write fixture");
    let set_mode = |cx: &mut gpui::VisualTestContext, mode| {
        cx.update(|_window, app| {
            harness.renderer.update(app, |pane, cx| {
                pane.rendered_preview_modes
                    .set(RenderedPreviewKind::Diagram, mode);
                cx.notify();
            });
        });
        harness.settle(cx);
    };
    set_mode(cx, RenderedPreviewMode::Source);
    harness.show_full_diff_with(
        cx,
        1,
        gitcomet_core::domain::DiffArea::Unstaged,
        REMOVED,
        "flow.mmd",
    );
    harness.scroll_diff_to(cx, 270, px(0.0));
    set_mode(cx, RenderedPreviewMode::Rendered);
    assert!(cx.debug_bounds("diff_diagram_container").is_some());

    harness.show_file(cx, "flow.mmd", true);

    assert_eq!(harness.editor_scroll_y(cx), px(0.0));
}

/// A diff that came back without the file's text ends the hand-over: a later
/// refresh of it is not scrolled to the editor's old place.
#[gpui::test]
async fn a_diff_without_text_lets_the_place_go(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_no_text", 9734);
    harness.show(cx, true);
    harness.scroll_editor_to(cx, 280, px(0.0));
    let mut empty = AppState::clone(&harness.state);
    let diff_state = &mut empty.repos[0].diff_state;
    diff_state.content_preview = false;
    diff_state.edit_mode = false;
    diff_state.diff_file = Loadable::Ready(None);
    diff_state.diff_file_rev = 1;
    cx.update(|_window, app| {
        harness
            .view
            .update(app, |view, cx| push_test_state(view, Arc::new(empty), cx));
    });
    harness.settle(cx);

    harness.show_full_diff(cx, 2);

    let y = harness.diff_scroll_y(cx);
    assert!(y < harness.row_height(cx) * 150.0, "{y:?}");
}

/// A rebuilt inline diff measures its widths again: the sideways offset is
/// put back once they allow it.
#[gpui::test]
async fn a_rebuilt_inline_diff_keeps_the_sideways_scroll(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_inline_x", 9735);
    harness.show_full_diff(cx, 1);
    harness.set_diff_view(cx, DiffViewMode::Inline);
    harness.show(cx, true);
    harness.scroll_editor_to(cx, 230, px(0.0));
    cx.update(|_window, app| {
        harness.renderer.update(app, |pane, cx| {
            let y = pane.file_editor_scroll.offset().y;
            pane.file_editor_scroll.set_offset(point(px(-100.0), y));
            cx.notify();
        });
    });
    harness.settle(cx);
    assert_eq!(harness.scroll_x(cx), px(-100.0), "the fixture must scroll");
    let file = harness.workdir.join("main.rs");
    let saved = std::fs::read_to_string(&file).unwrap() + "new();\n";
    std::fs::write(&file, saved).expect("write fixture");

    harness.show_full_diff(cx, 2);

    let x =
        cx.update(|_window, app| uniform_list_offset(&harness.renderer.read(app).diff_scroll).x);
    assert_eq!(x, px(-100.0));
}

/// The last line has no newline and wraps past a whole viewport: a place in
/// unsaved lines below it is the end, not that line's start, and comes back
/// when the save lands.
#[gpui::test]
async fn a_place_past_a_long_last_line_opens_the_preview_at_its_end(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "edit_keeps_scroll_long_last_line", 9736);
    let short = 50;
    harness.save_landed(cx, |_| {
        format!(
            "{}{}",
            "short();\n".repeat(short),
            "wraps and wraps ".repeat(2000)
        )
    });
    harness.set_word_wrap(cx);
    harness.show(cx, true);
    harness.append_lines(cx, 100);
    let line = short + 30;
    let editor_row =
        cx.update(|_window, app| harness.renderer.read(app).file_editor_wrap.line_starts()[line]);
    harness.scroll_editor_to(cx, editor_row, px(0.0));

    harness.show(cx, false);

    let max = cx.update(|_window, app| {
        let pane = harness.renderer.read(app);
        uniform_list_max_offset(&pane.worktree_preview_scroll).height
    });
    assert_eq!(
        harness.preview_scroll_y(cx),
        max,
        "the end, past the long line's start"
    );
    let edited = cx.update(|_window, app| {
        harness
            .renderer
            .read(app)
            .file_editor_input
            .read(app)
            .text()
            .to_string()
    });
    harness.save_landed(cx, |_| edited);
    let wanted = cx.update(|_window, app| {
        harness
            .renderer
            .read(app)
            .diff_visual_ix_for_source_visible_ix(line)
    });
    assert_eq!(
        harness.preview_scroll_y(cx),
        harness.row_height(cx) * wanted as f32
    );
}

// TEMPORARY perf probe (review F12/F15): what the old restore's walk cost.
#[gpui::test]
async fn perf_probe_collapsed_row_walk(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "perf_probe_walk", 9790);
    harness.show_full_diff_with(
        cx,
        1,
        gitcomet_core::domain::DiffArea::Unstaged,
        100_000,
        "main.rs",
    );
    set_diff_content_mode_for_test(cx, &harness.view, DiffContentMode::Collapsed);
    harness.settle(cx);
    let (rows, walk) = cx.update(|_window, app| {
        let pane = harness.renderer.read(app);
        assert!(pane.is_collapsed_diff_projection_active());
        let rows = pane.diff_visible_len();
        let start = std::time::Instant::now();
        let mut lines = 0usize;
        for visible in 0..rows {
            if pane.hosted_line_numbers(visible).1.is_some() {
                lines += 1;
            }
        }
        assert!(lines > 0);
        (rows, start.elapsed())
    });
    // The old restore walked from row 0 to the line's row; the old leaving
    // probe walked up to 4,096 rows on every update.
    let per_row = walk / rows as u32;
    eprintln!(
        "PERF collapsed rows={rows} full walk={walk:?} per row={per_row:?} 4096 rows={:?}",
        per_row * 4096
    );
    // The new restore: leave Edit near the end of the collapsed diff.
    harness.show(cx, true);
    harness.scroll_editor_to(cx, 390, px(0.0));
    let start = std::time::Instant::now();
    harness.show_full_diff_with(
        cx,
        2,
        gitcomet_core::domain::DiffArea::Unstaged,
        100_000,
        "main.rs",
    );
    eprintln!(
        "PERF leave edit into the collapsed diff, whole settle={:?}",
        start.elapsed()
    );
}

#[gpui::test]
async fn scrolling_measured_editor_rows_reuses_the_wrap_projection(cx: &mut gpui::TestAppContext) {
    let (harness, cx) = Harness::open(cx, "wrapped_scroll_visits", 9793);
    harness.set_word_wrap(cx);
    harness.show(cx, true);
    harness.scroll_editor_to(cx, 50, px(0.0));
    harness.scroll_editor_to(cx, 0, px(0.0));
    let before = cx.update(|_, app| {
        let pane = harness.renderer.read(app);
        pane.file_editor_wrap.clone()
    });
    assert!(before.line_starts().len() >= LINES && before.line_starts()[100] > 100);
    let height = harness.row_height(cx);
    for ix in 0..60 {
        cx.update(|window, app| {
            harness.renderer.update(app, |pane, cx| {
                pane.file_editor_scroll
                    .set_offset(point(px(0.), -(height * (ix % 20) as f32)));
                cx.notify();
            });
            let _ = window.draw(app);
        });
    }
    cx.update(|_, app| {
        let pane = harness.renderer.read(app);
        let current = &pane.file_editor_wrap;
        let input = pane
            .file_editor_input
            .read(app)
            .wrap_projection(current.line_starts().len());
        assert_eq!(current.generation(), before.generation());
        assert!(std::ptr::eq(current.line_starts(), before.line_starts()));
        assert!(std::ptr::eq(current.line_starts(), input.line_starts()));
    });
}
