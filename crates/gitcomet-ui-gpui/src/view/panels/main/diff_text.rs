use super::{
    AppTheme, DiffContentMode, DiffRenderer, DiffSplitResizeHandle, DiffSplitResizeState,
    DiffTextEmptySpaceDecoration, DiffTextRegion, DiffViewMode, Loadable, PANE_RESIZE_HANDLE_PX,
    ResizeDividerDrag, components, diff_split_drag_params, empty_diff_text_document,
    next_diff_split_drag_ratio,
};
use crate::kit::click::PointerClickExt as _;
use crate::kit::flow_uniform_list::flow_uniform_list;
use crate::view::panes::diff::helpers::state::DiffHorizontalScrollColumn;
use crate::view::panes::diff::{FileList, ZeroRowNotice};
use gpui::{
    AnyElement, CursorStyle, MouseButton, MouseDownEvent, Window, div, prelude::*, px, uniform_list,
};

struct StreamBlameDivider(gpui::Entity<DiffRenderer>);

impl gpui::UniformListDecoration for StreamBlameDivider {
    fn compute(
        &self,
        _: std::ops::Range<usize>,
        bounds: gpui::Bounds<gpui::Pixels>,
        scroll_offset: gpui::Point<gpui::Pixels>,
        _: gpui::Pixels,
        _: usize,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> AnyElement {
        let scale = crate::ui_scale::UiScale::current(cx);
        let Some(viewport) = self.0.read(cx).stream_text_viewport(scale) else {
            return div().into_any_element();
        };
        let visible = viewport
            .intersect(&window.content_mask().bounds)
            .intersect(&bounds);
        if visible.size.height <= px(0.0) {
            return div().into_any_element();
        }
        let handle = self.0.update(cx, |pane, cx| {
            pane.annotate_resize_handle(scale.percent(), pane.theme, cx)
        });
        div()
            .absolute()
            .top(visible.top() - bounds.top())
            .left(-scroll_offset.x)
            .w_full()
            .h(visible.size.height)
            .child(handle)
            .into_any_element()
    }
}

impl DiffRenderer {
    pub(super) fn render_selected_patch_diff(
        &mut self,
        theme: AppTheme,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        match self.rendered_patch_diff_loadable().cloned() {
            None => components::empty_state(theme, "Diff", "No repository.").into_any_element(),
            Some(Loadable::NotLoaded) => {
                components::empty_state(theme, "Diff", "Select a file.").into_any_element()
            }
            Some(Loadable::Loading) => {
                components::empty_state(theme, "Diff", "Loading").into_any_element()
            }
            Some(Loadable::Error(error)) => {
                components::empty_state(theme, "Diff", error).into_any_element()
            }
            Some(Loadable::Ready(_)) => {
                self.ensure_rendered_patch_diff_cache(cx);
                if self.rendered_patch_diff_cache_is_current() {
                    self.render_text_diff(theme, window, cx)
                } else {
                    components::empty_state(theme, "Diff", "Processing patch…").into_any_element()
                }
            }
        }
    }

