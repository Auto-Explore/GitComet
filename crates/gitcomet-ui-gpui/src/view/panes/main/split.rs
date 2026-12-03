use super::super::super::*;
use super::MainPaneView;

const HISTORY_MIN_HEIGHT_PX: f32 = 120.0;
const DIFF_MIN_HEIGHT_PX: f32 = 160.0;
const DEFAULT_HISTORY_SHARE: f32 = 0.4;
const DIVIDER_HEIGHT_PX: f32 = 6.0;

#[derive(Default)]
pub(super) struct HistoryDiffSplit {
    history_height: Option<Pixels>,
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
    #[cfg(test)]
    pub(super) fn history_height(&self) -> Option<Pixels> {
        self.history_height
    }

    fn shown_history_height(&self, scale: crate::ui_scale::UiScale) -> Option<Pixels> {
        let available = self.measured - px(DIVIDER_HEIGHT_PX);
        (self.measured > px(0.0)).then(|| {
            clamp_vertical_split_height(
                self.history_height
                    .unwrap_or(available * DEFAULT_HISTORY_SHARE),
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

    fn drag_to(&mut self, y: Pixels, scale: crate::ui_scale::UiScale) -> bool {
        let Some(resize) = self.resize else {
            return false;
        };
        let next = clamp_vertical_split_height(
            resize.start_height + (y - resize.start_y),
            self.measured - px(DIVIDER_HEIGHT_PX),
            scale.px(HISTORY_MIN_HEIGHT_PX),
            scale.px(DIFF_MIN_HEIGHT_PX),
        );
        let changed = self.history_height != Some(next);
        self.history_height = Some(next);
        changed
    }

    fn end_resize(&mut self) -> bool {
        self.resize.take().is_some()
    }
}

impl MainPaneView {
    pub(super) fn history_above_diff_view(&mut self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let theme = AppTheme::current(cx);
        let scale = crate::ui_scale::UiScale::current(cx);
        let history_height: gpui::Length = match self.split.shown_history_height(scale) {
            Some(height) => height.into(),
            None => relative(DEFAULT_HISTORY_SHARE).into(),
        };
        let measured = cx.weak_entity();
        div()
            .id("main_split")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.0))
            .child(
                div()
                    .debug_selector(|| "main_split_history".to_string())
                    .w_full()
                    .h(history_height)
                    .flex_none()
                    .child(stable_cached_fill_view(self.history_view.clone())),
            )
            .child(self.split_divider(theme, scale, cx))
            .child(
                div()
                    .debug_selector(|| "main_split_diff".to_string())
                    .w_full()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(stable_cached_fill_view(self.diff_renderer.clone())),
            )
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

    fn split_divider(
        &mut self,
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
                    if this.split.drag_to(e.event.position.y, scale) {
                        cx.notify();
                    }
                },
            ))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _e, _window, cx| {
                    if this.split.end_resize() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _e, _window, cx| {
                    if this.split.end_resize() {
                        cx.notify();
                    }
                }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(measured: f32, history_height: Option<f32>) -> HistoryDiffSplit {
        HistoryDiffSplit {
            history_height: history_height.map(px),
            resize: None,
            measured: px(measured),
        }
    }

    fn scale() -> crate::ui_scale::UiScale {
        crate::ui_scale::UiScale::from_percent(100)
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
        assert!(split.drag_to(px(350.0), scale()));
        assert_eq!(split.shown_history_height(scale()), Some(px(290.0)));
        assert!(split.drag_to(px(-900.0), scale()));
        assert_eq!(
            split.shown_history_height(scale()),
            Some(px(HISTORY_MIN_HEIGHT_PX))
        );
        assert!(split.end_resize());
        assert!(!split.drag_to(px(500.0), scale()), "no drag once released");
    }
}
