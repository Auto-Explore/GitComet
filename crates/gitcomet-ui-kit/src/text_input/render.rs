use super::element::TextElement;
use super::state::*;
use super::*;
use crate::click::PointerClickExt as _;
use crate::tooltip::GitCometTooltipExt as _;

/// The caret blinks while the input is in use and then rests, shown, as GTK's
/// `cursor-blink-timeout` does: every blink redraws the whole window.
pub(super) const CURSOR_BLINK_INTERVAL: Duration = Duration::from_millis(800);
pub(super) const CURSOR_BLINK_TIMEOUT: Duration = Duration::from_secs(10);

impl TextInput {
    /// The caret moved, the text changed or focus arrived: show the caret and
    /// blink again.
    pub(super) fn show_cursor(&mut self) {
        self.interaction.cursor_blink_visible = true;
        self.interaction.cursor_idle_blinks = 0;
    }

    fn cursor_blink_timed_out(&self) -> bool {
        self.interaction.cursor_idle_blinks * CURSOR_BLINK_INTERVAL >= CURSOR_BLINK_TIMEOUT
    }

    fn input_root(
        &self,
        id: gpui::EntityId,
        content_width_layout: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let outer = div()
            .id(ElementId::from(("text_input_root", id)))
            .when_some(self.read_only_reason, |outer, reason| {
                outer.gitcomet_read_only_tooltip(self.style.menu_theme, reason)
            });
        if content_width_layout {
            outer.min_w_full().items_start()
        } else {
            outer.w_full().min_w(px(0.0))
        }
    }

