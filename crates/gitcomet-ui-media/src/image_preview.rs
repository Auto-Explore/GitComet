//! Device-pixel image inspection shared by files, diffs and conflict previews.
use gitcomet_ui_kit::theme::AppTheme;
use gitcomet_ui_kit::zoom_wheel::ZoomStep;
use gpui::App;
use gpui::Entity;
use gpui::IntoElement;
use gpui::Pixels;
use gpui::Point;
use gpui::WeakEntity;
use gpui::Window;
use gpui::prelude::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(feature = "benchmarks")]
pub mod benchmarks;
mod cache;
mod comparison;
mod controls;
mod filter;
mod onion;
mod preferences;
mod resample;
mod source;
mod surface;
pub mod svg;
mod swipe;
mod viewport;
use cache::{Cache, TileKey};
pub use comparison::overlay_viewport;
pub use controls::{Choose, OpenMenu, apply_menu_zoom, toolbar, viewport};
pub use filter::{ImageSamplingMode, ImageSmoothFilter};
pub use preferences::{CompareMode, Preferences, SamplingChoice};
pub use source::Source;
pub use source::{limit_decoder, raster_format};
use viewport::Camera;

#[derive(Clone, Default)]
pub struct Input {
    pub source: Option<Arc<Source>>,
    pub preview: Option<Arc<gpui::RenderImage>>,
    pub frame: usize,
}

/// A toolbar menu the host opens on the chip's behalf.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum ImageMenu {
    Sampling,
    Zoom,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    Fit,
    Scale(f64),
    Step(ZoomStep),
}

struct Side {
    input: Input,
    camera: Camera,
    device_size: (f64, f64),
    generation: Arc<AtomicU64>,
    task: Option<gpui::Task<()>>,
    requested: Vec<TileKey>,
    error: Option<String>,
    focus: gpui::FocusHandle,
}
impl Side {
    fn cancel(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.task = None;
        self.requested.clear();
        self.error = None;
    }
}

pub struct Group {
    pub target: String,
    sides: [Side; 3],
    cache: Arc<Cache>,
    owns_cache: bool,
    pub linked: bool,
    pub paused: bool,
    active: usize,
    cap_fit: bool,
    dragging: Option<(usize, Point<Pixels>)>,
    zoom_wheel: gitcomet_ui_kit::zoom_wheel::ZoomWheel,
    overlay: comparison::Overlay,
}

/// Which part of a viewport's width a side paints, as fractions from its left
/// edge. A swipe paints the old image left of the divider and the new one
/// right of it; only the full view takes the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Span {
    Full,
    Before(f32),
    After(f32),
    /// The new image over the old one in the Transparency mode: paints the
    /// whole view and leaves the pointer to the layer beneath.
    Overlay,
}

impl Span {
    fn range(self) -> (f32, f32) {
        match self {
            Self::Full | Self::Overlay => (0.0, 1.0),
            Self::Before(divider) => (0.0, divider),
            Self::After(divider) => (divider, 1.0),
        }
    }
}

/// Re-renders an owner when its next animation frame is due.
#[derive(Default)]
pub struct FrameTimer {
    deadline: Option<std::time::Instant>,
    task: Option<gpui::Task<()>>,
}
impl FrameTimer {
    pub fn schedule<V: 'static>(
        &mut self,
        deadline: Option<std::time::Instant>,
        timer: fn(&mut V) -> &mut Self,
        cx: &mut gpui::Context<V>,
    ) {
        if self.deadline == deadline {
            return;
        }
        self.deadline = deadline;
        // Replacing the task cancels the earlier timer.
        self.task = deadline.map(|deadline| {
            cx.spawn(async move |view: WeakEntity<V>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(deadline.saturating_duration_since(std::time::Instant::now()))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    timer(this).deadline = None;
                    cx.notify();
                });
            })
        });
    }
}

/// Whether owners advance animation frames; the viewport shows detail otherwise.
pub fn animates(window: &Window, cx: &App) -> bool {
    window.is_window_active() && !cx.reduce_motion()
}

fn shown(sides: &[Side; 3]) -> Vec<u64> {
    sides
        .iter()
        .filter_map(|side| side.input.source.as_ref().map(|source| source.id))
        .collect()
}

impl Group {
    pub fn new(cx: &mut gpui::Context<Self>) -> Self {
        let originals =
            gitcomet_ui_kit::globals::read_default::<cache::SharedOriginals, _>(cx, |originals| {
                originals.0.clone()
            });
        Self::with_cache(Arc::new(Cache::new(originals)), true, cx)
    }

