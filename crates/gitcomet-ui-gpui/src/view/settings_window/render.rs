use super::*;
use crate::kit::click::PointerClickExt as _;
use crate::kit::focus_order::TabScopeExt as _;
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};

impl Render for SettingsWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        crate::view::perf::settings_rendered();
        let theme = self.sync_appearance(window, cx);
        #[cfg(test)]
        let show_overflow_probe =
            self.overflow_probe && matches!(self.current_view, SettingsView::Root);
        #[cfg(not(test))]
        let show_overflow_probe = false;

        if let Some(extension) = &self.extension_window {
            extension.set_theme(theme, cx);
        }
        let gate = match (&mut self.window_gates, &self.extension_window) {
            (Some(gates), Some(extension)) => gates.content(extension.host(), window, cx),
            _ => None,
        };
        let content = if let Some(gate) = gate {
            div().flex_1().min_h(px(0.0)).child(gate).into_any_element()
        } else if show_overflow_probe {
            self.overflow_probe_content(theme, cx).into_any_element()
        } else {
            match self.current_view {
                SettingsView::Root => self.root_page(theme, cx),
                SettingsView::OpenSourceLicenses => self.open_source_licenses_page(theme, cx),
            }
            .into_any_element()
        };

        let root = layout::frame(
            self,
            settings_window_title(),
            content,
            theme,
            self.ui_scale_percent,
            window,
            cx,
        );
        let ui_scale = crate::ui_scale::UiScale::from_percent(self.ui_scale_percent);
        let notices = ToastHost::layer(self.ui_scale_percent)
            .child(self.toast_host.clone())
            .when_some(
                self.extension_notice
                    .clone()
                    .filter(|_| self.extension_dialog.is_none()),
                |root, (kind, notice, actions)| {
                    use gitcomet_extension_api::NotificationKind;
                    let kind = match kind {
                        NotificationKind::Success => components::ToastKind::Success,
                        NotificationKind::Error => components::ToastKind::Error,
                        _ => components::ToastKind::Warning,
                    };
                    let buttons = div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(actions.into_iter().enumerate().map(|(ix, action)| {
                            components::Button::new(
                                format!("settings_notice_action_{ix}"),
                                action.label().clone(),
                            )
                            .on_click(theme, cx, move |_, _, _, cx| action.invoke(cx))
                        }))
                        .child(
                            components::Button::new("settings_notice_close", "Dismiss").on_click(
                                theme,
                                cx,
                                |view, _, _, cx| {
                                    view.extension_notice = None;
                                    cx.notify();
                                },
                            ),
                        );
                    root.child(
                        div()
                            .id("settings_notice")
                            .debug_selector(|| "settings_notice".to_string())
                            .self_end()
                            .occlude()
                            .child(components::toast(
                                theme,
                                ui_scale,
                                kind,
                                div().flex().flex_col().gap_2().child(notice).child(buttons),
                            )),
                    )
                },
            );
        let (root, notices) = if self
            .extension_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.anchor.is_some())
        {
            (root.child(notices), None)
        } else {
            (root, Some(notices))
        };
        let dialog = self.extension_dialog.as_ref().map(|dialog| {
            (
                dialog.title.clone(),
                dialog.content.clone(),
                dialog.anchor,
                dialog.menu,
                dialog.tab_scope.clone(),
            )
        });
        root.when_some(dialog, |root, (title, view, anchor, menu, tab_scope)| {
            let bounds = window.viewport_size();
            if let (true, Some(anchor)) = (menu, anchor) {
                let height = bounds.height - ui_scale.px(16.0);
                let menu = components::context_menu_surface(theme, ui_scale)
                    .id("settings_hosted_dialog")
                    .role(gpui::Role::Menu)
                    .debug_selector(|| "settings_hosted_dialog".to_string())
                    .tab_scope(&tab_scope)
                    .on_key_down(cx.listener(Self::hosted_dialog_key))
                    .occlude()
                    .p_1()
                    .child(
                        div()
                            .id("settings_hosted_menu_scroll")
                            .max_h(height.max(ui_scale.px(120.0)))
                            .overflow_y_scroll()
                            .child(view),
                    );
                return root.child(
                    div()
                        .id("settings_hosted_menu_backdrop")
                        .debug_selector(|| "settings_hosted_menu_backdrop".to_string())
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_any_pointer_click(
                            cx.listener(|view, _, window, cx| view.close_hosted_dialog(window, cx)),
                        )
                        .child(
                            components::anchored_context_menu(
                                menu,
                                ui_scale,
                                Some(ui_scale.px(380.0)),
                            )
                            .position(anchor),
                        ),
                );
            }
            let surface = match anchor {
                None => components::modal_surface(theme),
                Some(_) => components::popover_surface(theme),
            };
            let dialog = surface
                .id("settings_hosted_dialog")
                .debug_selector(|| "settings_hosted_dialog".to_string())
                .tab_scope(&tab_scope)
                .on_key_down(cx.listener(Self::hosted_dialog_key))
                .w(ui_scale.px(384.0))
                .max_h_full()
                .p(ui_scale.px(16.0))
                .flex()
                .flex_col()
                .gap(ui_scale.px(8.0))
                .text_color(theme.colors.foreground.primary)
                .child(title)
                .child(view)
                .child(
                    components::Button::new("settings_dialog_close", "Close").on_click(
                        theme,
                        cx,
                        |view, _, window, cx| view.close_hosted_dialog(window, cx),
                    ),
                );
            root.child(match anchor {
                None => components::modal_scrim(theme)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(dialog)
                    .into_any_element(),
                Some(anchor) => div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .child(
                        dialog
                            .absolute()
                            .left(
                                anchor
                                    .x
                                    .min((bounds.width - ui_scale.px(384.0)).max(px(0.0)))
                                    .max(px(0.0)),
                            )
                            .top(
                                anchor
                                    .y
                                    .min((bounds.height - ui_scale.px(120.0)).max(px(0.0)))
                                    .max(px(0.0)),
                            ),
                    )
                    .into_any_element(),
            })
        })
        .children(notices)
    }
}

