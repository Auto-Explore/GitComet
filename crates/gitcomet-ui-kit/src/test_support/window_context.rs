//! A test window that stays drawn.

use gpui::{
    AnyWindowHandle, App, AppContext, AvailableSpace, BackgroundExecutor, Bounds, Capslock,
    ClipboardItem, ClipboardKind, Context, Element, Entity, InputEvent, Keystroke, Modifiers,
    ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Render, Size, TestAppContext, TestPlatform, TestWindow, Window, WindowContext, WindowId,
};
use rustc_hash::FxHashMap;
use std::ops::Deref;
use std::rc::{Rc, Weak};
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
    if cx.has_global::<DrawingSkipped>() {
        return;
    }
    for _ in 0..MAX_REDRAWS {
        for window in cx.windows() {
            let _ = cx.update_window(window, |_, window, cx| {
                // Redraws only a changed window. There is no renderer to make
                // the picture, so the error it returns says nothing.
                let _ = window.capture_screenshot(cx);
            });
            keep_size(window, cx);
        }
    }
}

/// The size a test gave each window with [`VisualTestContext::simulate_resize`].
#[derive(Default)]
struct KeptSizes(FxHashMap<WindowId, Size<Pixels>>);
crate::global_state!(KeptSizes);

/// Turns down what `window` asked for in place of the size it has to keep,
/// before GPUI delivers it.
fn keep_size(window: AnyWindowHandle, cx: &mut TestAppContext) {
    let kept = cx.read_app(|app| {
        let sizes = app.try_global::<KeptSizes>()?;
        sizes.0.get(&window.window_id()).copied()
    });
    if let Some(kept) = kept
        && let Ok(size) = cx.update_window(window, |_, window, _| window.bounds().size)
        && size != kept
    {
        gpui::VisualTestContext::from_window(window, cx).simulate_resize(kept);
    }
}

struct DrawingSkipped;
crate::global_state!(DrawingSkipped);

/// What a test does with an application and its windows, which stay drawn.
pub trait TestWindows: AppContext {
    /// Opens a window over the whole test display, with `build`'s view as its
    /// root.
    fn open_view<V: Render + 'static>(
        &mut self,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> (Entity<V>, &mut VisualTestContext);

    /// Opens a window that shows nothing.
    fn open_empty_window(&mut self) -> &mut VisualTestContext;

    /// Leaves the application's windows undrawn for the rest of the test.
    fn skip_drawing(&mut self) {
        self.update_app(|app| crate::globals::set(app, DrawingSkipped));
    }
}

impl TestWindows for TestAppContext {
    fn open_view<V: Render + 'static>(
        &mut self,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> (Entity<V>, &mut VisualTestContext) {
        let (view, cx) = self.add_window_view(build);
        (view, VisualTestContext::new(cx).for_the_whole_test())
    }

    fn open_empty_window(&mut self) -> &mut VisualTestContext {
        VisualTestContext::new(self.add_empty_window()).for_the_whole_test()
    }
}

impl TestWindows for VisualTestContext {
    fn open_view<V: Render + 'static>(
        &mut self,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> (Entity<V>, &mut VisualTestContext) {
        let (view, cx) = self.app_context().add_window_view(build);
        (view, VisualTestContext::new(cx).for_the_whole_test())
    }

    fn open_empty_window(&mut self) -> &mut VisualTestContext {
        VisualTestContext::new(self.app_context().add_empty_window()).for_the_whole_test()
    }
}

/// Drives one window of a test and draws what each step changes, as a display
/// would. GPUI's own context, which this one uses, leaves the window as it was
/// until the test delivers a frame.
///
/// It does not keep the application alive, so a test can hold it by reference
/// from the call that opens the window to its last line: nothing drops the
/// context behind that reference, and what is left of it holds nothing.
#[derive(Clone)]
pub struct VisualTestContext {
    context: Weak<gpui::VisualTestContext>,
}

impl VisualTestContext {
    /// Drives `window`, which `cx`'s application has open.
    pub fn from_window(window: AnyWindowHandle, cx: &impl HasTestApp) -> Self {
        Self::new(gpui::VisualTestContext::from_window(window, &cx.test_app()))
    }

    /// Hands `cx` to its application, which drops it when the test quits.
    fn new(cx: gpui::VisualTestContext) -> Self {
        let kept = Rc::new(cx);
        let context = Rc::downgrade(&kept);
        let app = kept.cx.clone();
        app.read(|app| {
            app.on_app_quit(move |_| {
                let _ = &kept;
                async {}
            })
            .detach();
        });
        let mut cx = Self { context };
        cx.run_until_parked();
        cx
    }

