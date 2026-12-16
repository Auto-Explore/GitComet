use super::*;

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
    LocateBranch,
    LocateFile,
}

impl SidebarTabTarget {
    /// The tools after the tabs while this tab is selected, in order.
    fn tools(self) -> &'static [SidebarTool] {
        match self {
            Self::Branches => &[SidebarTool::Search, SidebarTool::LocateBranch],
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
            .and_then(SidebarExtensionTabs::showing);
        let active = if self.file_history_shown(cx) {
            SidebarTabTarget::History
        } else if let Some(index) = contributed {
            SidebarTabTarget::Extension(index)
        } else {
            match self.state.sidebar_mode {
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
        if self
            .extension_tabs
            .as_ref()
            .is_none_or(|tabs| tabs.host_tabs)
        {
            tabs.push((
                SidebarTabTarget::Branches,
                "sidebar_tab_branches".into(),
                "Branches".into(),
                Some("icons/git_branch.svg".into()),
                "Branches".into(),
            ));
            tabs.push((
                SidebarTabTarget::Files,
                "sidebar_tab_files".into(),
                "Files".into(),
                Some("icons/folder.svg".into()),
                "Files".into(),
            ));
        }
        if let Some(pane) = self.visible_file_history(cx) {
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
        for (index, title, icon) in self.extension_tabs.iter().flat_map(|tabs| &tabs.tabs) {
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
        let active_local_branch_name = self
            .section_locator_target(CollapsedSidebarSection::Local)
            .and_then(|target| match target {
                sticky::NavigationTarget::Branch(BranchMenuTarget::Local { name }) => Some(name),
                _ => None,
            });
        let can_locate_active_branch = active_local_branch_name.is_some();
        let can_locate_open_file = self
            .active_repo()
            .and_then(|repo| repo.open_file_path())
            .is_some();
        let explorer_settings = self
            .active_repo_id()
            .and_then(|repo_id| self.section_header_menu(&CollapsedSidebarSection::Files, repo_id));
        let explorer_settings_open = explorer_settings
            .as_ref()
            .is_some_and(|(invoker, _)| self.active_context_menu_invoker.as_ref() == Some(invoker));

        let mut tools_row: Vec<AnyElement> = Vec::new();
        for tool in active.tools() {
            tools_row.push(match tool {
                SidebarTool::Search => {
                    self.render_search_toggle("sidebar_search_toggle", tool_size, cx)
                }
                SidebarTool::ExplorerSettings => {
                    let explorer_settings = explorer_settings.clone();
                    components::Button::new("sidebar_explorer_settings", "")
                        .borderless()
                        .square(tool_size)
                        .style(components::ButtonStyle::Subtle)
                        .open(explorer_settings_open)
                        .disabled(explorer_settings.is_none())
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
                            scaled_px(14.0),
                        ))
                        .on_click(theme, cx, move |this, e, window, cx| {
                            if let Some((invoker, kind)) = explorer_settings.clone() {
                                this.open_popover_at(
                                    kind.invoked_by(invoker),
                                    e.position(),
                                    window,
                                    cx,
                                );
                            }
                        })
                        .gitcomet_tooltip(theme, "Files settings".into())
                        .debug_selector(|| "sidebar_explorer_settings".to_string())
                        .into_any_element()
                }
                SidebarTool::LocateBranch => {
                    let tooltip = active_local_branch_name.clone().map_or_else(
                        || SharedString::from("No active local branch to show"),
                        |name| {
                            SharedString::from(format!(
                                "Show and select the active local branch: {name}"
                            ))
                        },
                    );
                    components::Button::new("sidebar_locate_active_branch", "")
                        .borderless()
                        .square(tool_size)
                        .style(components::ButtonStyle::Subtle)
                        .disabled(!can_locate_active_branch)
                        .start_slot(crate::view::icons::svg_icon(
                            "icons/locate.svg",
                            if can_locate_active_branch {
                                theme.colors.foreground.secondary
                            } else {
                                with_alpha(theme.colors.foreground.secondary, 0.45)
                            },
                            scaled_px(14.0),
                        ))
                        .on_click(theme, cx, |this, _e, _window, cx| {
                            this.locate_active_local_branch(cx);
                        })
                        .gitcomet_tooltip(theme, tooltip)
                        .debug_selector(|| "sidebar_locate_active_branch".to_string())
                        .into_any_element()
                }
                SidebarTool::LocateFile => components::Button::new("sidebar_locate_open_file", "")
                    .borderless()
                    .square(tool_size)
                    .style(components::ButtonStyle::Subtle)
                    .disabled(!can_locate_open_file)
                    .start_slot(crate::view::icons::svg_icon(
                        "icons/locate.svg",
                        if can_locate_open_file {
                            theme.colors.foreground.secondary
                        } else {
                            with_alpha(theme.colors.foreground.secondary, 0.45)
                        },
                        scaled_px(14.0),
                    ))
                    .on_click(theme, cx, |this, _e, _window, cx| {
                        this.locate_open_file(cx);
                    })
                    .gitcomet_tooltip(
                        theme,
                        if can_locate_open_file {
                            format!(
                                "Show the open file in the explorer ({})",
                                crate::kit::components::secondary_shortcut("Shift+L")
                            )
                            .into()
                        } else {
                            SharedString::from("No file is open")
                        },
                    )
                    .debug_selector(|| "sidebar_locate_open_file".to_string())
                    .into_any_element(),
            });
        }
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
    }
}
