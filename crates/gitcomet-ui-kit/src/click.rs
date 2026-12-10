//! Completed pointer clicks shared by elements, canvases and text subtargets.
//! GPUI pairs element clicks; this layer also gives the innermost control sole
//! ownership and rejects mismatched buttons. Canvas targets use the same gate.
//! Movement with a button held retains the original target until release.
//! Focusing presses participate in the same press/release pairing.
use gpui::{prelude::*, *};
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use crate::hold::HoldAction;

/// A text subtarget can observe a press without taking selection away from
/// its editor. Both endpoints must identify the same link, and selection
/// movement cancels it. This also works when the editor stops bubbling down.
pub struct SubtargetClick<T> {
    pending: Option<(T, MouseDownEvent)>,
}

impl<T> Default for SubtargetClick<T> {
    fn default() -> Self {
        Self { pending: None }
    }
}

impl<T: PartialEq> SubtargetClick<T> {
    pub fn press(&mut self, target: Option<T>, event: &MouseDownEvent) {
        self.pending = target
            .filter(|_| event.button == MouseButton::Left && event.click_count == 1)
            .map(|target| (target, event.clone()));
    }

    pub fn moved(&mut self, event: &MouseMoveEvent) {
        if !event.dragging()
            || self
                .pending
                .as_ref()
                .is_some_and(|(_, down)| (event.position - down.position).magnitude() > 2.0)
        {
            self.pending = None;
        }
    }

    pub fn release(&mut self, target: Option<&T>, event: &MouseUpEvent) -> Option<ClickEvent> {
        let (origin, down) = self.pending.take()?;
        if target != Some(&origin) || down.button != event.button {
            return None;
        }
        Some(ClickEvent::Mouse(MouseClickEvent {
            down,
            up: event.clone(),
        }))
    }
}

#[derive(Default)]
struct ClickOrigin {
    pending: Option<PendingClick>,
}

struct PendingClick {
    window: WindowId,
    target: ClickTarget,
    down: MouseDownEvent,
    consumed: bool,
    released_on: Option<ClickTarget>,
    cleanup_scheduled: bool,
    hold: Option<Rc<HoldPress>>,
}

#[derive(Clone, PartialEq)]
enum ClickTarget {
    Element(GlobalElementId),
    Canvas(ElementId),
}

pub(crate) struct ElementClick {
    target: ClickTarget,
    hold: RefCell<Weak<HoldAction>>,
}

impl ElementClick {
    fn for_control(window: &mut Window) -> Rc<Self> {
        window.with_global_id("gitcomet-click".into(), |id, window| {
            window.with_element_state(id, |previous: Option<Rc<Self>>, _| {
                let element = previous.unwrap_or_else(|| {
                    Rc::new(Self {
                        target: ClickTarget::Element(id.clone()),
                        hold: RefCell::default(),
                    })
                });
                (element.clone(), element)
            })
        })
    }

    pub(crate) fn bind_hold(window: &mut Window, action: &Rc<HoldAction>) {
        *Self::for_control(window).hold.borrow_mut() = Rc::downgrade(action);
    }

    pub(crate) fn hold(&self) -> Option<Rc<HoldAction>> {
        self.hold.borrow().upgrade()
    }
}

pub(crate) struct HoldPress(Weak<ElementClick>);

impl HoldPress {
    pub(crate) fn action(&self) -> Option<Rc<HoldAction>> {
        self.0.upgrade()?.hold()
    }

    pub(crate) fn leave(action: &Rc<HoldAction>, window: &Window, cx: &mut App) {
        if let Some(pending) = cx
            .try_global::<ClickOrigin>()
            .and_then(|state| state.pending.as_ref())
            && pending.window == window.window_handle().window_id()
            && pending
                .hold
                .as_ref()
                .and_then(|press| press.action())
                .is_some_and(|bound| Rc::ptr_eq(&bound, action))
        {
            cx.global_mut::<ClickOrigin>()
                .pending
                .as_mut()
                .unwrap()
                .hold = None;
        }
    }

    pub(crate) fn consume(self: &Rc<Self>, window: &Window, cx: &mut App) -> bool {
        if cx.has_active_drag() {
            return false;
        }
        let Some(pending) = cx.global_mut::<ClickOrigin>().pending.as_mut() else {
            return false;
        };
        if pending.window != window.window_handle().window_id()
            || pending.cleanup_scheduled
            || pending
                .hold
                .as_ref()
                .is_none_or(|press| !Rc::ptr_eq(press, self))
        {
            return false;
        }
        pending.hold = None;
        pending.consumed = true;
        true
    }
}