impl SettingsWindowView {
    fn sync_appearance(&mut self, window: &Window, cx: &mut gpui::Context<Self>) -> AppTheme {
        let metrics = crate::appearance::current(cx);
        if self.appearance_metrics != metrics {
            self.appearance_metrics = metrics;
            for role in FontRole::ALL {
                self.font_size_inputs[role.index()].update(cx, |input, cx| {
                    input.set_text(metrics.size(role).to_string(), cx)
                });
            }
        }
        self.theme = self.theme.with_appearance(metrics);
        crate::theme::set_window_theme(cx, window.window_handle().window_id(), self.theme);
        self.theme
    }
}

impl crate::kit::window_chrome::TitledWindow for SettingsWindowView {
    fn title_bar_state(&mut self) -> &mut crate::kit::window_chrome::TitleBarState {
        &mut self.title_bar
    }

    fn close_window(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.request_close(window, cx);
    }
}

impl SettingsWindowView {
    fn root_page(&mut self, theme: AppTheme, cx: &mut gpui::Context<Self>) -> Stateful<gpui::Div> {
        // The visible page follows the selected nav category.
        // Expanding a row can only happen from within its owning
        // category, so deriving from an expanded section keeps the
        // page and the expanded row consistent.
        let active_category = self
            .expanded_section
            .map(SettingsSection::category)
            .unwrap_or(self.selected_category);
        let active_card = match self
            .expanded_section
            .is_none()
            .then(|| self.extension_page_card(theme))
            .flatten()
        {
            Some(card) => card,
            None => self.category_card(active_category, theme, cx),
        };

        layout::page(
            self.render_settings_nav(active_category, theme, cx),
            active_card,
            &self.settings_window_scroll,
            theme,
        )
    }

    fn open_source_licenses_page(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let rows = crate::view::open_source_licenses_data::open_source_license_rows();
        let breadcrumb = div()
            .id("settings_window_breadcrumb")
            .w_full()
            .px_2()
            .py_1()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .id("settings_window_breadcrumb_settings")
                    .debug_selector(|| "settings_window_breadcrumb_settings".to_string())
                    .px_2()
                    .py_1()
                    .rounded(px(theme.radii.row))
                    .control_interaction(
                        controls::InteractionStyle::new(theme),
                        controls::InteractionState::default(),
                    )
                    .text_size(theme.ui_text(14.0))
                    .text_color(theme.colors.accent.foreground)
                    .child("< Global Settings")
                    .on_activate(
                        false,
                        controls::ControlActivation::Action,
                        cx.listener(|this, _e: &ClickEvent, _window, cx| {
                            this.show_root(cx);
                        }),
                    ),
            )
            .child(
                div()
                    .text_size(theme.ui_text(14.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child("/"),
            )
            .child(
                div()
                    .text_size(theme.ui_text(14.0))
                    .font_weight(FontWeight::BOLD)
                    .child("Open source licenses"),
            );

        let list = if rows.is_empty() {
            div()
                .px_2()
                .py_1()
                .text_size(theme.ui_text(14.0))
                .text_color(theme.colors.foreground.secondary)
                .child("No dependency licenses found.")
                .into_any_element()
        } else {
            restrict_scroll_to_vertical_axis(
                uniform_list(
                    "settings_window_open_source_licenses_list",
                    rows.len(),
                    cx.processor(Self::render_open_source_license_rows),
                )
                .w_full()
                .min_w(px(0.0))
                .h_full()
                .min_h(px(0.0))
                .track_scroll(&self.open_source_licenses_scroll),
            )
            .into_any_element()
        };

        let list_container = div()
            .id("settings_window_open_source_licenses_list_container")
            .w_full()
            .min_w(px(0.0))
            .relative()
            .flex_1()
            .min_h(px(0.0))
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .h_full()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .pr(components::Scrollbar::gutter(
                        components::ScrollbarAxis::Vertical,
                    ))
                    .child(list),
            )
            .child(
                {
                    let scrollbar = components::Scrollbar::new(
                        "settings_window_open_source_licenses_scrollbar",
                        self.open_source_licenses_scroll.clone(),
                    )
                    .always_visible();
                    #[cfg(test)]
                    let scrollbar =
                        scrollbar.debug_selector("settings_window_open_source_licenses_scrollbar");
                    scrollbar
                }
                .render(theme),
            );

        let licenses_card = self
            .card(
                "settings_window_open_source_licenses_card",
                "Open source licenses",
                theme,
            )
            .flex_1()
            .min_h(px(0.0))
            .child(
                div()
                    .px_2()
                    .pb_1()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(format!("{} third-party crates listed", rows.len())),
            )
            .child(
                div()
                    .id("settings_window_open_source_licenses_columns")
                    .debug_selector(|| "settings_window_open_source_licenses_columns".to_string())
                    .px_2()
                    .py_1()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(crate::ui_scale::design_px_from_percent(
                                super::rows::SETTINGS_LICENSE_NAME_COLUMN_PX,
                                self.ui_scale_percent,
                            ))
                            .child("Crate"),
                    )
                    .child(
                        div()
                            .w(crate::ui_scale::design_px_from_percent(
                                super::rows::SETTINGS_LICENSE_VERSION_COLUMN_PX,
                                self.ui_scale_percent,
                            ))
                            .child("Version"),
                    )
                    .child(div().flex_1().min_w(px(0.0)).child("License")),
            )
            .child(list_container);

