use super::gitcomet_view::NavKeyFocus;
use super::*;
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
        if self.popover_host.read(cx).paints_above_toasts() {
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
        self.open_pending_prompts(window, cx);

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
        // Questions for the user wait in the toast stack until answered.
        self.sync_prompt_toasts(window, cx);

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
            .map(|root| self.register_dock_actions(root, cx))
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
                    // Double-click puts the dock back to its default width.
                    if e.click_count == 2
                        && let PaneDivider::Menu(menu) = handle
                    {
                        let side = match menu {
                            SidePane::Sidebar => super::dock::DockSide::Left,
                            SidePane::Details => super::dock::DockSide::Right,
                        };
                        this.run_dock_command(
                            super::dock::DockCommand::ResetDockSize(side),
                            None,
                            cx,
                        );
                        return;
                    }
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

impl GitCometView {
    /// Opens the prompts queued for this render. A close confirmation is
    /// modal: while one is open or queued, every other prompt stays queued and
    /// opens on the render after it closes.
    fn open_pending_prompts(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.open_pending_close_confirmations(window, cx);
        if self.close_confirmation_open_or_queued(cx) {
            return;
        }
        // Opening a second prompt dismisses the first as if the user
        // cancelled it. PopoverClosed schedules a render for the next one.
        if !self.popover_host.read(cx).has_open_popover() {
            self.open_next_repository_prompt(window, cx);
        }
        self.open_pending_hook_activity(window, cx);
    }

    fn open_next_repository_prompt(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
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
        } else if let Some(repo_id) = self.pending_pull_reconcile_prompt.take()
            && self.active_repo_id() == Some(repo_id)
        {
            self.open_popover_at(
                PopoverKind::PullReconcilePrompt { repo_id },
                self.last_mouse_pos,
                window,
                cx,
            );
        } else {
            self.open_pending_submodule_prompts(window, cx);
        }
    }

    fn open_pending_close_confirmations(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.close_confirmation_open_or_queued(cx) {
            return;
        }
        // These dialogs manage their own keyboard focus outside the host.
        if self.command_palette_open {
            self.close_command_palette(window, cx);
        }
        if self.reveal_commit_open {
            self.close_reveal_commit(window, cx);
        }
        if self.document_picker_open(cx) {
            self.document_picker
                .update(cx, |picker, cx| picker.close(window, cx));
        }
        self.open_pending_close_deletes(window, cx);
        if let Some(prompt) = self.pending_unsaved_file_edits_prompt.take() {
            self.open_popover_centered(PopoverKind::UnsavedFileEditsConfirm(prompt), window, cx);
        }
        if let Some(prompt) = self.pending_close_guard_prompt.take() {
            self.open_popover_centered(PopoverKind::CloseGuardConfirm(prompt), window, cx);
        }
        if let Some(prompt) = self.pending_terminal_shutdown_prompt.take() {
            self.open_popover_centered(PopoverKind::TerminalShutdownConfirm(prompt), window, cx);
        }
    }

    fn open_pending_hook_activity(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let Some((repo_id, operation_id)) = self.pending_hook_activity_open.take() else {
            return;
        };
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
            if let Some(finished) = operation.filter(|operation| !operation.status.is_active()) {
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

    /// Opens the submodule prompts the state queued for this render.
    fn open_pending_submodule_prompts(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // The push that stopped ran in the background, so nothing on screen
        // anchors this prompt.
        if self
            .pending_submodule_prompts
            .unpushed
            .as_ref()
            .is_some_and(|prompt| self.active_repo_id() == Some(prompt.repo_id))
            && let Some(prompt) = self.pending_submodule_prompts.unpushed.take()
        {
            self.open_popover_centered(PopoverKind::UnpushedSubmodulesConfirm(prompt), window, cx);
            return;
        }
        // The submodule push ran in the background, too.
        if self
            .pending_submodule_prompts
            .linked_push
            .as_ref()
            .is_some_and(|prompt| self.active_repo_id() == Some(prompt.child))
            && let Some(prompt) = self.pending_submodule_prompts.linked_push.take()
        {
            self.open_popover_centered(PopoverKind::LinkedPushConfirm(prompt), window, cx);
            return;
        }
        if self
            .pending_submodule_prompts
            .checkout
            .as_ref()
            .is_some_and(|prompt| self.active_repo_id() == Some(prompt.repo_id))
            && let Some(prompt) = self.pending_submodule_prompts.checkout.take()
        {
            self.open_popover_centered(PopoverKind::SubmoduleCheckoutConfirm(prompt), window, cx);
            return;
        }

        // A trust check just started: open the trust popover immediately in its
        // pending/spinner state so there is no dead gap while the background
        // check runs. It fills in with the real sources (or is closed on a
        // silent proceed) when the check resolves — see `apply_state_snapshot`.
        if let Some(check) = self.pending_submodule_prompts.trust_check.take()
            && self.active_repo_id() == Some(check.repo_id)
        {
            self.open_popover_at(
                PopoverKind::submodule(check.repo_id, SubmodulePopoverKind::TrustConfirm),
                self.last_mouse_pos,
                window,
                cx,
            );
        } else if let Some(prompt) = self.pending_submodule_prompts.trust.take()
            && self.active_repo_id() == Some(prompt.repo_id)
        {
            self.open_popover_at(
                PopoverKind::submodule(prompt.repo_id, SubmodulePopoverKind::TrustConfirm),
                self.last_mouse_pos,
                window,
                cx,
            );
        }
    }
}
