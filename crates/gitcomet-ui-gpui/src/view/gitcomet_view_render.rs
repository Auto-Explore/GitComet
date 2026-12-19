use super::gitcomet_view::NavKeyFocus;
use super::*;
use crate::kit::focus_order::TabScopeExt as _;
use crate::kit::search_keys::{
    DiffNextSearchMatchOrChange, DiffPrevSearchMatchOrChange, OpenActiveViewSearch,
    TextInputDiffNextSearchMatchOrChange, TextInputDiffPrevSearchMatchOrChange,
};
use crate::kit::window_chrome::{cursor_style_for_resize_edge, resize_edge};

#[cfg(test)]
use tooltip::clear_visible_tooltip_text_for_test;

impl GitCometView {
    fn popover_and_toast_layers(&self, cx: &gpui::App) -> [AnyElement; 2] {
        let popover = stable_overlay_view(self.popover_host.clone()).into_any_element();
        let toasts = stable_cached_overlay_view(self.toast_host.clone())
            .when(
                self.view_mode == GitCometViewMode::FocusedMergetool,
                |layer| layer.bottom(ui_scale::scaler(self.ui_scale_percent)(80.0)),
            )
            .into_any_element();
        if self.popover_host.read(cx).has_anchored_overlay() {
            [toasts, popover]
        } else {
            [popover, toasts]
        }
    }
}

impl Render for GitCometView {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        self.process_native_transfers(window, cx);
        self.open_pending_filesystem_dialog(window, cx);
        #[cfg(test)]
        clear_visible_tooltip_text_for_test();

        let gate_content = self.window_gate_content(window, cx);

        // The repository bar takes drops once repositories are open; Home
        // takes them before that.
        let external_repo_drop_enabled = !self.window_gated && renders_full_chrome(self.view_mode);
        if self.external_drag_paths.is_some()
            && (!external_repo_drop_enabled
                || (!cx.has_active_drag() && !self.external_drag_drop_pending))
        {
            self.clear_external_drag_state(false, cx);
        }

        let theme = self.theme;
        debug_assert!(matches!(
            self.view_mode,
            GitCometViewMode::Normal
                | GitCometViewMode::FocusedMergetool
                | GitCometViewMode::FocusedDiff
        ));
        self.sync_panel_header_layout(window, cx);
        let next_window_size = window.viewport_size();
        let previous_window_width = self.last_window_size.width;
        let window_width_changed = previous_window_width != next_window_size.width;
        if window_width_changed {
            self.sync_cached_pane_widths_from_design();
        }
        self.last_window_size = next_window_size;
        let metrics = crate::appearance::current(cx);
        if window_width_changed
            && action_bar_density(previous_window_width, self.ui_scale_percent, metrics)
                != action_bar_density(next_window_size.width, self.ui_scale_percent, metrics)
        {
            // The action bar chooses compact labels at narrow widths. It is
            // normally mounted through a cached view, so explicitly invalidate
            // that child when resizing crosses a breakpoint.
            self.action_bar.update(cx, |_bar, cx| cx.notify());
        }
        self.clamp_pane_widths_to_window();
        let ui_scale_percent = self.ui_scale_percent;

        if self
            .pending_branch_exists_prompt
            .as_ref()
            .is_some_and(|prompt| self.active_repo_id() == Some(prompt.repo_id))
        {
            let prompt = self
                .pending_branch_exists_prompt
                .take()
                .expect("branch-exists prompt checked above");
            self.open_popover_centered(
                PopoverKind::BranchExistsPrompt {
                    repo_id: prompt.repo_id,
                    name: prompt.name,
                    target: prompt.target,
                    operation: prompt.operation,
                },
                window,
                cx,
            );
        }

        if let Some(repo_id) = self.pending_pull_reconcile_prompt.take()
            && self.active_repo_id() == Some(repo_id)
        {
            self.open_popover_at(
                PopoverKind::PullReconcilePrompt { repo_id },
                self.last_mouse_pos,
                window,
                cx,
            );
        }

        if let Some(prompt) = self.pending_unsaved_file_edits_prompt.take() {
            let anchor = point(
                self.last_window_size.width / 2.0,
                self.last_window_size.height / 2.0,
            );
            self.open_popover_at(
                PopoverKind::UnsavedFileEditsConfirm(prompt),
                anchor,
                window,
                cx,
            );
        }

        if let Some(prompt) = self.pending_close_guard_prompt.take() {
            let anchor = point(
                self.last_window_size.width / 2.0,
                self.last_window_size.height / 2.0,
            );
            self.open_popover_at(PopoverKind::CloseGuardConfirm(prompt), anchor, window, cx);
        }

        if let Some(prompt) = self.pending_terminal_shutdown_prompt.take() {
            let anchor = point(
                self.last_window_size.width / 2.0,
                self.last_window_size.height / 2.0,
            );
            self.open_popover_at(
                PopoverKind::TerminalShutdownConfirm(prompt),
                anchor,
                window,
                cx,
            );
        }

        if self
            .pending_force_delete_branch_prompt
            .as_ref()
            .is_some_and(|prompt| self.active_repo_id() == Some(prompt.repo_id))
            && let Some(prompt) = self.pending_force_delete_branch_prompt.take()
        {
            if self.pending_force_delete_branch_centered {
                self.open_popover_centered(
                    PopoverKind::ForceDeleteBranchConfirm(prompt),
                    window,
                    cx,
                );
            } else {
                self.open_popover_at(
                    PopoverKind::ForceDeleteBranchConfirm(prompt),
                    self.last_mouse_pos,
                    window,
                    cx,
                );
            }
        }

