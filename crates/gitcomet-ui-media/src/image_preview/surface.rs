use super::{Group, Preferences, Side, Span, TileKey, Zoom, ZoomStep, animates, cache::TILE_COUNT};
use gitcomet_ui_kit::theme::AppTheme;
use gitcomet_ui_kit::tooltip::GitCometTooltipExt as _;
use gpui::prelude::*;
use gpui::{AnyElement, Bounds, Entity, Pixels, RenderImage, Window, div, px};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tiles::{VisibleImage, device_bounds};

mod tiles;

const GRID_SQUARE: f32 = 8.0;
const MASK_INSET_DEVICE_PX: f64 = 0.25;

enum Backdrop {
    Canvas,
    White,
    Grid,
}

struct Painting {
    image: VisibleImage,
    backdrop: Backdrop,
    preview: Option<Arc<RenderImage>>,
    frame: usize,
    keys: Vec<TileKey>,
    tiles: Vec<Option<Arc<RenderImage>>>,
}

fn content_mask(bounds: Bounds<f64>, dpr: f32) -> gpui::ContentMask<Pixels> {
    gpui::ContentMask {
        bounds: bounds
            .inset(MASK_INSET_DEVICE_PX)
            .map(|p| px(p as f32 / dpr)),
        ..Default::default()
    }
}

fn paint_image(window: &mut Window, bounds: Bounds<Pixels>, image: Arc<RenderImage>, frame: usize) {
    // paint_image rounds clipped texture coordinates to integer texels.
    // Keep the full mapping and clip only the content.
    let _ = window.paint_image(
        bounds,
        bounds,
        gpui::Corners::default(),
        0.0,
        image,
        frame,
        false,
    );
}

impl Painting {
    fn paint(self, theme: AppTheme, window: &mut Window) {
        if self.image.clip.is_empty() {
            return;
        }
        let dpr = window.scale_factor();
        let logical = |p: f64| px(p as f32 / dpr);
        let image = self.image.bounds.map(logical);
        let mask = content_mask(self.image.clip, dpr);
        window.with_content_mask(Some(mask), |window| {
            match self.backdrop {
                Backdrop::Canvas => {}
                Backdrop::White => {
                    window.paint_quad(gpui::PaintQuad::new(image).background(gpui::white()))
                }
                Backdrop::Grid => {
                    let light = theme.colors.surface.raised;
                    let pattern =
                        gpui::checkerboard(theme.colors.stroke.default, GRID_SQUARE * dpr);
                    window.paint_quad(gpui::PaintQuad::new(image).background(light));
                    window.paint_quad(gpui::PaintQuad::new(image).background(pattern));
                }
            }
            if self.tiles.iter().all(Option::is_none) {
                if let Some(preview) = self.preview {
                    paint_image(window, image, preview, self.frame);
                }
                return;
            }
            let mut tiles = self.tiles.into_iter();
            for key in self.keys {
                let bounds = self.image.tile_bounds(key);
                if let Some(tile) = tiles.next().flatten() {
                    paint_image(window, bounds.map(logical), tile, 0);
                } else if let Some(preview) = &self.preview {
                    let mask = content_mask(bounds.intersect(&self.image.clip), dpr);
                    window.with_content_mask(Some(mask), |window| {
                        paint_image(window, image, preview.clone(), self.frame);
                    });
                }
            }
        });
    }
}

impl Side {
    fn playing(&self, animate: bool) -> bool {
        animate
            && self
                .input
                .preview
                .as_ref()
                .is_some_and(|image| image.frame_count() > 1)
    }
}

impl Group {
    fn request(
        &mut self,
        index: usize,
        keys: &[TileKey],
        complete: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let side = &mut self.sides[index];
        if side.requested == keys && (complete || side.task.is_some() || side.error.is_some()) {
            return;
        }
        side.cancel();
        side.requested.extend_from_slice(keys);
        if complete {
            return;
        }
        let Some(source) = side.input.source.clone() else {
            return;
        };
        let keys = keys.to_vec();
        let generation = side.generation.clone();
        let expected = generation.load(Ordering::Relaxed);
        let cache = self.cache.clone();
        side.task = Some(cx.spawn(async move |group, cx| {
            let result = gitcomet_ui_kit::ui_runtime::background_compute_with_priority(
                cx.background_executor(),
                gpui::Priority::High,
                move || cache.render(&source, &keys, &generation, expected),
            )
            .await;
            let _ = group.update(cx, |this, cx| {
                let side = &mut this.sides[index];
                if side.generation.load(Ordering::Relaxed) != expected {
                    return;
                }
                side.task = None;
                side.error = result.err();
                this.cache.drain(cx);
                cx.notify();
            });
        }));
    }

