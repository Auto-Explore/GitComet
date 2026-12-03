//! Stash rows: the stash's title, then its branch and its age.

use super::*;

/// What a stash row draws, carried from the row list.
pub(super) struct StashRowData {
    pub(super) id: CommitId,
    pub(super) index: usize,
    pub(super) message: SharedString,
    pub(super) title: SharedString,
    pub(super) branch: Option<SharedString>,
    pub(super) created_at: Option<std::time::SystemTime>,
}

impl SidebarPaneView {
    /// One stash entry on two lines; click reveals its commit, double-click
    /// applies it.
    pub(super) fn sidebar_stash_item_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        stash: StashRowData,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let SidebarRowSlot { row_style, .. } = slot;
        let StashRowData {
            id,
            index,
            message,
            title,
            branch,
            created_at,
        } = stash;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let context_menu_invoker: SharedString =
            format!("stash_menu_{}_{}", repo_id.0, index).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let row_group: SharedString = format!("stash_row_{}_{}", repo_id.0, index).into();
        // Selected while its commit is the history's selection, as a branch
        // row is for its tip.
        let selected = ctx.selected_commit.as_ref() == Some(&id);
        let row_state = components::InteractiveRowState::default()
            .selected(selected, selected_branch_row_bg(theme))
            .open(context_menu_active);
        let title_color = if selected {
            selected_branch_label_color(theme)
        } else {
            theme.colors.foreground.primary
        };
        let age: SharedString = created_at
            .map(|at| date_time::format_relative_time(unix_seconds(at), ctx.now).into())
            .unwrap_or_default();
        let menu_key = gitcomet_extension_api::BuiltinRowKey::Stash(id.clone());
        let patch = ctx
            .patch_for(gitcomet_extension_api::BuiltinRowKey::Stash(id.clone()))
            .cloned();

        let name_line = div()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .overflow_hidden()
            .gap(ctx.px(5.0))
            .child(
                div()
                    .debug_selector(move || format!("stash_title_{index}"))
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .child(
                        components::TruncatedText::new(title.clone(), theme.ui_text(14.0))
                            .id(("stash_title_text", index))
                            .highlights(search_label_highlights(
                                &ctx.filter_query,
                                &title,
                                theme.colors.accent.foreground,
                            ))
                            // Explicit: TruncatedText's deferred measure misses ancestor colours.
                            .text_color(title_color)
                            .render(cx),
                    ),
            );
        let name_line = match &patch {
            Some(patch) => name_line.children(
                ctx.trailing_spans(&patch.trailing, format!("stash_extension_spans_{index}")),
            ),
            None => name_line,
        };
        let detail_height = sidebar_detail_line_height(ctx.ui_scale_percent);
        let secondary = theme.colors.foreground.secondary;
        let detail_line =
            div()
                .id(("stash_detail", index))
                .debug_selector(move || format!("stash_detail_{index}"))
                .h(detail_height)
                .line_height(detail_height)
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(ctx.gap())
                .overflow_hidden()
                .text_size(theme.ui_text(12.0))
                .text_color(secondary)
                .child(
                    div()
                        .debug_selector(move || format!("stash_branch_{index}"))
                        .flex()
                        .flex_1()
                        .min_w(px(0.0))
                        .items_center()
                        .gap(ctx.px(3.0))
                        .overflow_hidden()
                        .child(ctx.svg_icon("icons/git_branch.svg", secondary, 10.0))
                        .child(
                            components::TruncatedText::new(
                                branch.clone().unwrap_or_else(|| "detached".into()),
                                theme.ui_text(12.0),
                            )
                            .id(("stash_branch_text", index))
                            .text_color(secondary)
                            .render(cx),
                        ),
                )
                .child(
                    div()
                        .debug_selector(move || format!("stash_age_{index}"))
                        .flex_none()
                        .whitespace_nowrap()
                        .child(age.clone()),
                )
                .when_some(
                    patch.as_ref().and_then(|patch| patch.detail.as_ref()),
                    |line, detail| {
                        line.child(
                            div()
                                .debug_selector(move || format!("stash_extension_detail_{index}"))
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(ctx.gap())
                                .children(ctx.spans(
                                    &detail.spans,
                                    &format!("stash_extension_detail_{index}"),
                                )),
                        )
                    },
                );

