//! A press held in place: a control that acts on a click can do something
//! else when the button stays down, as a browser's Back button lists where
//! it leads.
//!
//! The hold fires once, [`HOLD_DELAY`] after the press, while the button is
//! still down. The press is then the hold's: its release completes no click.

use crate::click::HoldPress;
use gpui::{App, Bounds, Pixels, Point, Task, Window};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// How long a press lasts before it is a hold.
pub const HOLD_DELAY: Duration = Duration::from_millis(400);

/// The press a control is timing. Owned by the view that draws the control,
/// since the control itself is rebuilt every frame.
#[derive(Clone, Default)]
pub struct HoldGesture {
    waiting: Rc<RefCell<Option<Task<()>>>>,
}

pub trait HoldExt: Sized {
    /// Calls `handler` with the press position once the left button has been
    /// held down for [`HOLD_DELAY`] on an element that acts on a click
    /// (`click::on_click` or a control's `on_activate`).
    fn on_hold(
        self,
        gesture: &HoldGesture,
        handler: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self;
}

type HoldHandler = dyn Fn(Point<Pixels>, &mut Window, &mut App);

pub(crate) struct HoldAction {
    gesture: HoldGesture,
    handler: Box<HoldHandler>,
    pub(crate) bounds: Cell<Bounds<Pixels>>,
}

impl HoldAction {
    pub(crate) fn new(
        gesture: &HoldGesture,
        handler: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            gesture: gesture.clone(),
            handler: Box::new(handler),
            bounds: Cell::default(),
        }
    }