        if self
            .pending_force_remove_worktree_prompt
            .as_ref()
            .is_some_and(|prompt| self.active_repo_id() == Some(prompt.repo_id))
            && let Some(prompt) = self.pending_force_remove_worktree_prompt.take()
        {
            self.open_popover_at(
                PopoverKind::ForceRemoveWorktreeConfirm(prompt),
                self.last_mouse_pos,
                window,
                cx,
            );
        }

        // The push that stopped ran in the background, so nothing on screen
        // anchors this prompt.
        if self
            .pending_unpushed_submodules_prompt
            .as_ref()
            .is_some_and(|prompt| self.active_repo_id() == Some(prompt.repo_id))
            && let Some(prompt) = self.pending_unpushed_submodules_prompt.take()
        {
            self.open_popover_centered(PopoverKind::UnpushedSubmodulesConfirm(prompt), window, cx);
        }
        // The submodule push ran in the background, too.
        if self
            .pending_linked_push_prompt
            .as_ref()
            .is_some_and(|prompt| self.active_repo_id() == Some(prompt.child))
            && let Some(prompt) = self.pending_linked_push_prompt.take()
        {
            self.open_popover_centered(PopoverKind::LinkedPushConfirm(prompt), window, cx);
        }
        if self
            .pending_submodule_checkout_prompt
            .as_ref()
            .is_some_and(|prompt| self.active_repo_id() == Some(prompt.repo_id))
            && let Some(prompt) = self.pending_submodule_checkout_prompt.take()
        {
            self.open_popover_centered(PopoverKind::SubmoduleCheckoutConfirm(prompt), window, cx);
        }

        // A trust check just started: open the trust popover immediately in its
        // pending/spinner state so there is no dead gap while the background
        // check runs. It fills in with the real sources (or is closed on a
        // silent proceed) when the check resolves — see `apply_state_snapshot`.
        if let Some(check) = self.pending_submodule_trust_check.take()
            && self.active_repo_id() == Some(check.repo_id)
        {
            self.open_popover_at(
                PopoverKind::submodule(check.repo_id, SubmodulePopoverKind::TrustConfirm),
                self.last_mouse_pos,
                window,
                cx,
            );
        }

        if let Some(prompt) = self.pending_submodule_trust_prompt.take()
            && self.active_repo_id() == Some(prompt.repo_id)
        {
            self.open_popover_at(
                PopoverKind::submodule(prompt.repo_id, SubmodulePopoverKind::TrustConfirm),
                self.last_mouse_pos,
                window,
                cx,
            );
        }

        if let Some((repo_id, operation_id)) = self.pending_hook_activity_open.take() {
            let operation = self
                .state
                .repos
                .iter()
                .find(|repo| repo.id == repo_id)
                .and_then(|repo| {
                    repo.feedback
                        .hook_activity
                        .iter()
                        .find(|operation| operation.id == operation_id)
                })
                .filter(|operation| operation.is_reportable())
                .cloned();

            if operation.is_none() {
                self.set_hook_activity_dialog_repo(None, cx);
            } else if self.hook_activity_workflow_is_open(cx) {
                // A manual open won the race with the queued automatic open.
            } else if self.hook_activity_auto_open_blocked(cx) {
                self.minimize_hook_activity_chains([(repo_id, operation_id)], cx);
                if let Some(finished) = operation.filter(|operation| !operation.status.is_active())
                {
                    let (kind, message) = super::state_apply::hook_completion_notice(&finished);
                    self.toast_host.update(cx, |host, cx| {
                        host.push_hook_activity_toast(kind, message, repo_id, operation_id, cx);
                    });
                }
            } else {
                self.open_popover_centered(
                    PopoverKind::HookActivity {
                        repo_id,
                        operation_id: Some(operation_id),
                    },
                    window,
                    cx,
                );
            }
        }

        // A child can open a dialog directly through the popover host. Retract
        // background cards here too, including any timer armed before it opened.
        if self.background_hovers_blocked(cx) {
            self.dismiss_commit_message_hover(cx);
            if !self.history_refs_hover_host.read(cx).is_item_menu_open() {
                self.close_history_refs_hover(cx);
            }
            if self.command_palette_open || self.reveal_commit_open || self.document_picker_open(cx)
            {
                self.tooltip_host.update(cx, |host, cx| {
                    host.clear_tooltip(cx);
                });
            }
        }

        let decorations = window.window_decorations();
        self.sync_frame_decorations(decorations, cx);
        let (tiling, client_inset) = match decorations {
            Decorations::Client { tiling } => (
                Some(tiling),
                crate::kit::window_chrome::client_side_decoration_inset(self.ui_scale_percent),
            ),
            Decorations::Server => (None, px(0.0)),
        };
        window.set_client_inset(client_inset);

        let cursor = self
            .hover_resize_edge
            .map(cursor_style_for_resize_edge)
            .unwrap_or(CursorStyle::Arrow);

