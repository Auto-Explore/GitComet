use crate::preview::{caption, column, dismiss_on_escape, row, section, with_tooltips};
use gitcomet_ui_kit::{
    components::*, theme::AppTheme, tooltip_host::TooltipHost, ui_scale::UiScale,
};
use gpui::prelude::*;
use gpui::{Context, Div, MouseDownEvent, Window, div};

pub struct Menus {
    selection: Option<&'static str>,
    dialog_open: bool,
    submenu_open: bool,
    tooltip: gpui::Entity<TooltipHost>,
}

impl Menus {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            selection: None,
            dialog_open: false,
            submenu_open: false,
            tooltip: cx.new(|_| TooltipHost::default()),
        }
    }

    fn choose(&mut self, label: &'static str, cx: &mut Context<Self>) {
        self.selection = Some(label);
        cx.notify();
    }

    fn menu(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        use ContextMenuTone::*;
        let entries = [
            ("Open", "icons/folder.svg", Accent),
            ("Copy path", "icons/copy.svg", Neutral),
            ("Stage file", "icons/plus.svg", Success),
            ("Stash changes", "icons/stash.svg", Warning),
            ("Discard changes", "icons/trash.svg", Danger),
        ];
        let header = context_menu_header(
            theme,
            scale,
            ContextMenuText::single_line_with_tooltip("Component gallery"),
            Some(self.tooltip.downgrade()),
            cx,
        );
        let path = context_menu_description(
            theme,
            scale,
            ContextMenuText::path_single_line(
                "src/view/panels/tests/file_diff/cache_and_blame/revision_invalidation.rs",
            ),
            Some(self.tooltip.downgrade()),
            cx,
        )
        .debug_selector(|| "sample-menu-path".into());
        let mut contents = div()
            .flex()
            .flex_col()
            .child(header)
            .child(path)
            .child(context_menu_separator(theme, scale));
        for (i, (name, icon, tone)) in entries.into_iter().enumerate() {
            contents = contents.child(
                ContextMenuEntry::new(name, name)
                    .icon(ContextMenuIconSlot::Icon(icon.into()))
                    .tone(tone)
                    .shortcut(match i {
                        0 => Some(secondary_shortcut("O").into()),
                        1 => Some(secondary_shortcut("C").into()),
                        _ => None,
                    })
                    .selected(self.selection == Some(name))
                    .on_select(theme, scale, cx, move |this, _, _, cx| {
                        this.choose(name, cx)
                    }),
            );
        }
        let group = context_menu_group(theme, scale, true)
            .child(context_menu_label(theme, scale, "Destination", None, cx))
            .child(
                ContextMenuEntry::new("working-tree", "Working tree")
                    .detail(Some("Local changes".into()))
                    .icon(ContextMenuIconSlot::Reserved)
                    .selected(self.selection == Some("Working tree"))
                    .on_select(theme, scale, cx, |this, _, _, cx| {
                        this.choose("Working tree", cx)
                    }),
            )
            .child(
                ContextMenuEntry::new("remote", "Remote")
                    .disabled_reason(Some("Add a remote to browse it."))
                    .icon(ContextMenuIconSlot::Reserved)
                    .on_select(theme, scale, cx, |this, _, _, cx| this.choose("Remote", cx)),
            )
            .child(
                ContextMenuEntry::new("more", "More destinations")
                    .icon(ContextMenuIconSlot::Reserved)
                    .submenu(self.submenu_open)
                    .on_select(theme, scale, cx, |this, _, _, cx| {
                        this.submenu_open = !this.submenu_open;
                        cx.notify();
                    }),
            );
        context_menu_surface(theme, scale)
            .p_1()
            .max_w(scale.px(400.))
            .w_full()
            .child(context_menu(theme, contents.child(group)))
    }

    fn dialog(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let mut stage = div()
            .id("dialog-preview")
            .relative()
            .h(scale.px(176.))
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.colors.surface.canvas)
            .rounded(gpui::px(theme.radii.panel));
        if self.dialog_open {
            stage = stage.on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.dialog_open = false;
                cx.notify();
            }));
            let buttons = row()
                .child(
                    Button::new("cancel", "Cancel")
                        .separated_end_slot(ButtonSlot::keys(
                            "Esc",
                            theme.colors.foreground.secondary,
                            Some("cancel-hint"),
                        ))
                        .on_click(theme, cx, |this, _, _, cx| {
                            this.dialog_open = false;
                            this.choose("Cancel", cx);
                        }),
                )
                .child(
                    Button::new("discard", "Discard")
                        .style(ButtonStyle::Danger)
                        .on_click(theme, cx, |this, _, _, cx| {
                            this.dialog_open = false;
                            this.choose("Discard", cx);
                        }),
                );
            stage = stage.child(
                modal_scrim(theme)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        modal_surface(theme)
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child("Discard this sample change?")
                            .child(buttons),
                    ),
            );
        } else {
            stage = stage.child(
                Button::new("open-dialog", "Open dialog")
                    .style(ButtonStyle::Solid)
                    .on_click(theme, cx, |this, _, _, cx| {
                        this.dialog_open = true;
                        cx.notify();
                    }),
            );
        }
        div().child(stage)
    }
}

impl Render for Menus {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let scale = UiScale::current(cx);
        if self.dialog_open {
            dismiss_on_escape(window, cx, |this| this.dialog_open = false);
        }
        let arrows = popover_surface(theme)
            .relative()
            .h(scale.px(100.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(caption(theme, "Scroll arrows · idle and hovered"))
            .child(context_menu_scroll_arrow(
                theme,
                scale,
                MenuScrollDirection::Up,
                false,
            ))
            .child(context_menu_scroll_arrow(
                theme,
                scale,
                MenuScrollDirection::Down,
                true,
            ));
        let variants = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(scale.px(228.))
            .gap_3()
            .child(arrows)
            .child(caption(
                theme,
                self.selection.map_or_else(
                    || "No selection".into(),
                    |name| format!("Last selection · {name}"),
                ),
            ));
        let preview = row()
            .items_start()
            .child(
                div()
                    .flex_1()
                    .min_w(scale.px(272.))
                    .child(self.menu(theme, scale, cx)),
            )
            .child(variants);
        column()
            .child(section(theme, "ContextMenuEntry", "Hover over the clipped path to see it in full. Click a row with either mouse button. Remote is disabled.", preview))
            .child(section(theme, "Modal surface", "The dialog uses the same raised surface as the menu, with a scrim behind it. Press Escape to dismiss it.", self.dialog(theme, scale, cx)))
            .map(|column| with_tooltips(column, &self.tooltip))
    }
}