        let message_for_menu = message.to_string();
        div()
            .id(("stash_sidebar_row", index))
            .debug_selector(move || format!("stash_sidebar_row_{index}"))
            .relative()
            .group(row_group)
            .size_full()
            .flex()
            .items_center()
            .gap(ctx.gap())
            .pl(ctx.leaf_indent_px())
            .pr(ctx.trailing_pad())
            .interactive_row(row_style, row_state)
            .when(selected, |row| {
                row.row_accent(theme.colors.accent.foreground)
            })
            .gitcomet_rich_tooltip(theme, {
                let message = message.clone();
                let id = id.clone();
                let age = age.clone();
                let extension = patch.as_ref().and_then(|patch| patch.tooltip.clone());
                move |_cx: &mut App| {
                    with_extension_tooltip_line(
                        stash_row_tooltip(theme, index, &id, &message, &age),
                        extension.as_ref(),
                    )
                }
            })
            .child(ctx.tree_icon_slot(STASH_ICON_PATH, ctx.icon_primary, BRANCH_TREE_ICON_PX))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .child(name_line)
                    .child(detail_line),
            )
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener({
                    let id = id.clone();
                    move |this, e: &ClickEvent, _w, cx| match controls::RowClick::from_event(e) {
                        Some(controls::RowClick::Single) => {
                            this.reveal_ref_commit(repo_id, id.clone(), cx);
                        }
                        Some(controls::RowClick::Double) => {
                            this.store.dispatch(Msg::ApplyStash { repo_id, index });
                            cx.notify();
                        }
                        None => {}
                    }
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_popover_at(
                        (PopoverKind::StashMenu {
                            repo_id,
                            index,
                            message: message_for_menu.clone(),
                        })
                        .invoked_by(context_menu_invoker.clone())
                        .with_extension_items(this.extension_row_menu(menu_key.clone(), cx)),
                        e.position,
                        window,
                        cx,
                    );
                }),
            )
            .into_any_element()
    }
}

fn unix_seconds(at: std::time::SystemTime) -> i64 {
    at.duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

/// A stash row's tooltip: its whole title in bold with `stash@{N}`, the
/// branch it was made on (and the base commit git's default message names),
/// then when it was made and its commit.
pub(super) fn stash_row_tooltip(
    theme: AppTheme,
    index: usize,
    id: &CommitId,
    message: &str,
    age: &str,
) -> gitcomet_ui_kit::tooltip::RichTooltip {
    use crate::view::branch_sidebar::commit_age_tooltip_line;
    use gitcomet_ui_kit::tooltip::{RichTooltip, TooltipTone};
    let muted = theme.colors.foreground.secondary;
    let parsed = gitcomet_core::domain::StashMessage::parse(message);
    let mut tooltip = RichTooltip::default()
        .icon(STASH_ICON_PATH, muted)
        .text(parsed.title(), TooltipTone::Title)
        .text(format!(" · stash@{{{index}}}"), TooltipTone::Muted)
        .line()
        .icon("icons/git_branch.svg", muted);
    tooltip = match parsed.branch {
        Some(branch) => tooltip.text(format!("On {branch}"), TooltipTone::Normal),
        None => tooltip.text("Detached HEAD", TooltipTone::Muted),
    };
    if let Some(base) = parsed.base {
        tooltip = tooltip.text(format!(" at {base}"), TooltipTone::Muted);
    }
    commit_age_tooltip_line(
        theme,
        tooltip,
        (!age.is_empty()).then(|| age.to_owned()),
        Some(id.as_ref()),
    )
}

#[cfg(test)]
mod tests {
    use super::stash_row_tooltip;
    use crate::theme::AppTheme;
    use gitcomet_core::domain::CommitId;

    #[test]
    fn the_tooltip_names_the_stash_its_branch_and_age() {
        let id = CommitId("0123456789abcdef".into());
        let named = stash_row_tooltip(
            AppTheme::gitcomet_dark(),
            0,
            &id,
            "On main: fix login",
            "2 days ago",
        );
        assert_eq!(
            named.plain_text().as_ref(),
            "fix login · stash@{0}\nOn main\n2 days ago · 0123456"
        );
        let wip = stash_row_tooltip(
            AppTheme::gitcomet_dark(),
            3,
            &id,
            "WIP on (no branch): 1a2b3c4 Base subject",
            "",
        );
        assert_eq!(
            wip.plain_text().as_ref(),
            "WIP: Base subject · stash@{3}\nDetached HEAD at 1a2b3c4\n0123456"
        );
    }
}