    pub(crate) fn start(
        &self,
        press: Rc<HoldPress>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let gesture = Rc::downgrade(&self.gesture.waiting);
        *self.gesture.waiting.borrow_mut() = Some(window.spawn(cx, async move |cx| {
            cx.background_executor().timer(HOLD_DELAY).await;
            let _ = cx.update(|window, cx| {
                if let Some(action) = press.action()
                    && gesture.ptr_eq(&Rc::downgrade(&action.gesture.waiting))
                    && action.bounds.get().contains(&window.mouse_position())
                    && press.consume(window, cx)
                {
                    (action.handler)(position, window, cx);
                }
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::refresh_and_draw;
    use gpui::{
        Context, Modifiers, MouseButton, Render, TestAppContext, div, point, prelude::*, px,
    };

    #[derive(Default)]
    struct Fixture {
        gesture: HoldGesture,
        clicks: usize,
        holds: usize,
        child: bool,
        child_clicks: usize,
    }

    impl Render for Fixture {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let view = cx.entity();
            let control = crate::click::on_click(
                div().id("control").w(px(100.0)).h(px(40.0)),
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.clicks += 1),
            )
            .on_hold(&self.gesture, move |_, _, cx| {
                view.update(cx, |this, _| this.holds += 1)
            });
            let control = control.when(self.child, |control| {
                control.child(crate::click::on_click(
                    div().id("child").size_full(),
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.child_clicks += 1),
                ))
            });
            div().size_full().child(control)
        }
    }

    fn press(cx: &mut gpui::VisualTestContext, at: Point<Pixels>) {
        cx.simulate_mouse_move(at, None, Modifiers::default());
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    }

    fn release(cx: &mut gpui::VisualTestContext, at: Point<Pixels>) {
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
    }

    fn held_for(cx: &mut gpui::VisualTestContext, time: Duration) {
        cx.executor().advance_clock(time);
        cx.run_until_parked();
    }

    #[gpui::test]
    fn test_a_press_held_fires_the_hold_once_and_no_click(cx: &mut TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, _| Fixture::default());
        refresh_and_draw(cx);
        let inside = point(px(20.0), px(20.0));

        press(cx, inside);
        view.update(cx, |_, cx| cx.notify());
        refresh_and_draw(cx);
        held_for(cx, HOLD_DELAY - Duration::from_millis(1));
        assert_eq!(view.read_with(cx, |this, _| this.holds), 0);
        held_for(cx, Duration::from_millis(1));
        held_for(cx, HOLD_DELAY * 3);
        assert_eq!(view.read_with(cx, |this, _| this.holds), 1);

        release(cx, inside);
        assert_eq!(
            view.read_with(cx, |this, _| this.clicks),
            0,
            "the release belongs to the hold"
        );
    }

    #[gpui::test]
    fn test_a_press_released_early_is_a_click_and_no_hold(cx: &mut TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, _| Fixture::default());
        refresh_and_draw(cx);
        let inside = point(px(20.0), px(20.0));

        press(cx, inside);
        held_for(cx, HOLD_DELAY / 2);
        release(cx, inside);
        held_for(cx, HOLD_DELAY);
        assert_eq!(
            view.read_with(cx, |this, _| (this.clicks, this.holds)),
            (1, 0)
        );
    }

    #[gpui::test]
    fn test_an_old_timer_cannot_take_a_repeated_press_at_the_same_position(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = cx.add_window_view(|_, _| Fixture::default());
        refresh_and_draw(cx);
        let at = point(px(20.0), px(20.0));

        press(cx, at);
        held_for(cx, HOLD_DELAY / 2);
        release(cx, at);
        // The second press is on a control with a wait of its own, and is
        // still down when the first press would have become a hold.
        let first_wait = view.update(cx, |this, _| std::mem::take(&mut this.gesture));
        refresh_and_draw(cx);
        press(cx, at);
        held_for(cx, HOLD_DELAY * 3 / 4);
        drop(first_wait);
        assert_eq!(
            view.read_with(cx, |this, _| this.holds),
            0,
            "the first press was released"
        );
        release(cx, at);
        assert_eq!(view.read_with(cx, |this, _| this.clicks), 2);
    }

    #[gpui::test]
    fn a_hold_cannot_consume_the_next_windows_press(cx: &mut TestAppContext) {
        let mut other = cx.clone();
        let (first, left) = cx.add_window_view(|_, _| Fixture::default());
        let (second, right) = other.add_window_view(|_, _| Fixture::default());
        refresh_and_draw(left);
        refresh_and_draw(right);
        let at = point(px(20.0), px(20.0));
        press(left, at);
        held_for(left, HOLD_DELAY / 2);
        release(left, at);
        press(right, at);
        held_for(right, HOLD_DELAY / 2);
        assert_eq!(
            first.read_with(left, |view, _| (view.clicks, view.holds)),
            (1, 0)
        );
        assert_eq!(second.read_with(right, |view, _| view.holds), 0);
        held_for(right, HOLD_DELAY / 2);
        release(right, at);
        assert_eq!(
            second.read_with(right, |view, _| (view.clicks, view.holds)),
            (0, 1)
        );
    }

    #[gpui::test]
    fn a_childs_click_cannot_start_its_parents_hold(cx: &mut TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, _| Fixture {
            child: true,
            ..Fixture::default()
        });
        refresh_and_draw(cx);
        let at = point(px(20.0), px(20.0));
        press(cx, at);
        held_for(cx, HOLD_DELAY);
        release(cx, at);
        assert_eq!(
            view.read_with(cx, |view, _| (view.child_clicks, view.clicks, view.holds)),
            (1, 0, 0)
        );
    }

    #[gpui::test]
    fn dragging_off_cancels_the_hold_even_after_returning(cx: &mut TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, _| Fixture::default());
        refresh_and_draw(cx);
        let at = point(px(20.0), px(20.0));
        press(cx, at);
        held_for(cx, HOLD_DELAY / 2);
        cx.simulate_mouse_move(
            point(px(300.0), px(300.0)),
            Some(MouseButton::Left),
            Modifiers::default(),
        );
        cx.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::default());
        held_for(cx, HOLD_DELAY);
        release(cx, at);
        assert_eq!(
            view.read_with(cx, |view, _| (view.clicks, view.holds)),
            (1, 0)
        );
    }

    #[gpui::test]
    fn test_a_press_released_off_the_control_is_no_hold(cx: &mut TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, _| Fixture::default());
        refresh_and_draw(cx);

        press(cx, point(px(20.0), px(20.0)));
        release(cx, point(px(300.0), px(300.0)));
        held_for(cx, HOLD_DELAY);
        assert_eq!(
            view.read_with(cx, |this, _| (this.clicks, this.holds)),
            (0, 0)
        );
    }
}
