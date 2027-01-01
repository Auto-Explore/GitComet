//! The delete-in-progress dialog of a close. It draws the close attempt's
//! record, so rows settle while it is open.

use super::{ConfirmDialog, DIALOG_440_WIDTH, PopoverHost, cancel_button, popover_ui_scale};
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use crate::view::close_deletes::{self, CloseDeletesAction, ClosePhase, DeleteRow, DeleteStatus};
use crate::view::icons::{svg_icon, svg_spinner};
use crate::view::{components, path_display};
use gpui::prelude::*;
use gpui::{ListSizingBehavior, SharedString, UniformListScrollHandle, div, uniform_list};
use std::ops::Range;

/// Rows past this height scroll, so the buttons stay in the window.
const ROWS_MAX_HEIGHT: f32 = 200.0;
const ROW_ICON_SIZE: f32 = 14.0;

fn title(action: &CloseDeletesAction) -> String {
    match action {
        CloseDeletesAction::QuitApp => format!("Quit {}?", crate::view::product_name()),
        CloseDeletesAction::CloseWindow(_) => "Close window?".to_string(),
        CloseDeletesAction::DeleteWorkspace { .. } => "Delete workspace?".to_string(),
    }
}

/// Status icon, what the delete does, its path, and how it ended if not well.
/// The operation and the note keep their width; the path gives way, keeping
/// its last component.
fn row(
    this: &PopoverHost,
    theme: AppTheme,
    scale: UiScale,
    ix: usize,
    row: &DeleteRow,
    cx: &gpui::Context<PopoverHost>,
) -> gpui::Div {
    let size = scale.px(ROW_ICON_SIZE);
    let status = theme.colors.status;
    let warning = || svg_icon("icons/warning.svg", status.warning.foreground, size);
    let (state, icon, note): (&'static str, gpui::AnyElement, Option<&'static str>) = match row
        .status
    {
        DeleteStatus::Running => (
            "running",
            svg_spinner(
                ("close_deletes_spinner", ix),
                theme.colors.foreground.secondary,
                size,
            )
            .into_any_element(),
            None,
        ),
        DeleteStatus::Finished => (
            "finished",
            svg_icon("icons/circle_check.svg", status.success.foreground, size).into_any_element(),
            None,
        ),
        DeleteStatus::Failed => ("failed", warning().into_any_element(), Some("failed")),
        DeleteStatus::Stopped => ("stopped", warning().into_any_element(), Some("stopped")),
    };
    let path = components::TruncatedText::path(
        path_display::home_relative_display(&row.path),
        theme.ui_text(14.0),
    )
    .id(("close_deletes_path", ix))
    .text_color(theme.colors.foreground.secondary)
    .full_text_tooltip(this.tooltip_host.clone())
    .render(cx);
    div()
        .debug_selector(move || format!("close_deletes_row_{ix}_{state}"))
        .flex()
        // The list's width, whatever the path would take.
        .w_full()
        .items_center()
        .gap_2()
        .px_2()
        // The space between rows is part of each: the list's rows are uniform.
        .pb_1()
        // On the row, not the list: the list measures a row outside its own
        // text style, and a row of the window's default size is taller.
        .text_size(theme.ui_text(14.0))
        .child(icon)
        .child(div().flex_none().child(row.key.label(row.status)))
        .child(
            div()
                .debug_selector(move || format!("close_deletes_path_{ix}"))
                .flex()
                .flex_1()
                .min_w_0()
                .child(path),
        )
        .when_some(note, |row, note| {
            row.child(
                div()
                    .debug_selector(move || format!("close_deletes_note_{ix}"))
                    .flex_none()
                    .text_color(status.warning.foreground)
                    .child(note),
            )
        })
}

pub(super) fn panel(this: &mut PopoverHost, cx: &mut gpui::Context<PopoverHost>) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let scale = popover_ui_scale(cx);
    // The record goes first when its attempt ends; the dialog closes behind it.
    let Some(record) = close_deletes::record(cx) else {
        return div();
    };
    let shown = record.entity_id();
    let record = record.read(cx);
    let running = record.any_running();
    let stopping = record.phase == ClosePhase::Stopping;
    let label: SharedString = record.confirm_label().into();
    let title = title(&record.action);
    let body = record.body();
    let count = record.rows.len();
    let scroll = this.picker_prompt_scroll.clone();
    // The list scrolls the handle the dialog's keys and scrollbar use.
    let list_scroll = UniformListScrollHandle::new();
    list_scroll.0.borrow_mut().base_handle = scroll.clone();
    // Only the rows in view are built: a delete can list thousands of files,
    // and every row drawn is laid out, and may animate, each frame. Rows
    // carry the side padding and the list's right padding is the scrollbar's
    // gutter, so a short list ends on the buttons' edge.
    let list = uniform_list(
        "close_deletes_rows",
        count,
        cx.processor(move |this, range: Range<usize>, _, cx| {
            let Some(record) = close_deletes::record(cx) else {
                return Vec::new();
            };
            let rows = &record.read(cx).rows;
            range
                .filter_map(|ix| Some(row(this, theme, scale, ix, rows.get(ix)?, cx)))
                .collect()
        }),
    )
    .with_sizing_behavior(ListSizingBehavior::Infer)
    .debug_selector(|| "close_deletes_rows".into())
    .w_full()
    .flex_none()
    .max_h(scale.px(ROWS_MAX_HEIGHT))
    .pr(components::Scrollbar::visible_gutter(
        &scroll,
        components::ScrollbarAxis::Vertical,
    ))
    .text_color(theme.colors.foreground.primary)
    .track_scroll(&list_scroll);
    let scrollbar = components::Scrollbar::new("close_deletes_scrollbar", scroll).render(theme);
    let confirm = if stopping {
        components::Button::new("close_deletes_stopping", label)
            .style(components::ButtonStyle::Danger)
            .disabled_reason(Some("Waiting for the cancelled deletes to stop."))
    } else if running {
        components::Button::new("close_deletes_anyway", label)
            .style(components::ButtonStyle::Danger)
    } else {
        components::Button::new("close_deletes_confirm", label)
            .style(components::ButtonStyle::Filled)
    };
    // The body is one or two lines as the deletes settle; two lines of room
    // keep the rows and buttons where they are under the pointer.
    ConfirmDialog::new(title, DIALOG_440_WIDTH)
        .text_of_lines(theme, body, 2)
        .section(div().relative().child(list).child(scrollbar))
        .render(
            theme,
            cancel_button("close_deletes_cancel", "close_deletes_cancel_hint", theme).on_click(
                theme,
                cx,
                |this, _e, _window, cx| this.close_popover(cx),
            ),
            confirm.on_click(theme, cx, move |_this, _e, _window, cx| {
                close_deletes::confirm(shown, cx)
            }),
            cx,
        )
}
