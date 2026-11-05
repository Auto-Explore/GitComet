//! App-wide actions and key bindings.

use super::*;

pub(crate) fn toggle_active_window_fullscreen(cx: &mut App) {
    if let Some(window) = cx.active_window() {
        let _ = window.update(cx, |_, window, _cx| {
            #[cfg(target_os = "linux")]
            super::placement::prepare_wslg_fullscreen_exit(window, _cx);
            window.toggle_fullscreen();
        });
    }
}

pub(super) fn install_app_actions(cx: &mut App, backend: Arc<dyn GitBackend>) {
    install_global_diff_shortcut_fallback(cx);
    install_global_diff_navigation_actions(cx);

    cx.on_action(
        |action: &crate::view::command_shortcuts::RunBuiltinCommand, cx| {
            let Some(origin) = shortcut_window(cx) else {
                return;
            };
            let Some(owner) = shortcut_owner(origin, cx) else {
                return;
            };
            let owner = owner.view.clone();
            let id = action.id.clone();
            cx.defer(move |cx| {
                let _ = origin.update(cx, |_, window, cx| {
                    let _ = owner.update(cx, |view, cx| view.run_builtin_shortcut(&id, window, cx));
                });
            });
        },
    );

    let new_window_backend = Arc::clone(&backend);
    cx.on_action(move |_: &NewWindow, cx| {
        let backend = Arc::clone(&new_window_backend);
        cx.defer(move |cx| {
            let launch = normal_empty_launch_config(None);
            open_gitcomet_window(cx, backend, &launch);
            cx.activate(true);
        });
    });

    cx.on_action(|_: &OpenSettings, cx| {
        cx.defer(|cx| {
            crate::view::open_settings_window(cx);
        });
    });

    cx.on_action(|_: &OpenInCodeEditor, cx| {
        cx.defer(|cx| {
            let _ = update_active_or_existing_normal_gitcomet_window(cx, |view, cx| {
                view.open_active_repo_in_external_code_editor(cx);
            });
        });
    });

    let repo_backend = Arc::clone(&backend);
    cx.on_action(move |_: &OpenRepository, cx| {
        let backend = Arc::clone(&repo_backend);
        cx.defer(move |cx| {
            if existing_normal_gitcomet_window_blocks_repository_management_actions(cx) {
                return;
            }
            prompt_open_repository(cx, backend);
        });
    });

    let recent_picker_backend = Arc::clone(&backend);
    cx.on_action(move |_: &SwitchRepository, cx| {
        let backend = Arc::clone(&recent_picker_backend);
        cx.defer(move |cx| {
            if existing_normal_gitcomet_window_blocks_repository_management_actions(cx) {
                return;
            }
            open_repository_switcher_in_existing_or_new_window(cx, backend);
        });
    });
    let workspace_picker_backend = Arc::clone(&backend);
    cx.on_action(move |_: &OpenWorkspace, cx| {
        let backend = Arc::clone(&workspace_picker_backend);
        cx.defer(move |cx| open_workspace_picker_in_existing_or_new_window(cx, backend));
    });
    let command_palette_backend = Arc::clone(&backend);
    cx.on_action(move |_: &ToggleCommandPalette, cx| {
        let backend = Arc::clone(&command_palette_backend);
        cx.defer(move |cx| toggle_command_palette_in_active_existing_or_new_window(cx, backend));
    });
    // Reaches the window even with nothing focused inside it — the same reason
    // the palette needs an app-level handler alongside its window one.
    cx.on_action(|_: &crate::view::ToggleRevealCommit, cx| {
        cx.defer(toggle_reveal_commit_in_active_window);
    });
    cx.on_action(|_: &LocateFileInExplorer, cx| {
        cx.defer(locate_file_in_active_or_existing_normal_window);
    });
    cx.on_action(|_: &OpenRemoteInBrowser, cx| {
        cx.defer(open_remote_in_browser_in_active_window);
    });
    cx.on_action(|_: &ShowReflog, cx| {
        cx.defer(|cx| {
            let _ = update_active_normal_gitcomet_window(cx, |view, cx| {
                view.open_reflog_panel_for_active_repo(cx);
            });
        });
    });

    cx.on_action(|_: &Close, cx| {
        cx.defer(|cx| {
            let handled =
                update_active_normal_gitcomet_window(cx, |view, cx| view.close_active_repo_tab(cx))
                    .unwrap_or(false);
            if !handled {
                close_active_window_or_warn(cx);
            }
        });
    });
    cx.on_action(|_: &CloseWindow, cx| {
        cx.defer(close_active_window_or_warn);
    });
    cx.on_action(|_: &PreviousRepository, cx| {
        cx.defer(|cx| {
            let _ = update_active_normal_gitcomet_window(cx, |view, cx| {
                view.activate_previous_repo_tab(cx)
            });
        });
    });
    cx.on_action(|_: &NextRepository, cx| {
        cx.defer(|cx| {
            let _ = update_active_normal_gitcomet_window(cx, |view, cx| {
                view.activate_next_repo_tab(cx)
            });
        });
    });
    cx.on_action(|_: &MinimizeWindow, cx| {
        cx.defer(|cx| {
            if let Some(window) = cx.active_window() {
                let _ = window.update(cx, |_root, window, _cx| {
                    window.minimize_window();
                });
            }
        });
    });
    cx.on_action(|_: &ZoomWindow, cx| {
        cx.defer(|cx| {
            if let Some(window) = cx.active_window() {
                let _ = window.update(cx, |_root, window, _cx| {
                    crate::kit::window_chrome::toggle_window_zoom(window);
                });
            }
        });
    });
    cx.on_action(|_: &ToggleFullScreen, cx| {
        cx.defer(toggle_active_window_fullscreen);
    });
    // Zoom is per window: each step acts on the window the shortcut came from.
    cx.on_action(|_: &IncreaseUiScale, cx| step_window_ui_scale(cx, ui_scale::step_up));
    cx.on_action(|_: &DecreaseUiScale, cx| step_window_ui_scale(cx, ui_scale::step_down));
    cx.on_action(|_: &ResetUiScale, cx| {
        if let Some(window_id) = zoom_target_window(cx) {
            cx.defer(move |cx| set_window_ui_scale_percent(cx, window_id, None));
        }
    });
    cx.on_window_closed(ui_scale::forget_window).detach();
    cx.on_window_closed(crate::theme::forget_window_theme)
        .detach();
    cx.on_action(|_: &Hide, cx| cx.defer(|cx| cx.hide()));
    cx.on_action(|_: &HideOthers, cx| cx.defer(|cx| cx.hide_other_apps()));
    cx.on_action(|_: &ShowAll, cx| cx.defer(|cx| cx.unhide_other_apps()));
    cx.on_action(|_: &Quit, cx| cx.defer(quit_app_or_warn));
}

