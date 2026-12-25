use super::*;
use crate::kit::interaction as controls;
use crate::view::components::{ControlInteractionExt, InteractionState, InteractionStyle};

/// The settings window's scale, carrying the appearance so anything sized
/// through it follows the UI zoom and the density selection.
const SETTINGS_LICENSE_ROW_HEIGHT_PX: f32 = 24.0;
const SETTINGS_LICENSE_ROW_COMFORTABLE_HEIGHT_PX: f32 = 32.0;
pub(super) const SETTINGS_LICENSE_NAME_COLUMN_PX: f32 = 200.0;
pub(super) const SETTINGS_LICENSE_VERSION_COLUMN_PX: f32 = 90.0;

impl SettingsWindowView {
    pub(super) fn row_scale(&self, theme: AppTheme) -> crate::ui_scale::UiScale {
        crate::ui_scale::UiScale::from_percent(self.ui_scale_percent).with_appearance(theme.metrics)
    }

    pub(super) fn option_row(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        detail: impl Into<components::SettingsOptionDetail>,
        selected: bool,
        theme: AppTheme,
    ) -> Stateful<gpui::Div> {
        components::settings_option_row(
            id,
            label,
            detail,
            selected,
            None,
            theme,
            self.row_scale(theme),
        )
    }

    /// Short sets of mutually exclusive choices share a frame and one
    /// activation path. Larger option sets use the virtualized dropdown.
    pub(super) fn choice_list<
        T: Copy + Eq + 'static,
        Id: Into<SharedString>,
        Description: Into<SharedString>,
    >(
        &self,
        id: &'static str,
        options: impl IntoIterator<Item = (T, Id, &'static str, Description)>,
        selected: T,
        select: fn(&mut Self, T, &mut gpui::Context<Self>),
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let options = options.into_iter().map(|(value, id, label, description)| {
            let detail = components::SettingsOptionDetail::Description(description.into());
            (value, id, label, detail)
        });
        self.choice_rows(id, options, selected, select, theme, cx)
    }

    /// A [`Self::choice_list`] whose labels need no description.
    pub(super) fn plain_choice_list<T: Copy + Eq + 'static, Id: Into<SharedString>>(
        &self,
        id: &'static str,
        options: impl IntoIterator<Item = (T, Id, &'static str)>,
        selected: T,
        select: fn(&mut Self, T, &mut gpui::Context<Self>),
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let options = options
            .into_iter()
            .map(|(value, id, label)| (value, id, label, components::SettingsOptionDetail::None));
        self.choice_rows(id, options, selected, select, theme, cx)
    }

    fn choice_rows<T: Copy + Eq + 'static, Id: Into<SharedString>>(
        &self,
        id: &'static str,
        options: impl IntoIterator<Item = (T, Id, &'static str, components::SettingsOptionDetail)>,
        selected: T,
        select: fn(&mut Self, T, &mut gpui::Context<Self>),
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let mut list = self.detail_container(id, theme);
        for (value, id, label, detail) in options {
            let row = self
                .option_row(id, label, detail, value == selected, theme)
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _: &ClickEvent, _, cx| select(this, value, cx)),
                );
            list = list.child(row);
        }
        list
    }

    pub(super) fn empty_dropdown_list(
        &self,
        id: &'static str,
        message: &'static str,
        theme: AppTheme,
    ) -> Stateful<gpui::Div> {
        self.detail_container(id, theme)
            .h(SettingsOptionLayout::SingleLine.height(self.row_scale(theme)) + px(2.0))
            .justify_center()
            .px_2()
            .text_size(theme.ui_text(14.0))
            .text_color(theme.colors.foreground.secondary)
            .child(message)
    }

    /// Let GPUI measure short lists. For long lists the viewport fits an
    /// integral number of the same rows the kit draws, including at zoom.
    pub(super) fn dropdown_list(
        &self,
        container_id: &'static str,
        scrollbar_id: &'static str,
        scroll: &UniformListScrollHandle,
        layout: SettingsOptionLayout,
        list: gpui::UniformList,
        theme: AppTheme,
    ) -> Stateful<gpui::Div> {
        let visible_rows = match layout {
            SettingsOptionLayout::SingleLine => 8,
            SettingsOptionLayout::TwoLines => 5,
        };
        let row_height = layout.height(self.row_scale(theme));
        let max_height = row_height * visible_rows;
        let list = list
            .with_sizing_behavior(gpui::ListSizingBehavior::Infer)
            // GPUI uses this for line-based wheel events. Pixel deltas pass through.
            .line_height(row_height)
            .w_full()
            .min_w(px(0.0))
            .flex_none()
            .max_h(max_height)
            .track_scroll(scroll)
            // The list has already scrolled when it calls this. The page behind
            // it scrolls once the list is at its end and does not move.
            .on_scroll({
                let scroll = scroll.0.borrow().base_handle.clone();
                let before = std::cell::Cell::new(scroll.offset().y);
                move |_, _, cx| {
                    let after = scroll.offset().y;
                    if before.replace(after) != after {
                        cx.stop_propagation();
                    }
                }
            });
        // An inferred list reports its full content height to the frame.
        // Cap both, allowing for the frame's 1px top and bottom borders.
        self.detail_container(container_id, theme)
            .max_h(max_height + px(2.0))
            .flex_none()
            .relative()
            .child(restrict_scroll_to_vertical_axis(list))
            .child(components::Scrollbar::new(scrollbar_id, scroll.clone()).render(theme))
    }

    pub(super) fn detail_container(
        &self,
        container_id: &'static str,
        theme: AppTheme,
    ) -> Stateful<gpui::Div> {
        components::settings_detail_container(container_id, theme)
    }

    pub(super) fn summary_row(
        &self,
        id: &'static str,
        label: &'static str,
        value: SharedString,
        expanded: bool,
        theme: AppTheme,
    ) -> Stateful<gpui::Div> {
        components::settings_summary_row(id, label, value, expanded, theme, self.row_scale(theme))
    }

    pub(super) fn toggle_row(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        enabled: bool,
        theme: AppTheme,
    ) -> Stateful<gpui::Div> {
        components::settings_toggle_row(id, label, enabled, theme, self.row_scale(theme))
    }

    pub(super) fn disabled_toggle_row(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        enabled: bool,
        reason: impl Into<SharedString>,
        theme: AppTheme,
    ) -> Stateful<gpui::Div> {
        components::settings_disabled_toggle_row(
            id,
            label,
            enabled,
            reason,
            theme,
            self.row_scale(theme),
        )
    }

    pub(super) fn info_row(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        value: impl IntoElement,
        theme: AppTheme,
    ) -> Stateful<gpui::Div> {
        components::settings_info_row(id, label, value, theme)
    }

    /// Why the field above it rejected its value.
    pub(super) fn field_error(
        &self,
        id: &'static str,
        message: impl Into<SharedString>,
        theme: AppTheme,
    ) -> gpui::Div {
        div()
            .debug_selector(move || id.to_string())
            .px_2()
            .pb_1()
            .text_size(theme.ui_text(12.0))
            .text_color(theme.colors.status.danger.foreground)
            .child(message.into())
    }

    /// Environment rows hold read-only fields so their values can be selected.
    pub(super) fn environment_card(
        &mut self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let copy_button = components::Button::new("settings_window_copy_environment", "Copy")
            .style(components::ButtonStyle::Outlined)
            .start_slot(svg_icon(
                "icons/copy.svg",
                theme.colors.foreground.secondary,
                self.row_scale(theme).px(12.0),
            ))
            .on_click(theme, cx, |this, _, window, cx| {
                this.copy_environment_details(window, cx);
            });
        let mut card = self.card_with_action(
            "settings_window_environment",
            "Environment",
            copy_button,
            theme,
        );
        let mut shown = FxHashSet::default();
        for (index, section) in self
            .runtime_info
            .environment
            .sections()
            .into_iter()
            .enumerate()
        {
            card = card.child(
                div()
                    .px_2()
                    .pt_3()
                    .pb_2()
                    .font_weight(FontWeight::MEDIUM)
                    .child(section.title),
            );
            for row in section.rows {
                let id: SharedString = if index == 0 {
                    format!("settings_window_{}", row.key)
                } else {
                    format!("settings_window_{}_{}", row.key, index)
                }
                .into();
                let input = self.environment_value_input(id.clone(), row.value, cx);
                shown.insert(id.clone());
                card = card.child(self.info_row(id, row.label, input, theme));
            }
        }
        // Graphics sections follow the open windows.
        self.environment_value_inputs
            .retain(|id, _| shown.contains(id));
        card
    }

    fn environment_value_input(
        &mut self,
        id: SharedString,
        value: String,
        cx: &mut gpui::Context<Self>,
    ) -> Entity<components::TextInput> {
        let input = self
            .environment_value_inputs
            .entry(id)
            .or_insert_with(|| {
                cx.new(|cx| {
                    let mut input = components::TextInput::new(
                        components::TextInputOptions {
                            read_only: true,
                            chrome: components::TextInputChrome::None,
                            ..Default::default()
                        },
                        cx,
                    );
                    input.set_display_text(cx);
                    input.set_display_truncation(Some(components::TextTruncationProfile::End), cx);
                    input
                })
            })
            .clone();
        input.update(cx, |input, cx| {
            input.set_text(value, cx);
        });
        input
    }

    pub(super) fn link_row(
        &self,
        id: &'static str,
        label: &'static str,
        value: SharedString,
        theme: AppTheme,
    ) -> Stateful<gpui::Div> {
        components::settings_link_row(id, label, value, theme, self.row_scale(theme))
    }

    /// One row per theme file the loader refused, named and with its reason.
    ///
    /// A rejected file is otherwise silent: it simply is not in the picker, the
    /// app falls back to a bundled theme, and the account of why only ever
    /// reaches stderr. After a schema break every custom theme in the folder is
    /// rejected at once, and "my theme is gone" has to be answerable from here.
    pub(super) fn rejected_theme_rows(
        &self,
        issues: &[crate::theme::RuntimeThemeIssue],
        theme: AppTheme,
    ) -> Vec<AnyElement> {
        issues
            .iter()
            .enumerate()
            .map(|(ix, issue)| {
                let name: SharedString = issue
                    .path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| issue.path.display().to_string())
                    .into();
                let message: SharedString = issue.message.clone().into();
                div()
                    .debug_selector(move || format!("settings_window_theme_rejected_{ix}"))
                    .w_full()
                    .min_w(px(0.0))
                    .p_2()
                    .flex()
                    .flex_col()
                    .items_stretch()
                    .gap_0p5()
                    .border_b_1()
                    .border_color(settings_row_separator_color(theme))
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_size(theme.ui_text(14.0))
                            .child(svg_icon(
                                "icons/warning.svg",
                                theme.colors.status.warning.foreground,
                                self.row_scale(theme).px(13.0),
                            ))
                            .child(div().flex_1().min_w(px(0.0)).child(name)),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.0))
                            .text_size(theme.ui_text(14.0))
                            .text_color(theme.colors.foreground.secondary)
                            .child(message),
                    )
                    .into_any_element()
            })
            .collect()
    }

    pub(super) fn git_runtime_row(&self, theme: AppTheme) -> Stateful<gpui::Div> {
        let min_git_version = gitcomet_core::process::GitVersion::MINIMUM;
        let (git_icon_path, git_icon_color, git_status_text): (
            &'static str,
            gpui::Rgba,
            SharedString,
        ) = match self.runtime_info.git.compatibility {
            GitCompatibility::Checking => (
                "icons/question.svg",
                theme.colors.foreground.secondary,
                "Checking...".into(),
            ),
            GitCompatibility::Supported => (
                "icons/check.svg",
                theme.colors.status.success.foreground,
                format!("Git >= {min_git_version}").into(),
            ),
            GitCompatibility::TooOld => (
                "icons/warning.svg",
                theme.colors.status.warning.foreground,
                format!("Git < {min_git_version}").into(),
            ),
            GitCompatibility::Unknown => (
                "icons/warning.svg",
                theme.colors.status.warning.foreground,
                "Git version unknown".into(),
            ),
            GitCompatibility::Unavailable => (
                "icons/warning.svg",
                theme.colors.status.danger.foreground,
                "Unavailable".into(),
            ),
        };

        self.runtime_tool_row(
            "settings_window_git_runtime",
            "Git",
            None,
            Some((git_icon_path, git_icon_color)),
            self.runtime_info.git.version_display.clone(),
            (git_status_text, git_icon_color),
            theme,
        )
    }

    pub(super) fn signing_tool_row(
        &self,
        id: &'static str,
        label: &'static str,
        description: &'static str,
        info: &SigningToolInfo,
        theme: AppTheme,
    ) -> Stateful<gpui::Div> {
        let (icon, status_color, status_text) = match info.status {
            SigningToolStatus::Found => (
                Some("icons/check.svg"),
                theme.colors.status.success.foreground,
                "Found",
            ),
            SigningToolStatus::NotFound => (
                Some("icons/warning.svg"),
                theme.colors.status.warning.foreground,
                "Not found",
            ),
            SigningToolStatus::Unknown => (
                Some("icons/warning.svg"),
                theme.colors.foreground.secondary,
                "Unknown",
            ),
            SigningToolStatus::NotChecked => {
                (None, theme.colors.foreground.secondary, "Not checked")
            }
            SigningToolStatus::Detecting => (None, theme.colors.foreground.secondary, "Detecting…"),
        };

        self.runtime_tool_row(
            id,
            label,
            Some(description),
            icon.map(|icon| (icon, status_color)),
            info.version_display.clone(),
            (status_text.into(), status_color),
            theme,
        )
    }

    /// One detected executable, stacked so narrow windows never squeeze it: the
    /// program name and its status, then the detected version, then why GitComet
    /// needs the program.
    fn runtime_tool_row(
        &self,
        id: &'static str,
        label: &'static str,
        description: Option<&'static str>,
        icon: Option<(&'static str, gpui::Rgba)>,
        version_display: SharedString,
        (status_text, status_color): (SharedString, gpui::Rgba),
        theme: AppTheme,
    ) -> Stateful<gpui::Div> {
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .w_full()
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .overflow_hidden()
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .debug_selector(move || format!("{id}_label"))
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(theme.ui_text(14.0))
                            .line_clamp(1)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(label),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("{id}_status"))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .when_some(icon, |this, (path, color)| {
                                this.child(svg_icon(path, color, self.row_scale(theme).px(14.0)))
                            })
                            .child(
                                div()
                                    .text_size(theme.ui_text(12.0))
                                    .text_color(status_color)
                                    .whitespace_nowrap()
                                    .child(status_text),
                            ),
                    ),
            )
            .when(!version_display.is_empty(), |this| {
                this.child(
                    div()
                        .debug_selector(move || format!("{id}_value"))
                        .w_full()
                        .min_w(px(0.0))
                        .text_size(theme.ui_text(14.0))
                        .font_family(UI_MONOSPACE_FONT_FAMILY)
                        .text_color(theme.colors.foreground.secondary)
                        .child(version_display),
                )
            })
            .when_some(description, |this, description| {
                this.child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child(description),
                )
            })
    }

    pub(super) fn overflow_probe_content(
        &mut self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let info_value = self.environment_value_input(
            "settings_window_overflow_info".into(),
            self.runtime_info
                .environment
                .system
                .operating_system
                .clone()
                .unwrap_or_default(),
            cx,
        );
        div()
            .id("settings_window_overflow_probe_view")
            .w_full()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .child(
                self.card("settings_window_overflow_probe_card", "Overflow probe", theme)
                    .child(self.summary_row(
                        "settings_window_overflow_summary",
                        "Deliberately long summary label for overflow coverage",
                        "Extraordinarily long monospace-friendly summary value used to verify clipping"
                            .into(),
                        false,
                        theme,
                    ))
                    .child(self.toggle_row(
                        "settings_window_overflow_toggle",
                        "Deliberately long toggle label for overflow coverage",
                        true,
                        theme,
                    ))
                    .child(self.info_row(
                        "settings_window_overflow_info",
                        "Deliberately long info label for overflow coverage",
                        info_value,
                        theme,
                    ))
                    .child(self.link_row(
                        "settings_window_overflow_link",
                        "Deliberately long link label for overflow coverage",
                        "https://github.com/Auto-Explore/GitComet/releases/tag/settings-overflow-regression"
                            .into(),
                        theme,
                    ))
                    .child(self.git_runtime_row(theme))
                    .child(self.signing_tool_row(
                        "settings_window_gpg_runtime",
                        "GPG",
                        GPG_DESCRIPTION,
                        &gpg_info(self.runtime_info.signing_tools.as_ref()),
                        theme,
                    )),
            )
    }

    pub(super) fn open_source_license_row(
        &self,
        ix: usize,
        row: crate::view::open_source_licenses_data::OpenSourceLicenseRow,
        theme: AppTheme,
    ) -> Stateful<gpui::Div> {
        let ui_scale = self.row_scale(theme);
        div()
            .id(("settings_window_open_source_license_row", ix))
            .w_full()
            .px_2()
            .py_1()
            .h(ui_scale.row_height(
                SETTINGS_LICENSE_ROW_HEIGHT_PX,
                SETTINGS_LICENSE_ROW_COMFORTABLE_HEIGHT_PX,
            ))
            .flex()
            .items_center()
            .rounded(px(theme.radii.row))
            .control_interaction(InteractionStyle::new(theme), InteractionState::default())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(ui_scale.px(SETTINGS_LICENSE_NAME_COLUMN_PX))
                            .text_size(theme.ui_text(14.0))
                            .line_clamp(1)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(row.crate_name),
                    )
                    .child(
                        div()
                            .w(ui_scale.px(SETTINGS_LICENSE_VERSION_COLUMN_PX))
                            .text_size(theme.ui_text(12.0))
                            .font_family(UI_MONOSPACE_FONT_FAMILY)
                            .text_color(theme.colors.foreground.secondary)
                            .whitespace_nowrap()
                            .child(row.version),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(theme.ui_text(12.0))
                            .font_family(UI_MONOSPACE_FONT_FAMILY)
                            .text_color(theme.colors.foreground.secondary)
                            .line_clamp(1)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(row.license),
                    ),
            )
    }

    pub(super) fn render_open_source_license_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        _cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let rows = crate::view::open_source_licenses_data::open_source_license_rows();
        let theme = this.theme;

        range
            .filter_map(|ix| rows.get(ix).copied().map(|row| (ix, row)))
            .map(|(ix, row)| {
                this.open_source_license_row(ix, row, theme)
                    .into_any_element()
            })
            .collect()
    }

    pub(super) fn render_ui_font_option_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = this.theme;
        range
            .filter_map(|ix| {
                this.font_pickers
                    .ui_options
                    .get(ix)
                    .cloned()
                    .map(|family| (ix, family))
            })
            .map(|(ix, family)| {
                this.font_option_row_for_family(
                    "settings_window_ui_font",
                    ix,
                    family.as_str(),
                    this.ui_font_family == family,
                    theme,
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                        this.set_ui_font_family(family.clone(), cx);
                    }),
                )
                .into_any_element()
            })
            .collect()
    }

    pub(super) fn render_editor_font_option_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = this.theme;
        range
            .filter_map(|ix| {
                this.font_pickers
                    .editor_options
                    .get(ix)
                    .cloned()
                    .map(|family| (ix, family))
            })
            .map(|(ix, family)| {
                this.font_option_row_for_family(
                    "settings_window_editor_font",
                    ix,
                    family.as_str(),
                    this.editor_font_family == family,
                    theme,
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                        this.set_editor_font_family(family.clone(), cx);
                    }),
                )
                .into_any_element()
            })
            .collect()
    }

    pub(super) fn render_external_editor_option_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = this.theme;
        range
            .filter_map(|ix| this.external_editor_options.get(ix).cloned())
            .map(|option| {
                let selected = match &option.kind {
                    crate::external_editor::ExternalEditorOptionKind::None => {
                        this.external_editor_setting.is_none()
                    }
                    crate::external_editor::ExternalEditorOptionKind::Detected(setting) => {
                        this.external_editor_setting.as_ref() == Some(setting)
                    }
                    crate::external_editor::ExternalEditorOptionKind::Custom => {
                        this.external_editor_is_custom()
                    }
                };
                let row = this.option_row(
                    option.id.clone(),
                    option.label.clone(),
                    option.detail.clone().map(Into::into),
                    selected,
                    theme,
                );
                match option.kind {
                    crate::external_editor::ExternalEditorOptionKind::None => row
                        .on_activate(
                            false,
                            controls::ControlActivation::Action,
                            cx.listener(|this, _e: &ClickEvent, _window, cx| {
                                this.set_external_editor_setting(None, cx);
                            }),
                        )
                        .into_any_element(),
                    crate::external_editor::ExternalEditorOptionKind::Detected(setting) => row
                        .on_activate(
                            false,
                            controls::ControlActivation::Action,
                            cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                                this.set_external_editor_setting(Some(setting.clone()), cx);
                            }),
                        )
                        .into_any_element(),
                    crate::external_editor::ExternalEditorOptionKind::Custom => row
                        .on_activate(
                            false,
                            controls::ControlActivation::Action,
                            cx.listener(|this, _e: &ClickEvent, _window, cx| {
                                this.select_custom_external_editor(cx);
                            }),
                        )
                        .into_any_element(),
                }
            })
            .collect()
    }

    pub(super) fn render_date_format_option_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = this.theme;
        range
            .filter_map(|ix| {
                DateTimeFormat::all()
                    .get(ix)
                    .copied()
                    .map(|format| (ix, format))
            })
            .map(|(_ix, format)| {
                this.option_row(
                    match format {
                        DateTimeFormat::YmdHm => "settings_window_date_format_ymd_hm",
                        DateTimeFormat::YmdHms => "settings_window_date_format_ymd_hms",
                        DateTimeFormat::DmyHm => "settings_window_date_format_dmy_hm",
                        DateTimeFormat::MdyHm => "settings_window_date_format_mdy_hm",
                    },
                    format.label(),
                    None,
                    this.date_time_format == format,
                    theme,
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                        this.set_date_time_format(format, cx);
                    }),
                )
                .into_any_element()
            })
            .collect()
    }

    pub(super) fn render_timezone_option_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = this.theme;
        range
            .filter_map(|ix| {
                Timezone::all()
                    .get(ix)
                    .copied()
                    .map(|timezone| (ix, timezone))
            })
            .map(|(_ix, timezone)| {
                this.option_row(
                    format!("settings_window_timezone_{}", timezone.key()),
                    timezone.label(),
                    components::SettingsOptionDetail::Inline(timezone.cities().into()),
                    this.timezone == timezone,
                    theme,
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                        this.set_timezone(timezone, cx);
                    }),
                )
                .into_any_element()
            })
            .collect()
    }

    pub(super) fn render_change_tracking_option_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = this.theme;
        range
            .filter_map(|ix| CHANGE_TRACKING_OPTIONS.get(ix).copied())
            .map(|(id, option, detail)| {
                this.option_row(
                    id,
                    option.label(),
                    Some(detail.into()),
                    this.change_tracking_view == option,
                    theme,
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                        this.set_change_tracking_view(option, cx);
                    }),
                )
                .into_any_element()
            })
            .collect()
    }

    pub(super) fn render_file_list_layout_option_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = this.theme;
        range
            .filter_map(|ix| FILE_LIST_LAYOUT_OPTIONS.get(ix).copied())
            .map(|(id, option, detail)| {
                this.option_row(
                    id,
                    option.label(),
                    Some(detail.into()),
                    this.file_list_layout == option,
                    theme,
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                        this.set_file_list_layout(option, cx);
                    }),
                )
                .into_any_element()
            })
            .collect()
    }

    pub(super) fn render_file_list_sort_option_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = this.theme;
        range
            .filter_map(|ix| FILE_LIST_SORT_OPTIONS.get(ix).copied())
            .map(|(id, option, detail)| {
                this.option_row(
                    id,
                    option.label(),
                    Some(detail.into()),
                    this.file_list_sort == option,
                    theme,
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                        this.set_file_list_sort(option, cx);
                    }),
                )
                .into_any_element()
            })
            .collect()
    }

    pub(super) fn render_diff_tab_size_option_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = this.theme;
        range
            .filter_map(|ix| DIFF_TAB_SIZE_OPTIONS.get(ix).copied())
            .map(|(id, size)| {
                this.option_row(
                    id,
                    format!("{size} spaces"),
                    None,
                    this.diff_tab_size == size,
                    theme,
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                        this.set_diff_tab_size(size, cx);
                    }),
                )
                .into_any_element()
            })
            .collect()
    }

    pub(super) fn render_diff_scroll_sync_option_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = this.theme;
        range
            .filter_map(|ix| DIFF_SCROLL_SYNC_OPTIONS.get(ix).copied())
            .map(|(id, option)| {
                this.option_row(
                    id,
                    option.label(),
                    components::SettingsOptionDetail::None,
                    this.diff_scroll_sync == option,
                    theme,
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                        this.set_diff_scroll_sync(option, cx);
                    }),
                )
                .into_any_element()
            })
            .collect()
    }

    pub(super) fn render_diff_view_mode_option_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = this.theme;
        range
            .filter_map(|ix| DIFF_VIEW_MODE_OPTIONS.get(ix).copied())
            .map(|(id, option)| {
                this.option_row(
                    id,
                    option.settings_label(),
                    components::SettingsOptionDetail::None,
                    this.diff_view_mode == option,
                    theme,
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                        this.set_diff_view_mode(option, cx);
                    }),
                )
                .into_any_element()
            })
            .collect()
    }

    pub(super) fn render_diff_content_mode_option_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = this.theme;
        range
            .filter_map(|ix| DIFF_CONTENT_MODE_OPTIONS.get(ix).copied())
            .map(|(id, option)| {
                this.option_row(
                    id,
                    option.label(),
                    components::SettingsOptionDetail::None,
                    this.diff_content_mode == option,
                    theme,
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                        this.set_diff_content_mode(option, cx);
                    }),
                )
                .into_any_element()
            })
            .collect()
    }

    pub(super) fn render_remote_markdown_image_option_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = this.theme;
        range
            .filter_map(|ix| REMOTE_MARKDOWN_IMAGE_OPTIONS.get(ix).copied())
            .map(|(id, option, detail)| {
                this.option_row(
                    id,
                    option.settings_label(),
                    Some(detail.into()),
                    this.remote_markdown_image_policy == option,
                    theme,
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                        this.set_remote_markdown_image_policy(option, cx);
                    }),
                )
                .into_any_element()
            })
            .collect()
    }

    pub(super) fn render_remote_protocol_option_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = this.theme;
        range
            .filter_map(|ix| REMOTE_PROTOCOL_OPTIONS.get(ix).copied())
            .map(|(id, protocol, label, detail)| {
                components::settings_checkbox_row(
                    id,
                    label,
                    detail,
                    this.remote_url_policy.allows(protocol),
                    theme,
                    this.row_scale(theme),
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                        this.toggle_remote_protocol(protocol, cx);
                    }),
                )
                .into_any_element()
            })
            .collect()
    }

    pub(super) fn card(
        &self,
        id: &'static str,
        title: &'static str,
        theme: AppTheme,
    ) -> Stateful<gpui::Div> {
        components::settings_card(id, title, theme)
    }

    /// A card whose title row ends in one compact action.
    pub(super) fn card_with_action(
        &self,
        id: &'static str,
        title: &'static str,
        action: impl IntoElement,
        theme: AppTheme,
    ) -> Stateful<gpui::Div> {
        components::settings_card_with_action(id, title, action, theme)
    }

    pub(super) fn subsection_heading(
        &self,
        id: &'static str,
        title: &'static str,
        theme: AppTheme,
    ) -> Stateful<gpui::Div> {
        components::settings_subsection_heading(id, title, theme, self.row_scale(theme))
    }

    pub(super) fn settings_nav_item(
        &self,
        category: SettingsCategory,
        selected: bool,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        components::settings_nav_item(
            category.nav_id(),
            category.icon(),
            category.label(),
            selected,
            theme,
            self.row_scale(theme),
        )
        .on_activate(
            false,
            controls::ControlActivation::Action,
            cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                this.select_category(category, cx);
            }),
        )
    }

    pub(super) fn render_settings_nav(
        &self,
        active: SettingsCategory,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let query = &self.search_query;
        let mut items = Vec::new();
        for category in SettingsCategory::ALL.iter().copied() {
            if category.matches_query(query) {
                items.push(self.settings_nav_item(
                    category,
                    self.extension_page.is_none() && category == active,
                    theme,
                    cx,
                ));
            }
        }
        items.extend(self.extension_nav_items(query, theme, cx));
        layout::navigation(
            &self.search_input,
            &self.nav_scroll,
            items,
            theme,
            self.row_scale(theme),
        )
    }
}