    fn detail_budget(&self, index: usize, view: Bounds<f64>, span: Span, animate: bool) -> usize {
        let Some((old, new)) = self.active_overlay() else {
            let count = self
                .sides
                .iter()
                .filter(|s| s.input.source.is_some())
                .count();
            return TILE_COUNT / count.max(1);
        };
        let other = &self.sides[if index == old { new } else { old }];
        let Some(source) = &other.input.source else {
            return TILE_COUNT;
        };
        if other.playing(animate) {
            return TILE_COUNT;
        }
        let other_span = match span {
            Span::Before(x) => Span::After(x),
            Span::After(x) => Span::Before(x),
            Span::Full if self.overlay.opacity == 0. || self.overlay.opacity == 1. => {
                return TILE_COUNT;
            }
            Span::Overlay | Span::Full => Span::Full,
        };
        let other_image = VisibleImage::new(source, other.camera, view, other_span);
        TILE_COUNT - other_image.tile_count().min(TILE_COUNT / 2)
    }

    fn prepare_image(
        &mut self,
        index: usize,
        span: Span,
        view: Bounds<f64>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<Painting> {
        self.cache.drain(cx);
        let device_size = (view.size.width, view.size.height);
        let resized = self.sides[index].device_size != device_size;
        let before = self.sides[index].camera;
        self.sides[index].device_size = device_size;
        self.layout(index);
        let side = &self.sides[index];
        let camera = side.camera;
        if resized || (before.fit, before.scale) != (camera.fit, camera.scale) {
            let state = cx.entity().downgrade();
            window.on_next_frame(move |_, cx| {
                let _ = state.update(cx, |_, cx| cx.notify());
            });
        }
        let source = side.input.source.as_ref()?;
        let image = VisibleImage::new(source, camera, view, span);
        let prefs = Preferences::current(cx);
        let backdrop = if prefs.transparency_grid {
            Backdrop::Grid
        } else if source.vector {
            Backdrop::White
        } else {
            Backdrop::Canvas
        };
        let preview = side.input.preview.clone();
        let frame = side.input.frame;
        let animate = !self.paused && animates(window, cx);
        let limit = if side.playing(animate) {
            0
        } else {
            self.detail_budget(index, view, span, animate)
        };
        let keys = image.keys(source, frame, prefs, limit);
        let detail = &keys[..keys.len().min(limit)];
        let tiles = if detail.is_empty() {
            Vec::new()
        } else {
            self.cache.lookup(detail)
        };
        self.request(index, detail, tiles.iter().all(Option::is_some), cx);
        Some(Painting {
            image,
            backdrop,
            preview,
            frame,
            keys,
            tiles,
        })
    }

    fn listen_for_pan_zoom(
        state: Entity<Group>,
        index: usize,
        hitbox: gpui::Hitbox,
        window: &mut Window,
    ) {
        let zoom_state = state.clone();
        let origin = hitbox.origin;
        gitcomet_ui_kit::zoom_wheel::on_zoom_wheel(window, hitbox, move |event, window, cx| {
            let pointer = event.position - origin;
            let dpr = f64::from(window.scale_factor());
            zoom_state.update(cx, |this, cx| {
                this.wheel_zoom(index, event, pointer, dpr, cx)
            });
        });
        let moving = state.clone();
        window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
            if phase != gpui::DispatchPhase::Capture {
                return;
            }
            let Some((dragged, previous)) = moving.read(cx).dragging else {
                return;
            };
            if dragged != index {
                return;
            }
            moving.update(cx, |this, cx| {
                if !event.dragging() {
                    this.dragging = None;
                    cx.notify();
                    return;
                }
                let dpr = f64::from(window.scale_factor());
                let delta = event.position - previous;
                this.dragging = Some((index, event.position));
                this.pan(
                    index,
                    (
                        f64::from(f32::from(delta.x)) * dpr,
                        f64::from(f32::from(delta.y)) * dpr,
                    ),
                    cx,
                );
            });
        });
        window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, cx| {
            if phase == gpui::DispatchPhase::Capture
                && event.button == gpui::MouseButton::Left
                && state
                    .read(cx)
                    .dragging
                    .is_some_and(|(side, _)| side == index)
            {
                state.update(cx, |this, cx| {
                    this.dragging = None;
                    cx.notify();
                });
            }
        });
    }

    pub(super) fn render_viewport(
        &mut self,
        index: usize,
        theme: AppTheme,
        span: Span,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let interactive = !matches!(span, Span::Before(_) | Span::Overlay);
        let state = cx.entity();
        let painted_state = state.clone();
        let canvas = gpui::canvas(
            move |bounds, window, cx| {
                let view = device_bounds(bounds, window.scale_factor());
                let painting = state.update(cx, |this, cx| {
                    this.prepare_image(index, span, view, window, cx)
                });
                let hitbox =
                    interactive.then(|| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal));
                (hitbox, painting)
            },
            move |_, (hitbox, painting), window, _| {
                if let Some(painting) = painting {
                    painting.paint(theme, window);
                }
                if let Some(hitbox) = hitbox {
                    Self::listen_for_pan_zoom(painted_state, index, hitbox, window);
                }
            },
        )
        .size_full();
        if !interactive {
            return div()
                .size_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .overflow_hidden()
                .child(canvas)
                .into_any_element();
        }
        let warning = self.sides[index]
            .error
            .as_ref()
            .filter(|_| self.active_overlay().is_none());
        div()
            .id(("image_viewport", index))
            .debug_selector(|| "image_viewport".into())
            .size_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .overflow_hidden()
            .track_focus(&self.sides[index].focus)
            .tab_index(0)
            .cursor(if self.dragging.is_some() {
                gpui::CursorStyle::ClosedHand
            } else {
                gpui::CursorStyle::OpenHand
            })
            .gitcomet_tooltip(
                theme,
                "Drag or scroll to pan · Ctrl/Cmd+scroll to zoom · Double-click to fit".into(),
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    this.active = index;
                    window.focus(&this.sides[index].focus, cx);
                    if event.click_count == 2 {
                        this.zoom(Zoom::Fit, None, cx);
                    } else {
                        this.dragging = Some((index, event.position));
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            )
            .on_scroll_wheel(cx.listener(
                move |this, event: &gpui::ScrollWheelEvent, window, cx| {
                    // Zooming is the capture-phase listener's.
                    if gitcomet_ui_kit::zoom_wheel::is_zoom_wheel(&event.modifiers) {
                        return;
                    }
                    let delta = event.delta.pixel_delta(window.line_height());
                    let dpr = f64::from(window.scale_factor());
                    let delta = (
                        f64::from(f32::from(delta.x)) * dpr,
                        f64::from(f32::from(delta.y)) * dpr,
                    );
                    if this.pan(index, delta, cx) {
                        cx.stop_propagation();
                    }
                },
            ))
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                let modifiers = &event.keystroke.modifiers;
                if modifiers.control || modifiers.platform || modifiers.alt {
                    return;
                }
                let zoom = match event.keystroke.key.as_str() {
                    "+" | "=" => Zoom::Step(ZoomStep::In),
                    "-" => Zoom::Step(ZoomStep::Out),
                    "0" => Zoom::Fit,
                    "1" => Zoom::Scale(1.0),
                    _ => return,
                };
                this.active = index;
                this.zoom(zoom, None, cx);
                cx.stop_propagation();
            }))
            .child(canvas)
            .when_some(warning, |d, error| {
                d.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .p_1()
                        .bg(theme.colors.surface.raised)
                        .text_color(theme.colors.status.warning.foreground)
                        .child(format!("Detailed preview unavailable: {error}")),
                )
            })
            .into_any_element()
    }
}
