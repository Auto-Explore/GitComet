//! Both aligned projections use the same display conflict index. Folding
//! another block may move this row without changing its identity.
use super::{
    AnyElement, CONFLICT_ROW_ACCENT_BAR_WIDTH_PX, ConflictPickSide, CursorStyle, DiffRenderer,
    MouseButton, MouseDownEvent, SharedString, ThreeWayColumn, collapsed_block_summary,
    conflict_scaled_px, div, with_alpha,
};
use crate::kit::click::PointerClickExt;
use gpui::prelude::*;

#[derive(Clone, Copy)]
pub(super) enum Column {
    TwoWay(ConflictPickSide),
    ThreeWay(ThreeWayColumn),
}

impl Column {
    fn id(self) -> &'static str {
        match self {
            Self::TwoWay(ConflictPickSide::Ours) => "collapsed_two_way_ours",
            Self::TwoWay(ConflictPickSide::Theirs) => "collapsed_two_way_theirs",
            Self::ThreeWay(ThreeWayColumn::Base) => "collapsed_three_way_base",
            Self::ThreeWay(ThreeWayColumn::Ours) => "collapsed_three_way_ours",
            Self::ThreeWay(ThreeWayColumn::Theirs) => "collapsed_three_way_theirs",
        }
    }

    fn shows_label(self) -> bool {
        matches!(
            self,
            Self::TwoWay(ConflictPickSide::Ours) | Self::ThreeWay(ThreeWayColumn::Base)
        )
    }
}

impl DiffRenderer {
    pub(super) fn collapsed_conflict_row(
        &self,
        column: Column,
        conflict_ix: usize,
        visible_ix: usize,
        ui_scale_percent: u32,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let active = self.conflict_resolver.conflict_is_active(Some(conflict_ix));
        let id = column.id();
        div()
            .id((id, conflict_ix))
            .debug_selector(move || format!("{id}_{conflict_ix}"))
            .relative()
            .w_full()
            .h(theme.editor_row_height(ui_scale_percent))
            .flex()
            .items_center()
            .bg(with_alpha(
                theme.colors.status.success.foreground,
                if theme.is_dark { 0.08 } else { 0.06 },
            ))
            .when(active, |d| {
                d.child(
                    div()
                        .debug_selector(move || format!("{id}_active_{conflict_ix}"))
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(conflict_scaled_px(
                            CONFLICT_ROW_ACCENT_BAR_WIDTH_PX,
                            ui_scale_percent,
                        ))
                        .bg(theme.colors.accent.foreground),
                )
            })
            .px_2()
            .text_size(theme.editor_font_size(ui_scale_percent))
            .text_color(theme.colors.foreground.secondary)
            .when(column.shows_label(), |d| {
                let summary =
                    collapsed_block_summary(&self.conflict_resolver.conflict_choices, conflict_ix);
                d.child(format!("  {summary}"))
            })
            .cursor(CursorStyle::PointingHand)
            .on_pointer_click(
                MouseButton::Left,
                cx.listener(move |this, _e: &MouseDownEvent, _window, cx| {
                    this.conflict_resolver_select_conflict(conflict_ix, cx);
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let is_three_way = matches!(column, Column::ThreeWay(_));
                    let layout = if is_three_way { "three_way" } else { "two_way" };
                    let invoker: SharedString = format!(
                        "resolver_{layout}_collapsed_chunk_menu_{conflict_ix}_{visible_ix}"
                    )
                    .into();
                    let has_base = this
                        .conflict_resolver
                        .conflict_has_base
                        .get(conflict_ix)
                        .copied()
                        .unwrap_or(false);
                    let choices =
                        this.conflict_resolver_selected_choices_for_conflict_ix(conflict_ix);
                    this.open_conflict_resolver_chunk_context_menu(
                        invoker,
                        conflict_ix,
                        has_base,
                        is_three_way,
                        choices,
                        None,
                        e.position,
                        window,
                        cx,
                    );
                }),
            )
            .into_any_element()
    }
}
