use super::*;
use gitcomet_ui_kit::theme::AppTheme;
use gitcomet_ui_kit::tooltip::GitCometTooltipExt as _;
use gpui::AnyElement;
use gpui::Bounds;
use gpui::div;
use gpui::px;
use std::sync::Arc;

/// The transparency grid's squares, in logical pixels at every zoom.
pub(super) const GRID_SQUARE: f32 = 8.0;

/// The image's size on screen in device pixels.
fn output_size(source: &Source, camera: Camera) -> (u32, u32) {
    (
        (f64::from(source.dimensions.0) * camera.scale)
            .round()
            .max(1.0) as u32,
        (f64::from(source.dimensions.1) * camera.scale)
            .round()
            .max(1.0) as u32,
    )
}

/// The darker squares of a checkerboard anchored at `anchor`, clipped to
/// `area`; the lighter tone fills the whole area beneath them.
pub(super) fn checker_squares(area: Bounds<Pixels>, anchor: Point<Pixels>) -> Vec<Bounds<Pixels>> {
    let square = GRID_SQUARE;
    let span = |from: Pixels, to: Pixels, anchor: Pixels| {
        let first = ((f32::from(from) - f32::from(anchor)) / square).floor() as i64;
        let last = ((f32::from(to) - f32::from(anchor)) / square).ceil() as i64;
        first..last
    };
    let mut squares = Vec::new();
    if area.size.width <= px(0.0) || area.size.height <= px(0.0) {
        return squares;
    }
    for row in span(area.top(), area.bottom(), anchor.y) {
        for column in span(area.left(), area.right(), anchor.x) {
            if (row + column).rem_euclid(2) != 0 {
                continue;
            }
            let cell = Bounds::new(
                gpui::point(
                    anchor.x + px(column as f32 * square),
                    anchor.y + px(row as f32 * square),
                ),
                gpui::size(px(square), px(square)),
            )
            .intersect(&area);
            if cell.size.width > px(0.0) && cell.size.height > px(0.0) {
                squares.push(cell);
            }
        }
    }
    squares
}

/// `bounds` narrowed to `span`, its edges on device pixels so two spans
/// meeting at a divider neither overlap nor leave a seam.
pub(super) fn span_mask(bounds: Bounds<Pixels>, span: Span, dpr: f32) -> Bounds<Pixels> {
    let (from, to) = span.range();
    let edge = |fraction: f32, fallback: Pixels| {
        if fraction <= 0.0 || fraction >= 1.0 {
            return fallback;
        }
        let x = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * fraction;
        px((x * dpr).round() / dpr)
    };
    let left = edge(
        from,
        if from >= 1.0 {
            bounds.right()
        } else {
            bounds.left()
        },
    );
    let right = edge(
        to,
        if to <= 0.0 {
            bounds.left()
        } else {
            bounds.right()
        },
    )
    .max(left);
    Bounds::from_corners(
        gpui::point(left, bounds.top()),
        gpui::point(right, bounds.bottom()),
    )
}

/// Whether `key`'s tile meets `mask`, the part of the view a swipe side shows.
/// Each side loads only the tiles it shows, so the two share one view's
/// worth of the budget.
fn tile_in_mask(
    key: &TileKey,
    origin_x: f64,
    bounds: Bounds<Pixels>,
    mask: Bounds<Pixels>,
    dpr: f32,
) -> bool {
    let from = f64::from(f32::from(mask.left() - bounds.left()) * dpr);
    let to = f64::from(f32::from(mask.right() - bounds.left()) * dpr);
    let left = origin_x + f64::from(key.column * resample::TILE);
    left < to && left + f64::from(resample::TILE) > from
}

/// Where the grid goes: the image's on-screen rectangle within `mask`, and
/// the corner its squares start from.
fn grid_area(
    source: &Source,
    camera: Camera,
    origin: Point<Pixels>,
    mask: Bounds<Pixels>,
    dpr: f32,
) -> (Bounds<Pixels>, Point<Pixels>) {
    let output = output_size(source, camera);
    let size = gpui::size(px(output.0 as f32 / dpr), px(output.1 as f32 / dpr));
    (mask.intersect(&Bounds::new(origin, size)), origin)
}

fn paint_grid(
    window: &mut Window,
    (area, anchor): (Bounds<Pixels>, Point<Pixels>),
    (light, dark): (gpui::Rgba, gpui::Rgba),
) {
    window.paint_quad(gpui::PaintQuad::new(area).background(light));
    for square in checker_squares(area, anchor) {
        window.paint_quad(gpui::PaintQuad::new(square).background(dark));
    }
}

