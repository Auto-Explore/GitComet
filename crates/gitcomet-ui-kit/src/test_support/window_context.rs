//! A test window that stays drawn.

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Capslock, Context, Entity, InputEvent, Keystroke,
    Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, Render, Size, TestAppContext, Window, WindowContext,
};
use std::ops::{Deref, DerefMut};
use std::time::Duration;

/// A draw can change what the next one shows, as when it measures a list. The
/// limit stops a view that changes on every draw.
const MAX_REDRAWS: usize = 6;

/// Draws the windows of `cx` whose content changed.
///
/// GPUI redraws a test window on a display tick, which also runs the callbacks
/// waiting for the next frame. Those keep waiting here, so a test decides when
/// they run, with [`Window::run_next_frame_callbacks`].
pub fn draw_changed_windows(cx: &mut TestAppContext) {
    for _ in 0..MAX_REDRAWS {
        for window in cx.windows() {
            let _ = cx.update_window(window, |_, window, cx| {
                // Redraws only a changed window. There is no renderer to make
                // the picture, so the error it returns says nothing.
                let _ = window.capture_screenshot(cx);
            });
        }
    }
}

/// Opens windows that stay drawn while a test drives them.
pub trait TestWindows {
    /// Opens a window over the whole test display, with `build`'s view as its
    /// root. Bind the context by reference to keep it for the test:
    /// `let (view, ref mut cx) = cx.open_view(…)`.
    fn open_view<V: Render + 'static>(
        &mut self,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> (Entity<V>, VisualTestContext);

    /// Opens a window that shows nothing.
    fn open_empty_window(&mut self) -> VisualTestContext;
}

impl TestWindows for TestAppContext {
    fn open_view<V: Render + 'static>(
        &mut self,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> (Entity<V>, VisualTestContext) {
        let (view, cx) = self.add_window_view(build);
        let mut cx = VisualTestContext(cx);
        cx.run_until_parked();
        (view, cx)
    }

    fn open_empty_window(&mut self) -> VisualTestContext {
        VisualTestContext(self.add_empty_window())
    }
}

/// Drives one window of a test and draws what each step changes, as a display
/// would. GPUI's own context, which this one wraps, leaves the window as it was
/// until the test delivers a frame.
#[derive(Clone)]
pub struct VisualTestContext(gpui::VisualTestContext);

impl VisualTestContext {
    pub fn from_window(window: AnyWindowHandle, cx: &TestAppContext) -> Self {
        let mut cx = Self(gpui::VisualTestContext::from_window(window, cx));
        cx.draw_changes();
        cx
    }

    fn draw_changes(&mut self) {
        draw_changed_windows(&mut self.0);
    }

    /// Runs `step`, then draws what it changed.
    fn step<R>(&mut self, step: impl FnOnce(&mut gpui::VisualTestContext) -> R) -> R {
        let result = step(&mut self.0);
        self.draw_changes();
        result
    }

    pub fn update<R>(&mut self, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        self.step(|cx| cx.update(f))
    }

    /// Runs every task that is ready, including those a redraw starts.
    pub fn run_until_parked(&mut self) {
        loop {
            self.step(|cx| cx.run_until_parked());
            if !self.0.tick() {
                return;
            }
        }
    }

    /// Lets `duration` pass, running the tasks whose timers expire in it.
    pub fn advance_clock(&mut self, duration: Duration) {
        self.step(|cx| cx.advance_clock(duration));
    }

    pub fn debug_bounds(&mut self, selector: &'static str) -> Option<Bounds<Pixels>> {
        self.draw_changes();
        self.0.debug_bounds(selector)
    }

    #[track_caller]
    pub fn simulate_event<E: InputEvent>(&mut self, event: E) {
        self.draw_changes();
        self.0.simulate_event(event);
        self.run_until_parked();
    }

    #[track_caller]
    pub fn simulate_mouse_move(
        &mut self,
        position: Point<Pixels>,
        button: impl Into<Option<MouseButton>>,
        modifiers: Modifiers,
    ) {
        self.simulate_event(MouseMoveEvent {
            position,
            pressed_button: button.into(),
            modifiers,
        });
    }

