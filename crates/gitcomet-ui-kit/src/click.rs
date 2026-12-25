//! Completed pointer clicks shared by elements, canvases and text subtargets.
//! GPUI pairs element clicks; this layer also gives the innermost control sole
//! ownership and rejects mismatched buttons. Canvas targets use the same gate.
//! Movement with a button held retains the original target until release.
//! Focusing presses participate in the same press/release pairing.
use gpui::{prelude::*, *};
use smallvec::SmallVec;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::globals;
use crate::hold::{HoldAction, HoldGesture};

const HOLD_STATE_ID: &str = "gitcomet-hold";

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
    /// The controls under the press being dispatched, outermost first.
    pressed: SmallVec<[PressedControl; 4]>,
}
crate::global_state!(ClickOrigin);

struct PressedControl {
    target: ClickTarget,
    hold: Option<Weak<HoldControl>>,
}

struct PendingClick {
    window: WindowId,
    target: ClickTarget,
    /// How many controls with this target's id were under the press.
    nesting: usize,
    down: MouseDownEvent,
    consumed: bool,
    /// The controls under the release, outermost first.
    released_over: SmallVec<[ClickTarget; 4]>,
    cleanup_scheduled: bool,
    hold: Option<Rc<HoldPress>>,
}

impl PendingClick {
    fn released_on_target(&self) -> bool {
        self.released_over.last() == Some(&self.target)
            && nesting(self.released_over.iter(), &self.target) == self.nesting
    }
}

/// An element's own id is reusable in another subtree. GPUI already pairs a
/// click by the full path, so the id only has to tell a control from those
/// around it, and [`PendingClick::nesting`] does that for a nested namesake.
#[derive(Clone, PartialEq)]
enum ClickTarget {
    Element(ElementId),
    Canvas(ElementId),
}

fn nesting<'a>(path: impl Iterator<Item = &'a ClickTarget>, target: &ClickTarget) -> usize {
    path.filter(|control| *control == target).count()
}

pub(crate) struct HoldControl {
    gesture: HoldGesture,
    action: RefCell<Weak<HoldAction>>,
}

impl HoldControl {
    pub(crate) fn bind(
        window: &mut Window,
        gesture: &HoldGesture,
        action: &Rc<HoldAction>,
    ) -> Weak<Self> {
        #[cfg(test)]
        HOLD_STATE_LOOKUPS.with(|count| count.set(count.get() + 1));
        // Stored with the element, so a press cannot outlive its control: one
        // that left the tree and came back is another control.
        window.with_global_id(HOLD_STATE_ID.into(), |id, window| {
            window.with_element_state(id, |previous: Option<Rc<Self>>, _| {
                let element = previous
                    .filter(|control| control.gesture.same(gesture))
                    .unwrap_or_else(|| {
                        Rc::new(Self {
                            gesture: gesture.clone(),
                            action: RefCell::default(),
                        })
                    });
                *element.action.borrow_mut() = Rc::downgrade(action);
                (Rc::downgrade(&element), element)
            })
        })
    }

    /// Call after the same control's click has seen the press.
    pub(crate) fn on_press_capture(control: Weak<Self>, cx: &mut App) {
        globals::update::<ClickOrigin, _>(cx, |origin| {
            if let Some(pressed) = origin.pressed.last_mut() {
                pressed.hold = Some(control);
            }
        });
    }
}

pub(crate) struct HoldPress {
    control: Weak<HoldControl>,
    native_pair_lost: Cell<bool>,
}

impl HoldPress {
    pub(crate) fn action(&self) -> Option<Rc<HoldAction>> {
        self.control.upgrade()?.action.borrow().upgrade()
    }