    fn reset_focus(&mut self, cx: &mut Context<Self>) {
        self.interaction.has_focus = false;
        self.interaction.cursor_blink_visible = true;
        self.interaction.cursor_blink_task.take();
        self.interaction.context_menu = None;
        self.end_mouse_drag();
        self.interaction.took_press = false;
        self.interaction.pending_cursor_autoscroll = false;
        self.interaction.cursor_autoscroll_retries_remaining = 0;
        self.interaction.cursor_autoscroll_layout_waits_remaining = 0;
        cx.notify();
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.interaction.focus_subscriptions.is_none() {
            self.interaction.focus_subscriptions = Some(crate::window_focus::observe_blur(
                &self.focus_handle,
                window,
                cx,
                Self::reset_focus,
            ));
        }
        let action = std::mem::take(&mut self.probe_action);
        crate::ui_probe::action_phase(action, "rendered", || {
            let snapshot = self.content.snapshot();
            serde_json::json!({"window":format!("{:?}", window.window_handle().window_id()),
                "model":snapshot.model_id(), "revision":snapshot.revision(), "bytes":snapshot.len()})
        });
        self.sync_theme(cx);
        // Before the heights below read the row counts.
        self.measure_edited_wrap_rows(window, cx);
        let style = self.style;
        let focus = self.focus_handle.clone();
        let entity_id = cx.entity().entity_id();
        let chromeless = self.chrome == TextInputChrome::None;
        let multiline = self.multiline;
        let internal_scroll = self
            .scroll_max_height
            .zip(self.interaction.vertical_scroll_handle.clone());
        let display_width = (self.display_text && !multiline).then(|| {
            let style = window.text_style();
            let text: SharedString = self.text().to_owned().into();
            let run = style.to_run(text.len());
            let width = window
                .text_system()
                .shape_line(text, style.font_size.to_pixels(window.rem_size()), &[run])
                .width;
            // Explicit layout widths snap to the nearest device pixel. Round
            // intrinsic text widths up first so a fractional glyph advance
            // cannot shrink the label enough to trigger an ellipsis.
            (width * window.scale_factor()).ceil() / window.scale_factor()
        });
        self.appearance_metrics = crate::appearance::current(cx);
        self.editor_line_height = crate::ui_scale::design_px_from_window(
            crate::appearance::current(cx).editor_line_height(),
            window,
        );
        if self.font == TextInputFont::Editor {
            self.line_height_override = Some(self.editor_line_height);
        }
        let leading_icon = self.leading_icon;
        // Content-width layout: the wrappers below size to the widest line so an
        // outer `overflow_scroll` container can scroll the field horizontally
        // (and expose a horizontal `max_offset`), instead of clipping to the
        // viewport. Opt-in, non-wrapping multiline only.
        let content_width_layout =
            multiline && self.interaction.content_width_layout && !self.soft_wrap;
        let scaled_px = |value: f32| crate::ui_scale::design_px_from_window(value, window);
        let pad_x = scaled_px(if chromeless { 0.0 } else { FIELD_PADDING_X_PX });
        let pad_y = if chromeless || !multiline {
            px(0.0)
        } else {
            scaled_px(self.vertical_padding_override.unwrap_or(8.0))
        };
        // `min_h_full` alone makes GPUI treat the viewport height as the
        // multiline field's final height, so descendant text taller than the
        // viewport stops contributing to an outer scroll container's extent.
        // Pair an explicit full height with the document's pixel minimum: the
        // former fills short fields, while the latter keeps long fields
        // scrollable.
        let multiline_document_height = multiline.then(|| {
            let source_rows = self.content.snapshot().line_count();
            let visual_rows = if self.soft_wrap {
                self.wrap
                    .cache
                    .filter(|cache| cache.rows > 0)
                    .map(|cache| cache.rows)
                    .or(self.wrap.last_rows.filter(|rows| *rows > 0))
                    .unwrap_or(source_rows)
            } else {
                source_rows
            };
            self.effective_line_height(window) * visual_rows as f32 + pad_y * 2.0
        });
        let is_focused = crate::window_focus::is_active(&focus, window);

        if self.interaction.has_focus != is_focused {
            self.interaction.has_focus = is_focused;
            self.show_cursor();
            if !is_focused {
                self.reset_focus(cx);
            }
        }

        if is_focused
            && self.interaction.cursor_blink_task.is_none()
            && !self.cursor_blink_timed_out()
            && crate::ui_runtime::current().uses_cursor_blink()
        {
            let task = cx.spawn(
                async move |input: gpui::WeakEntity<TextInput>, cx: &mut gpui::AsyncApp| {
                    loop {
                        cx.background_executor().timer(CURSOR_BLINK_INTERVAL).await;
                        let should_continue = input
                            .update_in(cx, |input, window, cx| {
                                if !crate::window_focus::is_active(&input.focus_handle, window) {
                                    input.reset_focus(cx);
                                    return false;
                                }

                                input.interaction.cursor_idle_blinks += 1;
                                let resting = input.cursor_blink_timed_out();
                                // A selection paints no caret: keep it shown for when
                                // the selection collapses, without redrawing.
                                let visible = resting
                                    || !input.selection.range.is_empty()
                                    || !input.interaction.cursor_blink_visible;
                                if visible != input.interaction.cursor_blink_visible {
                                    input.interaction.cursor_blink_visible = visible;
                                    cx.notify();
                                }
                                if resting {
                                    // `show_cursor` (an edit or caret move) and the
                                    // next render start the blink again.
                                    input.interaction.cursor_blink_task = None;
                                }
                                !resting
                            })
                            .unwrap_or(false);

                        if !should_continue {
                            break;
                        }
                    }
                },
            );
            self.interaction.cursor_blink_task = Some(task);
        }

        let mut text_surface = div()
            // Refresh platform input registration when focus changes, while
            // keeping the surrounding field's in-flight click state intact.
            .id(if is_focused {
                "focused_text"
            } else {
                "blurred_text"
            })
            .pl(if leading_icon.is_some() {
                scaled_px(6.0)
            } else {
                pad_x
            })
            .pr(pad_x)
            .py(pad_y);
        if content_width_layout {
            // At least the viewport, but grow to the widest line so the outer
            // scroll container sees horizontal overflow. No clipping here — the
            // container owns horizontal scrolling. `flex_shrink_0` stops the
            // flex-row parent from shrinking it back down to the viewport.
            text_surface = text_surface.min_w_full().flex_shrink_0();
        } else {
            text_surface = text_surface.w_full().min_w(px(0.0)).overflow_hidden();
        }
        let text_surface = text_surface.child(TextElement { input: cx.entity() });
        let text_content = if let Some((max_height, scroll)) = internal_scroll.as_ref() {
            let border = if chromeless { px(0.0) } else { px(2.0) };
            let surface = div()
                .id(ElementId::from(("text_input_scroll", entity_id)))
                .w_full()
                .min_w(px(0.0))
                // The viewport fills the field's min_lines height, not just the text.
                .when(multiline && self.min_lines > 0, |d| {
                    let line_height = self.effective_line_height(window);
                    d.min_h(line_height * self.min_lines as f32 + pad_y * 2.0 - border)
                })
                .max_h((scaled_px(*max_height) - border).max(px(0.0)))
                .pr(crate::Scrollbar::gutter())
                .overflow_hidden()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .child(text_surface);
            div()
                .relative()
                .w_full()
                .min_w(px(0.0))
                .child(crate::restrict_scroll_to_vertical_axis(surface))
                .child(
                    crate::Scrollbar::new(
                        ElementId::from(("text_input_scrollbar", entity_id)),
                        scroll.clone(),
                    )
                    .render(style.menu_theme),
                )
                .into_any_element()
        } else {
            text_surface.into_any_element()
        };

        // `track_focus` alone leaves the element stateless, and gpui only
        // repaints on mouse-move for elements carrying an id — without one the
        // unfocused hover border further down never reaches the screen.
        let mut input = div().id(ElementId::from(("text_input_field", entity_id)));
        if content_width_layout {
            input = input.min_w_full();
        } else {
            input = input.w_full().min_w(px(0.0));
        }
        let mut input = input
            .flex()
            .track_focus(&focus)
            .key_context(crate::focus_order::key_context(
                "TextInput",
                self.keeps_tab(),
            ))
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::delete_to_line_start))
            .on_action(cx.listener(Self::delete_to_line_end))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::shift_enter))
            .when(self.commit_message && !self.read_only, |input| {
                input
                    .on_action(cx.listener(Self::tab_to_description))
                    .on_action(cx.listener(Self::shift_tab_to_summary))
            })
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::document_home))
            .on_action(cx.listener(Self::document_end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::select_page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::select_page_down))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::show_character_palette))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down_right))
            .when(!self.interaction.suppress_right_click, |input| {
                input.on_pointer_click(MouseButton::Right, cx.listener(Self::on_right_click))
            })
            .line_height(self.effective_line_height(window))
            .when(!self.display_text || self.text_size.is_some(), |d| {
                d.text_size(if let Some(size) = self.text_size {
                    crate::ui_scale::design_px_from_window(size, window)
                } else if self.font == TextInputFont::Editor {
                    crate::appearance::editor_size(window, cx)
                } else {
                    crate::ui_scale::design_px_from_window(
                        crate::appearance::current(cx).ui_text(13.0),
                        window,
                    )
                })
            })
            .when(self.font != TextInputFont::Ui, |d| {
                d.font_family(crate::font_preferences::current_editor_font_family(cx))
            })
            .when(!multiline && !chromeless, |d| {
                d.h(crate::ui_scale::design_px_from_window(
                    self.appearance_metrics
                        .row_height(SINGLE_LINE_INPUT_HEIGHT_PX, 32.0),
                    window,
                ))
            })
            // The outer multiline surface may be constrained to the viewport;
            // keep the document-sized inner field from flex-shrinking to that
            // height so a long buffer still creates vertical scroll range.
            .when(multiline, |d| d.flex_shrink_0())
            .when(multiline && self.min_lines > 0, |d| {
                let line_height = self.effective_line_height(window);
                d.min_h(line_height * self.min_lines as f32 + pad_y * 2.0)
            })
            .when(!multiline, |d| d.items_center())
            .when(multiline, |d| d.items_start())
            .when_some(leading_icon, |d, icon_path| {
                d.child(
                    div()
                        .pl(pad_x)
                        .flex_none()
                        .flex()
                        .items_center()
                        // Match a single-line input while keeping the icon
                        // beside the first line as a multiline field grows.
                        .h(self.effective_line_height(window))
                        .when(multiline, |d| d.mt(pad_y))
                        .child(crate::icons::svg_icon(
                            icon_path,
                            style.placeholder,
                            scaled_px(14.0),
                        )),
                )
            })
            .when(internal_scroll.is_some(), |d| {
                d.relative()
                    .overflow_hidden()
                    .debug_selector(|| "scrollable_text_input_field".to_owned())
            })
            .child(text_content);

        if self.chrome != TextInputChrome::None {
            input = field_chrome(input, style, &self.chrome, is_focused, self.invalid);
        }

        let mut outer = self
            .input_root(entity_id, content_width_layout)
            .when_some(display_width, |d, width| d.w(width).max_w_full())
            .flex()
            .flex_col()
            // The outer field fills a multiline viewport while the inner field
            // remains document-sized. That preserves the scroll container's
            // vertical content extent for long files, and lets presses in the
            // remainder below a short file bubble into the same handlers.
            .when_some(
                multiline_document_height.filter(|_| internal_scroll.is_none()),
                |d, document_height| {
                    d.h_full()
                        .min_h(document_height)
                        .cursor(CursorStyle::IBeam)
                        .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                        .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
                        .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
                        .on_mouse_move(cx.listener(Self::on_mouse_move))
                        .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down_right))
                        .when(!self.interaction.suppress_right_click, |input| {
                            input.on_pointer_click(
                                MouseButton::Right,
                                cx.listener(Self::on_right_click),
                            )
                        })
                },
            )
            .child(input);

        if let Some(state) = self.interaction.context_menu {
            outer = outer.child(
                deferred(
                    self.render_context_menu(state, cx)
                        .position(state.anchor + point(px(4.0), px(4.0))),
                )
                .priority(10_000),
            );
        }

        outer
    }
}

