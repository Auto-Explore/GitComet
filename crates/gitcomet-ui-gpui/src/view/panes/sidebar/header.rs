use super::*;
use crate::kit::click::PointerClickExt as _;
use crate::view::branch_sidebar::worktree_sort::WorktreeSort;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SidebarTabTarget {
    Branches,
    Files,
    History,
    Extension(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SidebarTool {
    Search,
    ExplorerSettings,
    LocateWorktree,
    LocateFile,
}

impl SidebarTabTarget {
    /// The tools after the tabs while this tab is selected, in order.
    fn tools(self) -> &'static [SidebarTool] {
        match self {
            Self::Branches => &[SidebarTool::Search, SidebarTool::LocateWorktree],
            Self::Files => &[
                SidebarTool::Search,
                SidebarTool::ExplorerSettings,
                SidebarTool::LocateFile,
            ],
            Self::History | Self::Extension(_) => &[],
        }
    }
}

impl SidebarPaneView {
    fn header(
        &self,
        cx: &mut App,
    ) -> (
        components::PanelHeader,
        Vec<SidebarTabTarget>,
        SidebarTabTarget,
    ) {
        let contributed = self
            .extension_tabs
            .as_ref()
            .filter(|_| self.dock.extension_tabs)
            .and_then(SidebarExtensionTabs::showing);
        let active = if self.file_history_shown(cx) {
            SidebarTabTarget::History
        } else if let Some(index) = contributed {
            SidebarTabTarget::Extension(index)
        } else {
            match self.sidebar_mode() {
                SidebarMode::Branches => SidebarTabTarget::Branches,
                SidebarMode::Files => SidebarTabTarget::Files,
            }
        };
        let mut tabs: Vec<(
            SidebarTabTarget,
            SharedString,
            SharedString,
            Option<SharedString>,
            SharedString,
        )> = Vec::new();
        let dock_tabs = self.dock.tabs;
        let host_tabs = !self.dock.extension_tabs
            || self
                .extension_tabs
                .as_ref()
                .is_none_or(|tabs| tabs.host_tabs);
        if host_tabs && dock_tabs.branches {
            tabs.push((
                SidebarTabTarget::Branches,
                "sidebar_tab_branches".into(),
                "Branches".into(),
                Some("icons/git_branch.svg".into()),
                "Branches".into(),
            ));
        }
        if host_tabs && dock_tabs.files {
            tabs.push((
                SidebarTabTarget::Files,
                "sidebar_tab_files".into(),
                "Files".into(),
                Some("icons/folder.svg".into()),
                "Files".into(),
            ));
        }
        if dock_tabs.history
            && let Some(pane) = self.visible_file_history(cx)
        {
            let title = pane
                .read(cx)
                .target
                .as_ref()
                .map(|(_, path)| path.display().to_string())
                .unwrap_or_default();
            tabs.push((
                SidebarTabTarget::History,
                "sidebar_tab_file_history".into(),
                "History".into(),
                Some("icons/history.svg".into()),
                title.into(),
            ));
        }
        for (index, title, icon) in self
            .extension_tabs
            .iter()
            .filter(|_| self.dock.extension_tabs)
            .flat_map(|tabs| &tabs.tabs)
        {
            tabs.push((
                SidebarTabTarget::Extension(*index),
                format!("sidebar_tab_extension_{index}").into(),
                title.clone(),
                icon.clone(),
                title.clone(),
            ));
        }
        let mut targets = Vec::with_capacity(tabs.len());
        let mut header = components::PanelHeader::new("sidebar_view_toggle", cx);
        for (target, id, title, icon, tooltip) in tabs {
            header = header.tab(id, title, icon, active == target, tooltip);
            targets.push(target);
        }
        (header.tools(active.tools().len()), targets, active)
    }

    pub(in crate::view) fn header_measure(
        &self,
        theme: AppTheme,
        scale: ui_scale::UiScale,
        window: &Window,
        cx: &mut App,
    ) -> components::PanelHeaderMeasure {
        let (header, _, _) = self.header(cx);
        header.measure(theme, scale, window)
    }

    pub(in crate::view) fn sidebar_width(&self, cx: &App) -> Pixels {
        self.root_view
            .read_with(cx, |root, _| root.sidebar_width)
            .unwrap_or_default()
    }

    pub(in crate::view) fn worktree_sort_button(
        &self,
        theme: AppTheme,
        size: Pixels,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let invoker: SharedString = "sidebar_worktree_sort".into();
        let open = self.active_context_menu_invoker.as_ref() == Some(&invoker);
        let sort = self.sidebar_preferences.worktree_sort;
        components::Button::new(invoker.clone(), "")
            .borderless()
            .square(size)
            .open(open)
            .tooltip(format!("Sort worktrees: {}", sort.label()))
            .start_slot(crate::view::icons::svg_icon(
                "icons/sort.svg",
                theme.colors.sidebar.secondary,
                ui_scale::UiScale::current(cx).px(14.0),
            ))
            .on_click_with_bounds(theme, cx, move |this, event, bounds, window, cx| {
                cx.stop_propagation();
                if !event.standard_click() {
                    return;
                }
                let weak = cx.weak_entity();
                let items = crate::view::hosted::choice_menu(
                    "Sort worktrees",
                    WorktreeSort::ALL.map(|option| {
                        let weak = weak.clone();
                        (option.label(), option == sort, move |cx: &mut App| {
                            let _ = weak.update(cx, |pane, cx| pane.set_worktree_sort(option, cx));
                        })
                    }),
                );
                crate::view::gitcomet_view_requests::open_hosted_menu_deferred(
                    this.root_view.clone(),
                    items,
                    invoker.clone(),
                    bounds.bottom_left(),
                    window,
                    cx,
                );
            })
            .flex_none()
            .into_any_element()
    }

    fn explorer_settings_button(
        &self,
        theme: AppTheme,
        tool_size: Pixels,
        icon_size: Pixels,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let explorer_settings = self
            .active_repo_id()
            .and_then(|repo_id| self.section_header_menu(&CollapsedSidebarSection::Files, repo_id));
        let explorer_settings_open = explorer_settings
            .as_ref()
            .is_some_and(|(invoker, _)| self.active_context_menu_invoker.as_ref() == Some(invoker));

        components::Button::new("sidebar_explorer_settings", "")
            .borderless()
            .square(tool_size)
            .open(explorer_settings_open)
            .disabled_when(explorer_settings.is_none(), OPEN_REPO_REASON)
            .tooltip("Files settings")
            .selected_bg(with_alpha(
                theme.colors.accent.foreground,
                if theme.is_dark { 0.34 } else { 0.24 },
            ))
            .start_slot(crate::view::icons::svg_icon(
                "icons/cog.svg",
                if explorer_settings_open {
                    theme.colors.accent.foreground
                } else if explorer_settings.is_some() {
                    theme.colors.foreground.secondary
                } else {
                    with_alpha(theme.colors.foreground.secondary, 0.45)
                },
                icon_size,
            ))
            .on_click(theme, cx, move |this, e, window, cx| {
                if let Some((invoker, kind)) = explorer_settings.clone() {
                    this.open_popover_at(kind.invoked_by(invoker), e.position(), window, cx);
                }
            })
            .into_any_element()
    }

    fn render_header_tool(
        &self,
        tool: SidebarTool,
        theme: AppTheme,
        tool_size: Pixels,
        icon_size: Pixels,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let (id, enabled, tooltip, keys) = match tool {
            SidebarTool::Search => {
                return self.render_search_toggle("sidebar_search_toggle", tool_size, cx);
            }
            SidebarTool::ExplorerSettings => {
                return self.explorer_settings_button(theme, tool_size, icon_size, cx);
            }
            SidebarTool::LocateWorktree => {
                let worktree = self
                    .section_locator_target(CollapsedSidebarSection::Builtin(
                        SidebarSection::Worktrees,
                    ))
                    .and_then(|_| self.active_repo());
                let tooltip = worktree.map_or_else(
                    || SharedString::from("No active worktree to show"),
                    |repo| {
                        format!(
                            "Show and select the active worktree: {}",
                            repo.spec.workdir.display()
                        )
                        .into()
                    },
                );
                (
                    "sidebar_locate_active_worktree",
                    worktree.is_some(),
                    tooltip,
                    Vec::new(),
                )
            }
            SidebarTool::LocateFile => {
                let enabled = self
                    .active_repo()
                    .and_then(|repo| repo.open_file_path())
                    .is_some();
                let (tooltip, keys) = if enabled {
                    (
                        "Show the open file in the explorer".into(),
                        vec![components::secondary_shortcut("Shift+L").into()],
                    )
                } else {
                    ("No file is open".into(), Vec::new())
                };
                ("sidebar_locate_open_file", enabled, tooltip, keys)
            }
        };
        let color = theme.colors.foreground.secondary;
        components::Button::new(id, "")
            .borderless()
            .square(tool_size)
            .disabled_when(!enabled, tooltip.clone())
            .tooltip_keyed(tooltip, keys)
            .start_slot(crate::view::icons::svg_icon(
                "icons/locate.svg",
                if enabled {
                    color
                } else {
                    with_alpha(color, 0.45)
                },
                icon_size,
            ))
            .on_click(theme, cx, move |this, _, window, cx| {
                if tool == SidebarTool::LocateWorktree {
                    this.locate_active_worktree(window, cx);
                } else {
                    this.locate_open_file(cx);
                }
            })
            .into_any_element()
    }

    pub(super) fn render_tab_bar(
        &mut self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let ui_scale_percent = ui_scale::current(cx).percent;
        let ui_scale = ui_scale::UiScale::current(cx);
        let scaled_px = ui_scale::scaler(ui_scale_percent);
        let (header, targets, active) = self.header(cx);
        let width = self.sidebar_width(cx);
        let header = if width <= scaled_px(300.0) {
            header.fold_inactive_labels()
        } else {
            header
        };
        let tool_size = if width <= scaled_px(components::SIDEBAR_COMPACT_WIDTH_PX) {
            components::in_row_control_height(ui_scale)
        } else {
            components::control_height(ui_scale)
        };
        let bg = theme.colors.sidebar.background;
        let bg = if active == SidebarTabTarget::Files
            && self
                .active_repo()
                .is_some_and(|repo| repo.browsing_commit().is_some())
        {
            crate::theme::historical_surface_bg(theme, bg)
        } else {
            bg
        };
        let shown_panel = self.shown_dock_panel(cx);
        let theme_for_drag = theme;
        let icon_size = scaled_px(14.0);
        let tools_row = active
            .tools()
            .iter()
            .map(|&tool| self.render_header_tool(tool, theme, tool_size, icon_size, cx))
            .collect();
        header
            .render(
                theme,
                ui_scale,
                bg,
                tools_row,
                cx,
                move |this, index, window, cx| {
                    match targets[index] {
                        SidebarTabTarget::Branches | SidebarTabTarget::Files => {
                            let mode = if targets[index] == SidebarTabTarget::Branches {
                                SidebarMode::Branches
                            } else {
                                SidebarMode::Files
                            };
                            this.file_history_selected = false;
                            this.store.dispatch(Msg::SetSidebarMode { mode });
                            this.select_routed_tab(None, window, cx);
                        }
                        SidebarTabTarget::History => this.show_file_history(window, cx),
                        SidebarTabTarget::Extension(index) => {
                            this.file_history_selected = false;
                            this.select_routed_tab(Some(index), window, cx);
                        }
                    }
                    cx.emit(SidebarHeaderChanged);
                    cx.notify();
                },
            )
            .id("sidebar_header")
            .debug_selector(|| "sidebar_header".to_string())
            // The strip stands for the tab it shows: right-click opens that
            // panel's layout menu, dragging moves it to another dock.
            .when_some(shown_panel, |strip, panel| {
                let panel = gitcomet_state::session::PanelId::from(panel);
                let title: SharedString = match panel.as_str() {
                    gitcomet_state::session::panel_ids::FILES => "Files".into(),
                    gitcomet_state::session::panel_ids::FILE_HISTORY => "File History".into(),
                    _ => "Branches".into(),
                };
                let drag = crate::view::dock::DockPanelDrag {
                    panel: panel.clone(),
                    title,
                };
                strip
                    .on_drag(drag, move |drag, _offset, _window, cx| {
                        cx.new(|_| crate::view::dock::DockDragPreview {
                            title: drag.title.clone(),
                            theme: theme_for_drag,
                        })
                    })
                    .on_pointer_click(
                        MouseButton::Right,
                        cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_dock_menu(
                                crate::view::dock::DockMenuTarget::Panel(panel.clone()),
                                e.position,
                                window,
                                cx,
                            );
                        }),
                    )
            })
    }
}
