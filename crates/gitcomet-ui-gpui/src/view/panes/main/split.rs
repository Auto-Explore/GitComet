use super::super::super::*;
use super::MainPaneView;

const HISTORY_MIN_HEIGHT_PX: f32 = 120.0;
const DIFF_MIN_HEIGHT_PX: f32 = 160.0;
const DEFAULT_HISTORY_SHARE: f32 = 0.4;
const DIVIDER_HEIGHT_PX: f32 = 6.0;

#[derive(Default)]
pub(super) struct HistoryDiffSplit {
    /// Design units, so the band keeps its size across zoom changes.
    history_height: Option<f32>,
    resize: Option<SplitResize>,
    measured: Pixels,
}

#[derive(Clone, Copy)]
struct SplitResize {
    start_y: Pixels,
    start_height: Pixels,
}

struct HistoryDiffSplitDrag;

impl HistoryDiffSplit {
    pub(super) fn history_height(&self) -> Option<f32> {
        self.history_height
    }

    pub(super) fn set_history_height(&mut self, height: Option<f32>) {
        self.history_height = height;
    }

    fn shown_history_height(&self, scale: crate::ui_scale::UiScale) -> Option<Pixels> {
        let available = self.measured - px(DIVIDER_HEIGHT_PX);
        (self.measured > px(0.0)).then(|| {
            clamp_vertical_split_height(
                self.history_height
                    .map_or(available * DEFAULT_HISTORY_SHARE, |height| scale.px(height)),
                available,
                scale.px(HISTORY_MIN_HEIGHT_PX),
                scale.px(DIFF_MIN_HEIGHT_PX),
            )
        })
    }

    fn begin_resize(&mut self, y: Pixels, scale: crate::ui_scale::UiScale) {
        self.resize = self
            .shown_history_height(scale)
            .map(|start_height| SplitResize {
                start_y: y,
                start_height,
            });
    }

    /// History grows as the divider moves away from it: down when History
    /// is on top, up when it is at the bottom.
    fn drag_to(
        &mut self,
        y: Pixels,
        history_on_top: bool,
        scale: crate::ui_scale::UiScale,
    ) -> bool {
        let Some(resize) = self.resize else {
            return false;
        };
        let moved = y - resize.start_y;
        let next = scale.design_units_from_pixels(clamp_vertical_split_height(
            resize.start_height + if history_on_top { moved } else { -moved },
            self.measured - px(DIVIDER_HEIGHT_PX),
            scale.px(HISTORY_MIN_HEIGHT_PX),
            scale.px(DIFF_MIN_HEIGHT_PX),
        ));
        let changed = self.history_height != Some(next);
        self.history_height = Some(next);
        changed
    }

    fn end_resize(&mut self) -> bool {
        self.resize.take().is_some()
    }
}