    pub(crate) fn leave(action: &Rc<HoldAction>, window: &Window, cx: &App) {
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
            action.cancel_wait();
        }
    }

    /// GPUI takes its saved press on any release. The original control can still
    /// finish the click when the matching button is released.
    pub(crate) fn other_button_released(up: &MouseUpEvent, window: &Window, cx: &App) {
        if let Some(pending) = cx
            .try_global::<ClickOrigin>()
            .and_then(|state| state.pending.as_ref())
            && pending.window == window.window_handle().window_id()
            && pending.down.button != up.button
            && let Some(press) = &pending.hold
        {
            press.native_pair_lost.set(true);
        }
    }

    pub(crate) fn consume(self: &Rc<Self>, window: &Window, cx: &mut App) -> bool {
        if cx.has_active_drag() {
            return false;
        }
        let window_id = window.window_handle().window_id();
        globals::update::<ClickOrigin, _>(cx, |origin| {
            let Some(pending) = origin.pending.as_mut() else {
                return false;
            };
            if pending.window != window_id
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
        })
        .unwrap_or(false)
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static HOLD_STATE_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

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

/// A new press supersedes the pending click across windows.
pub fn reset(cx: &mut App) {
    reset_if(cx, |_| true);
}

pub(crate) fn reset_window(window: &Window, cx: &mut App) {
    reset_if(cx, |pending| {
        pending.window == window.window_handle().window_id()
    });
}

fn reset_if(cx: &mut App, should_reset: impl FnOnce(&PendingClick) -> bool) {
    if !cx
        .try_global::<ClickOrigin>()
        .and_then(|state| state.pending.as_ref())
        .is_some_and(should_reset)
    {
        return;
    }
    #[cfg(any(test, feature = "test-support"))]
    CLICK_STATE_WRITES.with(|count| count.set(count.get() + 1));
    globals::update::<ClickOrigin, _>(cx, |origin| origin.pending = None);
}

pub fn is_pending(cx: &App) -> bool {
    cx.try_global::<ClickOrigin>()
        .is_some_and(|state| state.pending.is_some())
}

/// Capture visits outer controls first. Every one under the press is recorded,
/// so [`begin`] knows how deep the innermost one lies.
fn press_over(target: ClickTarget, cx: &mut App) {
    let first = globals::update_default::<ClickOrigin, _>(cx, |origin| {
        origin.pressed.push(PressedControl { target, hold: None });
        origin.pressed.len() == 1
    });
    if first {
        // Some presses never reach a paired click during bubble.
        cx.defer(|cx| {
            globals::update::<ClickOrigin, _>(cx, |origin| origin.pressed.clear());
        });
    }
}

fn begin(target: ClickTarget, down: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    if is_pending(cx) {
        return;
    }
    let window_id = window.window_handle().window_id();
    let hold = globals::update_default::<ClickOrigin, _>(cx, |origin| {
        let nesting = nesting(
            origin.pressed.iter().map(|control| &control.target),
            &target,
        );
        let hold = origin
            .pressed
            .drain(..)
            .rfind(|control| control.target == target)
            .and_then(|control| {
                let binding = control.hold?;
                let action = binding.upgrade()?.action.borrow().upgrade()?;
                let press = Rc::new(HoldPress {
                    control: binding,
                    native_pair_lost: Cell::new(false),
                });
                Some((press, action))
            });
        origin.pending = Some(PendingClick {
            window: window_id,
            target,
            nesting,
            down: down.clone(),
            consumed: false,
            released_over: SmallVec::new(),
            cleanup_scheduled: false,
            hold: hold.as_ref().map(|(press, _)| press.clone()),
        });
        hold
    });
    if let Some((press, action)) = hold {
        action.start(press, down.position, window, cx);
    }
}

/// Capture visits outer controls first. The innermost hovered control replaces
/// the release target, even if it never received the original press.
fn release_over(target: Option<ClickTarget>, up: &MouseUpEvent, window: &Window, cx: &mut App) {
    let Some(state) = cx.try_global::<ClickOrigin>() else {
        return;
    };
    let Some(pending) = state.pending.as_ref() else {
        return;
    };
    let window_id = window.window_handle().window_id();
    if pending.window != window_id {
        return;
    }
    if pending.down.button != up.button && pending.hold.is_some() {
        // Recorded by HoldPress::other_button_released; the press goes on.
        return;
    }
    let needs_cleanup = !pending.cleanup_scheduled;
    globals::update::<ClickOrigin, _>(cx, |origin| {
        let pending = origin.pending.as_mut().unwrap();
        pending.released_over.extend(target);
        pending.cleanup_scheduled = true;
    });
    if needs_cleanup {
        // Keep ownership until every bubble listener has observed this release.
        // An outside release must also cancel canvas and other custom targets.
        cx.defer(move |cx| {
            reset_if(cx, |pending| {
                pending.window == window_id && pending.cleanup_scheduled
            });
        });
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
        || pending.down.button != up.button
        || &pending.target != target
        || pending
            .hold
            .as_ref()
            .is_some_and(|press| press.action().is_none())
    {
        return None;
    }
    let down = pending.down.clone();
    let same_target = pending.released_on_target();
    globals::update::<ClickOrigin, _>(cx, |origin| {
        origin
            .pending
            .as_mut()
            .map(|pending| pending.consumed = true)
    })??;
    if !same_target || cx.has_active_drag() {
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

struct ElementClick<F: ?Sized> {
    target: ClickTarget,
    handler: F,
}

type ClickHandler = dyn Fn(&ClickEvent, &mut Window, &mut App);

impl ElementClick<ClickHandler> {
    fn pointer_up(&self, up: &MouseUpEvent, window: &mut Window, cx: &mut App) {
        if let Some(click) = complete(&self.target, up, window, cx) {
            self.activate(&click, window, cx);
        }
    }

    fn activate(&self, event: &ClickEvent, window: &mut Window, cx: &mut App) {
        cx.stop_propagation();
        (self.handler)(event, window, cx);
    }
}

/// Install native pairing without changing focus or keyboard policy.
pub fn on_click<E: Element + InteractiveElement>(
    mut control: Stateful<E>,
    button: MouseButton,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<E> {
    let id = control.interactivity().element_id.clone();
    // Erase the handler's type so the listeners below compile once per
    // element type instead of once per call site.
    let click: Rc<ElementClick<ClickHandler>> = Rc::new(ElementClick {
        target: ClickTarget::Element(id.expect("a stateful element has an id")),
        handler,
    });
    install_click(control, button, click)
}

fn install_click<E: Element + InteractiveElement>(
    mut control: Stateful<E>,
    button: MouseButton,
    click: Rc<ElementClick<ClickHandler>>,
) -> Stateful<E> {
    #[cfg(any(test, feature = "test-support"))]
    CLICK_TARGETS.with(|count| count.set(count.get() + 1));
    let covered = click.clone();
    let pressed = click.clone();
    let released_over = click.clone();
    let released = click.clone();
    control = control
        .capture_any_mouse_down(move |event, _, cx| {
            reset(cx);
            if event.button == button {
                press_over(covered.target.clone(), cx);
            }
        })
        .on_mouse_down_out(|_, _, cx| reset(cx))
        .on_mouse_move(|event, window, cx| {
            if event.pressed_button.is_none() {
                reset_window(window, cx);
            }
        })
        .on_mouse_down(button, move |event, window, cx| {
            if button == MouseButton::Right {
                crate::text_selection_owner::preserve(cx);
            }
            begin(pressed.target.clone(), event, window, cx);
        })
        .capture_any_mouse_up(move |event, window, cx| {
            let target = (event.button == button).then(|| released_over.target.clone());
            release_over(target, event, window, cx);
        })
        .on_mouse_up_out(button, |event, window, cx| {
            release_over(None, event, window, cx);
        })
        .on_mouse_up(button, move |event, window, cx| {
            if cx
                .try_global::<ClickOrigin>()
                .and_then(|state| state.pending.as_ref()?.hold.as_ref())
                .is_some_and(|press| press.native_pair_lost.get())
            {
                released.pointer_up(event, window, cx);
            }
        });
    let listener = move |event: &ClickEvent, window: &mut Window, cx: &mut App| match event {
        ClickEvent::Mouse(mouse) => {
            if mouse.down.button == button {
                click.pointer_up(&mouse.up, window, cx);
            }
        }
        ClickEvent::Keyboard(_) | ClickEvent::Touch(_) => click.activate(event, window, cx),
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
            if event.button == button && press_hitbox.is_hovered(window) {
                press_over(press_target.clone(), cx);
            }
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
    window.on_mouse_event(|event: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && event.pressed_button.is_none() {
            reset_window(window, cx);
        }
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            let target =
                (event.button == button && hitbox.is_hovered(window)).then(|| target.clone());
            release_over(target, event, window, cx);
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