fn visible_keys(
    source: &Source,
    frame: usize,
    camera: Camera,
    view: (f64, f64),
    prefs: Preferences,
) -> Vec<TileKey> {
    let output = output_size(source, camera);
    let origin = camera.origin(view);
    let left = (-origin.0).max(0.0).min(f64::from(output.0)) as u32;
    let top = (-origin.1).max(0.0).min(f64::from(output.1)) as u32;
    let right = (view.0 - origin.0).ceil().max(0.0).min(f64::from(output.0)) as u32;
    let bottom = (view.1 - origin.1).ceil().max(0.0).min(f64::from(output.1)) as u32;
    if right <= left || bottom <= top {
        return Vec::new();
    }
    // Integer output dimensions define the actual scale seen on screen.
    let scale = (f64::from(output.0) / f64::from(source.dimensions.0))
        .min(f64::from(output.1) / f64::from(source.dimensions.1));
    let sampling = if source.vector {
        filter::Sampling::Nearest
    } else {
        filter::sampling(prefs.mode, prefs.filter, scale)
    };
    let mut keys = Vec::new();
    for row in top / resample::TILE..bottom.div_ceil(resample::TILE) {
        for column in left / resample::TILE..right.div_ceil(resample::TILE) {
            keys.push(TileKey {
                source: source.id,
                frame,
                output,
                sampling,
                column,
                row,
            });
        }
    }
    keys
}

