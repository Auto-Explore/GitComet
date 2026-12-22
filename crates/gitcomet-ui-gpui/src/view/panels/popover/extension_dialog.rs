//! A dialog whose body an extension supplies. The host owns the frame, the
//! Close button, Escape, click-away, and focus restoration.

use super::*;

/// The open extension dialog's title and content.
pub(in crate::view) struct ExtensionDialog {
    pub(super) id: u64,
    pub(super) title: SharedString,
    pub(super) content: Option<gpui::AnyView>,
    pub(super) menu: Option<ContextMenuModel>,
    /// Told when the dialog goes, with it.
    pub(super) on_closed: Option<OnClosed>,
}

/// What an extension runs once its menu closes, however it closes: chosen
/// from, dismissed, replaced by another popover, or gone with its window.
/// It runs on the app's next turn after the dialog holding it is dropped,
/// never inside the update that dropped it.
pub(in crate::view) struct OnClosed {
    run: Option<gitcomet_extension_api::OnMenuClosed>,
    cx: gpui::AsyncApp,
}

impl OnClosed {
    pub(in crate::view) fn new(run: gitcomet_extension_api::OnMenuClosed, cx: &App) -> Self {
        Self {
            run: Some(run),
            cx: cx.to_async(),
        }
    }
}

impl Drop for OnClosed {
    fn drop(&mut self) {
        if let Some(run) = self.run.take() {
            let cx = self.cx.clone();
            self.cx
                .foreground_executor()
                .spawn(async move { cx.update(run) })
                .detach();
        }
    }
}

pub(super) fn panel(
    this: &mut PopoverHost,
    dialog_id: u64,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let Some(dialog) = this
        .extension_dialog
        .as_ref()
        .filter(|dialog| dialog.id == dialog_id)
    else {
        return div();
    };
    let title = dialog.title.clone();
    let Some(content) = dialog.content.clone() else {
        return div();
    };
    ConfirmDialog::new(title, DIALOG_440_WIDTH)
        .section(
            div()
                .id("extension_dialog_content")
                .debug_selector(|| "extension_dialog_content".to_string())
                .px_2()
                .py_1()
                .child(content),
        )
        .render(
            theme,
            div(),
            components::Button::new("extension_dialog_close", "Close").on_click(
                theme,
                cx,
                |this, _e, window, cx| {
                    this.close_popover_and_restore_focus(window, cx);
                },
            ),
            cx,
        )
}

impl PopoverHost {
    pub(in crate::view) fn set_window_gated(
        &mut self,
        gated: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.window_gated = gated;
        // An open menu shows which of its rows the gate blocks.
        cx.notify();
        if gated
            && self
                .popover
                .as_ref()
                .is_some_and(|kind| !kind.survives_gate())
        {
            self.close_popover_and_restore_focus(window, cx);
        }
    }

    pub(in crate::view) fn open_extension_dialog(
        &mut self,
        dialog_id: u64,
        title: SharedString,
        content: gpui::AnyView,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.extension_dialog = Some(ExtensionDialog {
            id: dialog_id,
            title,
            content: Some(content),
            menu: None,
            on_closed: None,
        });
        self.open_popover_centered(
            PopoverKind::Hosted {
                id: dialog_id,
                menu: false,
            },
            window,
            cx,
        );
    }

    pub(in crate::view) fn open_hosted_menu(
        &mut self,
        id: u64,
        items: Vec<gitcomet_extension_api::HostedMenuItem>,
        anchor: Point<Pixels>,
        on_closed: Option<OnClosed>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.set_hosted_menu(id, items);
        if let Some(dialog) = &mut self.extension_dialog {
            dialog.on_closed = on_closed;
        }
        self.open_popover_at(PopoverKind::Hosted { id, menu: true }, anchor, window, cx);
    }

    /// Holds `items` as hosted menu `id`, for a `PopoverKind::Hosted` menu
    /// the caller opens where it belongs.
    pub(in crate::view) fn set_hosted_menu(
        &mut self,
        id: u64,
        items: Vec<gitcomet_extension_api::HostedMenuItem>,
    ) {
        let (entries, tooltips) = hosted_menu_entries(items, 0);
        self.extension_dialog = Some(ExtensionDialog {
            id,
            title: "".into(),
            content: None,
            menu: Some(ContextMenuModel::new(entries).with_entry_tooltips(tooltips)),
            on_closed: None,
        });
    }

    pub(in crate::view) fn reanchor_hosted(
        &mut self,
        id: u64,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(kind @ PopoverKind::Hosted { id: current, .. }) = self.popover.clone()
            && id == current
        {
            self.open_popover_at(kind, anchor, window, cx);
        }
    }

    #[cfg(test)]
    pub(in crate::view) fn holds_extension_dialog_for_tests(&self) -> bool {
        self.extension_dialog.is_some()
    }

    /// Closes dialog `dialog_id` if it is still the one showing.
    pub(in crate::view) fn close_extension_dialog(
        &mut self,
        dialog_id: u64,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if matches!(self.popover, Some(PopoverKind::Hosted { id, .. }) if id == dialog_id) {
            self.close_popover_and_restore_focus(window, cx);
        }
    }
}

/// An extension's menu items as context menu entries, and their tooltips by
/// entry index counted from `first`.
pub(in crate::view) fn hosted_menu_entries(
    items: Vec<gitcomet_extension_api::HostedMenuItem>,
    first: usize,
) -> (Vec<ContextMenuItem>, FxHashMap<usize, SharedString>) {
    use gitcomet_extension_api::HostedMenuItem;
    let mut entries = Vec::with_capacity(items.len());
    let mut tooltips = FxHashMap::default();
    for item in items {
        let entry = match item {
            HostedMenuItem::Action {
                action,
                icon,
                disabled,
                tooltip,
                ..
            } => {
                let tooltip =
                    crate::view::extension_host::menu_action_tooltip(disabled, tooltip.as_ref());
                let disabled_reason = if disabled {
                    tooltip
                } else {
                    if let Some(tooltip) = tooltip {
                        tooltips.insert(first + entries.len(), tooltip);
                    }
                    None
                };
                ContextMenuItem::Entry {
                    label: action.label().clone(),
                    icon,
                    shortcut: None,
                    disabled_reason,
                    action: Box::new(ContextMenuAction::Hosted(action)),
                }
            }
            HostedMenuItem::Header(label) => ContextMenuItem::Header(label.into()),
            HostedMenuItem::Separator => ContextMenuItem::Separator,
            _ => continue,
        };
        entries.push(entry);
    }
    (entries, tooltips)
}