impl MainPaneView {
    pub(super) fn split_view(&mut self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let history_on_top =
            self.diff_renderer.read(cx).effective_placement() != DiffPlacement::SplitAbove;
        let theme = AppTheme::current(cx);
        let scale = crate::ui_scale::UiScale::current(cx);
        let history_height: gpui::Length = match self.split.shown_history_height(scale) {
            Some(height) => height.into(),
            None => relative(DEFAULT_HISTORY_SHARE).into(),
        };
        let measured = cx.weak_entity();
        let history = div()
            .debug_selector(|| "main_split_history".to_string())
            .w_full()
            .h(history_height)
            .flex_none()
            .child(stable_cached_fill_view(self.history_view.clone()))
            .into_any_element();
        let divider = self.split_divider(history_on_top, theme, scale, cx);
        let diff = div()
            .debug_selector(|| "main_split_diff".to_string())
            .w_full()
            .flex_1()
            .min_h(px(0.0))
            .child(stable_cached_fill_view(self.diff_renderer.clone()))
            .into_any_element();
        div()
            .id("main_split")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.0))
            .children(if history_on_top {
                [history, divider, diff]
            } else {
                [diff, divider, history]
            })
            .child(
                gpui::canvas(
                    move |bounds, _, cx| {
                        let _ = measured.update(cx, |pane, cx| {
                            if pane.split.measured != bounds.size.height {
                                pane.split.measured = bounds.size.height;
                                cx.notify();
                            }
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .into_any_element()
    }

    fn end_split_resize(&mut self, cx: &mut gpui::Context<Self>) {
        if self.split.end_resize() {
            cx.notify();
            let _ = self
                .root_view
                .update(cx, |root, cx| root.schedule_ui_settings_persist(cx));
        }
    }

    fn split_divider(
        &mut self,
        history_on_top: bool,
        theme: AppTheme,
        scale: crate::ui_scale::UiScale,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        div()
            .id("main_split_divider")
            .debug_selector(|| "main_split_divider".to_string())
            .group("main_split_divider")
            .h(px(DIVIDER_HEIGHT_PX))
            .w_full()
            .flex_none()
            .cursor(CursorStyle::ResizeUpDown)
            .child(components::resize_grip(
                theme,
                scale,
                "main_split_divider",
                components::ResizeGripAxis::Horizontal,
                self.split.resize.is_some(),
                Some(theme.colors.stroke.subtle),
            ))
            .on_resize_drag(HistoryDiffSplitDrag)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    crate::press_gesture::claim_press(cx);
                    crate::text_selection_owner::preserve(cx);
                    this.split.begin_resize(e.position.y, scale);
                    cx.notify();
                }),
            )
            .on_drag_move(cx.listener(
                move |this, e: &gpui::DragMoveEvent<HistoryDiffSplitDrag>, _window, cx| {
                    if this
                        .split
                        .drag_to(e.event.position.y, history_on_top, scale)
                    {
                        cx.notify();
                    }
                },
            ))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _e, _window, cx| this.end_split_resize(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _e, _window, cx| this.end_split_resize(cx)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(measured: f32, history_height: Option<f32>) -> HistoryDiffSplit {
        HistoryDiffSplit {
            history_height,
            resize: None,
            measured: px(measured),
        }
    }

    fn scale() -> crate::ui_scale::UiScale {
        crate::ui_scale::UiScale::from_percent(100)
    }

    #[test]
    fn a_zoom_change_scales_the_band_and_keeps_its_stored_height() {
        let doubled = crate::ui_scale::UiScale::from_percent(200);
        let mut split = split(1206.0, Some(240.0));
        assert_eq!(split.shown_history_height(doubled), Some(px(480.0)));
        split.begin_resize(px(500.0), doubled);
        assert!(split.drag_to(px(600.0), true, doubled));
        assert_eq!(
            split.history_height(),
            Some(290.0),
            "a 100px drag at 200% moves 50 design units"
        );
    }

    #[test]
    fn an_unmeasured_split_has_no_height_yet() {
        assert_eq!(split(0.0, None).shown_history_height(scale()), None);
    }

    #[test]
    fn the_history_takes_its_default_share_until_dragged() {
        let available = 1006.0 - DIVIDER_HEIGHT_PX;
        assert_eq!(
            split(1006.0, None).shown_history_height(scale()),
            Some(px(available * DEFAULT_HISTORY_SHARE))
        );
    }

    #[test]
    fn a_stored_height_keeps_both_sides_above_their_minimums() {
        assert_eq!(
            split(606.0, Some(20.0)).shown_history_height(scale()),
            Some(px(HISTORY_MIN_HEIGHT_PX))
        );
        assert_eq!(
            split(606.0, Some(590.0)).shown_history_height(scale()),
            Some(px(600.0 - DIFF_MIN_HEIGHT_PX))
        );
    }

    #[test]
    fn a_drag_moves_the_divider_by_the_pointer_delta_within_the_minimums() {
        let mut split = split(606.0, Some(240.0));
        split.begin_resize(px(300.0), scale());
        assert!(split.drag_to(px(350.0), true, scale()));
        assert_eq!(split.shown_history_height(scale()), Some(px(290.0)));
        assert!(split.drag_to(px(-900.0), true, scale()));
        assert_eq!(
            split.shown_history_height(scale()),
            Some(px(HISTORY_MIN_HEIGHT_PX))
        );
        assert!(split.end_resize());
        assert!(
            !split.drag_to(px(500.0), true, scale()),
            "no drag once released"
        );
    }

    #[test]
    fn history_at_the_bottom_grows_as_the_divider_moves_up() {
        let mut split = split(606.0, Some(240.0));
        split.begin_resize(px(360.0), scale());
        assert!(split.drag_to(px(310.0), false, scale()));
        assert_eq!(split.shown_history_height(scale()), Some(px(290.0)));
        assert!(split.drag_to(px(900.0), false, scale()));
        assert_eq!(
            split.shown_history_height(scale()),
            Some(px(HISTORY_MIN_HEIGHT_PX))
        );
    }
}