        let center_content = gate_content.unwrap_or_else(|| self.center_content(window, cx));
        let mut body = div()
            .flex()
            .flex_col()
            .size_full()
            .text_size(theme.ui_text(16.0))
            .text_color(theme.colors.foreground.primary)
            // Any click anywhere hides visible tooltips (both gpui-managed
            // bubbles and the canvas-driven TooltipHost overlay).
            .capture_any_mouse_down(cx.listener(|this, _e: &MouseDownEvent, _window, cx| {
                super::review_navigation::cancel_focus(cx);
                tooltip::dismiss_tooltips_on_mouse_down(cx);
                this.tooltip_host.update(cx, |host, cx| {
                    host.clear_tooltip(cx);
                });
                this.commit_message_hover_host
                    .update(cx, |host, cx| host.dismiss(cx));
            }));

        // Even with a native caption the main bar owns the repository tabs,
        // workspace picker and application menu.
        body = body.child(stable_cached_fixed_height_view(
            self.title_bar.clone(),
            crate::kit::window_chrome::TITLE_BAR_HEIGHT,
        ));

        body = body.child(center_content);

        if cx
            .try_read_global::<gitcomet_extension_api::host::RecoveredExit>()
            .is_some_and(|exit| exit.0.acknowledged())
        {
            self.startup_crash_report = None;
        }
        if let Some(report) = self.startup_crash_report.clone()
            && self.view_mode == GitCometViewMode::Normal
        {
            let summary = report.summary.clone();

            // A native review action takes precedence over the issue tracker.
            let report_button = self.can_report_startup_crash(cx).then(|| {
                components::Button::new("startup_crash_report_open", "Report Issue")
                    .style(components::ButtonStyle::Filled)
                    .on_click(theme, cx, |this, _e, _w, cx| {
                        this.report_startup_crash_report(cx);
                    })
            });

            let ignore_button = components::Button::new("startup_crash_report_ignore", "Dismiss")
                .style(components::ButtonStyle::Outlined)
                .on_click(theme, cx, |this, _e, _w, cx| {
                    this.ignore_startup_crash_report(cx);
                });

            body = body.child(
                div()
                    .id("startup_crash_report")
                    .debug_selector(|| "startup_crash_report".to_string())
                    .relative()
                    .px_2()
                    .py_1()
                    // Light's `status.*.background` is a saturated cream that
                    // reads as a coloured card rather than a notification. The
                    // status colour stays in the border; the panel is neutral,
                    // like the toasts and the progress shell.
                    .bg(if theme.is_dark {
                        with_alpha(theme.colors.status.warning.foreground, 0.13)
                    } else {
                        theme.colors.surface.raised
                    })
                    .border_1()
                    .border_color(if theme.is_dark {
                        with_alpha(theme.colors.status.warning.foreground, 0.30)
                    } else {
                        theme.colors.status.warning.border
                    })
                    .rounded(px(theme.radii.panel))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(theme.ui_text(14.0))
                                    .font_weight(FontWeight::BOLD)
                                    .child("Previous session report"),
                            )
                            .child(
                                div()
                                    .text_size(theme.ui_text(14.0))
                                    .text_color(theme.colors.foreground.secondary)
                                    .child(format!(
                                        "Would you like to contribute by reporting the issue to the {} developers?",
                                        crate::view::product_name()
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(theme.ui_text(12.0))
                                    .text_color(theme.colors.foreground.secondary)
                                    .child(summary),
                            )
                            .child(
                                div()
                                    .pt_1()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .children(report_button)
                                    .child(ignore_button),
                            ),
                    ),
            );
        }