    #[track_caller]
    pub fn simulate_mouse_down(
        &mut self,
        position: Point<Pixels>,
        button: MouseButton,
        modifiers: Modifiers,
    ) {
        self.simulate_event(MouseDownEvent {
            position,
            button,
            modifiers,
            click_count: 1,
            first_mouse: false,
        });
    }

    #[track_caller]
    pub fn simulate_mouse_up(
        &mut self,
        position: Point<Pixels>,
        button: MouseButton,
        modifiers: Modifiers,
    ) {
        self.simulate_event(MouseUpEvent {
            position,
            button,
            modifiers,
            click_count: 1,
        });
    }

    #[track_caller]
    pub fn simulate_click(&mut self, position: Point<Pixels>, modifiers: Modifiers) {
        self.simulate_mouse_down(position, MouseButton::Left, modifiers);
        self.simulate_mouse_up(position, MouseButton::Left, modifiers);
    }

    #[track_caller]
    pub fn simulate_modifiers_change(&mut self, modifiers: Modifiers) {
        self.simulate_event(ModifiersChangedEvent {
            modifiers,
            capslock: Capslock { on: false },
        });
    }

    /// Presses each of the space-separated `keystrokes`, such as
    /// `"secondary-k down"`.
    #[track_caller]
    pub fn simulate_keystrokes(&mut self, keystrokes: &str) {
        for source in keystrokes.split_whitespace() {
            self.press(crate::modifiers::parse_keystroke(source).expect("a keystroke"));
        }
        self.run_until_parked();
    }

    /// Types `input`, one character at a time.
    #[track_caller]
    pub fn simulate_input(&mut self, input: &str) {
        for character in input.chars() {
            let key = character.to_string();
            self.press(Keystroke {
                modifiers: Modifiers::default(),
                key_char: Some(key.clone()),
                key,
            });
        }
        self.run_until_parked();
    }

    #[track_caller]
    fn press(&mut self, keystroke: Keystroke) {
        let window = self.0.window_handle();
        self.step(|cx| cx.dispatch_keystroke(window, keystroke));
    }

    #[track_caller]
    pub fn dispatch_action(&mut self, action: impl gpui::Action) {
        self.0.dispatch_action(action);
        self.run_until_parked();
    }

    #[track_caller]
    pub fn simulate_resize(&mut self, size: Size<Pixels>) {
        self.step(|cx| cx.simulate_resize(size));
    }

    #[track_caller]
    pub fn deactivate_window(&mut self) {
        self.0.deactivate_window();
        self.run_until_parked();
    }

    #[track_caller]
    pub fn simulate_close(&mut self) -> bool {
        self.step(|cx| cx.simulate_close())
    }
}

impl Deref for VisualTestContext {
    type Target = gpui::VisualTestContext;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for VisualTestContext {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl AppContext for VisualTestContext {
    fn read_app<R>(&self, read: impl FnOnce(&App) -> R) -> R {
        self.0.read_app(read)
    }

    fn update_app<R>(&mut self, update: impl FnOnce(&mut App) -> R) -> R {
        self.step(|cx| cx.update_app(update))
    }

    fn update_for_entity_creation<R>(&mut self, create: impl FnOnce(&mut App) -> R) -> R {
        self.step(|cx| cx.update_for_entity_creation(create))
    }
}

impl WindowContext for VisualTestContext {
    type Result<T> = T;

    fn window_handle(&self) -> AnyWindowHandle {
        self.0.window_handle()
    }

    fn update_context_window<R>(&mut self, update: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        self.update(update)
    }

    fn update_window_entity<V: 'static, R>(
        &mut self,
        view: &Entity<V>,
        update: impl FnOnce(&mut V, &mut Window, &mut Context<V>) -> R,
    ) -> R {
        self.step(|cx| cx.update_window_entity(view, update))
    }
}