    fn render_zero_row_notice(
        &self,
        notice: ZeroRowNotice,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let buttons = div().flex().flex_wrap().justify_center().gap_2();
        let state = components::empty_state(theme, notice.title(), notice.message())
            .text_center()
            .debug_selector(|| notice.debug_selector().to_string());
        match notice {
            ZeroRowNotice::OnlyCaseDiffers { src_ix } => state
                .id("diff_case_notice")
                .size_full()
                .on_pointer_click(
                    MouseButton::Right,
                    cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                        this.open_diff_hunk_menu_at(src_ix, e.position, window, cx);
                    }),
                )
                .child(
                    buttons
                        .child(
                            components::Button::new(
                                format!("diff_case_show_{src_ix}"),
                                "Show changes",
                            )
                            .style(components::ButtonStyle::Filled)
                            .on_click(
                                theme,
                                cx,
                                move |this, _, _, cx| this.toggle_case_hunk(src_ix, cx),
                            ),
                        )
                        .when(self.diff_stage_gutter_area().is_some(), |buttons| {
                            buttons.child(
                                components::Button::new("diff_case_hunk_actions", "Hunk actions")
                                    .style(components::ButtonStyle::Outlined)
                                    .on_click(theme, cx, move |this, e, window, cx| {
                                        this.open_diff_hunk_menu_at(
                                            src_ix,
                                            e.position(),
                                            window,
                                            cx,
                                        )
                                    }),
                            )
                        }),
                )
                .into_any_element(),
            ZeroRowNotice::OnlyTextDiffers => state
                .size_full()
                .child(
                    buttons
                        .child(
                            components::Button::new("difftastic_show_full", "Show full text")
                                .on_click(theme, cx, |this, _, _, cx| {
                                    this.set_diff_content_mode(DiffContentMode::Full, cx)
                                }),
                        )
                        .child(
                            components::Button::new(
                                "difftastic_show_line_changes",
                                "Show line changes",
                            )
                            .on_click(theme, cx, |this, _, _, cx| this.show_line_changes(cx)),
                        ),
                )
                .into_any_element(),
            ZeroRowNotice::NoChanges
            | ZeroRowNotice::EmptyFile { .. }
            | ZeroRowNotice::NoChangedLines { .. } => empty_diff_text_document(
                cx.entity(),
                DiffTextRegion::Inline,
                state.into_any_element(),
            ),
        }
    }

    pub(super) fn render_text_diff(
        &mut self,
        theme: AppTheme,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let editor_font_family = crate::font_preferences::current_editor_font_family(cx);
        let ui_scale_percent = crate::ui_scale::UiScale::current(cx).percent();
        self.ensure_diff_visible_indices();
        self.ensure_diff_wrap_visible_rows(window, cx);
        self.maybe_autoscroll_diff_to_first_change();
        self.maybe_advance_after_stage();

        if let Some(notice) = self.zero_row_notice() {
            self.render_zero_row_notice(notice, theme, cx)
        } else if self.diff_visible_len() == 0 {
            components::empty_state(theme, "Diff", "Nothing to render.").into_any_element()
        } else {
            let markers = self.diff_scrollbar_markers_cache.clone();
            let rows = self.diff_list_len();
            self.note_diff_list_built(rows, window, cx);
            // Before the split sync, which carries it to the other side.
            self.apply_held_list_place(FileList::DiffRows, rows);
            match self.diff_view {
                // A stream section's rows at their full height; the stream
                // scrolls them and shows only those it clips in.
                DiffViewMode::Inline if self.is_stream_section() => {
                    let pitch = self.stream_section_row_pitch(window, cx);
                    let list = flow_uniform_list(
                        "diff",
                        rows,
                        pitch,
                        &self.diff_scroll,
                        cx.processor(Self::render_projected_inline),
                    )
                    .with_decoration(DiffTextEmptySpaceDecoration {
                        view: cx.entity(),
                        region: DiffTextRegion::Inline,
                    })
                    .when(self.annotation_active(), |list| {
                        list.with_decoration(StreamBlameDivider(cx.entity()))
                    })
                    .when(!self.diff_word_wrap, |list| {
                        list.with_horizontal_sizing_behavior(
                            gpui::ListHorizontalSizingBehavior::Unconstrained,
                        )
                    });
                    div()
                        .id("diff_scroll_container")
                        .relative()
                        .w_full()
                        .bg(theme.colors.surface.canvas)
                        .font_family(editor_font_family.clone())
                        .child(list)
                        .into_any_element()
                }
                DiffViewMode::Inline => {
                    let scrollbar_gutter = self.diff_vertical_scrollbar_gutter_for_column(
                        DiffHorizontalScrollColumn::Primary,
                        self.diff_scroll.clone(),
                    );
                    let bottom_gutter = self.diff_horizontal_scrollbar_gutter(&[&self.diff_scroll]);
                    let list =
                        uniform_list("diff", rows, cx.processor(Self::render_projected_inline))
                            .h_full()
                            .min_h(px(0.0))
                            .pb(bottom_gutter)
                            .track_scroll(&self.diff_scroll)
                            .with_decoration(DiffTextEmptySpaceDecoration {
                                view: cx.entity(),
                                region: DiffTextRegion::Inline,
                            })
                            .when(!self.diff_word_wrap, |list| {
                                list.with_horizontal_sizing_behavior(
                                    gpui::ListHorizontalSizingBehavior::Unconstrained,
                                )
                            });
                    let over =
                        self.render_hosted_over_layer(None, scrollbar_gutter, bottom_gutter, cx);
                    div()
                        .id("diff_scroll_container")
                        .relative()
                        .h_full()
                        .min_h(px(0.0))
                        .bg(theme.colors.surface.canvas)
                        .font_family(editor_font_family.clone())
                        .child(
                            div()
                                .h_full()
                                .min_h(px(0.0))
                                .pr(scrollbar_gutter)
                                .child(list),
                        )
                        .children(over)
                        // Anchored to the rows container so the
                        // handle's hover highlight matches the
                        // annotation column height exactly.
                        .when(self.annotation_active(), |d| {
                            d.child(self.annotate_resize_handle(ui_scale_percent, theme, cx))
                        })
                        .child(
                            components::Scrollbar::new("diff_scrollbar", self.diff_scroll.clone())
                                .markers(markers)
                                .always_visible()
                                .render(theme),
                        )
                        .when(!self.diff_word_wrap, |d| {
                            d.child(Self::render_diff_horizontal_scrollbar(
                                theme,
                                "diff_hscrollbar",
                                self.diff_scroll.clone(),
                                scrollbar_gutter,
                                "diff_hscrollbar",
                            ))
                        })
                        .into_any_element()
                }
                // A stream section's two columns, at their full height like
                // its inline rows.
                DiffViewMode::Split if self.is_stream_section() => {
                    self.sync_stream_split_scroll();
                    let pitch = self.stream_section_row_pitch(window, cx);
                    let [left_w, right_w] = self.diff_columns().widths;
                    let wrap = self.diff_word_wrap;
                    let column = |list: crate::kit::flow_uniform_list::FlowUniformList,
                                  region: DiffTextRegion,
                                  width: gpui::Pixels| {
                        let list = list
                            .with_decoration(DiffTextEmptySpaceDecoration {
                                view: cx.entity(),
                                region,
                            })
                            .when(!wrap, |list| {
                                list.with_horizontal_sizing_behavior(
                                    gpui::ListHorizontalSizingBehavior::Unconstrained,
                                )
                            });
                        div().w(width).flex_none().overflow_hidden().child(list)
                    };
                    let left = column(
                        flow_uniform_list(
                            "diff_split_left",
                            rows,
                            pitch,
                            &self.diff_scroll,
                            cx.processor(Self::render_projected_left),
                        )
                        .when(self.annotation_active(), |list| {
                            list.with_decoration(StreamBlameDivider(cx.entity()))
                        }),
                        DiffTextRegion::SplitLeft,
                        left_w,
                    );
                    let right = column(
                        flow_uniform_list(
                            "diff_split_right",
                            rows,
                            pitch,
                            &self.diff_split_right_scroll,
                            cx.processor(Self::render_projected_right),
                        ),
                        DiffTextRegion::SplitRight,
                        right_w,
                    );
                    div()
                        .id("diff_scroll_container")
                        .relative()
                        .w_full()
                        .flex()
                        .bg(theme.colors.surface.canvas)
                        .font_family(editor_font_family.clone())
                        .child(left)
                        // The stream gives a dragged ratio to its other files.
                        .child(
                            self.diff_split_resize_handle(
                                "diff_split_resize_handle_body",
                                ui_scale_percent,
                                cx,
                            )
                            .flex_none()
                            .h(pitch * rows as f32),
                        )
                        .child(right)
                        .into_any_element()
                }
                DiffViewMode::Split => {
                    self.sync_diff_split_scroll();
                    let vertical_sync_enabled = self.diff_scroll_sync.includes_vertical();
                    let columns = self.diff_columns();
                    let shared_scrollbar_gutter = columns.shared_gutter;
                    let [left_gutter, right_gutter] = columns.gutters;
                    let [left_w, right_w] = columns.widths;
                    let bottom_gutter = self.diff_horizontal_scrollbar_gutter(&[
                        &self.diff_scroll,
                        &self.diff_split_right_scroll,
                    ]);
                    let left = uniform_list(
                        "diff_split_left",
                        rows,
                        cx.processor(Self::render_projected_left),
                    )
                    .h_full()
                    .min_h(px(0.0))
                    .pb(bottom_gutter)
                    .track_scroll(&self.diff_scroll)
                    .with_decoration(DiffTextEmptySpaceDecoration {
                        view: cx.entity(),
                        region: DiffTextRegion::SplitLeft,
                    })
                    .when(!self.diff_word_wrap, |list| {
                        list.with_horizontal_sizing_behavior(
                            gpui::ListHorizontalSizingBehavior::Unconstrained,
                        )
                    });
                    let right = uniform_list(
                        "diff_split_right",
                        rows,
                        cx.processor(Self::render_projected_right),
                    )
                    .h_full()
                    .min_h(px(0.0))
                    .pb(bottom_gutter)
                    .track_scroll(&self.diff_split_right_scroll)
                    .with_decoration(DiffTextEmptySpaceDecoration {
                        view: cx.entity(),
                        region: DiffTextRegion::SplitRight,
                    })
                    .when(!self.diff_word_wrap, |list| {
                        list.with_horizontal_sizing_behavior(
                            gpui::ListHorizontalSizingBehavior::Unconstrained,
                        )
                    });
                    // Over the columns' rows, short of their scrollbars.
                    let left_over = self.render_hosted_over_layer(
                        Some(gitcomet_extension_api::DiffLineSide::Old),
                        left_gutter,
                        bottom_gutter,
                        cx,
                    );
                    let right_over = self.render_hosted_over_layer(
                        Some(gitcomet_extension_api::DiffLineSide::New),
                        right_gutter,
                        bottom_gutter,
                        cx,
                    );
                    // Built before `resize_handle` captures `cx`.
                    let split_annotate_handle = self
                        .annotation_active()
                        .then(|| self.annotate_resize_handle(ui_scale_percent, theme, cx));

                    div()
                        .id("diff_split_scroll_container")
                        .relative()
                        .h_full()
                        .min_h(px(0.0))
                        .flex()
                        .flex_col()
                        .bg(theme.colors.surface.canvas)
                        .font_family(editor_font_family.clone())
                        .child(
                            div()
                                .relative()
                                .pr(shared_scrollbar_gutter)
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_h(px(0.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_h(px(0.0))
                                        .flex()
                                        .child(
                                            div()
                                                .relative()
                                                .w(left_w)
                                                .min_w(px(0.0))
                                                .h_full()
                                                .child(
                                                    div()
                                                        .h_full()
                                                        .min_h(px(0.0))
                                                        .pr(left_gutter)
                                                        .child(left),
                                                )
                                                .children(left_over)
                                                .when(!vertical_sync_enabled, |d| {
                                                    d.child(
                                                        components::Scrollbar::new(
                                                            "diff_split_left_scrollbar",
                                                            self.diff_scroll.clone(),
                                                        )
                                                        .markers(markers.clone())
                                                        .always_visible()
                                                        .render(theme),
                                                    )
                                                })
                                                .when(!self.diff_word_wrap, |d| {
                                                    d.child(Self::render_diff_horizontal_scrollbar(
                                                        theme,
                                                        "diff_split_left_hscrollbar",
                                                        self.diff_scroll.clone(),
                                                        left_gutter,
                                                        "diff_split_left_hscrollbar",
                                                    ))
                                                })
                                                .when_some(split_annotate_handle, |d, handle| {
                                                    d.child(handle)
                                                }),
                                        )
                                        .child(self.diff_split_resize_handle(
                                            "diff_split_resize_handle_body",
                                            ui_scale_percent,
                                            cx,
                                        ))
                                        .child(
                                            div()
                                                .relative()
                                                .w(right_w)
                                                .min_w(px(0.0))
                                                .h_full()
                                                .child(
                                                    div()
                                                        .h_full()
                                                        .min_h(px(0.0))
                                                        .pr(right_gutter)
                                                        .child(right),
                                                )
                                                .children(right_over)
                                                .when(!vertical_sync_enabled, |d| {
                                                    d.child(
                                                        components::Scrollbar::new(
                                                            "diff_split_right_scrollbar",
                                                            self.diff_split_right_scroll.clone(),
                                                        )
                                                        .markers(markers.clone())
                                                        .always_visible()
                                                        .render(theme),
                                                    )
                                                })
                                                .when(!self.diff_word_wrap, |d| {
                                                    d.child(Self::render_diff_horizontal_scrollbar(
                                                        theme,
                                                        "diff_split_right_hscrollbar",
                                                        self.diff_split_right_scroll.clone(),
                                                        right_gutter,
                                                        "diff_split_right_hscrollbar",
                                                    ))
                                                }),
                                        ),
                                )
                                .when(vertical_sync_enabled, |d| {
                                    d.child(
                                        components::Scrollbar::new(
                                            "diff_scrollbar",
                                            self.diff_scroll.clone(),
                                        )
                                        .markers(markers)
                                        .always_visible()
                                        .render(theme),
                                    )
                                }),
                        )
                        .into_any_element()
                }
            }
        }
    }

    /// The divider between the split columns: a drag sets this renderer's
    /// split ratio, back to the middle when the pane is too narrow to split
    /// elsewhere.
    fn diff_split_resize_handle(
        &self,
        id: &'static str,
        ui_scale_percent: u32,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        let handle_w = px(PANE_RESIZE_HANDLE_PX);
        let (_, min_col_w) = diff_split_drag_params(self.diff_columns().split);
        let split_dragging = self.diff_split_resize.is_some();
        div()
            .id(id)
            .group(id)
            .w(handle_w)
            .h_full()
            .cursor(CursorStyle::ResizeLeftRight)
            .child(components::resize_grip(
                theme,
                ui_scale_percent,
                id,
                components::ResizeGripAxis::Vertical,
                split_dragging,
                Some(theme.colors.stroke.default),
            ))
            .on_resize_drag(DiffSplitResizeHandle::Divider)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                    cx.stop_propagation();
                    crate::press_gesture::claim_press(cx);
                    crate::text_selection_owner::preserve(cx);
                    this.diff_split_resize = Some(DiffSplitResizeState {
                        handle: DiffSplitResizeHandle::Divider,
                        start_x: e.position.x,
                        start_ratio: this.diff_split_ratio,
                    });
                    cx.notify();
                }),
            )
            .on_drag_move(cx.listener(
                move |this, e: &gpui::DragMoveEvent<DiffSplitResizeHandle>, _w, cx| {
                    let Some(state) = this.diff_split_resize else {
                        return;
                    };
                    if state.handle != *e.drag(cx) {
                        return;
                    }

                    // The width the layout divides.
                    let available = (this.diff_columns().split - handle_w).max(px(0.0));
                    let dx = e.event.position.x - state.start_x;
                    match next_diff_split_drag_ratio(available, min_col_w, state.start_ratio, dx) {
                        None => {
                            if (this.diff_split_ratio - 0.5).abs() > f32::EPSILON {
                                this.diff_split_ratio = 0.5;
                                cx.notify();
                            }
                        }
                        Some(next_ratio) => {
                            if (this.diff_split_ratio - next_ratio).abs() > f32::EPSILON {
                                this.diff_split_ratio = next_ratio;
                                cx.notify();
                            }
                        }
                    }
                },
            ))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    if this.diff_split_resize.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    if this.diff_split_resize.take().is_some() {
                        cx.notify();
                    }
                }),
            )
    }
}