impl Global for ClickOrigin {}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    // Click targets installed, and writes to the shared press state.
    static CLICK_TARGETS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static CLICK_STATE_WRITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Click targets installed since the last call, which resets the count.
#[cfg(any(test, feature = "test-support"))]
pub fn take_click_targets_installed_for_tests() -> usize {
    CLICK_TARGETS.with(|count| count.replace(0))
}

/// Press-state writes since the last call, which resets the count.
#[cfg(any(test, feature = "test-support"))]
pub fn take_click_state_writes_for_tests() -> usize {
    CLICK_STATE_WRITES.with(|count| count.replace(0))
}

/// Every clickable element resets on each press and idle move, and a write is
/// a new global plus observer effects, so nothing is written with no press
/// pending.
pub fn reset(cx: &mut App) {
    if !is_pending(cx) {
        return;
    }
    #[cfg(any(test, feature = "test-support"))]
    CLICK_STATE_WRITES.with(|count| count.set(count.get() + 1));
    cx.set_global(ClickOrigin::default());
}

pub fn is_pending(cx: &App) -> bool {
    cx.try_global::<ClickOrigin>()
        .is_some_and(|state| state.pending.is_some())
}

fn begin(target: ClickTarget, down: &MouseDownEvent, window: &Window, cx: &mut App) -> bool {
    if is_pending(cx) {
        return false;
    }
    cx.set_global(ClickOrigin {
        pending: Some(PendingClick {
            window: window.window_handle().window_id(),
            target,
            down: down.clone(),
            consumed: false,
            released_on: None,
            cleanup_scheduled: false,
            hold: None,
        }),
    });
    true
}

/// Capture visits outer controls first. The innermost hovered control replaces
/// the release target, even if it never received the original press.
fn release_over(target: Option<ClickTarget>, cx: &mut App) {
    let Some(state) = cx.try_global::<ClickOrigin>() else {
        return;
    };
    let Some(pending) = state.pending.as_ref() else {
        return;
    };
    let needs_cleanup = !pending.cleanup_scheduled;
    let pending = cx.global_mut::<ClickOrigin>().pending.as_mut().unwrap();
    if target.is_some() {
        pending.released_on = target;
    }
    pending.cleanup_scheduled = true;
    if needs_cleanup {
        // Keep ownership until every bubble listener has observed this release.
        // An outside release must also cancel canvas and other custom targets.
        cx.defer(reset);
    }
}

fn complete(
    target: &ClickTarget,
    up: &MouseUpEvent,
    window: &Window,
    cx: &mut App,
) -> Option<ClickEvent> {
    let pending = cx.try_global::<ClickOrigin>()?.pending.as_ref()?;
    if pending.consumed
        || pending.window != window.window_handle().window_id()
        || &pending.target != target
    {
        return None;
    }
    let down = pending.down.clone();
    let same_target = pending.released_on.as_ref() == Some(target);
    cx.global_mut::<ClickOrigin>().pending.as_mut()?.consumed = true;
    if !same_target || down.button != up.button || cx.has_active_drag() {
        return None;
    }
    let action = crate::ui_probe::begin_action("click");
    crate::ui_probe::action_phase(action, "accepted", || {
        serde_json::json!({
            "window":format!("{:?}", window.window_handle().window_id())
        })
    });
    Some(ClickEvent::Mouse(MouseClickEvent {
        down,
        up: up.clone(),
    }))
}

