//! Measures the merge tool: the work on the whole file when a merge opens, and
//! the frames after that.

use super::{MergeDisplay, MergeLayout, MergeView, Pane, PreparedMerge};
use crate::theme::AppTheme;
use crate::view::conflict_resolver::document::{
    MarkerStyle, MergeAction, MergeDocument, MergeSide,
};
use crate::view::panes::diff::diff_search::{DiffSearchMatcher, DiffSearchOptions};
use gitcomet_core::conflict_session::{ConflictPayload, ConflictSession};
use gitcomet_core::domain::FileConflictKind;
use gpui::context::AppContextWindow as _;
use gpui::{
    AnyWindowHandle, App, Entity, InputEvent as _, ScrollDelta, ScrollWheelEvent, TestAppContext,
    TouchPhase, Window, point, px,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How big a merge is.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MergeToolMetrics {
    pub lines: u64,
    pub changes: u64,
    pub conflicts: u64,
}

/// A merge of a made-up Rust file in a window of its own.
pub struct MergeToolFixture {
    base: Arc<str>,
    local: Arc<str>,
    remote: Arc<str>,
    view: Entity<MergeView>,
    window: AnyWindowHandle,
    cx: TestAppContext,
    is_going_up: bool,
}

impl MergeToolFixture {
    /// Half of the `changes` are conflicts. The others come from one side.
    pub fn new(lines: usize, changes: usize) -> Self {
        let [base, local, remote] = [0, 1, 2].map(|side| made_up_file(side, lines, changes));
        let mut cx = TestAppContext::single();
        let window = cx.add_window(|_, cx| {
            let theme = AppTheme::gitcomet_dark();
            let mut view = MergeView::new(theme, cx);
            let display = MergeDisplay {
                theme,
                width: px(1600.0),
                line_numbers: true,
                tab_size: 4,
                auto_advance: true,
                base_pane: false,
                layout: Some(MergeLayout::Columns),
                collapse_unchanged: false,
                ignored: Default::default(),
                engine: Default::default(),
                reveal_whitespace: false,
                word_wrap: false,
                scroll_sync: Default::default(),
                borders: Default::default(),
                blame: false,
                has_history: false,
            };
            view.show_as(display, cx);
            view
        });
        let view = window.root(&mut cx).expect("the window");
        let mut fixture = Self {
            base,
            local,
            remote,
            view,
            window: window.into(),
            cx,
            is_going_up: false,
        };
        fixture.show();
        // The colours of a big file are ready a moment later.
        fixture.cx.run_until_parked();
        fixture
    }

    pub fn metrics(&self) -> MergeToolMetrics {
        self.view.read_with(&self.cx, |view, cx| {
            let document = view.document().expect("a merge");
            let result = view.input(Pane::Result).read(cx).text_snapshot();
            MergeToolMetrics {
                lines: result.line_count() as u64,
                changes: document.changes().len() as u64,
                conflicts: document.conflict_count() as u64,
            }
        })
    }

    /// From the three texts to the changes between them, the result and the
    /// texts for the editors. Returns the length of the result.
    pub fn open(&self) -> usize {
        self.merge().document.result_len()
    }

    fn merge(&self) -> PreparedMerge {
        let [base, local, remote] = [&self.base, &self.local, &self.remote]
            .map(|text| ConflictPayload::Text(Arc::clone(text)));
        let session = ConflictSession::from_stage_inputs(
            PathBuf::from("merge.rs"),
            FileConflictKind::BothModified,
            base,
            local,
            remote,
        );
        let merge = MergeDocument::from_session(&session, None);
        let (document, result, _) = merge.expect("a merge plan");
        PreparedMerge::new(document, &result, None, 4)
    }

    /// Open the merge and draw its first frame.
    pub fn show(&mut self) {
        let merge = self.merge();
        self.frame(|view, _, app| {
            view.update(app, |view, cx| view.open(merge, Path::new("merge.rs"), cx));
        });
    }

    /// Turn the wheel over the result and draw.
    pub fn scroll(&mut self) {
        let is_going_up = self.is_going_up;
        self.is_going_up = self.frame(|view, window, app| {
            let scroll = view.read(app).panes[Pane::Result.index()].scroll.clone();
            let by = if is_going_up { 60.0 } else { -60.0 };
            let event = ScrollWheelEvent {
                position: scroll.bounds().center(),
                delta: ScrollDelta::Pixels(point(px(0.0), px(by))),
                modifiers: Default::default(),
                touch_phase: TouchPhase::Moved,
            };
            window.dispatch_event(event.to_platform_input(), app);
            let top = -scroll.offset().y;
            if is_going_up {
                top > px(0.0)
            } else {
                top >= scroll.max_offset().y
            }
        });
    }

    /// Hide the lines that no side changed, or show them.
    pub fn collapse_unchanged(&mut self, collapse_unchanged: bool) {
        self.show_as(|display| display.collapse_unchanged = collapse_unchanged);
    }

    /// Let long lines go on below, or beyond the edge. Draws nothing when they
    /// do already.
    pub fn word_wrap(&mut self, word_wrap: bool) {
        let display = self.view.read_with(&self.cx, |view, _| view.display);
        if display.is_some_and(|display| display.word_wrap != word_wrap) {
            self.show_as(|display| display.word_wrap = word_wrap);
        }
    }

    /// Change how the merge is shown and draw.
    fn show_as(&mut self, change: impl FnOnce(&mut MergeDisplay)) {
        self.frame(|view, _, app| {
            view.update(app, |view, cx| {
                let mut display = view.display.expect("a merge on screen");
                change(&mut display);
                view.show_as(display, cx);
            });
        });
    }

    /// Take a side of a conflict in the middle of the file, and take it back.
    pub fn decide(&mut self) {
        for action in [MergeAction::TakeOnly(MergeSide::Local), MergeAction::Reopen] {
            self.frame(|view, _, app| {
                view.update(app, |view, cx| {
                    let document = view.document().expect("a merge");
                    let middle = document.conflict(document.conflict_count() / 2);
                    view.decide(middle.expect("a conflict"), action, cx);
                });
            });
        }
    }

    /// Type a letter in the middle of the file, and take it back.
    pub fn type_letter(&mut self) {
        for (removed, inserted) in [(0, "x"), (1, "")] {
            self.frame(|view, _, app| {
                let result = view.read(app).input(Pane::Result).clone();
                result.update(app, |input, cx| {
                    let text = input.text_snapshot().rope();
                    let at = text.line_range(text.line_count() / 2).start;
                    input.replace_utf8_range_preserving_view(at..at + removed, inserted, cx);
                });
            });
        }
    }

    /// Search all of the texts. Returns how many matches there are.
    pub fn search(&self, query: &str) -> usize {
        let matcher = DiffSearchMatcher::new(query, DiffSearchOptions::default());
        self.view.read_with(&self.cx, |view, cx| {
            let texts = view.texts(cx).expect("a merge");
            texts.matches(&matcher, usize::MAX).len()
        })
    }

    /// The text to save while conflicts are open.
    pub fn save(&self) -> String {
        self.view.read_with(&self.cx, |view, cx| {
            let result = view.result(cx).expect("a merge");
            result.text_with_markers(&MarkerStyle::default())
        })
    }

    /// Change something and draw a frame.
    fn frame<R>(
        &mut self,
        change: impl FnOnce(&Entity<MergeView>, &mut Window, &mut App) -> R,
    ) -> R {
        let view = self.view.clone();
        self.cx
            .update_window(self.window, |_, window, app| {
                let result = change(&view, window, app);
                // A test window paints when this update ends.
                window.refresh();
                result
            })
            .expect("the window")
    }
}

/// The text of the base (0), of Local (1) or of Remote (2).
fn made_up_file(side: usize, lines: usize, changes: usize) -> Arc<str> {
    let every = (lines / changes.max(1)).max(2);
    let line = |at: usize| {
        let change = at / every;
        let is_changed = at % every == every / 2
            && change < changes
            && match change % 4 {
                1 => side == 1,
                3 => side == 2,
                _ => side != 0,
            };
        if is_changed {
            format!("    let changed_{at}: usize = side_{side}(value_{change}); // changed\n")
        } else {
            format!("    let value_{at}: usize = compute_{at}(shared, \"text {at}\");\n")
        }
    };
    (0..lines).map(line).collect::<String>().into()
}

#[cfg(test)]
#[test]
fn the_fixture_merges_what_it_says() {
    let mut fixture = MergeToolFixture::new(2_000, 100);
    let metrics = MergeToolMetrics {
        lines: 2_001,
        changes: 100,
        conflicts: 50,
    };
    assert_eq!(fixture.metrics(), metrics);
    let before = fixture.save();
    assert_eq!(before.matches("<<<<<<<").count(), 50);
    fixture.decide();
    fixture.type_letter();
    for _ in 0..3 {
        fixture.scroll();
    }
    assert_eq!(fixture.save(), before);
    assert!(fixture.search("changed_") > 100);
}