impl Group {
    fn request(
        &mut self,
        index: usize,
        source: Arc<Source>,
        keys: Vec<TileKey>,
        cx: &mut gpui::Context<Self>,
    ) {
        let side = &mut self.sides[index];
        if side.requested == keys
            && (side.task.is_some()
                || side.error.is_some()
                || keys.iter().all(|k| self.cache.peek(k).is_some()))
        {
            return;
        }
        side.cancel();
        side.requested = keys.clone();
        if keys.iter().all(|key| self.cache.peek(key).is_some()) {
            return;
        }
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

    pub(super) fn render_viewport(
        &mut self,
        index: usize,
        theme: AppTheme,
        span: Span,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        // In a swipe the old image's layer only paints; the new image's layer
        // beneath it takes the pointer for the whole view.
        let interactive = !matches!(span, Span::Before(_) | Span::Overlay);
        let grid_tones = (theme.colors.surface.raised, theme.colors.stroke.default);
        let state = cx.entity();
        let painted_state = state.clone();
        let canvas = gpui::canvas(
            move |bounds, window, cx| {
                state.update(cx, |this, cx| {
                    this.cache.drain(cx);
                    let dpr = window.scale_factor();
                    let view = (
                        f64::from(f32::from(bounds.size.width) * dpr),
                        f64::from(f32::from(bounds.size.height) * dpr),
                    );
                    let resized = this.sides[index].device_size != view;
                    let before = this.sides[index].camera;
                    this.sides[index].device_size = view;
                    this.layout(index);
                    let after = this.sides[index].camera;
                    if resized || (before.fit, before.scale) != (after.fit, after.scale) {
                        let state = cx.entity().downgrade();
                        window.on_next_frame(move |_, cx| {
                            let _ = state.update(cx, |_, cx| cx.notify());
                        });
                    }
                    let input = this.sides[index].input.clone();
                    let camera = this.sides[index].camera;
                    let Some(source) = input.source else {
                        return (None, None, Vec::new());
                    };
                    let hitbox = interactive
                        .then(|| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal));
                    let prefs = Preferences::current(cx);
                    let mask = span_mask(bounds, span, dpr);
                    let mut keys = visible_keys(&source, input.frame, camera, view, prefs);
                    let origin_x = camera.origin(view).0;
                    keys.retain(|key| tile_in_mask(key, origin_x, bounds, mask, dpr));
                    // Reduced motion or an inactive window holds the frame still.
                    let playing = !this.paused
                        && input.preview.as_ref().is_some_and(|i| i.frame_count() > 1)
                        && animates(window, cx);
                    if !playing {
                        // Very large displays can exceed the entire tile budget.
                        // Keep detail nearest the viewport center and use the bounded
                        // preview elsewhere, instead of continuously evicting and
                        // rebuilding the other comparison pane's visible tiles.
                        let count = this
                            .sides
                            .iter()
                            .filter(|s| s.input.source.is_some())
                            .count()
                            .max(1);
                        let mut detailed = keys.clone();
                        if detailed.len() > cache::TILE_COUNT / count {
                            let origin = camera.origin(view);
                            detailed.sort_by(|a, b| {
                                let distance = |key: &TileKey| {
                                    let x =
                                        f64::from(key.column * resample::TILE) + 256.0 + origin.0
                                            - view.0 / 2.0;
                                    let y = f64::from(key.row * resample::TILE) + 256.0 + origin.1
                                        - view.1 / 2.0;
                                    x * x + y * y
                                };
                                distance(a).total_cmp(&distance(b))
                            });
                            detailed.truncate(cache::TILE_COUNT / count);
                        }
                        this.request(index, source.clone(), detailed, cx);
                    }
                    let origin = camera.origin(view);
                    let origin = gpui::point(
                        px((f32::from(bounds.origin.x) * dpr).round() / dpr
                            + origin.0 as f32 / dpr),
                        px((f32::from(bounds.origin.y) * dpr).round() / dpr
                            + origin.1 as f32 / dpr),
                    );
                    let grid = (prefs.transparency_grid && span != Span::Overlay)
                        .then(|| grid_area(&source, camera, origin, mask, dpr));
                    let mut draws = Vec::new();
                    for key in keys {
                        let tile_origin = origin
                            + gpui::point(
                                px((key.column * resample::TILE) as f32 / dpr),
                                px((key.row * resample::TILE) as f32 / dpr),
                            );
                        let tile_size = gpui::size(
                            px(
                                resample::TILE.min(key.output.0 - key.column * resample::TILE)
                                    as f32
                                    / dpr,
                            ),
                            px(
                                resample::TILE.min(key.output.1 - key.row * resample::TILE) as f32
                                    / dpr,
                            ),
                        );
                        let tile_bounds = Bounds::new(tile_origin, tile_size);
                        if !playing && let Some(image) = this.cache.peek(&key) {
                            draws.push((mask.intersect(&tile_bounds), tile_bounds, image, 0));
                        } else if let Some(image) = input.preview.as_ref() {
                            // Clip the temporary preview to missing tiles so translucent
                            // pixels never composite on top of a second copy of themselves.
                            let image_bounds = Bounds::new(
                                origin,
                                gpui::size(
                                    px(key.output.0 as f32 / dpr),
                                    px(key.output.1 as f32 / dpr),
                                ),
                            );
                            draws.push((
                                mask.intersect(&tile_bounds),
                                image_bounds,
                                image.clone(),
                                input.frame,
                            ));
                        }
                    }
                    (hitbox, grid, draws)
                })
            },
            move |_, (hitbox, grid, draws), window, _cx| {
                if let Some(grid) = grid {
                    paint_grid(window, grid, grid_tones);
                }
                for (clip, bounds, image, frame) in draws {
                    // paint_image rounds clipped texture coordinates to integer
                    // texels. Keep the full mapping and clip only the content.
                    window.with_content_mask(
                        Some(gpui::ContentMask {
                            bounds: clip,
                            ..Default::default()
                        }),
                        |window| {
                            let _ = window.paint_image(
                                bounds,
                                bounds,
                                gpui::Corners::default(),
                                0.0,
                                image,
                                frame,
                                false,
                            );
                        },
                    );
                }
                if let Some(hitbox) = hitbox {
                    let state = painted_state.clone();
                    let origin = hitbox.origin;
                    gitcomet_ui_kit::zoom_wheel::on_zoom_wheel(
                        window,
                        hitbox,
                        move |event, window, cx| {
                            let pointer = event.position - origin;
                            let dpr = f64::from(window.scale_factor());
                            state.update(cx, |this, cx| {
                                this.wheel_zoom(index, event, pointer, dpr, cx)
                            });
                        },
                    );
                }
                let state = painted_state.clone();
                window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Bubble {
                        return;
                    }
                    state.update(cx, |this, cx| {
                        let Some((side, previous)) = this.dragging else {
                            return;
                        };
                        if side != index {
                            return;
                        }
                        if !event.dragging() {
                            this.dragging = None;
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
                let state = painted_state.clone();
                window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Bubble
                        && event.button == gpui::MouseButton::Left
                    {
                        state.update(cx, |this, cx| {
                            if this.dragging.take().is_some() {
                                cx.notify();
                            }
                        });
                    }
                });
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
            .when_some(self.sides[index].error.clone(), |d, error| {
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_scale_is_independent_of_dpr_and_only_visible_tiles_are_requested() {
        let source = super::super::tests::source(1200, 800);
        let camera = Camera {
            fit: false,
            scale: 1.0,
            center: (600.0, 400.0),
        };
        for dpr in [1.0, 1.5, 2.0] {
            let keys = visible_keys(
                &source,
                0,
                camera,
                (400.0 * dpr, 300.0 * dpr),
                Preferences::default(),
            );
            assert!(keys.len() <= 6);
            assert!(keys.iter().all(|k| k.output == (1200, 800)));
        }
        let camera = Camera {
            scale: 64.0,
            ..camera
        };
        let keys = visible_keys(&source, 0, camera, (400.0, 300.0), Preferences::default());
        assert!(keys.len() <= 4);
        assert!(keys.iter().all(|k| k.sampling == filter::Sampling::Nearest));
    }
}