/// The field's fill and border. An invalid field keeps its danger border in
/// every state and shows hover and focus as a ring inside it. A quiet field
/// rests with neither, and shows them while it has focus or the pointer is
/// over it or over the group it names.
fn field_chrome(
    input: gpui::Stateful<gpui::Div>,
    style: TextInputStyle,
    chrome: &TextInputChrome,
    is_focused: bool,
    invalid: bool,
) -> gpui::Stateful<gpui::Div> {
    let quiet = matches!(chrome, TextInputChrome::Quiet { .. });
    let clear = gpui::rgba(0x00000000);
    let revealed = style.menu_theme.hover_overlay();
    let reveal = move |s: gpui::StyleRefinement| if quiet { s.bg(revealed) } else { s };
    let input = input
        .bg(if quiet && !is_focused {
            clear
        } else {
            style.background
        })
        .border_1()
        .rounded(px(style.radius));
    let input = match chrome {
        TextInputChrome::Quiet { group: Some(group) } if !is_focused => {
            input.group_hover_style(group.clone(), reveal)
        }
        _ => input,
    };
    if invalid {
        let InvalidMarks {
            border,
            hover_ring,
            focus_ring,
        } = style.invalid_marks();
        let input = input.border_color(border);
        let input = if is_focused {
            input.shadow(vec![focus_ring.clone()])
        } else {
            input.hover_style(move |s| reveal(s).shadow(vec![hover_ring]))
        };
        return input.focus_style(move |s| s.bg(style.background).shadow(vec![focus_ring]));
    }
    let input = if is_focused {
        input.border_color(style.focus_border)
    } else {
        input
            .border_color(if quiet { clear } else { style.border })
            .hover_style(move |s| reveal(s).border_color(style.hover_border))
    };
    input.focus_style(move |s| s.bg(style.background).border_color(style.focus_border))
}
