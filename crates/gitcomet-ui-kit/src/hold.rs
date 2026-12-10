//! A press held in place: a control that acts on a click can do something
//! else when the button stays down, as a browser's Back button lists where
//! it leads.
//!
//! The hold fires once, [`HOLD_DELAY`] after the press, while the button is
//! still down. The press is then the hold's: its release completes no click.

use gpui::{App, MouseButton, Pixels, Point, Stateful, Task, Window, prelude::*};
use std::cell::RefCell;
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

impl<E: InteractiveElement> HoldExt for Stateful<E> {
    fn on_hold(
        self,
        gesture: &HoldGesture,
        handler: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        let handler = Rc::new(handler);
        let gesture = gesture.clone();
        self.on_mouse_down(MouseButton::Left, move |event, window, cx| {
            let position = event.position;
            let handler = handler.clone();
            // A new press replaces, and so cancels, the wait of the last.
            *gesture.waiting.borrow_mut() = Some(window.spawn(cx, async move |cx| {
                cx.background_executor().timer(HOLD_DELAY).await;
                let _ = cx.update(|window, cx| {
                    // The click layer forgets the press when it is released;
                    // a press it holds now may be a later one elsewhere.
                    if !crate::click::is_pending_from(position, cx) {
                        return;
                    }
                    crate::click::reset(cx);
                    handler(position, window, cx);
                });
            }));
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::refresh_and_draw;
    use gpui::{Context, Modifiers, Render, TestAppContext, div, point, px};

    #[derive(Default)]
    struct Fixture {
        gesture: HoldGesture,
        clicks: usize,
        holds: usize,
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
    fn test_a_later_press_elsewhere_is_not_the_hold(cx: &mut TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, _| Fixture::default());
        refresh_and_draw(cx);
        let (first, second) = (point(px(20.0), px(20.0)), point(px(60.0), px(20.0)));

        press(cx, first);
        held_for(cx, HOLD_DELAY / 2);
        release(cx, first);
        // The second press is on a control with a wait of its own, and is
        // still down when the first press would have become a hold.
        let first_wait = view.update(cx, |this, _| std::mem::take(&mut this.gesture));
        refresh_and_draw(cx);
        press(cx, second);
        held_for(cx, HOLD_DELAY * 3 / 4);
        drop(first_wait);
        assert_eq!(
            view.read_with(cx, |this, _| this.holds),
            0,
            "the first press was released"
        );
        release(cx, second);
        assert_eq!(view.read_with(cx, |this, _| this.clicks), 2);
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