        div()
            .id("settings_window_open_source_licenses_view")
            .w_full()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .child(breadcrumb)
            .child(licenses_card)
    }
    pub(super) fn density_control(&mut self, cx: &mut gpui::Context<Self>) -> gpui::Div {
        let theme = self.theme;
        let mut density = div()
            .debug_selector(|| "settings_window_density_controls".to_string())
            .w_full()
            .px_2()
            .pt_1()
            .pb_3()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .border_b_1()
            .border_color(settings_row_separator_color(theme))
            .child(
                div()
                    .flex_1()
                    .text_size(theme.ui_text(14.0))
                    .child("UI density"),
            );
        for value in UiDensity::ALL {
            density = density.child(
                components::Button::new(format!("settings_density_{}", value.key()), value.label())
                    .selected(self.appearance_metrics.density == value)
                    .on_click(theme, cx, move |this, _, _, cx| this.set_density(value, cx)),
            );
        }
        density
    }

    pub(super) fn font_size_controls(&mut self, cx: &mut gpui::Context<Self>) -> gpui::Div {
        let theme = self.theme;
        let mut rows = div()
            .debug_selector(|| "settings_window_font_size_controls".to_string())
            .flex()
            .flex_col()
            .gap_3()
            .p_2();
        for role in FontRole::ALL {
            let value = self.appearance_metrics.size(role);
            let control = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(div().flex_1().child(role.label()))
                .child(
                    components::Button::new(format!("font_size_{}_decrease", role.index()), "−")
                        .disabled_when(
                            value <= *role.range().start(),
                            "This font is already at its minimum size.",
                        )
                        .on_click(theme, cx, move |this, _, _, cx| {
                            this.set_font_size(role, value.saturating_sub(1), cx)
                        }),
                )
                .child(
                    div()
                        .w(ui_scale::design_px(56.0, cx))
                        .child(self.font_size_inputs[role.index()].clone()),
                )
                .child("px")
                .child(
                    components::Button::new(format!("font_size_{}_increase", role.index()), "+")
                        .disabled_when(
                            value >= *role.range().end(),
                            "This font is already at its maximum size.",
                        )
                        .on_click(theme, cx, move |this, _, _, cx| {
                            this.set_font_size(role, value + 1, cx)
                        }),
                )
                .child(
                    components::Button::new(format!("font_size_{}_reset", role.index()), "Reset")
                        .on_click(theme, cx, move |this, _, _, cx| {
                            this.set_font_size(role, role.default_size(), cx)
                        }),
                );
            let valid = self.font_size_inputs[role.index()]
                .read(cx)
                .text()
                .trim()
                .parse::<u32>()
                .ok()
                .is_some_and(|size| role.range().contains(&size));
            rows = rows.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(control)
                    .when(!valid, |row| {
                        row.child(div().text_size(theme.ui_text(12.0)).child(format!(
                            "Enter a whole number from {} to {}.",
                            role.range().start(),
                            role.range().end()
                        )))
                    }),
            );
        }
        rows.child(div().text_size(theme.ui_text(12.0)).text_color(theme.colors.foreground.secondary)
            .child("Font sizes are measured at 100% UI scale. Each text area can be adjusted independently."))
    }
}