        if let Some(prompt) = self.state.auth_prompt.clone() {
            let prompt_key = prompt.generation;
            let is_new_prompt = self.auth_prompt_key != Some(prompt_key);
            if is_new_prompt {
                self.auth_prompt_key = Some(prompt_key);
                self.auth_prompt_username_input
                    .update(cx, |input, cx| input.set_text("", cx));
                self.auth_prompt_secret_input
                    .update(cx, |input, cx| input.set_text("", cx));
            }

            let is_validating = prompt.status == AuthPromptStatus::Validating
                || self.auth_prompt_submitted_generation == Some(prompt.generation);
            let lock = is_validating.then_some("Wait for authentication to finish.");
            self.auth_prompt_username_input
                .update(cx, |input, cx| input.set_edit_disabled_reason(lock, cx));
            let is_host_verification = prompt.kind == AuthPromptKind::HostVerification;
            self.auth_prompt_secret_input.update(cx, |input, cx| {
                input.set_masked(!is_host_verification, cx);
                input.set_edit_disabled_reason(lock, cx);
            });
            if is_new_prompt && !is_validating {
                let first_input = match prompt.kind {
                    AuthPromptKind::UsernamePassword => {
                        Some(self.auth_prompt_username_input.clone())
                    }
                    AuthPromptKind::Passphrase => Some(self.auth_prompt_secret_input.clone()),
                    AuthPromptKind::HostVerification => None,
                };
                if let Some(input) = first_input {
                    self.focus_new_auth_prompt(&input, window, cx);
                }
            }

            let requires_username = prompt.kind == AuthPromptKind::UsernamePassword;
            let is_pin = prompt
                .challenge
                .as_ref()
                .is_some_and(|challenge| challenge.is_pin());
            let title = match prompt.kind {
                AuthPromptKind::UsernamePassword => "Repository authentication required",
                AuthPromptKind::Passphrase if is_pin => "Security key PIN required",
                AuthPromptKind::Passphrase => "Passphrase required",
                AuthPromptKind::HostVerification => "Host authenticity confirmation required",
            };
            let subtitle = if is_validating {
                "Checking authentication…"
            } else {
                match prompt.kind {
                    AuthPromptKind::UsernamePassword => {
                        "Enter username and password, then confirm to continue."
                    }
                    AuthPromptKind::Passphrase if is_pin => {
                        "Enter your security key's PIN, then confirm to continue."
                    }
                    AuthPromptKind::Passphrase => {
                        "Enter your key passphrase, then confirm to continue."
                    }
                    AuthPromptKind::HostVerification => {
                        "Enter `yes` to trust this host key, or paste the shown fingerprint."
                    }
                }
            };

            let inline_error =
                self.auth_prompt_input_error
                    .clone()
                    .or_else(|| match &prompt.status {
                        AuthPromptStatus::Rejected { message } => Some(message.clone()),
                        AuthPromptStatus::AwaitingInput | AuthPromptStatus::Validating => None,
                    });
            let details = prompt
                .output
                .clone()
                .or_else(|| {
                    prompt
                        .challenge
                        .as_ref()
                        .map(|challenge| challenge.prompt.clone())
                })
                .unwrap_or_default();

            let confirm_button = components::Button::new(
                "auth_prompt_confirm",
                if is_validating {
                    "Checking…"
                } else {
                    "Confirm"
                },
            )
            .style(components::ButtonStyle::Filled)
            .disabled_reason(lock)
            .on_click(theme, cx, move |this, _e, _w, cx| {
                this.try_auth_prompt_submit(cx);
            })
            .debug_selector(|| "auth_prompt_confirm".to_string());

            let cancel_button = components::Button::new("auth_prompt_cancel", "Cancel")
                .style(components::ButtonStyle::Outlined)
                .on_click(theme, cx, |this, _e, _w, cx| {
                    this.cancel_auth_prompt(cx);
                });

            let prompt_form = prompt_banner_form(theme, title, subtitle)
                .tab_scope(&self.auth_prompt_tab_scope)
                .when(requires_username, |this| {
                    this.child(self.auth_prompt_username_input.clone())
                })
                .child(self.auth_prompt_secret_input.clone())
                .when(is_host_verification, |this| {
                    this.child(
                        div()
                            .text_size(theme.ui_text(12.0))
                            .text_color(theme.colors.foreground.secondary)
                            .child("Use Cancel if you do not trust this host."),
                    )
                })
                .when_some(inline_error, |this, error| {
                    this.child(
                        div()
                            .id("auth_prompt_error")
                            .debug_selector(|| "auth_prompt_error".to_string())
                            .text_size(theme.ui_text(12.0))
                            .text_color(theme.colors.status.danger.foreground)
                            .child(error),
                    )
                })
                .when(!details.trim().is_empty(), |this| {
                    this.child(prompt_banner_details(
                        theme,
                        ui_scale_percent,
                        "auth_prompt_details_scroll",
                        details,
                    ))
                })
                .child(
                    div()
                        .pt_1()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(confirm_button)
                        .child(cancel_button),
                );

            body = body.child(prompt_banner(theme, prompt_form));
        } else {
            self.auth_prompt_key = None;
            self.restore_focus_after_auth_prompt(window, cx);
        }

        if let Some(banner) = self.annex_remote_check_banner(theme, cx) {
            body = body.child(banner);
        }

