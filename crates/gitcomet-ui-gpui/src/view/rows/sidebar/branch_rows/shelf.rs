//! Shelf rows: the entry's name, the branch it was shelved from, its file
//! count and its age.

use super::*;
use crate::view::ShelfPopoverKind;
use gitcomet_core::shelf::ShelfId;

const SHELF_ICON_PATH: &str = crate::view::icons::SHELF_ICON_PATH;

/// What a shelf row draws, carried from the row list.
struct ShelfRowData {
    id: ShelfId,
    title: SharedString,
    branch: Option<SharedString>,
    files: usize,
    time: std::time::SystemTime,
}

impl SidebarPaneView {
    /// A row of the Shelf section: its header, placeholder or an entry.
    pub(super) fn sidebar_shelf_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        row: BranchSidebarRow,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        match row {
            BranchSidebarRow::ShelfHeader {
                collapsed,
                collapse_key,
                count,
            } => {
                let fold = SectionFold::new(collapsed, collapse_key, count);
                Self::sidebar_shelf_header_row(this, ctx, slot, fold, cx)
            }
            BranchSidebarRow::ShelfItem {
                id,
                title,
                branch,
                files,
                time,
            } => {
                let data = ShelfRowData {
                    id,
                    title,
                    branch,
                    files,
                    time,
                };
                Self::sidebar_shelf_item_row(this, ctx, slot, data, cx)
            }
            BranchSidebarRow::ShelfPlaceholder { message } => {
                ctx.placeholder_row("shelf_placeholder", slot.ix, message)
            }
            _ => unreachable!("only shelf rows come here"),
        }
    }

    /// Shelf section header, with a spinner while the list loads.
    fn sidebar_shelf_header_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        fold: SectionFold,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let SidebarRowSlot {
            ix,
            stuck,
            row_style,
            row_surface,
        } = slot;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let show_spinner = this.active_repo().is_some_and(|r| {
            matches!(r.shelf.entries, Loadable::Loading)
                || (!fold.collapsed && matches!(r.shelf.entries, Loadable::NotLoaded))
        });
        let context_menu_invoker: SharedString = format!("shelf_section_menu_{}", repo_id.0).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let row_state = components::InteractiveRowState::default().open(context_menu_active);

        ctx.section_row(ix, fold.collapse_key.clone())
            .debug_selector(move || format!("shelf_section_{ix}"))
            .interactive_row(row_style, row_state)
            .child(ctx.section_title(ix, "Shelf", &fold))
            .when(show_spinner, |d| {
                d.child(
                    div()
                        .debug_selector(move || format!("shelf_spinner_{}", repo_id.0))
                        .child(ctx.svg_spinner(("shelf_spinner", repo_id.0), ctx.icon_muted, 12.0)),
                )
            })
            .child(ctx.section_actions(this, ix, &fold.collapse_key, cx))
            .gitcomet_tooltip(theme, "Shelf (Right-click for actions)".into())
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() || e.click_count() != 1 {
                        return;
                    }
                    this.activate_section_header(&fold.collapse_key, fold.collapsed, stuck, cx);
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_popover_at(
                        PopoverKind::shelf(repo_id, ShelfPopoverKind::SectionMenu)
                            .invoked_by(context_menu_invoker.clone()),
                        e.position,
                        window,
                        cx,
                    );
                }),
            )
            .map(|row| ctx.paint_header(row.into_any_element(), row_surface))
            .into_any_element()
    }

    /// One shelf entry; a click or double-click opens its files.
    fn sidebar_shelf_item_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        data: ShelfRowData,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let ShelfRowData {
            id,
            title,
            branch,
            files,
            time,
        } = data;
        let ix = slot.ix;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let context_menu_invoker: SharedString = format!("shelf_menu_{}_{id}", repo_id.0).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let row_group: SharedString = format!("shelf_row_{}_{id}", repo_id.0).into();
        let (row_style, row_state) = ctx.item_row_look(slot, false, context_menu_active);
        let age = ctx.short_time(time);
        let menu = PopoverKind::shelf(repo_id, ShelfPopoverKind::Menu { id: id.clone() });
        let file_count: SharedString = match files {
            1 => "1 file".into(),
            n => format!("{n} files").into(),
        };
        let notes = ctx.notes(
            Some(ctx.branch_note(
                format!("shelf_branch_{ix}"),
                ("shelf_branch_text", ix),
                branch.clone(),
                cx,
            )),
            Some(
                div()
                    .debug_selector(move || format!("shelf_files_{ix}"))
                    .whitespace_nowrap()
                    .text_size(theme.ui_text(12.5))
                    .text_color(theme.colors.sidebar.muted)
                    .child(file_count.clone()),
            ),
        );
        let lead = ctx.name_and_note(
            div()
                .debug_selector(move || format!("shelf_title_{ix}"))
                .min_w(px(0.0))
                .overflow_hidden()
                .child(
                    components::TruncatedText::new(title.clone(), theme.ui_text(13.5))
                        .id(("shelf_title_text", ix))
                        .highlights(search_label_highlights(
                            &ctx.filter_query,
                            &title,
                            theme.colors.sidebar.accent,
                        ))
                        .text_color(theme.colors.sidebar.foreground)
                        .render(cx),
                ),
            notes,
        );
        let tooltip: SharedString = format!(
            "{title}\n{} · {file_count} · {age}",
            match &branch {
                Some(branch) => format!("Shelved from {branch}"),
                None => "Shelved from a detached HEAD".to_owned(),
            }
        )
        .into();

        div()
            .id(("shelf_sidebar_row", ix))
            .debug_selector(move || format!("shelf_sidebar_row_{ix}"))
            .relative()
            .group(row_group.clone())
            .size_full()
            .flex()
            .items_center()
            .gap(ctx.part_gap())
            .pl(ctx.leading_pad())
            .pr(ctx.trailing_pad())
            .interactive_row(row_style, row_state)
            .gitcomet_tooltip(theme, tooltip)
            .child(ctx.icon_slot(ctx.svg_icon(
                SHELF_ICON_PATH,
                theme.colors.sidebar.secondary,
                BRANCH_TREE_ICON_PX,
            )))
            .child(lead.flex_1().min_w(px(0.0)))
            .child(ctx.time_or_actions(
                format!("shelf_age_{ix}"),
                row_group,
                Some(age),
                context_menu_active,
                false,
                menu.clone().invoked_by(context_menu_invoker.clone()),
                None,
                cx,
            ))
            .on_activate(false, controls::ControlActivation::Composite, {
                let id = id.clone();
                cx.listener(move |this, e: &ClickEvent, window, cx| {
                    if controls::RowClick::from_event(e).is_none() {
                        return;
                    }
                    this.open_popover_at(
                        PopoverKind::shelf(repo_id, ShelfPopoverKind::Entry { id: id.clone() }),
                        e.position(),
                        window,
                        cx,
                    );
                })
            })
            .on_pointer_click(
                MouseButton::Right,
                sidebar_menu_click(menu.invoked_by(context_menu_invoker), None, cx),
            )
            .into_any_element()
    }
}
