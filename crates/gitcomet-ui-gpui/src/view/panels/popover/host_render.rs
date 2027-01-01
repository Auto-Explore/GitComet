use super::*;
use crate::kit::click::PointerClickExt as _;

impl Render for PopoverHost {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        // From render, not mirrored at each open/close site: there are many
        // dismiss paths and one that forgot would latch the flag on for good.
        // A no-op when unchanged.
        crate::text_selection_owner::set_overlay_open(window, self.is_open(), cx);

        let Some(kind) = self.popover.clone() else {
            return div().into_any_element();
        };
        self.sync_picker_search_tab(cx);

        let history_refs_menu_active = self.history_refs_menu_active();
        let close = cx.listener(|this, _e: &MouseDownEvent, window, cx| {
            this.close_popover_and_restore_focus(window, cx);
        });

        let close_confirmation = popover_is_close_confirmation(&kind);
        let popover = tooltip::overlay(self.popover_view(kind, window, cx).into_any_element());
        let is_centered = matches!(self.popover_anchor, Some(PopoverAnchor::Centered));
        let mut layer = div()
            .id("popover_layer")
            .absolute()
            .top_0()
            .left_0()
            .size_full();
        if close_confirmation {
            // Modal: dims the window and takes every pointer event behind the
            // dialog. Only the dialog's buttons and Escape answer it.
            let theme = AppTheme::current(cx);
            let scrim = components::modal_scrim(theme)
                .id("close_confirmation_scrim")
                .debug_selector(|| "close_confirmation_scrim".to_string());
            layer = layer.child(scrim);
        } else if !history_refs_menu_active && !is_centered {
            let scrim = div()
                .id("popover_scrim")
                .debug_selector(|| "repo_popover_close".to_string())
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .bg(gpui::rgba(0x00000000))
                .occlude()
                .on_any_pointer_click(close);
            layer = layer.child(scrim);
        }
        layer = layer.child(popover);
        // Painted after the popover, so it hit-tests above the picker it floats
        // over and its own scrim intercepts the click that would otherwise
        // reach `popover_scrim` and close the whole picker.
        if let Some(row_menu) = picker_row_menu::layer(self, window, cx) {
            layer = layer.child(row_menu);
        }
        if self.submenus.root.is_some() {
            let generation = self.menu_generation;
            let key = cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                this.menu_key(
                    generation,
                    &event.keystroke.key,
                    event.keystroke.modifiers,
                    window,
                    cx,
                );
            });
            layer = if self.picker_row_menu.is_some() {
                macro_rules! picker_keys {
                    ($layer:expr, $($action:ty => $key:literal),+) => {
                        $layer$(.capture_action(cx.listener(move |this, _: &$action, window, cx| {
                            this.menu_key(generation, $key, gpui::Modifiers::default(), window, cx);
                        })))+
                    };
                }
                picker_keys!(
                    layer.capture_key_down(key),
                    crate::kit::Right => "right",
                    crate::kit::Left => "left",
                    crate::kit::Up => "up",
                    crate::kit::Down => "down",
                    crate::kit::Enter => "enter",
                    crate::kit::Home => "home",
                    crate::kit::End => "end",
                    crate::kit::PageUp => "pageup",
                    crate::kit::PageDown => "pagedown",
                    crate::view::PopoverPromptDismiss => "escape"
                )
            } else {
                layer
                    .role(gpui::Role::Group)
                    .track_focus(&self.context_menu_focus_handle)
                    .key_context(focus_order::key_context("ContextMenu", true))
                    .on_key_down(key)
            };
        }
        layer
            .children(self.submenu_layers(window, cx))
            .into_any_element()
    }
}