        let mut root = div()
            .size_full()
            .cursor(cursor)
            .font(crate::font_preferences::current_ui_font(cx))
            .text_color(theme.colors.foreground.primary);
        root = root.relative();
        root = root.on_drop(
            cx.listener(|this, paths: &gpui::ExternalPaths, window, cx| {
                if let Some(transfer) = window.take_file_drop() {
                    transfer
                        .completion
                        .complete(Some(gpui::FileTransferOperation::Copy));
                }
                this.open_document_paths(paths.paths().to_vec(), cx);
                cx.stop_propagation();
            }),
        );
        root = root.on_drop(cx.listener(|this, drag: &panes::ExplorerDrag, window, cx| {
            if let Some(transfer) = window.take_file_drop() {
                transfer
                    .completion
                    .complete(Some(gpui::FileTransferOperation::Copy));
            }
            this.open_document_paths(drag.paths.to_vec(), cx);
            cx.stop_propagation();
        }));
        if external_repo_drop_enabled {
            root = root.on_drag_move(cx.listener(
                |this, event: &gpui::DragMoveEvent<gpui::ExternalPaths>, _window, cx| {
                    this.begin_external_drag_classification(event.drag(cx).clone(), false, cx);
                },
            ));
        }
        root = root
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if this.view_mode != GitCometViewMode::FocusedDiff
                    || event.keystroke.modifiers != gpui::Modifiers::default()
                    || !matches!(event.keystroke.key.as_str(), "escape" | "q")
                    || window.context_stack().iter().any(|context| {
                        context.contains("TextInput")
                            || context.contains("ContextMenu")
                            || context.contains("PopoverPrompt")
                    })
                {
                    return;
                }
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        crate::app::close_window_or_warn(window, cx)
                    });
                });
                cx.stop_propagation();
            }))
            .on_action(cx.listener(
                |this, action: &super::command_shortcuts::RunBuiltinCommand, window, cx| {
                    this.run_builtin_shortcut(&action.id, window, cx);
                    cx.stop_propagation();
                },
            ))
            .on_action(cx.listener(
                |this, action: &super::extension_host::RunExtensionCommand, _window, cx| {
                    this.run_extension_command(&action.id, cx);
                    cx.stop_propagation();
                },
            ))
            .on_action(cx.listener(|this, _: &ToggleCommandPalette, window, cx| {
                if !command_palette_available(this.view_mode) {
                    cx.stop_propagation();
                    return;
                }
                this.toggle_command_palette(window, cx);
                cx.stop_propagation();
            }))
            .on_action(
                cx.listener(|this, _: &crate::app::OpenWorkspace, window, cx| {
                    // Claimed either way so the app-level handler cannot toggle
                    // the chooser a second time.
                    this.toggle_workspace_picker(window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleRevealCommit, window, cx| {
                // The availability gate lives in `toggle_reveal_commit`, which
                // the app-level handler reaches too. Claiming the action either
                // way keeps the chord from falling through to that handler and
                // toggling the dialog a second time.
                this.toggle_reveal_commit(window, cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &LocateFileInExplorer, _window, cx| {
                if !this.shell_action_allowed(super::shell_policy::ShellAction::Repository) {
                    cx.stop_propagation();
                    return;
                }
                this.locate_open_file_in_explorer(cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &OpenRemoteInBrowser, window, cx| {
                if !this.shell_action_allowed(super::shell_policy::ShellAction::Repository) {
                    cx.stop_propagation();
                    return;
                }
                this.open_remote_in_browser(window, cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &CommandPaletteDismiss, window, cx| {
                if this.command_palette_open {
                    this.close_command_palette(window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &TextInputCommitSubmit, window, cx| {
                if !this.shell_action_allowed(super::shell_policy::ShellAction::Repository) {
                    cx.stop_propagation();
                    return;
                }
                let handled = this.details_pane.update(cx, |pane, cx| {
                    pane.handle_commit_submit_shortcut(false, window, cx)
                });
                if handled {
                    cx.stop_propagation();
                }
            }))
            .on_action(
                cx.listener(|this, _: &TextInputCommitAndPushSubmit, window, cx| {
                    if !this.shell_action_allowed(super::shell_policy::ShellAction::Repository) {
                        cx.stop_propagation();
                        return;
                    }
                    let handled = this.details_pane.update(cx, |pane, cx| {
                        pane.handle_commit_submit_shortcut(true, window, cx)
                    });
                    if handled {
                        cx.stop_propagation();
                    }
                }),
            );

        root = with_diff_actions(root, &cx.weak_entity());

        root = root.on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
            this.last_mouse_pos = e.position;
            this.history_refs_hover_host
                .update(cx, |host, cx| host.on_mouse_moved(e.position, cx));
            this.commit_message_hover_host
                .update(cx, |host, cx| host.on_mouse_moved(e.position, cx));
            this.tooltip_host
                .update(cx, |tooltip, cx| tooltip.on_mouse_moved(e.position, cx));

            let Decorations::Client { tiling } = window.window_decorations() else {
                if this.hover_resize_edge.is_some() {
                    this.hover_resize_edge = None;
                    cx.notify();
                }
                return;
            };

            let size = window.viewport_size();
            let next = resize_edge(
                e.position,
                crate::kit::window_chrome::client_side_decoration_inset(this.ui_scale_percent),
                size,
                tiling,
            );
            if next != this.hover_resize_edge {
                this.hover_resize_edge = next;
                cx.notify();
            }
        }));
        root = Self::with_mouse_navigation(root, cx.weak_entity());
        if tiling.is_some() {
            root = root.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    let Decorations::Client { tiling } = window.window_decorations() else {
                        return;
                    };

                    let size = window.viewport_size();
                    let edge = resize_edge(
                        e.position,
                        crate::kit::window_chrome::client_side_decoration_inset(
                            this.ui_scale_percent,
                        ),
                        size,
                        tiling,
                    );
                    let Some(edge) = edge else {
                        return;
                    };

                    cx.stop_propagation();
                    crate::kit::window_chrome::begin_window_resize(window, edge);
                }),
            );
        } else if self.hover_resize_edge.is_some() {
            self.hover_resize_edge = None;
        }

        let framed_content = div().relative().size_full().child(body);

        let frame_overlay = self.frame_overlay(cx);

        root = root.child(crate::kit::window_chrome::window_frame(
            theme,
            decorations,
            framed_content.into_any_element(),
            Some(frame_overlay.into_any_element()),
            self.ui_scale_percent,
        ));
        // Painted last, so viewports with their own Ctrl/Cmd+scroll zoom
        // capture the wheel first.
        root = root.child(UiScaleScrollCapture { view: cx.entity() });

        if crate::startup_probe::is_enabled()
            && self.is_home_screen_active()
            && self.state.git_runtime.is_available()
            && !crate::startup_probe::home_ready_recorded()
        {
            root = root.on_children_prepainted(move |_, window, _| {
                window.on_next_frame(move |_, cx| {
                    crate::startup_probe::mark_home_ready();
                    if crate::startup_probe::should_exit_after_first_interactive() {
                        crate::app::mark_clean_shutdown_requested(cx);
                        cx.quit();
                    }
                });
            });
        }

        root
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PaneDivider {
    Menu(SidePane),
    Panel(super::side_panels::PanelId),
}

impl GitCometView {
    fn frame_overlay(&self, cx: &gpui::App) -> gpui::Div {
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(stable_overlay_view(self.history_refs_hover_host.clone()))
            .child(stable_overlay_view(self.commit_message_hover_host.clone()))
            .child(self.command_palette.clone())
            .child(self.document_picker.clone())
            .child(stable_overlay_view(self.reveal_commit_dialog.clone()))
            .children(self.popover_and_toast_layers(cx))
            .child(stable_overlay_view(self.tooltip_host.clone()))
    }

    pub(super) fn with_mouse_navigation<E: gpui::InteractiveElement>(
        element: E,
        root: WeakEntity<Self>,
    ) -> E {
        element.on_any_mouse_down(move |event, _, cx| {
            let _ = root.update(cx, |this, cx| {
                this.dismiss_history_refs_menus(cx);
                if let MouseButton::Navigate(direction) = event.button {
                    cx.stop_propagation();
                    this.dispatch_global_nav(direction == gpui::NavigationDirection::Forward, cx);
                }
            });
        })
    }

    pub(super) fn pane_resize_handle(
        &self,
        id: &'static str,
        handle: SidePane,
        cx: &gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let collapsed = match handle {
            SidePane::Sidebar => self.sidebar_collapsed,
            SidePane::Details => self.details_collapsed,
        };
        if collapsed {
            return div().id(id).w(px(0.0)).h_full();
        }
        let dragging = self.pane_resize.is_some_and(|state| state.handle == handle);
        self.vertical_divider(
            id.into(),
            PaneDivider::Menu(handle),
            self.pane_resize_handle_width(),
            dragging,
            handle == SidePane::Details,
            cx,
        )
    }

    pub(super) fn side_panel_divider(
        &self,
        id: super::side_panels::PanelId,
        feature: &str,
        width: Pixels,
        dragging: bool,
        idle_line: bool,
        cx: &gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let name = format!("side_panel_divider_{feature}").into();
        self.vertical_divider(name, PaneDivider::Panel(id), width, dragging, idle_line, cx)
    }

    fn vertical_divider(
        &self,
        id: SharedString,
        handle: PaneDivider,
        width: Pixels,
        dragging: bool,
        idle_line: bool,
        cx: &gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let selector = id.clone();
        div()
            .id(id.clone())
            .debug_selector(move || selector.to_string())
            .group(id.clone())
            .w(width)
            .h_full()
            .flex_none()
            .cursor(CursorStyle::ResizeLeftRight)
            .child(components::resize_grip(
                self.theme,
                self.ui_scale(),
                id,
                components::ResizeGripAxis::Vertical,
                dragging,
                idle_line.then_some(self.theme.colors.stroke.default),
            ))
            .on_resize_drag(handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                    cx.stop_propagation();
                    crate::press_gesture::claim_press(cx);
                    crate::text_selection_owner::preserve(cx);
                    match handle {
                        PaneDivider::Panel(id) => this
                            .repositories
                            .side_panels
                            .update(cx, |panels, _| panels.start_resize(id, e.position.x)),
                        PaneDivider::Menu(menu) => this.start_menu_resize(menu, e.position.x, cx),
                    }
                    cx.notify();
                }),
            )
            .on_drag_move(
                cx.listener(move |this, e: &gpui::DragMoveEvent<PaneDivider>, _w, cx| {
                    if *e.drag(cx) != handle {
                        return;
                    }
                    let x = e.event.position.x;
                    let changed = match handle {
                        PaneDivider::Panel(id) => this
                            .repositories
                            .side_panels
                            .update(cx, |panels, _| panels.drag(id, x)),
                        PaneDivider::Menu(menu) => this.drag_menu(menu, x),
                    };
                    if changed {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.end_pane_resize(handle, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.end_pane_resize(handle, cx)),
            )
    }

    fn end_pane_resize(&mut self, handle: PaneDivider, cx: &mut gpui::Context<Self>) {
        let finished = match handle {
            PaneDivider::Panel(id) => self
                .repositories
                .side_panels
                .update(cx, |panels, _| panels.finish_resize(id)),
            PaneDivider::Menu(menu) => self
                .pane_resize
                .take_if(|state| state.handle == menu)
                .is_some(),
        };
        if finished {
            self.schedule_layout_persist(cx);
            cx.notify();
        }
    }

    fn start_menu_resize(&mut self, handle: SidePane, x: Pixels, cx: &App) {
        // A drag cancels any running collapse animation.
        let committed = match handle {
            SidePane::Sidebar => self.sidebar_width,
            SidePane::Details => self.details_width,
        };
        let (width, anim_seq, animating) = self.side_pane_width_anim(handle);
        *anim_seq = anim_seq.wrapping_add(1);
        *animating = false;
        *width = committed;
        let minimum = match handle {
            SidePane::Sidebar => self.sidebar_min_width(),
            SidePane::Details => self.details_min_width(),
        };
        let mut state = PaneResizeState::new(
            handle,
            x,
            self.sidebar_width,
            self.details_width,
            self.last_window_size.width,
            self.sidebar_collapsed,
            self.details_collapsed,
        )
        .with_minimums(minimum, self.main_min_width(), self.pane_collapsed_width());
        if let Some(room) = self.panel_owner().and_then(|owner| {
            self.repositories
                .side_panels
                .read(cx)
                .menu_resize_room(owner)
        }) {
            state.max_width = state.max_width.min(committed + room);
        }
        self.pane_resize = Some(state);
    }

    fn drag_menu(&mut self, menu: SidePane, x: Pixels) -> bool {
        let Some(state) = self.pane_resize.filter(|state| state.handle == menu) else {
            return false;
        };
        let width = next_pane_resize_drag_width(
            &state,
            x,
            self.last_window_size.width,
            self.sidebar_collapsed,
            self.details_collapsed,
        );
        match menu {
            SidePane::Sidebar
                if self.sidebar_width != width || self.sidebar_render_width != width =>
            {
                self.set_sidebar_width_from_pixels(width);
                self.sidebar_render_width = width;
            }
            SidePane::Details
                if self.details_width != width || self.details_render_width != width =>
            {
                self.set_details_width_from_pixels(width);
                self.details_render_width = width;
            }
            _ => return false,
        }
        true
    }
}

/// The frame the passphrase, host-key and special-remote prompts share.
fn prompt_banner(theme: AppTheme, form: gpui::Div) -> gpui::Div {
    let (background, border) = GitCometView::auth_prompt_banner_colors(theme);
    div()
        .relative()
        .px_2()
        .py_1()
        .bg(background)
        .border_1()
        .border_color(border)
        .rounded(px(theme.radii.panel))
        .child(form)
}

/// A prompt's title and the line under it.
fn prompt_banner_form(
    theme: AppTheme,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_size(theme.ui_text(14.0))
                .font_weight(FontWeight::BOLD)
                .child(title.into()),
        )
        .child(
            div()
                .text_size(theme.ui_text(14.0))
                .text_color(theme.colors.foreground.secondary)
                .child(subtitle.into()),
        )
}

/// Longer prompt text, scrolled within a few lines.
fn prompt_banner_details(
    theme: AppTheme,
    ui_scale_percent: u32,
    id: &'static str,
    text: impl Into<SharedString>,
) -> impl IntoElement {
    restrict_scroll_to_vertical_axis(
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .max_h(ui_scale::scaler(ui_scale_percent)(96.0))
            .overflow_y_scroll(),
    )
    .child(
        div()
            .text_size(theme.ui_text(12.0))
            .text_color(theme.colors.foreground.secondary)
            .child(text.into()),
    )
}

impl GitCometView {
    /// Asks the user to confirm the location of a special remote someone else
    /// configured, which git-annex will not use until then.
    fn annex_remote_check_banner(
        &mut self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Div> {
        let ui_scale_percent = self.ui_scale_percent;
        let repo = self.active_repo()?;
        let repo_id = repo.id;
        let Loadable::Ready(support) = &repo.large_file_support else {
            return None;
        };
        let check = support
            .annex
            .unverified_remotes
            .iter()
            .find(|check| {
                !self.annex_remote_later.contains(&(
                    repo_id,
                    check.name.clone(),
                    check.configuration.clone(),
                ))
            })?
            .clone();
        let name = check.name.clone();
        if self.annex_remote_rejected.as_ref() == Some(&(repo_id, name.clone())) {
            let remove = components::Button::new(
                "annex_remote_check_remove",
                "Remove remote and its settings",
            )
            .style(components::ButtonStyle::Danger)
            .on_click(theme, cx, move |this, _e, _w, cx| {
                this.annex_remote_rejected = None;
                this.store.dispatch(Msg::RemoveRemote {
                    repo_id,
                    name: name.clone(),
                });
                cx.notify();
            });
            let back = components::Button::new("annex_remote_check_back", "Back")
                .style(components::ButtonStyle::Outlined)
                .on_click(theme, cx, |this, _e, _w, cx| {
                    this.annex_remote_rejected = None;
                    cx.notify();
                });
            let form = prompt_banner_form(
                theme,
                format!("Remove special remote \u{201c}{}\u{201d}?", check.name),
                "If you do not recognise its location, someone else may have set it up. \
                 Git pushes to every remote stay blocked while it exists.",
            )
            .child(prompt_banner_details(
                theme,
                ui_scale_percent,
                "annex_remote_check_details",
                "No annexed files have moved to or from it. Branches fetched from it, \
                 the git-annex branch among them, may need cleaning up.",
            ))
            .child(
                div()
                    .pt_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(remove)
                    .child(back),
            );
            return Some(prompt_banner(theme, form));
        }
        let confirm = components::Button::new("annex_remote_check_confirm", "Confirm location")
            .style(components::ButtonStyle::Filled)
            .on_click(theme, cx, {
                let check = check.clone();
                move |this, _e, _w, cx| {
                    this.store.dispatch(Msg::RunLargeFileCommand {
                        repo_id,
                        command: gitcomet_core::large_files::LargeFileCommand::AnnexVerifyRemote {
                            name: check.name.clone(),
                            id: check.id.clone(),
                        },
                    });
                    cx.notify();
                }
            });
        let not_mine = components::Button::new("annex_remote_check_not_mine", "Not my location")
            .style(components::ButtonStyle::Outlined)
            .on_click(theme, cx, {
                let name = name.clone();
                move |this, _e, _w, cx| {
                    this.annex_remote_rejected = Some((repo_id, name.clone()));
                    cx.notify();
                }
            });
        let later = components::Button::new("annex_remote_check_later", "Later")
            .style(components::ButtonStyle::Outlined)
            .on_click(theme, cx, {
                let check = check.clone();
                move |this, _e, _w, cx| {
                    this.annex_remote_later.insert((
                        repo_id,
                        check.name.clone(),
                        check.configuration.clone(),
                    ));
                    cx.notify();
                }
            });
        let configuration = if check.configuration.is_empty() {
            "git-annex shows no settings for this remote.".to_string()
        } else {
            check.configuration.clone()
        };
        let form = prompt_banner_form(
            theme,
            format!("Confirm where \u{201c}{}\u{201d} stores files", check.name),
            "Someone else configured this special remote. git-annex sends no annexed files to it, \
             and git pushes to every remote wait, until you confirm its location.",
        )
        .child(prompt_banner_details(
            theme,
            ui_scale_percent,
            "annex_remote_check_details",
            configuration,
        ))
        .child(
            div()
                .pt_1()
                .flex()
                .items_center()
                .gap_1()
                .child(confirm)
                .child(not_mine)
                .child(later),
        );
        Some(prompt_banner(theme, form))
    }
}

/// The diff's key actions, on the root of every window that can show this
/// window's diff: the main window and the diff's own.
pub(super) fn with_diff_actions<E: gpui::InteractiveElement>(
    element: E,
    root: &WeakEntity<GitCometView>,
) -> E {
    fn listener<A: gpui::Action>(
        root: &WeakEntity<GitCometView>,
        handle: impl Fn(&mut GitCometView, &mut Window, &mut gpui::Context<GitCometView>) + 'static,
    ) -> impl Fn(&A, &mut Window, &mut App) + 'static {
        let root = root.clone();
        move |_, window, cx| {
            let _ = root.update(cx, |this, cx| {
                handle(this, window, cx);
                cx.stop_propagation();
            });
        }
    }
    fn adjacent_file(
        this: &mut GitCometView,
        direction: i8,
        from_text_input: bool,
        window: &Window,
        cx: &mut gpui::Context<GitCometView>,
    ) {
        if !this.shell_action_allowed(super::shell_policy::ShellAction::Repository)
            || !show_diff_file_navigation(this.view_mode)
        {
            return;
        }
        if from_text_input {
            this.defer_text_input_adjacent_diff_file_navigation(
                direction,
                window.window_handle(),
                cx,
            );
        } else {
            this.defer_adjacent_diff_file_navigation(direction, window.window_handle(), cx);
        }
    }
    fn search_match(
        this: &mut GitCometView,
        forward: bool,
        pressed_in: NavKeyFocus,
        window: &mut Window,
        cx: &mut gpui::Context<GitCometView>,
    ) {
        if !this.step_focused_pane_search(forward, window, cx) {
            this.defer_search_match_navigation(forward, pressed_in, window, cx);
        }
    }
    let search_root = root.clone();
    element
        .on_action(listener::<FocusNextReviewPane>(root, |this, window, cx| {
            this.defer_review_cycle(false, window.window_handle(), cx)
        }))
        .on_action(listener::<FocusPreviousReviewPane>(
            root,
            |this, window, cx| this.defer_review_cycle(true, window.window_handle(), cx),
        ))
        .on_action(move |_: &OpenActiveViewSearch, window, cx| {
            let _ = search_root.update(cx, |this, cx| {
                if !this.shell_action_allowed(super::shell_policy::ShellAction::Repository) {
                    cx.stop_propagation();
                    return;
                }
                let handled = if this.sidebar_pane.read(cx).contains_focus(window, cx) {
                    this.sidebar_pane
                        .update(cx, |pane, cx| pane.open_search(window, cx))
                } else if this.details_pane.read(cx).contains_focus(window, cx) {
                    this.details_pane
                        .update(cx, |pane, cx| pane.open_review_search(window, cx))
                } else {
                    false
                } || this.open_main_slot_search(window, cx);
                if handled {
                    cx.stop_propagation();
                }
            });
        })
        .on_action(listener::<TextInputDiffPrevFile>(
            root,
            |this, window, cx| adjacent_file(this, -1, true, window, cx),
        ))
        .on_action(listener::<TextInputDiffNextFile>(
            root,
            |this, window, cx| adjacent_file(this, 1, true, window, cx),
        ))
        .on_action(listener::<DiffPrevFile>(root, |this, window, cx| {
            adjacent_file(this, -1, false, window, cx)
        }))
        .on_action(listener::<DiffNextFile>(root, |this, window, cx| {
            adjacent_file(this, 1, false, window, cx)
        }))
        .on_action(listener::<TextInputDiffPrevSearchMatchOrChange>(
            root,
            |this, window, cx| search_match(this, false, NavKeyFocus::TextInput, window, cx),
        ))
        .on_action(listener::<TextInputDiffNextSearchMatchOrChange>(
            root,
            |this, window, cx| search_match(this, true, NavKeyFocus::TextInput, window, cx),
        ))
        .on_action(listener::<DiffPrevSearchMatchOrChange>(
            root,
            |this, window, cx| search_match(this, false, NavKeyFocus::Elsewhere, window, cx),
        ))
        .on_action(listener::<DiffNextSearchMatchOrChange>(
            root,
            |this, window, cx| search_match(this, true, NavKeyFocus::Elsewhere, window, cx),
        ))
        .on_action(listener::<DiffPrevChange>(root, |this, window, cx| {
            this.defer_diff_change_navigation(true, window.window_handle(), cx)
        }))
        .on_action(listener::<DiffNextChange>(root, |this, window, cx| {
            this.defer_diff_change_navigation(false, window.window_handle(), cx)
        }))
        .on_action(listener::<TextInputDiffPrevChange>(
            root,
            |this, window, cx| {
                this.defer_diff_pane_action(window.window_handle(), cx, |pane, _window, cx| {
                    pane.navigate_prev_diff_change(cx)
                })
            },
        ))
        .on_action(listener::<TextInputDiffNextChange>(
            root,
            |this, window, cx| {
                this.defer_diff_pane_action(window.window_handle(), cx, |pane, _window, cx| {
                    pane.navigate_next_diff_change(cx)
                })
            },
        ))
}
