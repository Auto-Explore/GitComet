use super::super::{
    AppTheme, ContextMenuAction, ContextMenuModel, PopoverHost, components, context_menu,
    picker_row_menu, popover_ui_scale,
};
use super::files::Section;
use crate::kit::click::PointerClickExt as _;
use crate::view::file_list_controller::{layout_for, mode_for};
use crate::view::panes::diff::services::{DiffCommand, DiffCommands, DiffPopoverAnchor};
use crate::view::rows::FileListId;
use crate::view::{DiffMenu, GitCometTooltipExt as _, PopoverKind, StatusSection, svg_icon};
use gpui::{Div, MouseButton, MouseDownEvent, Pixels, Window, div, prelude::*};
use std::rc::Rc;

/// The draft owns the window's popover slot. Open its diff menus in the
/// same layer as its sort and layout menus, leaving the draft underneath.
pub(super) fn diff_commands(owner: gpui::WeakEntity<PopoverHost>) -> DiffCommands {
    DiffCommands {
        dispatch: Some(Rc::new(move |command, app| {
            let DiffCommand::OpenPopover {
                request,
                anchor: DiffPopoverAnchor::Point(position),
                pane: Some(pane),
                ..
            } = command
            else {
                return;
            };
            let PopoverKind::DiffMenu(menu @ (DiffMenu::ContentMode | DiffMenu::Actions)) =
                request.kind
            else {
                return;
            };
            let _ = owner.update(app, |host, cx| {
                if host.stash_preview_renderer() != Some(&pane)
                    || host
                        .stash_prompt
                        .as_ref()
                        .is_some_and(|state| state.submitting)
                {
                    return;
                }
                pane.update(cx, |pane, cx| {
                    pane.set_active_context_menu_invoker(request.invoker, cx)
                });
                picker_row_menu::open(
                    host,
                    picker_row_menu::PickerRowMenuTarget::StashDiff { menu, pane },
                    0,
                    position,
                    cx,
                );
            });
        })),
        navigation: None,
    }
}

#[derive(Clone, Copy)]
pub(in super::super) enum FileMenu {
    Sort(StatusSection),
    Layout(StatusSection),
}

impl FileMenu {
    fn section(self) -> StatusSection {
        match self {
            Self::Sort(section) | Self::Layout(section) => section,
        }
    }

    fn open(
        self,
        host: &mut PopoverHost,
        position: gpui::Point<Pixels>,
        cx: &mut gpui::Context<PopoverHost>,
    ) {
        if host
            .stash_prompt
            .as_ref()
            .is_some_and(|state| !state.submitting)
        {
            picker_row_menu::open(
                host,
                picker_row_menu::PickerRowMenuTarget::StashFiles(self),
                0,
                position,
                cx,
            );
        }
    }

    pub(in super::super) fn model(self, host: &PopoverHost) -> ContextMenuModel {
        let Some(state) = host.stash_prompt.as_ref() else {
            return ContextMenuModel::new(Vec::new());
        };
        let Some(section) = state
            .draft
            .ready()
            .and_then(|draft| draft.section(self.section()))
        else {
            return ContextMenuModel::new(Vec::new());
        };
        let list = FileListId::Status(section.kind);
        let controller = section.controller.borrow();
        match self {
            Self::Sort(_) => context_menu::commit_file_sort::model_for_sort(list, controller.sort),
            Self::Layout(_) => context_menu::file_list_layout::model_for_layout(
                state.repo_id,
                list,
                layout_for(controller.mode),
            ),
        }
    }

    pub(in super::super) fn apply(
        self,
        host: &mut PopoverHost,
        action: ContextMenuAction,
        cx: &mut gpui::Context<PopoverHost>,
    ) {
        let Some(section) = host
            .editing_stash()
            .and_then(|draft| draft.section(self.section()))
        else {
            return;
        };
        let mut controller = section.controller.borrow_mut();
        match action {
            ContextMenuAction::SetCommitFileSort { sort, .. } => controller.set_sort(sort),
            ContextMenuAction::SetFileListLayout { layout, .. } => {
                controller.set_mode(mode_for(layout))
            }
            _ => return,
        }
        section.notify_rows(cx);
        cx.notify();
    }
}

impl Section {
    pub(super) fn controls(&self, theme: AppTheme, cx: &mut gpui::Context<PopoverHost>) -> Div {
        let section = self.kind;
        let name = section.id_label();
        let scale = popover_ui_scale(cx);
        let controller = self.controller.borrow();
        let layout = layout_for(controller.mode);
        let sort = controller.sort;
        let layout_button = components::list_layout_button(
            format!("stash_{name}_layout_button"),
            layout,
            theme,
            scale,
        )
        .on_click(theme, cx, move |host, event, _, cx| {
            if event.standard_click()
                && let Some(section) = host
                    .editing_stash()
                    .and_then(|draft| draft.section(section))
            {
                section
                    .controller
                    .borrow_mut()
                    .set_mode(mode_for(layout.next()));
                cx.notify();
            }
        })
        .on_pointer_click(
            MouseButton::Right,
            cx.listener(move |host, e: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                FileMenu::Layout(section).open(host, e.position, cx);
            }),
        )
        .debug_selector(move || format!("stash_{name}_layout_button"))
        .gitcomet_tooltip(theme, layout.tooltip());
        let sort_button = components::Button::new(format!("stash_{name}_sort_button"), "")
            .style(components::ButtonStyle::Transparent)
            .start_slot(svg_icon(
                "icons/sort.svg",
                theme.colors.foreground.secondary,
                scale.px(14.0),
            ))
            .on_click_with_bounds(theme, cx, move |host, event, bounds, _, cx| {
                if event.standard_click() {
                    FileMenu::Sort(section).open(host, bounds.bottom_left(), cx);
                }
            })
            .debug_selector(move || format!("stash_{name}_sort_button"))
            .gitcomet_tooltip(theme, format!("Sort: {}", sort.label()).into());
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .child(layout_button)
            .child(sort_button)
    }
}

impl PopoverHost {
    pub(super) fn stash_menu_keys(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        use super::super::picker_nav::{PickerNavKeys, PickerNavOutcome, handle_picker_nav};
        let Some(actions) = picker_row_menu::nav_actions(self, cx) else {
            return;
        };
        let Some(index) = self.open_picker_selected_index() else {
            return;
        };
        let mut keys = PickerNavKeys::default();
        match event.keystroke.key.as_str() {
            "escape" => keys.escape = true,
            "up" => keys.arrow_up = true,
            "down" => keys.arrow_down = true,
            "tab" if event.keystroke.modifiers.shift => keys.shift_tab = true,
            "tab" => keys.tab = true,
            "home" => keys.home = true,
            "end" => keys.end = true,
            "enter" => keys.enter = true,
            _ => return,
        }
        cx.stop_propagation();
        match handle_picker_nav(&keys, index, actions.len(), actions.len()) {
            PickerNavOutcome::Escape => picker_row_menu::close(self, cx),
            PickerNavOutcome::Navigated => cx.notify(),
            PickerNavOutcome::Enter => {
                let selected = index.unwrap_or(0);
                picker_row_menu::activate_nth(self, selected, window, cx);
            }
            PickerNavOutcome::Idle => {}
        }
    }
}
