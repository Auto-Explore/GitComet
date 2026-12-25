use super::*;
use crate::view::conflict_resolver::document::MergeAction;
use gitcomet_core::merge::{MergeOptions, build_merge_plan_with_optional_base};
use gpui::context::AppContextEntity as _;
use gpui::{
    Bounds, Modifiers, MouseButton, Point, TestAppContext, VisualTestContext, point, px, size,
};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

mod aligning;
mod apart;
mod base;
mod blame;
mod borders;
mod cards;
mod deciding;
mod difftastic;
mod folding;
mod highlighting;
mod layout;
mod outline;
mod regrouping;
mod reopening;
mod scrolling;
mod searching;
mod simple;
mod unmarked;
mod wrapping;

const LOCAL: MergeSide = MergeSide::Local;
const REMOTE: MergeSide = MergeSide::Remote;

const COLUMNS: Option<MergeLayout> = Some(MergeLayout::Columns);
const STACKED: Option<MergeLayout> = Some(MergeLayout::Stacked);
const CARDS: Option<MergeLayout> = Some(MergeLayout::Cards);

/// A merge on screen.
struct Merging<'a> {
    view: Entity<MergeView>,
    cx: &'a mut VisualTestContext,
}

/// What a merge asks the pane around it for.
#[derive(Clone, Debug, PartialEq)]
enum Asked {
    Commit(String),
    HideBase,
    KeepBorders(Borders),
    Menu(Pane, Option<usize>),
}

fn merge(base: Option<&str>, local: &str, remote: &str) -> (MergeDocument, String) {
    let options = MergeOptions::default();
    let plan = build_merge_plan_with_optional_base(base, local, remote, &options);
    MergeDocument::from_plan(&plan, plan.line_ending)
}

/// A merge that can be shown.
fn prepared((document, result): (MergeDocument, String)) -> PreparedMerge {
    PreparedMerge::new(document, &result, None, 4)
}

/// `count` lines that all differ, with `line` in place of some of them.
fn numbered(count: usize, line: impl Fn(usize) -> Option<String>) -> String {
    (0..count)
        .map(|at| line(at).unwrap_or_else(|| format!("line {at}\n")))
        .collect()
}

impl<'a> Merging<'a> {
    fn open(cx: &'a mut TestAppContext, base: &str, local: &str, remote: &str) -> Self {
        Self::open_document(cx, merge(Some(base), local, remote))
    }

    fn open_document(cx: &'a mut TestAppContext, merge: (MergeDocument, String)) -> Self {
        Self::open_in(cx, merge, "merge.rs")
    }

    fn open_in(cx: &'a mut TestAppContext, merge: (MergeDocument, String), path: &str) -> Self {
        Self::open_as(cx, merge, path, true)
    }

    /// Open a merge whose colours have to be ready within a frame.
    fn open_with_budget(cx: &'a mut TestAppContext, merge: (MergeDocument, String)) -> Self {
        Self::open_as(cx, merge, "merge.rs", false)
    }