fn step_window_ui_scale(cx: &mut App, step: fn(u32) -> u32) {
    let Some(window_id) = zoom_target_window(cx) else {
        return;
    };
    cx.defer(move |cx| {
        let next = step(ui_scale::percent_for_window(cx, window_id));
        set_window_ui_scale_percent(cx, window_id, Some(next));
    });
}

/// Navigation also reaches a visible diff when focus is outside the
/// window's view tree. A window handler stops propagation when it acts.
pub(super) fn install_global_diff_navigation_actions(cx: &mut App) {
    cx.on_action(|_: &crate::view::FocusNextReviewPane, cx| {
        defer_global_diff_navigation(cx, |view, origin, cx| {
            view.defer_review_cycle(false, origin, cx)
        });
    });
    cx.on_action(|_: &crate::view::FocusPreviousReviewPane, cx| {
        defer_global_diff_navigation(cx, |view, origin, cx| {
            view.defer_review_cycle(true, origin, cx)
        });
    });
    cx.on_action(|_: &DiffPrevFile, cx| {
        defer_global_diff_navigation(cx, |view, origin, cx| {
            view.defer_adjacent_diff_file_navigation(-1, origin, cx);
        });
    });
    cx.on_action(|_: &DiffNextFile, cx| {
        defer_global_diff_navigation(cx, |view, origin, cx| {
            view.defer_adjacent_diff_file_navigation(1, origin, cx);
        });
    });
    cx.on_action(|_: &DiffPrevChange, cx| {
        defer_global_diff_navigation(cx, |view, origin, cx| {
            view.defer_diff_change_navigation(true, origin, cx);
        });
    });
    cx.on_action(|_: &DiffNextChange, cx| {
        defer_global_diff_navigation(cx, |view, origin, cx| {
            view.defer_diff_change_navigation(false, origin, cx);
        });
    });
}

fn defer_global_diff_navigation(
    cx: &mut App,
    navigate: impl FnOnce(&mut GitCometView, gpui::AnyWindowHandle, &mut gpui::Context<GitCometView>)
    + 'static,
) {
    let Some(origin) = shortcut_window(cx) else {
        return;
    };
    let Some(owner) = shortcut_owner(origin, cx) else {
        return;
    };
    let view = owner.view.clone();
    cx.defer(move |cx| {
        let _ = view.update(cx, |view, cx| navigate(view, origin, cx));
    });
}

