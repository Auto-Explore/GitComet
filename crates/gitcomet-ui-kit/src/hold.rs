//! A press held in place: a control that acts on a click can do something
//! else when the button stays down, as a browser's Back button lists where
//! it leads.
//!
//! The hold fires once, [`HOLD_DELAY`] after the press, while the button is
//! still down. The press is then the hold's: its release completes no click.

use crate::click::{HoldControl, HoldPress};
use gpui::{App, Bounds, IntoElement, Pixels, Point, Task, Window};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

/// How long a press lasts before it is a hold.
pub const HOLD_DELAY: Duration = Duration::from_millis(400);

/// The press a control is timing. Owned by the view that draws the control,
/// since the control itself is rebuilt every frame.
#[derive(Clone, Default)]
pub struct HoldGesture {
    waiting: Rc<RefCell<Option<Task<()>>>>,
}

impl HoldGesture {
    pub(crate) fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.waiting, &other.waiting)
    }
}

pub trait HoldExt: IntoElement {
    /// Finish a paired click control with a hold action. Configure the primary
    /// click, disabled state, and other modifiers before attaching the hold.
    /// The handler receives the press position after [`HOLD_DELAY`].
    fn on_hold(
        self,
        gesture: &HoldGesture,
        handler: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement<Element = Self::Element>;
}

type HoldHandler = dyn Fn(Point<Pixels>, &mut Window, &mut App);

pub(crate) struct HoldAction {
    gesture: HoldGesture,
    handler: Box<HoldHandler>,
    bounds: Cell<Bounds<Pixels>>,
    control: RefCell<Weak<HoldControl>>,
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
            control: RefCell::default(),
        }
    }

    pub(crate) fn bind(self: &Rc<Self>, bounds: Bounds<Pixels>, window: &mut Window) {
        self.bounds.set(bounds);
        *self.control.borrow_mut() = HoldControl::bind(window, &self.gesture, self);
    }

    pub(crate) fn on_press_capture(&self, cx: &mut App) {
        HoldControl::on_press_capture(self.control.borrow().clone(), cx);
    }

    pub(crate) fn cancel_wait(&self) {
        self.gesture.waiting.borrow_mut().take();
    }

    pub(crate) fn start(
        &self,
        press: Rc<HoldPress>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        *self.gesture.waiting.borrow_mut() = Some(window.spawn(cx, async move |cx| {
            cx.background_executor().timer(HOLD_DELAY).await;
            let _ = cx.update(|window, cx| {
                if let Some(action) = press.action()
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
    use crate::interaction::{ControlActivation, ControlInteractionExt};
    use crate::test_support::refresh_and_draw;
    use crate::test_support::{TestWindows as _, VisualTestContext};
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
        child_hold: Option<HoldGesture>,
        disabled: bool,
        hidden: bool,
    }

    impl Render for Fixture {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let view = cx.entity();
            let control = div().id("control").w(px(100.0)).h(px(40.0));
            let control = if self.disabled {
                control
            } else {
                crate::click::on_click(
                    control,
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.clicks += 1),
                )
            };
            let control = control.when(self.child, |control| {
                control.child(crate::click::on_click(
                    div().id("child").size_full(),
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.child_clicks += 1),
                ))
            });
            let control = control.when_some(self.child_hold.as_ref(), |control, gesture| {
                control.child(
                    div()
                        .id("inactive_child")
                        .size_full()
                        .on_activate(true, ControlActivation::Action, |_, _, _| unreachable!())
                        .on_hold(gesture, |_, _, _| {
                            panic!("the child did not acquire the press")
                        }),
                )
            });
            div().size_full().when(!self.hidden, |root| {
                root.child(control.on_hold(&self.gesture, move |_, _, cx| {
                    view.update(cx, |this, _| this.holds += 1)
                }))
            })
        }
    }

    fn press(cx: &mut VisualTestContext, at: Point<Pixels>) {
        cx.simulate_mouse_move(at, None, Modifiers::default());
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    }

    fn release(cx: &mut VisualTestContext, at: Point<Pixels>) {
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
    }

    fn held_for(cx: &mut VisualTestContext, time: Duration) {
        cx.advance_clock(time);
        cx.run_until_parked();
    }

    #[gpui::test]
    fn only_controls_with_a_hold_handler_look_up_hold_state_on_draw(cx: &mut TestAppContext) {
        let (view, cx) = cx.open_view(|_, _| Fixture::default());
        refresh_and_draw(cx);
        crate::click::HOLD_STATE_LOOKUPS.with(|count| count.set(0));
        refresh_and_draw(cx);
        let parent_lookups = crate::click::HOLD_STATE_LOOKUPS.with(|count| count.replace(0));
        assert!(parent_lookups > 0);

        view.update(cx, |view, cx| {
            view.child = true;
            cx.notify();
        });
        refresh_and_draw(cx);
        crate::click::HOLD_STATE_LOOKUPS.with(|count| count.set(0));
        refresh_and_draw(cx);
        assert_eq!(
            crate::click::HOLD_STATE_LOOKUPS.with(|count| count.get()),
            parent_lookups,
            "adding a click-only child should add no hold lookup"
        );
    }

    #[gpui::test]
    fn test_a_press_held_fires_the_hold_once_and_no_click(cx: &mut TestAppContext) {
        let (view, cx) = cx.open_view(|_, _| Fixture::default());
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
        let (view, cx) = cx.open_view(|_, _| Fixture::default());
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
    fn a_secondary_release_leaves_the_left_hold_armed(cx: &mut TestAppContext) {
        let (view, cx) = cx.open_view(|_, _| Fixture::default());
        refresh_and_draw(cx);
        let at = point(px(20.0), px(20.0));

        press(cx, at);
        held_for(cx, HOLD_DELAY / 2);
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        held_for(cx, HOLD_DELAY / 2);
        release(cx, at);
        assert_eq!(
            view.read_with(cx, |view, _| (view.clicks, view.holds)),
            (0, 1)
        );
    }

    #[gpui::test]
    fn a_short_press_on_a_hold_control_survives_a_secondary_release(cx: &mut TestAppContext) {
        let (view, cx) = cx.open_view(|_, _| Fixture::default());
        refresh_and_draw(cx);
        let at = point(px(20.0), px(20.0));
        press(cx, at);
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        release(cx, at);
        release(cx, at);
        held_for(cx, HOLD_DELAY);
        assert_eq!(
            view.read_with(cx, |view, _| (view.clicks, view.holds)),
            (1, 0)
        );
    }

    #[gpui::test]
    fn a_recovered_click_cannot_reach_a_remounted_control(cx: &mut TestAppContext) {
        let (view, cx) = cx.open_view(|_, _| Fixture::default());
        refresh_and_draw(cx);
        let at = point(px(20.0), px(20.0));
        press(cx, at);
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        for hidden in [true, false] {
            view.update(cx, |view, cx| {
                view.hidden = hidden;
                cx.notify();
            });
            refresh_and_draw(cx);
        }
        release(cx, at);
        assert_eq!(
            view.read_with(cx, |view, _| (view.clicks, view.holds)),
            (0, 0)
        );
        press(cx, at);
        release(cx, at);
        assert_eq!(view.read_with(cx, |view, _| view.clicks), 1);
    }

    #[gpui::test]
    fn a_child_without_a_primary_action_leaves_its_parents_hold_armed(cx: &mut TestAppContext) {
        let (view, cx) = cx.open_view(|_, _| Fixture {
            child_hold: Some(HoldGesture::default()),
            ..Fixture::default()
        });
        refresh_and_draw(cx);
        let at = point(px(20.0), px(20.0));
        press(cx, at);
        held_for(cx, HOLD_DELAY);
        release(cx, at);
        assert_eq!(
            view.read_with(cx, |view, _| (view.clicks, view.holds)),
            (0, 1)
        );
    }

    #[gpui::test]
    fn disabling_a_held_control_cancels_the_wait(cx: &mut TestAppContext) {
        let (view, cx) = cx.open_view(|_, _| Fixture::default());
        refresh_and_draw(cx);
        let at = point(px(20.0), px(20.0));
        press(cx, at);
        view.update(cx, |view, cx| {
            view.disabled = true;
            cx.notify();
        });
        refresh_and_draw(cx);
        held_for(cx, HOLD_DELAY);
        release(cx, at);
        assert_eq!(
            view.read_with(cx, |view, _| (view.clicks, view.holds)),
            (0, 0)
        );
    }

    #[gpui::test]
    fn a_replaced_hold_cannot_resume_after_its_gesture_returns(cx: &mut TestAppContext) {
        let (view, cx) = cx.open_view(|_, _| Fixture::default());
        refresh_and_draw(cx);
        let at = point(px(20.0), px(20.0));
        press(cx, at);
        let previous = view.update(cx, |view, _| std::mem::take(&mut view.gesture));
        refresh_and_draw(cx);
        view.update(cx, |view, _| view.gesture = previous);
        refresh_and_draw(cx);
        held_for(cx, HOLD_DELAY);
        assert_eq!(view.read_with(cx, |view, _| view.holds), 0);
    }

    #[gpui::test]
    fn test_an_old_timer_cannot_take_a_repeated_press_at_the_same_position(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = cx.open_view(|_, _| Fixture::default());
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
        let (first, left) = cx.open_view(|_, _| Fixture::default());
        let (second, right) = other.open_view(|_, _| Fixture::default());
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
        let (view, cx) = cx.open_view(|_, _| Fixture {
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
        for stray_release in [false, true] {
            let (view, cx) = cx.open_view(|_, _| Fixture::default());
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
            if stray_release {
                cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
            }
            held_for(cx, HOLD_DELAY);
            release(cx, at);
            assert_eq!(
                view.read_with(cx, |view, _| (view.clicks, view.holds)),
                (1, 0)
            );
        }
    }

    #[gpui::test]
    fn test_a_press_released_off_the_control_is_no_hold(cx: &mut TestAppContext) {
        let (view, cx) = cx.open_view(|_, _| Fixture::default());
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