    pub fn shared(owner: &Entity<Self>, cx: &mut gpui::Context<Self>) -> Self {
        let cache = owner.read(cx).cache.clone();
        Self::with_cache(cache, false, cx)
    }

    fn with_cache(cache: Arc<Cache>, owns_cache: bool, cx: &mut gpui::Context<Self>) -> Self {
        let mut prefs = Preferences::current(cx);
        Preferences::subscribe(cx, move |this, cx| {
            let next = Preferences::current(cx);
            // Only sampling changes the drawn tiles; the grid and the layout
            // reuse them.
            if next.resamples(prefs) {
                for side in &mut this.sides {
                    side.cancel();
                }
            }
            prefs = next;
            if this.overlay.mode != next.compare {
                this.overlay.mode = next.compare;
                this.overlay.dragging = false;
                this.dragging = None;
            }
            cx.notify();
        })
        .detach();
        cx.on_release(|this, cx| {
            for side in &mut this.sides {
                side.cancel();
            }
            this.cache.show(&shown(&this.sides), &[]);
            if this.owns_cache {
                this.cache.close(cx);
            } else {
                this.cache.drain(cx);
            }
        })
        .detach();
        Self {
            target: String::new(),
            sides: std::array::from_fn(|_| Side {
                input: Input::default(),
                camera: Camera::default(),
                device_size: (0.0, 0.0),
                generation: Arc::new(AtomicU64::new(0)),
                task: None,
                requested: Vec::new(),
                error: None,
                focus: gitcomet_ui_kit::focus_order::field(cx),
            }),
            cache,
            owns_cache,
            linked: true,
            paused: false,
            active: 0,
            cap_fit: false,
            dragging: None,
            zoom_wheel: Default::default(),
            overlay: comparison::Overlay::new(prefs.compare, cx),
        }
    }

    pub fn set_inputs(
        &mut self,
        target: String,
        inputs: [Input; 3],
        cap_fit: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let reset = self.target != target;
        if reset {
            self.target = target;
            self.linked = true;
            self.paused = false;
            self.dragging = None;
            self.zoom_wheel = Default::default();
            self.overlay.reset();
            self.active = inputs.iter().position(|i| i.source.is_some()).unwrap_or(0);
        }
        let mut changed = reset;
        if inputs[self.active].source.is_none() {
            self.active = inputs
                .iter()
                .position(|input| input.source.is_some())
                .unwrap_or(0);
        }
        self.cap_fit = cap_fit;
        let before = shown(&self.sides);
        for (side, input) in self.sides.iter_mut().zip(inputs) {
            if reset
                || side.input.source.as_ref().map(|s| s.id) != input.source.as_ref().map(|s| s.id)
                || side.input.frame != input.frame
            {
                side.cancel();
                changed = true;
            }
            if reset {
                side.camera = Camera::default();
                side.device_size = (0.0, 0.0);
            }
            side.input = input;
        }
        let after = shown(&self.sides);
        if before != after {
            self.cache.show(&before, &after);
            self.cache.drain(cx);
        }
        if changed {
            cx.notify();
        }
    }