fn shortcut_window(cx: &App) -> Option<gpui::AnyWindowHandle> {
    match cx.current_window_id() {
        Some(id) => cx
            .windows()
            .into_iter()
            .find(|window| window.window_id() == id),
        None => cx.active_window(),
    }
}

fn shortcut_owner(origin: gpui::AnyWindowHandle, cx: &App) -> Option<&GitCometWindowEntry> {
    cx.try_read_global::<GitCometWindowRegistry>()?
        .normal_window_owner(origin.window_id())
}

pub(super) fn install_global_diff_shortcut_fallback(cx: &mut App) {
    cx.observe_keystrokes(|event, window, cx| {
        // Observers also run after a bound action handled the keystroke (gpui
        // passes that action here); acting again would run F3 twice and skip
        // every other change block.
        let line_key = crate::view::is_diff_line_key(&event.keystroke);
        if event.action.is_some()
            || !(line_key || is_diff_shortcut_candidate(&event.keystroke))
            || event.context_stack.iter().any(|context| {
                context.contains("TextInput")
                    // File lists own their navigation keys but not S/U,
                    // which act on the diff's outlined block from there.
                    || (context.contains("ChangedFiles") && !line_key)
                    || context.contains("ReviewDiff")
                    || context.contains("ExtensionSidePanel")
                    || context.contains("HistoryList")
                    || context.contains("Terminal")
                    || context.contains("ContextMenu")
                    || context.contains("PopoverPrompt")
                    || (context.contains("StatusSection")
                        && crate::view::is_status_section_shortcut(&event.keystroke))
            })
        {
            return;
        }

        // In the diff's own window the keys are still its main window's diff's.
        let origin = window.window_handle();
        let Some(entry) = shortcut_owner(origin, cx)
            .filter(|entry| {
                if origin == entry.handle {
                    entry.diff_fallback_enabled
                } else {
                    entry
                        .view
                        .read_with(cx, |view, cx| view.external_diff_accepts_keys(window, cx))
                        .unwrap_or(false)
                }
            })
            .cloned()
        else {
            return;
        };

        // Bare S/U/D from outside the diff act only on its outlined change
        // block, never through the full diff shortcut table (conflict picks).
        if line_key {
            let handled = entry
                .view
                .update(cx, |view, cx| {
                    view.handle_outlined_change_line_key(&event.keystroke, window, cx)
                })
                .unwrap_or(false);
            if handled {
                // The key changed the diff only; other panes follow the store.
                let _ = entry.diff_renderer.update(cx, |_, cx| cx.notify());
                cx.stop_propagation();
            }
            return;
        }

        let handled = entry
            .diff_renderer
            .update(cx, |pane, cx| {
                let handled = if origin != entry.handle {
                    pane.handle_diff_shortcut(&event.keystroke, window, cx)
                } else {
                    pane.handle_diff_shortcut_from_outside(&event.keystroke, window, cx)
                };
                if handled {
                    cx.notify();
                }
                handled
            })
            .unwrap_or(false);
        if handled {
            cx.stop_propagation();
        }
    })
    .detach();
}

#[cfg(test)]
pub(crate) fn install_global_diff_shortcut_fallback_for_test(cx: &mut App) {
    install_global_diff_shortcut_fallback(cx);
}