/// Install native pairing without changing focus or keyboard policy.
pub fn on_click<E: Element + InteractiveElement>(
    mut control: Stateful<E>,
    button: MouseButton,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<E> {
    #[cfg(any(test, feature = "test-support"))]
    CLICK_TARGETS.with(|count| count.set(count.get() + 1));
    let target = Rc::new(RefCell::new(None));
    let rendered_target = target.clone();
    control.interactivity().on_prepaint(move |_, window, _| {
        // Local ids are reusable in different subtrees. Capture the full path
        // during layout, so even identically named nested actions stay distinct.
        *rendered_target.borrow_mut() = Some(ElementClick::for_control(window));
    });
    let press_target = target.clone();
    let release_target = target.clone();
    control = control
        .on_mouse_down_all(|_, phase, _, _, cx| {
            if phase == DispatchPhase::Capture {
                reset(cx);
            }
        })
        .on_mouse_move(|event, _, cx| {
            if event.pressed_button.is_none() {
                reset(cx);
            }
        })
        .on_mouse_down(button, move |event, window, cx| {
            if button == MouseButton::Right {
                crate::text_selection_owner::preserve(cx);
            }
            if let Some(owner) = press_target.borrow().as_ref()
                && begin(owner.target.clone(), event, window, cx)
                && button == MouseButton::Left
                && let Some(action) = owner.hold()
            {
                let press = Rc::new(HoldPress(Rc::downgrade(owner)));
                cx.global_mut::<ClickOrigin>()
                    .pending
                    .as_mut()
                    .unwrap()
                    .hold = Some(press.clone());
                action.start(press, event.position, window, cx);
            }
        })
        .on_mouse_up_all(move |event, phase, hitbox, window, cx| {
            if phase == DispatchPhase::Capture {
                let target = (event.button == button && hitbox.is_hovered(window))
                    .then(|| {
                        release_target
                            .borrow()
                            .as_ref()
                            .map(|owner| owner.target.clone())
                    })
                    .flatten();
                release_over(target, cx);
            }
        });
    let listener = move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
        if let ClickEvent::Mouse(mouse) = event
            && (mouse.down.button != button
                || target
                    .borrow()
                    .as_ref()
                    .is_none_or(|owner| complete(&owner.target, &mouse.up, window, cx).is_none()))
        {
            return;
        }
        cx.stop_propagation();
        handler(event, window, cx);
    };
    if button == MouseButton::Left {
        control.interactivity().on_click(listener);
    } else {
        control.interactivity().on_aux_click(listener);
    }
    control
}

/// Pointer-only actions (including secondary context menus) receive the
/// original press only after the matching release. Selection/focus setup can
/// stay in a separate press listener; commands belong in this callback.
pub trait PointerClickExt: Sized {
    fn on_any_pointer_click(
        mut self,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        let handler = std::rc::Rc::new(handler);
        for button in MouseButton::all() {
            let handler = handler.clone();
            self =
                self.on_pointer_click(button, move |event, window, cx| handler(event, window, cx));
        }
        self
    }

    fn on_pointer_click(
        self,
        button: MouseButton,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self;
}

impl<E: Element + InteractiveElement> PointerClickExt for Stateful<E> {
    fn on_pointer_click(
        self,
        button: MouseButton,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        on_click(self, button, move |event, window, cx| {
            if let ClickEvent::Mouse(event) = event {
                handler(&event.down, window, cx);
            }
        })
    }
}

/// A canvas click target's id: `name` plus a hash of what identifies the
/// target. A formatted string cost several allocations per row, every frame.
pub fn canvas_target(name: &'static str, key: impl std::hash::Hash) -> ElementId {
    use std::hash::Hasher as _;
    let mut hasher = rustc_hash::FxHasher::default();
    key.hash(&mut hasher);
    (name, hasher.finish()).into()
}

/// Each canvas action has a stable semantic id, including its view, document
/// revision and subtarget. A redraw retains ownership; replacement content
/// cannot inherit it. Call during paint, just as for ordinary hitbox handlers.
pub fn on_canvas_click(
    window: &mut Window,
    target: ElementId,
    hitbox: &Hitbox,
    button: MouseButton,
    consume_press: bool,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) {
    #[cfg(any(test, feature = "test-support"))]
    CLICK_TARGETS.with(|count| count.set(count.get() + 1));
    let target = ClickTarget::Canvas(target);
    let press_target = target.clone();
    let press_hitbox = hitbox.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            reset(cx);
        } else if event.button == button && press_hitbox.is_hovered(window) {
            if crate::press_gesture::is_press_claimed(cx) {
                return;
            }
            if button == MouseButton::Right {
                crate::text_selection_owner::preserve(cx);
            }
            begin(press_target.clone(), event, window, cx);
            if consume_press {
                cx.stop_propagation();
            }
        }
    });
    let hitbox = hitbox.clone();
    window.on_mouse_event(|event: &MouseMoveEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture && event.pressed_button.is_none() {
            reset(cx);
        }
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            let target =
                (event.button == button && hitbox.is_hovered(window)).then(|| target.clone());
            release_over(target, cx);
        } else if phase == DispatchPhase::Bubble
            && hitbox.is_hovered(window)
            && let Some(click) = complete(&target, event, window, cx)
        {
            cx.stop_propagation();
            handler(&click, window, cx);
        }
    });
}

#[cfg(test)]
#[path = "click_tests.rs"]
mod tests;