    fn natural(&self, index: usize) -> (f64, f64) {
        let dimensions = |side: &Side| side.input.source.as_ref().map_or((0, 0), |s| s.dimensions);
        let (w, h) = if self.shares_camera() {
            self.sides
                .iter()
                .map(dimensions)
                .fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)))
        } else {
            dimensions(&self.sides[index])
        };
        (f64::from(w), f64::from(h))
    }

    fn view_size(&self, index: usize) -> (f64, f64) {
        if !self.linked || self.active_overlay().is_some() {
            return self.sides[index].device_size;
        }
        self.sides
            .iter()
            .filter(|side| {
                side.input.source.is_some() && side.device_size.0 > 0.0 && side.device_size.1 > 0.0
            })
            .map(|side| side.device_size)
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1)))
            .unwrap_or(self.sides[index].device_size)
    }

    fn layout(&mut self, index: usize) {
        let natural = self.natural(index);
        let view = self.view_size(index);
        let linked = self.shares_camera();
        let mut camera = self.sides[if linked { self.active } else { index }].camera;
        camera.layout(view, natural, self.cap_fit);
        if linked {
            let overlay = self.active_overlay().is_some();
            for side in &mut self.sides {
                if overlay {
                    side.device_size = view;
                }
                side.camera = camera;
            }
        } else {
            self.sides[index].camera = camera;
        }
    }

    pub fn zoom(&mut self, zoom: Zoom, pointer: Option<(f64, f64)>, cx: &mut gpui::Context<Self>) {
        let index = self.active;
        self.layout(index);
        let view = self.sides[index].device_size;
        let camera = &mut self.sides[index].camera;
        let anchor = pointer.unwrap_or((view.0 / 2.0, view.1 / 2.0));
        match zoom {
            Zoom::Fit => camera.fit = true,
            Zoom::Scale(scale) => camera.zoom(scale, anchor, view),
            Zoom::Step(step) => camera.zoom(camera.step(step), anchor, view),
        }
        self.layout(index);
        cx.notify();
    }

    fn zoom_side(&mut self, index: usize, zoom: Zoom, cx: &mut gpui::Context<Self>) {
        if self.sides[index].input.source.is_some() {
            self.active = index;
            self.zoom(zoom, None, cx);
        }
    }

    fn pan(&mut self, index: usize, delta: (f64, f64), cx: &mut gpui::Context<Self>) -> bool {
        self.active = index;
        let camera = &mut self.sides[index].camera;
        // Fit shows the whole image, so there is nothing to pan; keeping Fit
        // lets a resize refit.
        if camera.fit {
            return false;
        }
        let before = camera.center;
        camera.center.0 -= delta.0 / camera.scale;
        camera.center.1 -= delta.1 / camera.scale;
        self.layout(index);
        let moved = self.sides[index].camera.center != before;
        if moved {
            cx.notify();
        }
        moved
    }

    fn wheel_zoom(
        &mut self,
        index: usize,
        event: &gpui::ScrollWheelEvent,
        pointer: Point<Pixels>,
        dpr: f64,
        cx: &mut gpui::Context<Self>,
    ) {
        self.active = index;
        let Some(step) = self.zoom_wheel.step(event) else {
            return;
        };
        self.zoom(
            Zoom::Step(step),
            Some((
                f64::from(f32::from(pointer.x)) * dpr,
                f64::from(f32::from(pointer.y)) * dpr,
            )),
            cx,
        );
    }

    pub fn toggle_linked(&mut self, cx: &mut gpui::Context<Self>) {
        self.linked = !self.linked;
        if self.linked {
            // Adopt the active pane's actual zoom, including when that pane
            // was fitted to a smaller source. Fit can be requested again for
            // the combined source extents.
            self.sides[self.active].camera.fit = false;
        }
        self.layout(self.active);
        cx.notify();
    }
    pub fn toggle_paused(&mut self, cx: &mut gpui::Context<Self>) {
        self.paused = !self.paused;
        for side in &mut self.sides {
            side.cancel();
        }
        cx.notify();
    }
    pub fn animated(&self) -> bool {
        self.sides.iter().any(|s| {
            s.input
                .preview
                .as_ref()
                .is_some_and(|i| i.frame_count() > 1)
        })
    }
    /// Whether every side uses one camera: linked, or two images in one
    /// place, which always share it.
    pub fn shares_camera(&self) -> bool {
        self.linked || self.active_overlay().is_some()
    }
    pub fn comparison(&self) -> bool {
        self.sides
            .iter()
            .filter(|s| s.input.source.is_some())
            .count()
            > 1
    }
    pub fn raster(&self) -> bool {
        self.sides
            .iter()
            .any(|s| s.input.source.as_ref().is_some_and(|s| !s.vector))
    }
    pub fn zoom_label(&self) -> String {
        self.zoom_label_for(self.active)
    }
    fn zoom_label_for(&self, index: usize) -> String {
        let camera = self.sides[index].camera;
        if camera.fit {
            format!("Fit · {:.0}%", camera.scale * 100.0)
        } else {
            format!("{:.0}%", camera.scale * 100.0)
        }
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn requested_tiles(&self) -> usize {
        self.sides.iter().map(|side| side.requested.len()).sum()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Group {
    /// The decoded preview `side` shows while its detailed tiles load.
    pub fn side_preview(&self, side: usize) -> Option<&Arc<gpui::RenderImage>> {
        self.sides[side].input.preview.as_ref()
    }

    /// Why `side`'s last detail request failed, if it did.
    pub fn side_error(&self, side: usize) -> Option<&str> {
        self.sides[side].error.as_deref()
    }
}

#[derive(gpui::IntoElement)]
pub struct ImageViewport {
    pub group: Entity<Group>,
    pub side: usize,
    pub theme: AppTheme,
}
impl gpui::RenderOnce for ImageViewport {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.group.update(cx, |group, cx| {
            group.render_viewport(self.side, self.theme, Span::Full, cx)
        })
    }
}

#[cfg(test)]
mod tests;