pub(super) fn bind_app_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("secondary-n", NewWindow, None),
        KeyBinding::new("secondary-shift-n", NewWindow, None),
        KeyBinding::new("secondary-,", OpenSettings, None),
        KeyBinding::new("secondary-o", OpenRepository, None),
        KeyBinding::new("secondary-shift-o", SwitchRepository, None),
        KeyBinding::new("secondary-shift-a", SwitchRepository, None),
        KeyBinding::new("secondary-shift-r", OpenWorkspace, None),
        KeyBinding::new("secondary-f", OpenActiveViewSearch, None),
        KeyBinding::new("secondary-p", ToggleCommandPalette, None),
        KeyBinding::new("secondary-shift-p", ToggleCommandPalette, None),
        KeyBinding::new("secondary-g", crate::view::ToggleRevealCommit, None),
        KeyBinding::new("secondary-shift-l", LocateFileInExplorer, None),
        KeyBinding::new("secondary-k", OpenRemoteInBrowser, None),
        KeyBinding::new("secondary-w", Close, None),
        KeyBinding::new("secondary-shift-w", CloseWindow, None),
        KeyBinding::new("secondary-pageup", PreviousRepository, None),
        KeyBinding::new("secondary-pagedown", NextRepository, None),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-shift-tab", PreviousRepository, None),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-tab", NextRepository, None),
        KeyBinding::new("secondary-+", IncreaseUiScale, None),
        KeyBinding::new("secondary-=", IncreaseUiScale, None),
        KeyBinding::new("secondary--", DecreaseUiScale, None),
        KeyBinding::new("secondary-0", ResetUiScale, None),
        KeyBinding::new("secondary-q", Quit, None),
        KeyBinding::new("secondary-shift-f12", crate::view::dock::HideAllDocks, None),
        // Shift+' arrives as the key `"` without Shift, so bind the character.
        KeyBinding::new("secondary-\"", crate::view::dock::MaximizeDock, None),
        KeyBinding::new("f1", DiffPrevFile, None),
        KeyBinding::new("f6", crate::view::FocusNextReviewPane, None),
        KeyBinding::new("shift-f6", crate::view::FocusPreviousReviewPane, None),
        KeyBinding::new("f4", DiffNextFile, None),
        KeyBinding::new("shift-f7", DiffPrevChange, None),
        KeyBinding::new("f7", DiffNextChange, None),
        KeyBinding::new("f2", DiffPrevSearchMatchOrChange, None),
        KeyBinding::new("f3", DiffNextSearchMatchOrChange, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("alt-cmd-o", SwitchRepository, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-{", PreviousRepository, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("alt-cmd-left", PreviousRepository, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-}", NextRepository, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("alt-cmd-right", NextRepository, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-m", MinimizeWindow, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("f11", ToggleFullScreen, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-h", Hide, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("alt-cmd-h", HideOthers, None),
    ]);
    crate::view::command_shortcuts::bind_keys(cx);
    bind_dock_keys(cx);
    refresh_external_editor_key_binding(cx);
}

/// Alt+1..9 (Cmd+1..9 on macOS) show and hide the built-in panels;
/// Ctrl+Alt+1..9 (Cmd+Alt+1..9) apply saved layouts.
fn bind_dock_keys(cx: &mut App) {
    use crate::view::dock::{ApplySavedLayout, BUILTIN_PANEL_COUNT, ToggleDockPanel};
    let panel = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "alt"
    };
    let saved = if cfg!(target_os = "macos") {
        "cmd-alt"
    } else {
        "ctrl-alt"
    };
    let mut bindings = Vec::new();
    for index in 1..=9usize {
        if index <= BUILTIN_PANEL_COUNT {
            bindings.push(KeyBinding::new(
                &format!("{panel}-{index}"),
                ToggleDockPanel { index },
                None,
            ));
        }
        bindings.push(KeyBinding::new(
            &format!("{saved}-{index}"),
            ApplySavedLayout { index },
            None,
        ));
    }
    cx.bind_keys(bindings);
}

pub(super) fn refresh_external_editor_key_binding(cx: &mut App) {
    refresh_external_editor_key_binding_for_configured(
        cx,
        crate::external_editor::configured_setting().is_some(),
    );
}

pub(super) fn refresh_external_editor_key_binding_for_configured(cx: &mut App, configured: bool) {
    if configured {
        cx.bind_keys([KeyBinding::new("secondary-shift-e", OpenInCodeEditor, None)]);
    } else {
        cx.bind_keys([KeyBinding::new(
            "secondary-shift-e",
            Unbind(OpenInCodeEditor.name().into()),
            None,
        )]);
    }
}

pub(crate) fn refresh_external_editor_app_surfaces_for_setting(
    setting: Option<&session::ExternalCodeEditorSetting>,
    cx: &mut App,
) {
    let configured = setting.is_some_and(crate::external_editor::setting_is_configured);
    refresh_external_editor_key_binding_for_configured(cx, configured);
    #[cfg(target_os = "macos")]
    refresh_macos_app_menus_for_external_editor(cx, configured);
}