    fn open_as(
        cx: &'a mut TestAppContext,
        (document, result): (MergeDocument, String),
        path: &str,
        parse_without_budget: bool,
    ) -> Self {
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.activate();
            let theme = AppTheme::current(cx);
            let mut view = MergeView::new(theme, cx);
            view.parse_without_budget = parse_without_budget;
            view.show_as(
                MergeDisplay {
                    theme,
                    width: px(1200.0),
                    line_numbers: true,
                    tab_size: 4,
                    auto_advance: true,
                    base_pane: false,
                    layout: Some(MergeLayout::Columns),
                    collapse_unchanged: false,
                    ignored: IgnoredDifferences::default(),
                    engine: DiffEngine::LineByLine,
                    reveal_whitespace: false,
                    word_wrap: false,
                    scroll_sync: DiffScrollSync::Both,
                    borders: Borders::default(),
                    blame: false,
                    has_history: true,
                },
                cx,
            );
            view
        });
        cx.update(|_, app| crate::app::bind_text_input_keys_for_test(app));
        cx.simulate_resize(size(px(1200.0), px(760.0)));
        cx.run_until_parked();
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.open(prepared((document, result)), Path::new(path), cx);
            });
        });
        let mut merging = Self { view, cx };
        merging.draw();
        merging
    }

    fn draw(&mut self) {
        // An editor that scrolls to its caret asks for another frame.
        for _ in 0..2 {
            self.cx.run_until_parked();
            self.cx.update(|window, app| {
                window.refresh();
                let _ = window.draw(app);
            });
        }
    }

    /// Open the same merge anew, shown like this. As with a file, its texts
    /// are there before anything says how to show them.
    fn reopen_as(&mut self, change: impl FnOnce(&mut MergeDisplay)) {
        let mut display = self.read(|view, _| view.display.unwrap());
        change(&mut display);
        let texts = [Pane::Base, Pane::Local, Pane::Remote].map(|pane| self.text(pane));
        let (document, result) = merge(Some(&texts[0]), &texts[1], &texts[2]);
        self.view = self.update(|view, cx| {
            let path = Arc::clone(&view.path);
            cx.new(|cx| {
                let mut view = MergeView::new(display.theme, cx);
                view.parse_without_budget = true;
                view.open(prepared((document, result)), &path, cx);
                view.show_as(display, cx);
                view
            })
        });
    }

    /// Change how the merge is shown.
    fn show_as(&mut self, change: impl FnOnce(&mut MergeDisplay)) {
        self.update(|view, cx| {
            let mut display = view.display.unwrap();
            change(&mut display);
            view.show_as(display, cx);
        });
    }

    fn update<R>(&mut self, f: impl FnOnce(&mut MergeView, &mut Context<MergeView>) -> R) -> R {
        let result = self
            .cx
            .update(|_, app| self.view.update(app, |view, cx| f(view, cx)));
        self.draw();
        result
    }

    fn read<R>(&mut self, f: impl FnOnce(&MergeView, &gpui::App) -> R) -> R {
        self.cx.update(|_, app| f(self.view.read(app), app))
    }

    fn text(&mut self, pane: Pane) -> String {
        self.read(|view, cx| view.input(pane).read(cx).text().to_string())
    }

    fn result(&mut self) -> String {
        self.text(Pane::Result)
    }

    fn open_conflicts(&mut self) -> usize {
        self.read(|view, _| view.document().unwrap().open_conflict_count())
    }

    fn bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        self.cx.debug_bounds(selector.to_string().leak())
    }

    /// Where a button, a tag or a pane is. Fails when it is not drawn.
    fn find(&mut self, selector: &str) -> Bounds<Pixels> {
        self.bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not on screen"))
    }

    fn click(&mut self, selector: &str) {
        self.click_with(selector, Modifiers::default());
    }

    fn click_with(&mut self, selector: &str, modifiers: Modifiers) {
        let at = self.find(selector).center();
        self.cx.simulate_click(at, modifiers);
        self.draw();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.draw();
    }

    fn typing(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.draw();
    }

    /// The middle of a line in a pane, near the start of its text.
    fn line(&mut self, pane: Pane, line: usize) -> Point<Pixels> {
        self.read(|view, _| {
            let lines = view.placement.lines(pane).unwrap();
            let y = (lines.line_top(line) + lines.line_bottom(line)) / 2.0;
            let left = view.panes[pane.index()].scroll.bounds().left();
            point(left + px(4.0), view.window_y(pane, y))
        })
    }

    /// Put the caret of the result into a line.
    fn click_line(&mut self, line: usize) {
        let at = self.line(Pane::Result, line);
        self.cx.simulate_click(at, Modifiers::default());
        self.draw();
    }

    /// Select whole lines of a pane with the mouse.
    fn select(&mut self, pane: Pane, lines: Range<usize>) {
        let (start, end) = (self.line(pane, lines.start), self.line(pane, lines.end - 1));
        let end = point(self.text_area(pane).right() - px(20.0), end.y);
        self.drag(point(start.x - px(3.0), start.y), end);
    }

    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        let (left, none) = (MouseButton::Left, Modifiers::default());
        self.cx.simulate_mouse_down(from, left, none);
        self.cx.simulate_mouse_move(to, Some(left), none);
        self.cx.simulate_mouse_up(to, left, none);
        self.draw();
    }

    fn right_click(&mut self, at: Point<Pixels>) {
        let (right, none) = (MouseButton::Right, Modifiers::default());
        self.cx.simulate_mouse_down(at, right, none);
        self.cx.simulate_mouse_up(at, right, none);
        self.draw();
    }

    /// Everything the merge asks for from now on.
    fn asked_for(&mut self) -> Rc<RefCell<Vec<Asked>>> {
        let asked = Rc::new(RefCell::new(Vec::new()));
        self.cx.update(|_, app| {
            let asked = Rc::clone(&asked);
            app.subscribe(&self.view, move |_, event, _| match event {
                MergeEvent::HideBasePane => asked.borrow_mut().push(Asked::HideBase),
                MergeEvent::BordersMoved(borders) => {
                    asked.borrow_mut().push(Asked::KeepBorders(*borders));
                }
                MergeEvent::Menu { pane, change, .. } => {
                    asked.borrow_mut().push(Asked::Menu(*pane, *change));
                }
                MergeEvent::ShowCommit(commit) => {
                    asked.borrow_mut().push(Asked::Commit(commit.to_string()));
                }
                MergeEvent::Changed => {}
            })
            .detach();
        });
        asked
    }

    fn selected(&mut self) -> Option<usize> {
        self.read(|view, _| view.selected())
    }

    /// What is said about something that the pointer rests on.
    fn tooltip(&mut self, selector: &'static str) -> String {
        let tooltip = crate::kit::test_support::hover_tooltip(self.cx, selector);
        tooltip.expect("a tooltip").to_string()
    }

    fn wheel(&mut self, at: Point<Pixels>, lines: f32) {
        self.cx.simulate_event(gpui::ScrollWheelEvent {
            position: at,
            delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-20.0 * lines))),
            ..Default::default()
        });
        self.draw();
    }

    /// Scroll every pane to the top.
    fn go_to_top(&mut self) {
        self.update(|view, cx| {
            for pane in &view.panes {
                pane.scroll.set_offset(Point::default());
            }
            cx.notify();
        });
    }

    fn scroll_top(&mut self, pane: Pane) -> f32 {
        self.read(|view, _| f32::from(-view.panes[pane.index()].scroll.offset().y))
    }
}
