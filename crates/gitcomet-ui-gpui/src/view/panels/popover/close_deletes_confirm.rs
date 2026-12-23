//! The delete-in-progress dialog of a close. It draws the close attempt's
//! record, so rows settle while it is open.

use super::{ConfirmDialog, DIALOG_440_WIDTH, PopoverHost, cancel_button, popover_ui_scale};
use crate::theme::AppTheme;
use crate::view::close_deletes::{self, CloseDeletesAction, ClosePhase, DeleteRow, DeleteStatus};
use crate::view::components;
use crate::view::icons::{svg_icon, svg_spinner};
use gpui::prelude::*;
use gpui::{SharedString, div};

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

fn row(theme: AppTheme, scale: crate::ui_scale::UiScale, ix: usize, row: &DeleteRow) -> gpui::Div {
    let size = scale.px(ROW_ICON_SIZE);
    let status = theme.colors.status;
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
        DeleteStatus::Failed => (
            "failed",
            svg_icon("icons/warning.svg", status.warning.foreground, size).into_any_element(),
            Some("failed"),
        ),
        DeleteStatus::Stopped => (
            "stopped",
            svg_icon("icons/warning.svg", status.warning.foreground, size).into_any_element(),
            Some("stopped"),
        ),
    };
    div()
        .debug_selector(move || format!("close_deletes_row_{ix}_{state}"))
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .child(icon)
        // The path may not widen the dialog.
        .child(div().flex_1().min_w_0().truncate().child(row.label.clone()))
        .when_some(note, |row, note| {
            row.child(
                div()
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
    let record = record.read(cx);
    let running = record.any_running();
    let stopping = record.phase == ClosePhase::Stopping;
    let label: SharedString = record.confirm_label().into();
    let title = title(&record.action);
    let body = if running {
        "Deleting is still in progress."
    } else {
        "Deleting has finished."
    };
    let rows: Vec<gpui::Div> = record
        .rows
        .iter()
        .enumerate()
        .map(|(ix, delete)| row(theme, scale, ix, delete))
        .collect();
    let scroll = this.picker_prompt_scroll.clone();
    let list = div()
        .id("close_deletes_rows")
        .debug_selector(|| "close_deletes_rows".into())
        .px_2()
        .pb_1()
        .flex()
        .flex_col()
        .gap_1()
        .min_h_0()
        .max_h(scale.px(ROWS_MAX_HEIGHT))
        .pr(components::Scrollbar::visible_gutter(
            &scroll,
            components::ScrollbarAxis::Vertical,
        ))
        .text_size(theme.ui_text(14.0))
        .text_color(theme.colors.foreground.secondary)
        .track_scroll(&scroll)
        .overflow_y_scroll()
        .children(rows);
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
    ConfirmDialog::new(title, DIALOG_440_WIDTH)
        .text(theme, body)
        .section(div().relative().child(list).child(scrollbar))
        .render(
            theme,
            cancel_button("close_deletes_cancel", "close_deletes_cancel_hint", theme).on_click(
                theme,
                cx,
                |this, _e, _window, cx| this.close_popover(cx),
            ),
            confirm.on_click(theme, cx, |_this, _e, _window, cx| {
                close_deletes::confirm(cx)
            }),
            cx,
        )
}