pub(super) fn bind_text_input_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(
            "enter",
            PushUpstreamRemoteOpenOrSelect,
            Some("PushUpstreamRemoteSelector"),
        ),
        KeyBinding::new(
            "space",
            PushUpstreamRemoteOpenOrSelect,
            Some("PushUpstreamRemoteSelector"),
        ),
        KeyBinding::new(
            "up",
            PushUpstreamRemotePrev,
            Some("PushUpstreamRemoteSelector"),
        ),
        KeyBinding::new(
            "down",
            PushUpstreamRemoteNext,
            Some("PushUpstreamRemoteSelector"),
        ),
        KeyBinding::new(
            "escape",
            PushUpstreamRemoteClose,
            Some("PushUpstreamRemoteSelector"),
        ),
        KeyBinding::new("escape", PopoverPromptDismiss, Some("PopoverPrompt")),
    ]);
    // Tab and Shift-Tab, with what answers them: every window kind binds
    // these keys, so none may be left with the keys and no handler.
    cx.bind_keys(gitcomet_ui_kit::focus_order::key_bindings());
    gitcomet_ui_kit::focus_order::install(cx);
    cx.bind_keys([
        KeyBinding::new("backspace", crate::kit::Backspace, Some("TextInput")),
        KeyBinding::new("shift-backspace", crate::kit::Backspace, Some("TextInput")),
        KeyBinding::new("delete", crate::kit::Delete, Some("TextInput")),
        KeyBinding::new(
            "ctrl-backspace",
            crate::kit::DeleteWordLeft,
            Some("TextInput"),
        ),
        KeyBinding::new(
            "ctrl-delete",
            crate::kit::DeleteWordRight,
            Some("TextInput"),
        ),
        KeyBinding::new(
            "alt-backspace",
            crate::kit::DeleteWordLeft,
            Some("TextInput"),
        ),
        KeyBinding::new("alt-delete", crate::kit::DeleteWordRight, Some("TextInput")),
        KeyBinding::new(
            "cmd-backspace",
            crate::kit::DeleteToLineStart,
            Some("TextInput"),
        ),
        KeyBinding::new("cmd-delete", crate::kit::DeleteToLineEnd, Some("TextInput")),
        // The Windows/Linux counterpart, as in GTK text views. Plain
        // Ctrl-Backspace/Delete already delete a word there.
        KeyBinding::new(
            "ctrl-shift-backspace",
            crate::kit::DeleteToLineStart,
            Some("TextInput"),
        ),
        KeyBinding::new(
            "ctrl-shift-delete",
            crate::kit::DeleteToLineEnd,
            Some("TextInput"),
        ),
        KeyBinding::new("enter", crate::kit::Enter, Some("TextInput")),
        KeyBinding::new(
            "shift-enter",
            crate::kit::ShiftEnter,
            Some("TextInput && !HistoryFind"),
        ),
        // Disjoint scopes keep this independent of registration order.
        KeyBinding::new(
            "shift-enter",
            HistoryFindPrevious,
            Some("HistoryFind > TextInput"),
        ),
        KeyBinding::new("secondary-enter", TextInputCommitSubmit, Some("TextInput")),
        KeyBinding::new(
            "secondary-shift-enter",
            TextInputCommitAndPushSubmit,
            Some("TextInput"),
        ),
        KeyBinding::new("f1", TextInputDiffPrevFile, Some("TextInput")),
        KeyBinding::new("f4", TextInputDiffNextFile, Some("TextInput")),
        KeyBinding::new(
            "f2",
            TextInputDiffPrevSearchMatchOrChange,
            Some("TextInput"),
        ),
        KeyBinding::new(
            "f3",
            TextInputDiffNextSearchMatchOrChange,
            Some("TextInput"),
        ),
        KeyBinding::new("shift-f7", TextInputDiffPrevChange, Some("TextInput")),
        KeyBinding::new("f7", TextInputDiffNextChange, Some("TextInput")),
        KeyBinding::new("left", crate::kit::Left, Some("TextInput")),
        KeyBinding::new("right", crate::kit::Right, Some("TextInput")),
        KeyBinding::new("up", crate::kit::Up, Some("TextInput")),
        KeyBinding::new("down", crate::kit::Down, Some("TextInput")),
        // Word navigation (Ctrl on Windows/Linux, Option on macOS)
        KeyBinding::new("ctrl-left", crate::kit::WordLeft, Some("TextInput")),
        KeyBinding::new("ctrl-right", crate::kit::WordRight, Some("TextInput")),
        KeyBinding::new(
            "ctrl-shift-left",
            crate::kit::SelectWordLeft,
            Some("TextInput"),
        ),
        KeyBinding::new(
            "ctrl-shift-right",
            crate::kit::SelectWordRight,
            Some("TextInput"),
        ),
        KeyBinding::new("alt-left", crate::kit::WordLeft, Some("TextInput")),
        KeyBinding::new("alt-right", crate::kit::WordRight, Some("TextInput")),
        KeyBinding::new(
            "alt-shift-left",
            crate::kit::SelectWordLeft,
            Some("TextInput"),
        ),
        KeyBinding::new(
            "alt-shift-right",
            crate::kit::SelectWordRight,
            Some("TextInput"),
        ),
        KeyBinding::new("shift-left", crate::kit::SelectLeft, Some("TextInput")),
        KeyBinding::new("shift-right", crate::kit::SelectRight, Some("TextInput")),
        KeyBinding::new("shift-up", crate::kit::SelectUp, Some("TextInput")),
        KeyBinding::new("shift-down", crate::kit::SelectDown, Some("TextInput")),
        KeyBinding::new("home", crate::kit::Home, Some("TextInput")),
        KeyBinding::new("ctrl-home", crate::kit::DocumentHome, Some("TextInput")),
        KeyBinding::new("ctrl-end", crate::kit::DocumentEnd, Some("TextInput")),
        KeyBinding::new("cmd-home", crate::kit::DocumentHome, Some("TextInput")),
        KeyBinding::new("cmd-end", crate::kit::DocumentEnd, Some("TextInput")),
        KeyBinding::new("shift-home", crate::kit::SelectHome, Some("TextInput")),
        KeyBinding::new("end", crate::kit::End, Some("TextInput")),
        KeyBinding::new("shift-end", crate::kit::SelectEnd, Some("TextInput")),
        KeyBinding::new("cmd-left", crate::kit::Home, Some("TextInput")),
        KeyBinding::new("cmd-shift-left", crate::kit::SelectHome, Some("TextInput")),
        KeyBinding::new("cmd-right", crate::kit::End, Some("TextInput")),
        KeyBinding::new("cmd-shift-right", crate::kit::SelectEnd, Some("TextInput")),
        KeyBinding::new("pageup", crate::kit::PageUp, Some("TextInput")),
        KeyBinding::new("shift-pageup", crate::kit::SelectPageUp, Some("TextInput")),
        KeyBinding::new("pagedown", crate::kit::PageDown, Some("TextInput")),
        KeyBinding::new(
            "shift-pagedown",
            crate::kit::SelectPageDown,
            Some("TextInput"),
        ),
        KeyBinding::new("cmd-a", crate::kit::SelectAll, Some("TextInput")),
        KeyBinding::new("ctrl-a", crate::kit::SelectAll, Some("TextInput")),
        KeyBinding::new("cmd-v", crate::kit::Paste, Some("TextInput")),
        KeyBinding::new("ctrl-v", crate::kit::Paste, Some("TextInput")),
        KeyBinding::new("cmd-c", crate::kit::Copy, Some("TextInput")),
        KeyBinding::new("ctrl-c", crate::kit::Copy, Some("TextInput")),
        KeyBinding::new("cmd-a", crate::kit::SelectAll, Some("MarkdownPreview")),
        KeyBinding::new("ctrl-a", crate::kit::SelectAll, Some("MarkdownPreview")),
        KeyBinding::new("cmd-c", crate::kit::Copy, Some("MarkdownPreview")),
        KeyBinding::new("ctrl-c", crate::kit::Copy, Some("MarkdownPreview")),
        KeyBinding::new("cmd-x", crate::kit::Cut, Some("TextInput")),
        KeyBinding::new("ctrl-x", crate::kit::Cut, Some("TextInput")),
        KeyBinding::new("cmd-z", crate::kit::Undo, Some("TextInput")),
        KeyBinding::new("ctrl-z", crate::kit::Undo, Some("TextInput")),
        KeyBinding::new("cmd-shift-z", crate::kit::Redo, Some("TextInput")),
        KeyBinding::new("ctrl-shift-z", crate::kit::Redo, Some("TextInput")),
        #[cfg(target_os = "macos")]
        KeyBinding::new(
            "ctrl-cmd-space",
            crate::kit::ShowCharacterPalette,
            Some("TextInput"),
        ),
    ]);
}

pub(super) fn bind_terminal_keys(cx: &mut App) {
    cx.bind_keys([
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-c", TerminalCopy, Some("Terminal")),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-v", TerminalPaste, Some("Terminal")),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-a", TerminalSelectAll, Some("Terminal")),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-shift-c", TerminalCopy, Some("Terminal")),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-shift-v", TerminalPaste, Some("Terminal")),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("secondary-shift-a", TerminalSelectAll, Some("Terminal")),
    ]);
}