    fn for_the_whole_test(self) -> &'static mut Self {
        Box::leak(Box::new(self))
    }

    /// Whether the application quit. Its windows are closed then, and only
    /// waiting for its tasks is still allowed.
    pub fn has_quit(&self) -> bool {
        self.context.upgrade().is_none()
    }

    #[track_caller]
    fn context(&self) -> gpui::VisualTestContext {
        gpui::VisualTestContext::clone(
            &self
                .context
                .upgrade()
                .expect("the application of this test has quit"),
        )
    }

    /// The application, without a window of its own.
    #[track_caller]
    pub fn app_context(&self) -> TestAppContext {
        self.context().cx
    }

    #[track_caller]
    pub fn platform(&self) -> impl Deref<Target = TestPlatform> + use<> {
        struct Platform(TestAppContext);
        impl Deref for Platform {
            type Target = TestPlatform;
            fn deref(&self) -> &TestPlatform {
                self.0.platform()
            }
        }
        Platform(self.app_context())
    }

    #[track_caller]
    pub fn platform_window(&self) -> TestWindow {
        self.context().platform_window()
    }

    #[track_caller]
    pub fn executor(&self) -> BackgroundExecutor {
        self.app_context().executor()
    }

    #[track_caller]
    pub fn windows(&self) -> Vec<AnyWindowHandle> {
        self.app_context().windows()
    }

    #[track_caller]
    pub fn window_title(&self) -> Option<String> {
        self.context().window_title()
    }

    #[track_caller]
    pub fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        self.read_app(|app| app.read_clipboard(ClipboardKind::Standard))
    }

    #[track_caller]
    pub fn write_to_clipboard(&self, item: ClipboardItem) {
        self.read_app(|app| app.write_clipboard(ClipboardKind::Standard, item));
    }

    /// Runs `step`, then draws what it changed.
    #[track_caller]
    fn step<R>(&mut self, step: impl FnOnce(&mut gpui::VisualTestContext) -> R) -> R {
        let mut cx = self.context();
        let result = step(&mut cx);
        draw_changed_windows(&mut cx);
        result
    }

    /// Runs `f` as if this window were handling input.
    #[track_caller]
    pub fn update<R>(&mut self, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        self.step(|cx| {
            cx.update(|window, app| {
                crate::current_window::enter(window, app);
                f(window, app)
            })
        })
    }

    /// Runs every task that is ready, including those a redraw starts. After a
    /// quit there are none.
    pub fn run_until_parked(&mut self) {
        let Some(cx) = self.context.upgrade() else {
            return;
        };
        let mut cx = gpui::VisualTestContext::clone(&cx);
        loop {
            cx.run_until_parked();
            draw_changed_windows(&mut cx);
            if !cx.tick() {
                return;
            }
        }
    }

    /// Lets `duration` pass, running the tasks whose timers expire in it.
    #[track_caller]
    pub fn advance_clock(&mut self, duration: Duration) {
        self.step(|cx| cx.advance_clock(duration));
    }

    #[track_caller]
    pub fn debug_bounds(&mut self, selector: &'static str) -> Option<Bounds<Pixels>> {
        let mut cx = self.context();
        draw_changed_windows(&mut cx);
        cx.debug_bounds(selector)
    }

    /// Paints an element on its own, in place of the window's content.
    #[track_caller]
    pub fn draw<E: Element>(
        &mut self,
        origin: Point<Pixels>,
        space: impl Into<Size<AvailableSpace>>,
        f: impl FnOnce(&mut Window, &mut App) -> E,
    ) -> (E::RequestLayoutState, E::PrepaintState) {
        self.context().draw(origin, space, f)
    }

    #[track_caller]
    pub fn simulate_event<E: InputEvent>(&mut self, event: E) {
        self.step(|_| {});
        self.context().simulate_event(event);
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
    /// `"secondary-k down"`. None is released: a test that needs the release
    /// sends it.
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
        self.update(|window, app| window.dispatch_keystroke(keystroke, app));
    }

    #[track_caller]
    pub fn dispatch_action(&mut self, action: impl gpui::Action) {
        self.context().dispatch_action(action);
        self.run_until_parked();
    }

    /// Simulates a screen reader connecting to this window.
    #[track_caller]
    pub fn simulate_accessibility_activation(&mut self) {
        self.context().simulate_accessibility_activation();
        self.run_until_parked();
    }

    /// Gives the window `size`, which it keeps whatever it asks for, as under a
    /// tiling window manager.
    #[track_caller]
    pub fn simulate_resize(&mut self, size: Size<Pixels>) {
        self.step(|cx| {
            let window = cx.window_handle().window_id();
            cx.update_app(|app| {
                crate::globals::update_default(app, |sizes: &mut KeptSizes| {
                    sizes.0.insert(window, size)
                })
            });
            cx.simulate_resize(size);
        });
    }

    /// Gives the window `size`, which it may still change.
    #[track_caller]
    pub fn simulate_floating_resize(&mut self, size: Size<Pixels>) {
        self.step(|cx| {
            let window = cx.window_handle().window_id();
            cx.update_app(|app| {
                crate::globals::update(app, |sizes: &mut KeptSizes| sizes.0.remove(&window))
            });
            cx.simulate_resize(size);
        });
    }

    #[track_caller]
    pub fn deactivate_window(&mut self) {
        self.context().deactivate_window();
        self.run_until_parked();
    }

    #[track_caller]
    pub fn simulate_close(&mut self) -> bool {
        self.step(|cx| cx.simulate_close())
    }
}

impl AppContext for VisualTestContext {
    fn read_app<R>(&self, read: impl FnOnce(&App) -> R) -> R {
        self.context().read_app(read)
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
        self.context().window_handle()
    }

    fn update_context_window<R>(&mut self, update: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        self.update(update)
    }

    fn update_window_entity<V: 'static, R>(
        &mut self,
        view: &Entity<V>,
        update: impl FnOnce(&mut V, &mut Window, &mut Context<V>) -> R,
    ) -> R {
        self.step(|cx| {
            cx.update_window_entity(view, |view, window, cx| {
                crate::current_window::enter(window, cx);
                update(view, window, cx)
            })
        })
    }
}

/// Contexts that belong to a test application.
pub trait HasTestApp {
    fn test_app(&self) -> TestAppContext;
}

impl HasTestApp for TestAppContext {
    fn test_app(&self) -> TestAppContext {
        self.clone()
    }
}

impl HasTestApp for VisualTestContext {
    fn test_app(&self) -> TestAppContext {
        self.app_context()
    }
}
