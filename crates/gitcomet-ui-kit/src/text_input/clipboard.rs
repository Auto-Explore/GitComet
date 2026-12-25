use super::editing::EditOrigin;
use super::shaping::primary_modifier_label;
use super::state::*;
use super::*;
use crate::clipboard::CopySource;
use crate::components::{ContextMenuEntry, ContextMenuText};

impl TextInput {
    pub(super) fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        // Only macOS has one.
        #[cfg(target_os = "macos")]
        window.show_character_palette();
        #[cfg(not(target_os = "macos"))]
        let _ = window;
    }

    pub(super) fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let Some(text) = crate::clipboard::read_text(cx) else {
            return;
        };
        if self.multiline || !self.interaction.reports_paste_overflow {
            self.replace_text_in_range_from(EditOrigin::Paste, None, &text, window, cx);
            return;
        }
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let (first_line, rest) = match text.split_once('\n') {
            Some((first_line, rest)) => (first_line, Some(rest.to_string())),
            None => (text.as_str(), None),
        };
        self.replace_text_in_range_from(EditOrigin::Paste, None, first_line, window, cx);
        if let Some(rest) = rest.filter(|rest| !rest.is_empty()) {
            self.interaction.paste_overflow = Some(rest);
            cx.notify();
        }
    }

    pub(super) fn copy(&mut self, _: &Copy, window: &mut Window, cx: &mut Context<Self>) {
        self.copy_with_source(CopySource::TextInputShortcut, window, cx);
    }

    fn clipboard_selection(&self) -> Option<String> {
        if self.commit_message && !self.selection.range.is_empty() {
            return Some(self.commit_message_range(self.selection.range.clone()));
        }
        self.selected_text()
    }

    fn copy_with_source(&self, source: CopySource, window: &Window, cx: &mut Context<Self>) {
        crate::clipboard::copy_selected_text(
            window.window_handle().window_id(),
            self.clipboard_selection(),
            source,
            cx,
        );
    }

    pub(super) fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        self.cut_with_source(CopySource::TextInputShortcut, window, cx);
    }

    fn cut_with_source(&mut self, source: CopySource, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.clipboard_selection() else {
            return;
        };
        crate::clipboard::cut_text(window.window_handle().window_id(), text, source, cx, |cx| {
            let before = self.content.len();
            let selection = self.range_to_utf16(&self.selection.range);
            self.replace_text_in_range(Some(selection), "", window, cx);
            self.content.len() < before
        });
    }

    pub(super) fn on_mouse_down_right(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Before the suppression guard: when an ancestor renders this input's
        // menu (the conflict resolver's output pane) the press is still ours.
        // Adopt rather than preserve -- the menu belongs to this input.
        self.selection_owner.adopt(window, cx);
        self.interaction.took_press = true;
        if self.interaction.suppress_right_click {
            return;
        }

        crate::press_gesture::claim_press(cx);
        cx.stop_propagation();
        window.focus(&self.focus_handle, cx);
        self.show_cursor();
        self.end_mouse_drag();
        self.interaction.vertical_motion_x = None;

        let index = self
            .mouse_down_index(event, window, cx)
            .unwrap_or_else(|| self.cursor_offset());
        let click_inside_selection = !self.selection.range.is_empty()
            && index >= self.selection.range.start
            && index <= self.selection.range.end;
        if !click_inside_selection {
            self.move_to(index, cx);
        }

        cx.notify();
    }

    pub(super) fn on_right_click(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.interaction.suppress_right_click {
            return;
        }
        self.interaction.context_menu = Some(TextInputContextMenuState {
            can_paste: crate::clipboard::read_text(cx).is_some(),
            anchor: event.position,
        });
        cx.notify();
    }

    pub(super) fn render_context_menu(
        &mut self,
        state: TextInputContextMenuState,
        cx: &mut Context<Self>,
    ) -> gpui::Anchored {
        let ui_scale = crate::ui_scale::UiScale::current(cx);
        let mut menu_theme = self.style.menu_theme;
        menu_theme.metrics = self.appearance_metrics;
        let primary = primary_modifier_label();
        let read_only = self
            .read_only
            .then_some(self.read_only_reason.unwrap_or("This field is read-only."));
        let selection = self
            .selection
            .range
            .is_empty()
            .then_some("Select text first.");
        let undo = read_only.or(self
            .selection
            .undo_stack
            .is_empty()
            .then_some("There are no edits to undo."));
        let redo = read_only.or(self
            .selection
            .redo_stack
            .is_empty()
            .then_some("There are no edits to redo."));
        let paste = read_only.or((!state.can_paste).then_some("The clipboard contains no text."));
        let select_all = self.content.is_empty().then_some("This field is empty.");

        let item = |label: &'static str,
                    shortcut: SharedString,
                    disabled_reason: Option<&'static str>,
                    action: fn(&mut Self, &mut Window, &mut Context<Self>),
                    cx: &mut Context<Self>| {
            ContextMenuEntry::new(label, ContextMenuText::new(label).max_lines(1))
                .shortcut(Some(shortcut))
                .disabled_reason(disabled_reason)
                .on_select(menu_theme, ui_scale, cx, move |this, _, window, cx| {
                    this.interaction.context_menu = None;
                    action(this, window, cx);
                    cx.notify();
                })
                .role(gpui::Role::MenuItem)
                .w_full()
        };
        let undo_row = item(
            "Undo",
            format!("{primary}+Z").into(),
            undo,
            |this, window, cx| this.undo(&Undo, window, cx),
            cx,
        );
        let redo_row = item(
            "Redo",
            format!("{primary}+Shift+Z").into(),
            redo,
            |this, window, cx| this.redo(&Redo, window, cx),
            cx,
        );
        let cut_row = item(
            "Cut",
            format!("{primary}+X").into(),
            read_only.or(selection),
            |this, window, cx| this.cut_with_source(CopySource::TextInputContextMenu, window, cx),
            cx,
        )
        .debug_selector(|| "text_input_context_cut".to_string());
        let copy_row = item(
            "Copy",
            format!("{primary}+C").into(),
            selection,
            |this, window, cx| this.copy_with_source(CopySource::TextInputContextMenu, window, cx),
            cx,
        )
        .debug_selector(|| "text_input_context_copy".to_string());
        let paste_row = item(
            "Paste",
            format!("{primary}+V").into(),
            paste,
            |this, window, cx| this.paste(&Paste, window, cx),
            cx,
        )
        .debug_selector(|| "text_input_context_paste".to_string());
        let delete_row = item(
            "Delete",
            "Del".into(),
            read_only.or(selection),
            |this, window, cx| {
                if !this.selection.range.is_empty() && !this.read_only {
                    this.replace_text_in_range(None, "", window, cx);
                }
            },
            cx,
        );
        let select_all_row = item(
            "Select all",
            format!("{primary}+A").into(),
            select_all,
            |this, window, cx| this.select_all(&SelectAll, window, cx),
            cx,
        )
        .debug_selector(|| "text_input_context_select_all".to_string());

        let menu = crate::components::context_menu_surface(menu_theme, ui_scale)
            .id("text_input_context_menu")
            .occlude()
            .role(gpui::Role::Menu)
            .w(ui_scale.ui_text(188.0))
            .p_1()
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_this, _e: &MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|_this, _e: &MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                }),
            )
            .child(undo_row)
            .child(redo_row)
            .child(crate::components::context_menu_separator(
                menu_theme, ui_scale,
            ))
            .child(cut_row)
            .child(copy_row)
            .child(paste_row)
            .child(delete_row)
            .child(crate::components::context_menu_separator(
                menu_theme, ui_scale,
            ))
            .child(select_all_row);
        crate::components::anchored_context_menu(menu, ui_scale, None)
    }
}
