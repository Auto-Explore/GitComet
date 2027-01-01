use super::*;

pub(super) fn model(
    repo_id: RepoId,
    session_seq: u64,
    context: TerminalMenuContext,
    cx: &gpui::Context<PopoverHost>,
) -> ContextMenuModel {
    let clipboard_has_text = crate::clipboard::read_text(cx).is_some_and(|text| !text.is_empty());
    let command = |command| {
        Box::new(ContextMenuAction::TerminalCommand {
            repo_id,
            session_seq,
            command,
        })
    };

    ContextMenuModel::new(vec![
        ContextMenuItem::Entry {
            label: "Copy".into(),
            icon: None,
            shortcut: Some(terminal_copy_shortcut().into()),
            disabled_reason: (!context.has_selection)
                .then_some("Select text in the terminal first.".into()),
            action: command(gitcomet_ui_terminal::TerminalCommand::Copy),
        },
        ContextMenuItem::Entry {
            label: "Paste".into(),
            icon: None,
            shortcut: Some(terminal_paste_shortcut().into()),
            disabled_reason: if !context.connected {
                Some("The terminal is disconnected.".into())
            } else {
                (!clipboard_has_text).then_some("The clipboard contains no text.".into())
            },
            action: command(gitcomet_ui_terminal::TerminalCommand::Paste),
        },
        ContextMenuItem::Entry {
            label: "Select All".into(),
            icon: None,
            shortcut: Some(terminal_select_all_shortcut().into()),
            disabled_reason: (!context.has_buffer)
                .then_some("There is no active terminal buffer.".into()),
            action: command(gitcomet_ui_terminal::TerminalCommand::SelectAll),
        },
        ContextMenuItem::Separator,
        ContextMenuItem::Entry {
            label: "Clear Screen and Scrollback".into(),
            icon: None,
            shortcut: None,
            disabled_reason: (!context.has_buffer)
                .then_some("There is no active terminal buffer.".into()),
            action: command(gitcomet_ui_terminal::TerminalCommand::ClearScreenAndScrollback),
        },
        ContextMenuItem::Entry {
            label: "Open in External Terminal".into(),
            icon: None,
            shortcut: None,
            disabled_reason: (!context.has_session)
                .then_some("Start a terminal session first.".into()),
            action: Box::new(ContextMenuAction::TerminalOpenExternal {
                repo_id,
                session_seq,
            }),
        },
    ])
}

fn terminal_copy_shortcut() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd+C"
    } else {
        "Ctrl+Shift+C"
    }
}

fn terminal_paste_shortcut() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd+V"
    } else {
        "Ctrl+Shift+V"
    }
}

fn terminal_select_all_shortcut() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd+A"
    } else {
        "Ctrl+Shift+A"
    }
}
