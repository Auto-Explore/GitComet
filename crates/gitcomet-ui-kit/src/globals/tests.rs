use super::*;
use gpui::{Empty, Render, TestAppContext, Window};
use std::cell::Cell;
use std::rc::Rc;

#[derive(Default)]
struct Silent(u32);
crate::global_state!(Silent);

#[derive(Default)]
struct Observed(u32);
crate::observed_global_state!(Observed);

/// Reads both states while rendering, as a view does, and counts its renders.
struct Reader(Rc<Cell<usize>>);

impl Render for Reader {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.0.set(self.0.get() + 1);
        let _ = cx.try_read_global::<Silent>().map(|state| state.0);
        let _ = cx.try_read_global::<Observed>().map(|state| state.0);
        Empty
    }
}

/// Counts the changes of the observed state it subscribed to.
struct Subscriber {
    changes: usize,
    _subscription: Subscription,
}

impl Subscriber {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            changes: 0,
            _subscription: subscribe::<Observed, _>(cx, |this, _| this.changes += 1),
        }
    }
}

fn changes(subscriber: &gpui::Entity<Subscriber>, cx: &mut TestAppContext) -> usize {
    cx.run_until_parked();
    subscriber.read_with(cx, |subscriber, _| subscriber.changes)
}

#[gpui::test]
fn no_write_redraws_a_view_that_read_the_state(cx: &mut TestAppContext) {
    cx.update(|cx| {
        set(cx, Silent(1));
        set(cx, Observed(1));
    });
    let renders = Rc::new(Cell::new(0));
    let counter = Rc::clone(&renders);
    cx.add_window(move |_, _| Reader(counter));
    // A second window: a notify would redraw readers in every window.
    cx.add_window(|_, _| Empty);
    cx.run_until_parked();
    assert_eq!(renders.get(), 1);

    cx.update(|cx| {
        set(cx, Silent(2));
        update::<Silent, _>(cx, |state| state.0 += 1);
        update_default::<Silent, _>(cx, |state| state.0 += 1);
        set(cx, Observed(2));
        update::<Observed, _>(cx, |state| state.0 += 1);
        assert_eq!(cx.try_read_global::<Silent>().map(|state| state.0), Some(4));
        assert_eq!(
            cx.try_read_global::<Observed>().map(|state| state.0),
            Some(3)
        );
    });
    cx.run_until_parked();
    assert_eq!(renders.get(), 1, "a write redrew a view that only read");
}

#[gpui::test]
fn subscribers_hear_each_write_of_their_state_only(cx: &mut TestAppContext) {
    let subscriber = cx.new(Subscriber::new);
    assert_eq!(changes(&subscriber, cx), 0, "subscribing is not a write");

    // The first `set` lands on the state `subscribe` stored, keeping it attached.
    cx.update(|cx| set(cx, Observed(1)));
    assert_eq!(changes(&subscriber, cx), 1);
    cx.update(|cx| update::<Observed, _>(cx, |state| state.0 += 1));
    assert_eq!(changes(&subscriber, cx), 2);
    cx.update(|cx| update_default::<Observed, _>(cx, |state| state.0 += 1));
    assert_eq!(changes(&subscriber, cx), 3);

    cx.update(|cx| set(cx, Silent(1)));
    assert_eq!(changes(&subscriber, cx), 3, "another state's write");
}

#[gpui::test]
fn update_if_tells_subscribers_only_of_a_write(cx: &mut TestAppContext) {
    let subscriber = cx.new(Subscriber::new);
    let read = cx.update(|cx| update_if::<Observed, _>(cx, |state| (state.0, false)));
    assert_eq!(read, Some(0));
    assert_eq!(changes(&subscriber, cx), 0, "nothing was written");

    let wrote = cx.update(|cx| {
        update_if::<Observed, _>(cx, |state| {
            state.0 = 5;
            (state.0, true)
        })
    });
    assert_eq!(wrote, Some(5));
    assert_eq!(changes(&subscriber, cx), 1);
}

#[gpui::test]
fn on_change_runs_after_each_write(cx: &mut TestAppContext) {
    let heard = Rc::new(Cell::new(0));
    let counter = Rc::clone(&heard);
    let subscription = cx.update(|cx| {
        on_change::<Observed>(cx, move |cx| {
            let value = cx.try_read_global::<Observed>().map(|state| state.0);
            counter.set(value.unwrap_or_default());
        })
    });
    cx.update(|cx| set(cx, Observed(7)));
    cx.run_until_parked();
    assert_eq!(heard.get(), 7);

    drop(subscription);
    cx.update(|cx| set(cx, Observed(8)));
    cx.run_until_parked();
    assert_eq!(heard.get(), 7, "a dropped subscription still ran");
}

#[gpui::test]
fn update_and_remove_leave_missing_state_missing(cx: &mut TestAppContext) {
    cx.update(|cx| {
        assert_eq!(update::<Silent, _>(cx, |state| state.0), None);
        assert!(cx.try_read_global::<Silent>().is_none());

        set(cx, Silent(3));
        assert_eq!(update::<Silent, _>(cx, |state| state.0), Some(3));
        remove::<Silent>(cx);
        assert!(cx.try_read_global::<Silent>().is_none());
    });
}

/// A crate's own clippy.toml replaces the workspace one, so the ban on gpui's
/// global methods is written twice.
#[test]
fn both_clippy_configs_ban_the_same_gpui_global_methods() {
    let banned = |config: &'static str| -> Vec<&'static str> {
        config
            .lines()
            .filter(|line| line.contains("path = \"gpui::"))
            .collect()
    };
    let workspace = banned(include_str!("../../../../clippy.toml"));
    let app = banned(include_str!("../../../gitcomet-ui-gpui/clippy.toml"));
    assert!(workspace.len() > 2, "the workspace ban list was not found");
    assert_eq!(workspace, app);
}
