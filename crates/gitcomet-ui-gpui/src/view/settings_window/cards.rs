//! Settings category cards. Each card is its own function and only the
//! visible one is built, which keeps the render stack frame small in
//! unoptimized builds.

use super::*;
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::view::branch_sidebar::section_order::SectionMove;

/// What the master switch hides, and why it is on by default.
const HIDDEN_REFS_TOOLTIP: &str = "Refs that coding agents, review systems and Git's own bookkeeping \
     write next to your branches.\nHiding them keeps All branches readable, and new ones no longer \
     rebuild the history index.";

/// The Diff card's toggle rows, each flipping one preference.
struct DiffToggleRows {
    whitespace: Stateful<gpui::Div>,
    case: Stateful<gpui::Div>,
    reveal_whitespace: Stateful<gpui::Div>,
    word_wrap: Stateful<gpui::Div>,
    line_numbers: Stateful<gpui::Div>,
    italic_comments: Stateful<gpui::Div>,
    lens: Stateful<gpui::Div>,
}

impl SettingsWindowView {
    pub(super) fn category_card(
        &mut self,
        category: SettingsCategory,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        crate::view::perf::settings_page_rendered();
        match category {
            SettingsCategory::General => self.general_card(theme, cx),
            SettingsCategory::Appearance => self.appearance_card(theme, cx),
            SettingsCategory::Workspaces => self.workspaces_card(theme, cx),
            SettingsCategory::SecurityPrivacy => self.security_privacy_card(theme, cx),
            SettingsCategory::Terminal => self.terminal_card(theme, cx),
            SettingsCategory::Sidebar => self.sidebar_card(theme, cx),
            SettingsCategory::ChangeTracking => self.change_tracking_card(theme, cx),
            SettingsCategory::Diff => self.diff_card(theme, cx),
            SettingsCategory::FileEditing => self.file_editing_card(theme, cx),
            SettingsCategory::GitLog => self.git_log_card(theme, cx),
            SettingsCategory::Remotes => self.remotes_card(theme, cx),
            SettingsCategory::LargeFiles => self.large_files_card(theme, cx),
            SettingsCategory::Tags => self.tags_card(theme, cx),
            SettingsCategory::Maintenance => self.maintenance_card(theme, cx),
            SettingsCategory::GitActivity => self.git_activity_card(theme, cx),
            SettingsCategory::GitExecutable => self.git_executable_card(theme, cx),
            SettingsCategory::Environment => self.environment_card(theme, cx),
            SettingsCategory::Links => self.links_card(theme, cx),
        }
    }

    fn general_card(
        &mut self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let card = self.card("settings_window_general", "General", theme);
        let card = self.general_integration_rows(card, theme, cx);
        let card = self.general_date_time_rows(card, theme, cx);
        #[cfg(target_os = "windows")]
        let card = self.graphics_renderer_rows(card, theme, cx);
        card
    }

    fn general_integration_rows(
        &self,
        mut general_card: Stateful<gpui::Div>,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let no_separator = gpui::rgba(0x00000000);
        let external_editor_row = self
            .summary_row(
                "settings_window_external_code_editor",
                "External code editor",
                crate::external_editor::label_for_setting(self.external_editor_setting.as_ref())
                    .into(),
                self.expanded_section == Some(SettingsSection::ExternalCodeEditor),
                theme,
            )
            .border_color(no_separator)
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::ExternalCodeEditor, cx);
                }),
            );

        let browser_open_target_row = self
            .summary_row(
                "settings_window_browser_open_target",
                "Command-line repository opens",
                self.browser_open_target.label().into(),
                self.expanded_section == Some(SettingsSection::BrowserOpenTarget),
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::BrowserOpenTarget, cx);
                }),
            );

        general_card = general_card.child(self.subsection_heading(
            "settings_window_general_integrations",
            "Integrations",
            theme,
        ));
        general_card = general_card.child(browser_open_target_row);
        if self.expanded_section == Some(SettingsSection::BrowserOpenTarget) {
            let options = crate::app::BrowserOpenTarget::ALL.map(|target| {
                (
                    target,
                    format!("settings_window_browser_open_target_{}", target.key()),
                    target.label(),
                    target.detail(),
                )
            });
            general_card = general_card.child(self.choice_list(
                "settings_window_browser_open_target_container",
                options,
                self.browser_open_target,
                Self::set_browser_open_target,
                theme,
                cx,
            ));
        }

        general_card = general_card.child(external_editor_row);
        if self.expanded_section == Some(SettingsSection::ExternalCodeEditor) {
            let id = "settings_window_external_code_editor_list_container";
            general_card = general_card.child(if self.external_editor_options_loading() {
                self.empty_dropdown_list(id, "Detecting installed editors…", theme)
            } else {
                self.dropdown_list(
                    id,
                    "settings_window_external_code_editor_scrollbar",
                    &self.external_editor_scroll,
                    SettingsOptionLayout::TwoLines,
                    uniform_list(
                        "settings_window_external_code_editor_list",
                        self.external_editor_options.len(),
                        cx.processor(Self::render_external_editor_option_rows),
                    ),
                    theme,
                )
            });
        }

        if self.external_editor_is_custom() {
            let browse_button =
                components::Button::new("settings_window_external_code_editor_browse", "Browse")
                    .style(components::ButtonStyle::Outlined)
                    .on_click(theme, cx, |this, _e, window, cx| {
                        let view = cx.weak_entity();
                        let directory = crate::view::path_prompt::folder_of_existing_entry(
                            this.external_editor_custom_path_input.read(cx).text(),
                        );
                        let rx = cx.prompt_for_paths(custom_external_editor_path_prompt_options(
                            directory,
                        ));

                        window
                            .spawn(cx, async move |cx| {
                                let result = rx.await;
                                let paths = match result {
                                    Ok(Ok(Some(paths))) => paths,
                                    Ok(Ok(None)) => return,
                                    Ok(Err(_)) | Err(_) => return,
                                };
                                let Some(path) = paths.into_iter().next() else {
                                    return;
                                };
                                let _ = view.update(cx, |this, cx| {
                                    this.apply_browsed_external_editor_path(path, cx);
                                });
                            })
                            .detach();
                    });

            general_card = general_card.child(
                self.detail_container(
                    "settings_window_external_code_editor_custom_container",
                    theme,
                )
                .child(
                    div()
                        .px_2()
                        .pt_1()
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child("Custom editor executable"),
                )
                .child(
                    div()
                        .px_2()
                        .pb_1()
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .child(self.external_editor_custom_path_input.clone()),
                        )
                        .child(browse_button),
                )
                .child(
                    div()
                        .px_2()
                        .pt_1()
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child("Arguments"),
                )
                .child(
                    div()
                        .px_2()
                        .pb_1()
                        .w_full()
                        .min_w(px(0.0))
                        .child(self.external_editor_custom_arguments_input.clone()),
                ),
            );
        }
        general_card
    }

    fn general_date_time_rows(
        &self,
        mut general_card: Stateful<gpui::Div>,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let no_separator = gpui::rgba(0x00000000);
        let date_format_row = self
            .summary_row(
                "settings_window_date_format",
                "Date format",
                self.date_time_format.label().into(),
                self.expanded_section == Some(SettingsSection::DateFormat),
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::DateFormat, cx);
                }),
            );

        let timezone_row = self
            .summary_row(
                "settings_window_timezone",
                "Date timezone",
                self.timezone.label().into(),
                self.expanded_section == Some(SettingsSection::Timezone),
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::Timezone, cx);
                }),
            );

        let show_timezone_row = self
            .toggle_row(
                "settings_window_show_timezone",
                "Show timezone",
                self.show_timezone,
                theme,
            )
            .border_color(no_separator)
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.set_show_timezone(!this.show_timezone, cx);
                }),
            );

        general_card = general_card
            .child(self.subsection_heading(
                "settings_window_general_date_time",
                "Date & Time",
                theme,
            ))
            .child(date_format_row);
        if self.expanded_section == Some(SettingsSection::DateFormat) {
            general_card = general_card.child(self.dropdown_list(
                "settings_window_date_format_list_container",
                "settings_window_date_format_scrollbar",
                &self.date_format_scroll,
                SettingsOptionLayout::SingleLine,
                uniform_list(
                    "settings_window_date_format_list",
                    DateTimeFormat::all().len(),
                    cx.processor(Self::render_date_format_option_rows),
                ),
                theme,
            ));
        }

        general_card = general_card.child(timezone_row);
        if self.expanded_section == Some(SettingsSection::Timezone) {
            general_card = general_card.child(self.dropdown_list(
                "settings_window_timezone_list_container",
                "settings_window_timezone_scrollbar",
                &self.timezone_scroll,
                SettingsOptionLayout::SingleLine,
                uniform_list(
                    "settings_window_timezone_list",
                    Timezone::all().len(),
                    cx.processor(Self::render_timezone_option_rows),
                ),
                theme,
            ));
        }

        general_card = general_card.child(show_timezone_row);
        general_card
    }

    fn terminal_card(&self, theme: AppTheme, cx: &mut gpui::Context<Self>) -> Stateful<gpui::Div> {
        let no_separator = gpui::rgba(0x00000000);
        let terminal_external_row = self
            .summary_row(
                "settings_window_terminal_external",
                "External terminal",
                self.terminal_preferences.external_summary().into(),
                self.expanded_section == Some(SettingsSection::TerminalExternal),
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::TerminalExternal, cx);
                }),
            );

        let terminal_button_row = self
            .summary_row(
                "settings_window_terminal_button",
                "Terminal button opens",
                self.terminal_preferences
                    .terminal_button_target
                    .label()
                    .into(),
                self.expanded_section == Some(SettingsSection::TerminalButton),
                theme,
            )
            .border_color(no_separator)
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::TerminalButton, cx);
                }),
            );

        let mut terminal_card = self.card("settings_window_terminal_card", "Terminal", theme);

        terminal_card = terminal_card.child(terminal_external_row);
        if self.expanded_section == Some(SettingsSection::TerminalExternal) {
            terminal_card = terminal_card
                .child(
                    div()
                        .px_2()
                        .pb_1()
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child(
                            "System default is best effort. Use a custom launcher for predictable cross-platform behavior.",
                        ),
                )
                .child(self.choice_list(
                    "settings_window_terminal_external_list",
                    [
                        (
                            ExternalTerminalMode::SystemDefault,
                            "settings_window_terminal_external_default",
                            ExternalTerminalMode::SystemDefault.label(),
                            "Use the platform default when possible",
                        ),
                        (
                            ExternalTerminalMode::CustomProgram,
                            "settings_window_terminal_external_custom",
                            ExternalTerminalMode::CustomProgram.label(),
                            "Choose a launcher and explicit arguments",
                        ),
                    ],
                    self.terminal_preferences.external_terminal_mode,
                    Self::set_external_terminal_mode,
                    theme,
                    cx,
                ));

            if self.terminal_preferences.external_terminal_mode
                == ExternalTerminalMode::CustomProgram
            {
                terminal_card = terminal_card
                    .child(
                        div()
                            .px_2()
                            .pt_1()
                            .text_size(theme.ui_text(12.0))
                            .text_color(theme.colors.foreground.secondary)
                            .child("Program"),
                    )
                    .child(
                        div()
                            .px_2()
                            .pb_1()
                            .w_full()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .child(self.terminal_external_program_input.clone()),
                            )
                            .child(
                                components::Button::new(
                                    "settings_window_terminal_external_browse",
                                    "Browse",
                                )
                                .style(components::ButtonStyle::Outlined)
                                .on_click(
                                    theme,
                                    cx,
                                    |this, _e, window, cx| {
                                        this.browse_terminal_program_input(
                                            TerminalProgramInputTarget::ExternalTerminal,
                                            window,
                                            cx,
                                        );
                                    },
                                ),
                            ),
                    )
                    .child(
                        div()
                            .px_2()
                            .pt_1()
                            .text_size(theme.ui_text(12.0))
                            .text_color(theme.colors.foreground.secondary)
                            .child("Arguments"),
                    )
                    .child(
                        div()
                            .px_2()
                            .pb_1()
                            .w_full()
                            .min_w(px(0.0))
                            .child(self.terminal_external_args_input.clone()),
                    )
                    .child(
                        div()
                            .px_2()
                            .pb_1()
                            .text_size(theme.ui_text(12.0))
                            .text_color(theme.colors.foreground.secondary)
                            .child(
                                "One argument per line. Use {cwd} and {repo_name} placeholders.",
                            ),
                    )
                    .child(
                        div()
                            .px_2()
                            .pb_1()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                components::Button::new(
                                    "settings_window_terminal_external_save",
                                    "Save",
                                )
                                .style(components::ButtonStyle::Filled)
                                .on_click(
                                    theme,
                                    cx,
                                    |this, _e, _w, cx| {
                                        this.save_terminal_external_draft(cx);
                                    },
                                ),
                            )
                            .child(
                                components::Button::new(
                                    "settings_window_terminal_external_reset",
                                    "Reset",
                                )
                                .style(components::ButtonStyle::Outlined)
                                .on_click(
                                    theme,
                                    cx,
                                    |this, _e, _w, cx| {
                                        this.reset_terminal_external_draft(cx);
                                    },
                                ),
                            )
                            .child(
                                components::Button::new(
                                    "settings_window_terminal_external_test",
                                    "Test launch",
                                )
                                .style(components::ButtonStyle::Outlined)
                                .on_click(
                                    theme,
                                    cx,
                                    |this, _e, _w, cx| {
                                        this.test_terminal_launch_from_draft(cx);
                                    },
                                ),
                            ),
                    );
            }
        }

        terminal_card = terminal_card.child(terminal_button_row);
        if self.expanded_section == Some(SettingsSection::TerminalButton) {
            terminal_card = terminal_card
                .child(
                    div()
                        .px_2()
                        .pb_1()
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child("Each option can have its own global shortcut."),
                )
                .child(self.plain_choice_list(
                    "settings_window_terminal_button_list",
                    [
                        (
                            TerminalButtonTarget::Embedded,
                            "settings_window_terminal_button_embedded",
                            TerminalButtonTarget::Embedded.label(),
                        ),
                        (
                            TerminalButtonTarget::External,
                            "settings_window_terminal_button_external",
                            TerminalButtonTarget::External.label(),
                        ),
                    ],
                    self.terminal_preferences.terminal_button_target,
                    Self::set_terminal_button_target,
                    theme,
                    cx,
                ));
        }

        if let Some(status) = self.terminal_status.clone() {
            terminal_card = terminal_card.child(
                div()
                    .px_2()
                    .pt_1()
                    .text_size(theme.ui_text(12.0))
                    .text_color(if status.is_error {
                        theme.colors.status.danger.foreground
                    } else {
                        theme.colors.status.success.foreground
                    })
                    .child(status.text),
            );
        }
        terminal_card
    }

    fn security_privacy_card(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let no_separator = gpui::rgba(0x00000000);
        let allowed_remote_protocols_row = self
            .summary_row(
                "settings_window_allowed_remote_protocols",
                "Allowed remote protocols",
                remote_url_policy_settings_label(self.remote_url_policy).into(),
                self.expanded_section == Some(SettingsSection::AllowedRemoteProtocols),
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::AllowedRemoteProtocols, cx);
                }),
            );

        let remote_markdown_images_row = self
            .summary_row(
                "settings_window_remote_markdown_images",
                "Remote Markdown images",
                self.remote_markdown_image_policy.settings_label().into(),
                self.expanded_section == Some(SettingsSection::RemoteMarkdownImages),
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::RemoteMarkdownImages, cx);
                }),
            );

        let update_check_locked = crate::view::update_checks_disabled_by_environment();
        let update_check_id = "settings_window_check_for_updates_on_startup";
        let update_check_label = "Automatically check for updates on startup";
        let update_check_row = if update_check_locked {
            self.disabled_toggle_row(
                update_check_id,
                update_check_label,
                false,
                "GITCOMET_NO_UPDATE_CHECK disables automatic update checks.",
                theme,
            )
        } else {
            self.toggle_row(
                update_check_id,
                update_check_label,
                self.check_for_updates_on_startup,
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.set_check_for_updates_on_startup(!this.check_for_updates_on_startup, cx);
                }),
            )
        }
        .border_color(no_separator);

        let mut security_privacy_card = self
            .card(
                "settings_window_security_privacy_card",
                "Security / Privacy",
                theme,
            )
            .child(
                div()
                    .p_2()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(
                        "Only selected built-in URL protocols may be passed to Git. Custom remote helpers stay blocked. Local paths and SCP-style SSH locations remain available.",
                    ),
            )
            .child(allowed_remote_protocols_row);

        if self.expanded_section == Some(SettingsSection::AllowedRemoteProtocols) {
            security_privacy_card = security_privacy_card.child(self.dropdown_list(
                "settings_window_remote_protocols_list_container",
                "settings_window_remote_protocols_scrollbar",
                &self.remote_protocols_scroll,
                SettingsOptionLayout::TwoLines,
                uniform_list(
                    "settings_window_remote_protocols_list",
                    REMOTE_PROTOCOL_OPTIONS.len(),
                    cx.processor(Self::render_remote_protocol_option_rows),
                ),
                theme,
            ));
        }

        security_privacy_card = security_privacy_card
            .child(
                div()
                    .p_2()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(
                        "Repository-controlled HTTP/HTTPS images can act as tracking pixels and reveal that you opened a document. Safe relative images from the repository continue to load in every mode.",
                    ),
            )
            .child(remote_markdown_images_row);

        if self.expanded_section == Some(SettingsSection::RemoteMarkdownImages) {
            security_privacy_card = security_privacy_card.child(self.dropdown_list(
                "settings_window_remote_markdown_images_list_container",
                "settings_window_remote_markdown_images_scrollbar",
                &self.remote_markdown_images_scroll,
                SettingsOptionLayout::TwoLines,
                uniform_list(
                    "settings_window_remote_markdown_images_list",
                    REMOTE_MARKDOWN_IMAGE_OPTIONS.len(),
                    cx.processor(Self::render_remote_markdown_image_option_rows),
                ),
                theme,
            ));
        }

        // A product without an update source has nothing to toggle.
        if !crate::view::update_checks_available() {
            return security_privacy_card;
        }
        security_privacy_card = security_privacy_card.child(update_check_row);
        if update_check_locked {
            security_privacy_card = security_privacy_card.child(
                div()
                    .id("settings_window_update_check_environment_note")
                    .px_2()
                    .pb_3()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(
                        format!(
                            "Disabled by GITCOMET_NO_UPDATE_CHECK. Remove the environment variable and restart {} to change this setting.",
                            crate::view::product_name()
                        ),
                    ),
            );
        }
        security_privacy_card
    }

    fn change_tracking_card(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let no_separator = gpui::rgba(0x00000000);
        let change_tracking_row = self
            .summary_row(
                "settings_window_change_tracking",
                "Untracked files",
                self.change_tracking_view.settings_label().into(),
                self.expanded_section == Some(SettingsSection::ChangeTracking),
                theme,
            )
            .border_color(no_separator)
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::ChangeTracking, cx);
                }),
            );

        let file_list_layout_row = self
            .summary_row(
                "settings_window_file_list_layout",
                "Changed-file lists",
                self.file_list_layout.label().into(),
                self.expanded_section == Some(SettingsSection::FileListLayout),
                theme,
            )
            .border_color(no_separator)
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::FileListLayout, cx);
                }),
            );

        let file_list_sort_row = self
            .summary_row(
                "settings_window_file_list_sort",
                "Changed-file sort",
                self.file_list_sort.label().into(),
                self.expanded_section == Some(SettingsSection::FileListSort),
                theme,
            )
            .border_color(no_separator)
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::FileListSort, cx);
                }),
            );

        let mut change_tracking_card = self
            .card(
                "settings_window_change_tracking_card",
                "Change tracking",
                theme,
            )
            .child(change_tracking_row);

        if self.expanded_section == Some(SettingsSection::ChangeTracking) {
            change_tracking_card = change_tracking_card.child(self.dropdown_list(
                "settings_window_change_tracking_list_container",
                "settings_window_change_tracking_scrollbar",
                &self.change_tracking_scroll,
                SettingsOptionLayout::TwoLines,
                uniform_list(
                    "settings_window_change_tracking_list",
                    CHANGE_TRACKING_OPTIONS.len(),
                    cx.processor(Self::render_change_tracking_option_rows),
                ),
                theme,
            ));
        }

        change_tracking_card = change_tracking_card.child(file_list_layout_row);

        if self.expanded_section == Some(SettingsSection::FileListLayout) {
            change_tracking_card = change_tracking_card.child(self.dropdown_list(
                "settings_window_file_list_layout_list_container",
                "settings_window_file_list_layout_scrollbar",
                &self.file_list_layout_scroll,
                SettingsOptionLayout::TwoLines,
                uniform_list(
                    "settings_window_file_list_layout_list",
                    FILE_LIST_LAYOUT_OPTIONS.len(),
                    cx.processor(Self::render_file_list_layout_option_rows),
                ),
                theme,
            ));
        }

        change_tracking_card = change_tracking_card.child(file_list_sort_row);

        if self.expanded_section == Some(SettingsSection::FileListSort) {
            change_tracking_card = change_tracking_card.child(self.dropdown_list(
                "settings_window_file_list_sort_list_container",
                "settings_window_file_list_sort_scrollbar",
                &self.file_list_sort_scroll,
                SettingsOptionLayout::TwoLines,
                uniform_list(
                    "settings_window_file_list_sort_list",
                    FILE_LIST_SORT_OPTIONS.len(),
                    cx.processor(Self::render_file_list_sort_option_rows),
                ),
                theme,
            ));
        }
        change_tracking_card
            .children(self.open_next_file_rows(no_separator, theme, cx))
            .children(self.commit_message_rows(no_separator, theme, cx))
            .children(self.follow_submodule_pointers_rows(no_separator, theme, cx))
    }

    /// The setting that opens the next file once the open one has no changes
    /// left, and its help.
    fn open_next_file_rows(
        &self,
        no_separator: gpui::Rgba,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> [AnyElement; 2] {
        [
            self.toggle_row(
                "settings_window_open_next_file_after_last_change",
                "Automatically open the next file when the current one has no changes left",
                self.open_next_file_after_last_change,
                theme,
            )
            .border_color(no_separator)
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.set_open_next_file_after_last_change(
                        !this.open_next_file_after_last_change,
                        cx,
                    );
                }),
            )
            .into_any_element(),
            div()
                .debug_selector(|| {
                    "settings_window_open_next_file_after_last_change_help".to_string()
                })
                .px_2()
                .pb_2()
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .child(
                    "When S, U, the gutter buttons, a diff menu or Discard leaves the open file with no changes in its list, the diff opens the next file in that list, or the previous one at the end. When off, the diff stays on the file, or closes if you discarded the whole file. Space and the Stage/Unstage button move to the next file either way.",
                )
                .into_any_element(),
        ]
    }

    /// The commit message's column limits, their error, and wrapping.
    fn commit_message_rows(
        &self,
        no_separator: gpui::Rgba,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = vec![
            self.info_row(
                "settings_window_commit_summary_warning",
                "Commit summary warning (columns)",
                div()
                    .w(ui_scale::design_px(NUMBER_INPUT_WIDTH_PX, cx))
                    .child(self.commit_summary_warning_input.clone()),
                theme,
            )
            .into_any_element(),
            self.info_row(
                "settings_window_commit_line_limit",
                "Commit message line limit (columns)",
                div()
                    .w(ui_scale::design_px(NUMBER_INPUT_WIDTH_PX, cx))
                    .child(self.commit_line_limit_input.clone()),
                theme,
            )
            .into_any_element(),
        ];
        if let Some(error) = self.commit_limit_error {
            rows.push(
                self.field_error("settings_window_commit_limit_error", error, theme)
                    .into_any_element(),
            );
        }
        rows.push(
            self.toggle_row(
                "settings_window_commit_message_auto_wrap",
                "Wrap commit descriptions as you type",
                self.commit_message_auto_wrap,
                theme,
            )
            .border_color(no_separator)
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.set_commit_message_auto_wrap(!this.commit_message_auto_wrap, cx);
                }),
            )
            .into_any_element(),
        );
        rows
    }

    /// The setting that moves submodules after a checkout, and its help.
    fn follow_submodule_pointers_rows(
        &self,
        no_separator: gpui::Rgba,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> [AnyElement; 2] {
        [
            self.toggle_row(
                "settings_window_follow_submodule_pointers",
                "Move submodules to their new commits",
                self.follow_submodule_pointers,
                theme,
            )
            .border_color(no_separator)
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.set_follow_submodule_pointers(!this.follow_submodule_pointers, cx);
                }),
            )
            .into_any_element(),
            div()
                .debug_selector(|| "settings_window_follow_submodule_pointers_help".to_string())
                .px_2()
                .pb_2()
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .child(
                    "When a checkout (Create branch and checkout too), pull, merge, hard reset, or stash apply, pop or branch changes the commit a repository records for a submodule, check that submodule out at the new commit if it matched the old one. A submodule with uncommitted changes stays where it is. Skipped when Git's submodule.recurse is set, since Git moves submodules itself.",
                )
                .into_any_element(),
        ]
    }

    /// The Diff card's toggle rows, in the order the card shows them.
    fn diff_toggle_rows(&self, theme: AppTheme, cx: &mut gpui::Context<Self>) -> DiffToggleRows {
        let toggle = |id: &'static str,
                      label: &'static str,
                      enabled: bool,
                      action: fn(&mut Self, &mut gpui::Context<Self>)| {
            self.toggle_row(id, label, enabled, theme).on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(move |this, _e: &ClickEvent, _window, cx| action(this, cx)),
            )
        };
        DiffToggleRows {
            whitespace: toggle(
                "settings_window_diff_whitespace_mode",
                "Show whitespace changes",
                self.diff_whitespace_mode == DiffWhitespaceMode::Show,
                |this, cx| this.set_diff_whitespace_mode(this.diff_whitespace_mode.toggled(), cx),
            ),
            case: toggle(
                "settings_window_diff_case_mode",
                "Ignore case",
                self.diff_case_mode == DiffCaseMode::Ignore,
                |this, cx| this.set_diff_case_mode(this.diff_case_mode.toggled(), cx),
            ),
            reveal_whitespace: toggle(
                "settings_window_diff_reveal_whitespace_chars",
                "Reveal whitespace characters",
                self.diff_reveal_whitespace_chars,
                |this, cx| {
                    this.set_diff_reveal_whitespace_chars(!this.diff_reveal_whitespace_chars, cx)
                },
            ),
            word_wrap: toggle(
                "settings_window_diff_word_wrap",
                "Word wrap",
                self.diff_word_wrap,
                |this, cx| this.set_diff_word_wrap(!this.diff_word_wrap, cx),
            ),
            line_numbers: toggle(
                "settings_window_diff_show_line_numbers",
                "Show line numbers",
                self.diff_show_line_numbers,
                |this, cx| this.set_diff_show_line_numbers(!this.diff_show_line_numbers, cx),
            ),
            italic_comments: toggle(
                "settings_window_diff_italic_comments",
                "Render comments as italic",
                self.appearance_metrics.italic_comments,
                |this, cx| this.set_italic_comments(!this.appearance_metrics.italic_comments, cx),
            ),
            lens: toggle(
                "settings_window_diff_lens",
                "Show Diff Lens",
                self.diff_lens,
                |this, cx| this.set_diff_lens(!this.diff_lens, cx),
            ),
        }
    }

    fn diff_card(&self, theme: AppTheme, cx: &mut gpui::Context<Self>) -> Stateful<gpui::Div> {
        let diff_scroll_sync_row = self
            .summary_row(
                "settings_window_diff_scroll_sync",
                "Scroll sync",
                self.diff_scroll_sync.label().into(),
                self.expanded_section == Some(SettingsSection::Diff),
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::Diff, cx);
                }),
            );

        let diff_content_mode_row = self
            .summary_row(
                "settings_window_diff_content_mode",
                "Diff mode",
                self.diff_content_mode.settings_label().into(),
                self.expanded_section == Some(SettingsSection::DiffContentMode),
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::DiffContentMode, cx);
                }),
            );

        let rows = self.diff_toggle_rows(theme, cx);
        let diff_tab_size_row = self
            .summary_row(
                "settings_window_diff_tab_size",
                "Tab size",
                format!("{} spaces", self.diff_tab_size).into(),
                self.expanded_section == Some(SettingsSection::DiffTabSize),
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::DiffTabSize, cx);
                }),
            );

        let mut diff_card = self
            .card("settings_window_diff_card", "Diff", theme)
            .child(self.diff_engine_row(theme, cx));
        if self.expanded_section == Some(SettingsSection::DiffEngine) {
            let engines = DiffEngine::ALL.map(|engine| {
                let detail = match engine {
                    DiffEngine::LineByLine => "Compare changed lines and words",
                    DiffEngine::Difftastic => "Compare syntax; works in Split and Inline views",
                };
                (
                    engine,
                    format!("settings_window_diff_engine_{}", engine.key()),
                    engine.label(),
                    detail,
                )
            });
            diff_card = diff_card.child(self.choice_list(
                "settings_window_diff_engine_list",
                engines,
                self.diff_engine,
                Self::set_diff_engine,
                theme,
                cx,
            ));
        }
        diff_card = diff_card.child(diff_content_mode_row);

        if self.expanded_section == Some(SettingsSection::DiffContentMode) {
            diff_card = diff_card.child(self.dropdown_list(
                "settings_window_diff_content_mode_list_container",
                "settings_window_diff_content_mode_scrollbar",
                &self.diff_content_mode_scroll,
                SettingsOptionLayout::SingleLine,
                uniform_list(
                    "settings_window_diff_content_mode_list",
                    DIFF_CONTENT_MODE_OPTIONS.len(),
                    cx.processor(Self::render_diff_content_mode_option_rows),
                ),
                theme,
            ));
        }

        let diff_view_mode_row = self
            .summary_row(
                "settings_window_diff_view_mode",
                "View mode",
                self.diff_view_mode.settings_label().into(),
                self.expanded_section == Some(SettingsSection::DiffViewMode),
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::DiffViewMode, cx);
                }),
            );

        diff_card = diff_card.child(diff_view_mode_row);

        if self.expanded_section == Some(SettingsSection::DiffViewMode) {
            diff_card = diff_card.child(self.dropdown_list(
                "settings_window_diff_view_mode_list_container",
                "settings_window_diff_view_mode_scrollbar",
                &self.diff_view_mode_scroll,
                SettingsOptionLayout::SingleLine,
                uniform_list(
                    "settings_window_diff_view_mode_list",
                    DIFF_VIEW_MODE_OPTIONS.len(),
                    cx.processor(Self::render_diff_view_mode_option_rows),
                ),
                theme,
            ));
        }

        diff_card = diff_card
            .child(rows.whitespace)
            .child(rows.case)
            .child(rows.reveal_whitespace)
            .child(rows.word_wrap)
            .child(diff_tab_size_row);

        if self.expanded_section == Some(SettingsSection::DiffTabSize) {
            diff_card = diff_card.child(self.dropdown_list(
                "settings_window_diff_tab_size_list_container",
                "settings_window_diff_tab_size_scrollbar",
                &self.diff_tab_size_scroll,
                SettingsOptionLayout::SingleLine,
                uniform_list(
                    "settings_window_diff_tab_size_list",
                    DIFF_TAB_SIZE_OPTIONS.len(),
                    cx.processor(Self::render_diff_tab_size_option_rows),
                ),
                theme,
            ));
        }

        diff_card = diff_card
            .child(rows.line_numbers)
            .child(rows.italic_comments)
            .children(self.diff_palette_rows(theme, cx))
            .child(rows.lens)
            .child(diff_scroll_sync_row);

        if self.expanded_section == Some(SettingsSection::Diff) {
            diff_card = diff_card.child(self.dropdown_list(
                "settings_window_diff_scroll_sync_list_container",
                "settings_window_diff_scroll_sync_scrollbar",
                &self.diff_scroll_sync_scroll,
                SettingsOptionLayout::SingleLine,
                uniform_list(
                    "settings_window_diff_scroll_sync_list",
                    DIFF_SCROLL_SYNC_OPTIONS.len(),
                    cx.processor(Self::render_diff_scroll_sync_option_rows),
                ),
                theme,
            ));
        }
        diff_card.children(self.external_tool_settings(theme, cx))
    }

    /// The Diff colors row, then its choices while the row is expanded.
    fn diff_palette_rows(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> impl Iterator<Item = Stateful<gpui::Div>> + use<> {
        let selected = self.appearance_metrics.diff_palette;
        let expanded = self.expanded_section == Some(SettingsSection::DiffPalette);
        let row = self
            .summary_row(
                "settings_window_diff_palette",
                "Diff colors",
                selected.label().into(),
                expanded,
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_section(SettingsSection::DiffPalette, cx)
                }),
            );
        let choices = expanded.then(|| {
            let palettes = DiffPalette::ALL.map(|palette| {
                let detail = match palette {
                    DiffPalette::RedGreen => "Removed lines in red, added lines in green",
                    DiffPalette::OrangeBlue => {
                        "Removed lines in orange, added lines in blue, for red-green color blindness"
                    }
                };
                (
                    palette,
                    format!("settings_window_diff_palette_{}", palette.key()),
                    palette.label(),
                    detail,
                )
            });
            self.choice_list(
                "settings_window_diff_palette_list",
                palettes,
                selected,
                Self::set_diff_palette,
                theme,
                cx,
            )
        });
        std::iter::once(row).chain(choices)
    }

    fn diff_engine_row(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        self.summary_row(
            "settings_window_diff_engine",
            "Diff engine",
            self.diff_engine.label().into(),
            self.expanded_section == Some(SettingsSection::DiffEngine),
            theme,
        )
        .on_activate(
            false,
            controls::ControlActivation::Action,
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_section(SettingsSection::DiffEngine, cx)
            }),
        )
    }

    fn external_tool_settings(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> [Stateful<gpui::Div>; 2] {
        [ExternalTool::Diff, ExternalTool::Merge]
            .map(|kind| self.external_tool_row(kind, theme, cx))
    }

    fn external_tool_row(
        &self,
        kind: ExternalTool,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        use gitcomet_core::external_tool::{DifftoolCommand, MergetoolCommand};
        let command = kind.current(cx);
        let (field, id, reset_id, label, hint) = match kind {
            ExternalTool::Diff => (
                &self.external_diff,
                "settings_window_external_diff_tool",
                "settings_window_external_diff_reset",
                "External diff command",
                if command.is_none() {
                    "Uses Git’s diff.guitool, then diff.tool. Enter a command such as meld $1 $2 to override it."
                } else {
                    "$1 is the old file and $2 is the new file. Use a command that waits until you close the comparison."
                },
            ),
            ExternalTool::Merge => (
                &self.external_merge,
                "settings_window_external_merge_tool",
                "settings_window_external_merge_reset",
                "External merge command",
                if command.is_none() {
                    "Uses Git’s merge.tool or merge.guitool. Enter a command such as kdiff3 $1 $2 $3 -o $4 to override it."
                } else {
                    "$1 is base, $2 is ours and $3 is theirs. Write the result to $4 and wait until the merge is complete."
                },
            ),
        };
        let error = field.save_error.as_deref().or_else(|| {
            command.and_then(|text| match kind {
                ExternalTool::Diff => DifftoolCommand::parse(text).err(),
                ExternalTool::Merge => MergetoolCommand::parse(text).err(),
            })
        });
        let input = field.input.clone();
        let reset = components::Button::new(reset_id, "Use Git default")
            .style(components::ButtonStyle::Outlined)
            .disabled_when(command.is_none(), "This tool already uses the Git default.")
            .on_click(theme, cx, move |_, _, _, cx| {
                input.update(cx, |input, cx| input.set_text("", cx));
            });
        self.detail_container(id, theme)
            .child(
                div()
                    .px_2()
                    .pt_1()
                    .text_size(theme.ui_text(14.0))
                    .child(label),
            )
            .child(
                div()
                    .px_2()
                    .py_1()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w(px(0.0)).child(field.input.clone()))
                    .child(reset),
            )
            .child(
                div()
                    .px_2()
                    .pb_1()
                    .text_size(theme.ui_text(12.0))
                    .text_color(if error.is_some() {
                        theme.colors.status.danger.foreground
                    } else {
                        theme.colors.foreground.secondary
                    })
                    .child(error.unwrap_or(hint).to_owned()),
            )
    }

    fn file_editing_card(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let no_separator = gpui::rgba(0x00000000);
        self.card("settings_window_file_editing_card", "File editing", theme)
            .child(
                self.toggle_row(
                    "settings_window_auto_save_file_edits",
                    "Auto-save edits",
                    self.auto_save_file_edits,
                    theme,
                )
                .border_color(no_separator)
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(|this, _e: &ClickEvent, _window, cx| {
                        this.set_auto_save_file_edits(!this.auto_save_file_edits, cx);
                    }),
                ),
            )
    }

    fn git_log_card(&self, theme: AppTheme, cx: &mut gpui::Context<Self>) -> Stateful<gpui::Div> {
        let no_separator = gpui::rgba(0x00000000);
        let history_default_mode_row = self
            .summary_row(
                "settings_window_git_log_default_mode",
                "Default history mode",
                crate::view::history_mode::history_mode_label(self.default_history_mode).into(),
                self.expanded_section == Some(SettingsSection::GitLogDefaultMode),
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::GitLogDefaultMode, cx);
                }),
            );

        let history_columns_row = self
            .summary_row(
                "settings_window_git_log_columns",
                "History columns",
                history_columns_settings_label(
                    self.history_show_graph,
                    self.history_show_author,
                    self.history_show_date,
                    self.history_show_sha,
                ),
                self.expanded_section == Some(SettingsSection::GitLogColumns),
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::GitLogColumns, cx);
                }),
            );

        let highlight_commit_chain_row = self
            .toggle_row(
                "settings_window_git_log_highlight_commit_chain",
                "Highlight selected commit lane",
                self.history_highlight_commit_chain,
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.set_history_highlight_commit_chain(
                        !this.history_highlight_commit_chain,
                        cx,
                    );
                }),
            );

        let files_follow_selected_commit_row = self
            .toggle_row(
                "settings_window_git_log_files_follow_selected_commit",
                "Follow selected commit while file browsing",
                self.files_follow_selected_commit,
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.set_files_follow_selected_commit(!this.files_follow_selected_commit, cx);
                }),
            );

        let relative_dates_row = self
            .toggle_row(
                "settings_window_git_log_relative_dates",
                "Relative dates in history view",
                self.history_relative_dates,
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.set_history_relative_dates(!this.history_relative_dates, cx);
                }),
            );

        let verify_commit_signatures_row = self
            .toggle_row(
                "settings_window_git_log_verify_signatures",
                "Verify commit signatures",
                self.history_verify_commit_signatures,
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.set_verify_commit_signatures(!this.history_verify_commit_signatures, cx);
                }),
            );

        let show_history_tags_row = self
            .toggle_row(
                "settings_window_git_log_show_tags",
                "Show tags in history view",
                self.history_show_tags,
                theme,
            )
            .border_color(no_separator)
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.set_history_show_tags(!this.history_show_tags, cx);
                }),
            );

        let mut git_log_card = self
            .card("settings_window_git_log_card", "Git log", theme)
            .child(history_default_mode_row);

        if self.expanded_section == Some(SettingsSection::GitLogDefaultMode) {
            let modes = crate::view::history_mode::history_mode_ui_specs()
                .iter()
                .map(|spec| {
                    (
                        spec.mode,
                        spec.settings_row_id,
                        spec.label,
                        spec.settings_description,
                    )
                });
            let mode_container = self.choice_list(
                "settings_window_git_log_default_mode_container",
                modes,
                self.default_history_mode,
                Self::set_default_history_mode,
                theme,
                cx,
            );
            git_log_card = git_log_card.child(
                mode_container.child(
                    div()
                        .px_2()
                        .pb_1()
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child(
                            "Applies when opening repositories that do not already have a saved history mode.",
                        ),
                ),
            );
        }

        git_log_card = git_log_card.child(
            self.summary_row(
                "settings_window_git_log_branch_names",
                "Branch names",
                self.history_branch_names.settings_label().into(),
                self.expanded_section == Some(SettingsSection::GitLogBranchNames),
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::GitLogBranchNames, cx);
                }),
            ),
        );
        if self.expanded_section == Some(SettingsSection::GitLogBranchNames) {
            let mut options =
                self.detail_container("settings_window_git_log_branch_names_container", theme);
            for (mode, id) in [
                (
                    HistoryBranchNamesMode::SeparateColumn,
                    "settings_window_git_log_branch_names_separate",
                ),
                (
                    HistoryBranchNamesMode::Inline,
                    "settings_window_git_log_branch_names_inline",
                ),
            ] {
                options = options.child(
                    self.option_row(
                        id,
                        mode.settings_label(),
                        None,
                        self.history_branch_names == mode,
                        theme,
                    )
                    .on_activate(
                        false,
                        controls::ControlActivation::Action,
                        cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                            this.set_history_branch_names(mode, cx);
                        }),
                    ),
                );
            }
            git_log_card = git_log_card.child(options);
        }

        git_log_card = self.git_log_hidden_refs_rows(git_log_card, theme, cx);
        git_log_card = git_log_card.child(history_columns_row);

        if self.expanded_section == Some(SettingsSection::GitLogColumns) {
            git_log_card = git_log_card.child(
                self.detail_container("settings_window_git_log_columns_container", theme)
                    .child(
                        self.toggle_row(
                            "settings_window_git_log_column_graph",
                            "Graph",
                            self.history_show_graph,
                            theme,
                        )
                        .on_activate(
                            false,
                            controls::ControlActivation::Action,
                            cx.listener(|this, _e: &ClickEvent, _window, cx| {
                                this.set_history_column_preferences(
                                    !this.history_show_graph,
                                    this.history_show_author,
                                    this.history_show_date,
                                    this.history_show_sha,
                                    cx,
                                );
                            }),
                        ),
                    )
                    .child(
                        self.toggle_row(
                            "settings_window_git_log_column_author",
                            "Author",
                            self.history_show_author,
                            theme,
                        )
                        .on_activate(
                            false,
                            controls::ControlActivation::Action,
                            cx.listener(|this, _e: &ClickEvent, _window, cx| {
                                this.set_history_column_preferences(
                                    this.history_show_graph,
                                    !this.history_show_author,
                                    this.history_show_date,
                                    this.history_show_sha,
                                    cx,
                                );
                            }),
                        ),
                    )
                    .child(
                        self.toggle_row(
                            "settings_window_git_log_column_date",
                            "Commit date",
                            self.history_show_date,
                            theme,
                        )
                        .on_activate(
                            false,
                            controls::ControlActivation::Action,
                            cx.listener(|this, _e: &ClickEvent, _window, cx| {
                                this.set_history_column_preferences(
                                    this.history_show_graph,
                                    this.history_show_author,
                                    !this.history_show_date,
                                    this.history_show_sha,
                                    cx,
                                );
                            }),
                        ),
                    )
                    .child(
                        self.toggle_row(
                            "settings_window_git_log_column_sha",
                            "SHA",
                            self.history_show_sha,
                            theme,
                        )
                        .on_activate(
                            false,
                            controls::ControlActivation::Action,
                            cx.listener(|this, _e: &ClickEvent, _window, cx| {
                                this.set_history_column_preferences(
                                    this.history_show_graph,
                                    this.history_show_author,
                                    this.history_show_date,
                                    !this.history_show_sha,
                                    cx,
                                );
                            }),
                        ),
                    )
                    .child(
                        div()
                            .px_2()
                            .pb_1()
                            .text_size(theme.ui_text(12.0))
                            .text_color(theme.colors.foreground.secondary)
                            .child("Columns may auto-hide in narrow windows."),
                    )
                    .child(
                        self.link_row(
                            "settings_window_git_log_reset_widths",
                            "Reset column widths",
                            "Reset".into(),
                            theme,
                        )
                        .border_color(no_separator)
                        .on_activate(
                            false,
                            controls::ControlActivation::Action,
                            cx.listener(|this, _e: &ClickEvent, _window, cx| {
                                this.broadcast_preference(
                                    PreferenceChange::ResetHistoryColumnWidths,
                                    cx,
                                );
                                cx.notify();
                            }),
                        ),
                    ),
            );
        }

        git_log_card = git_log_card.child(
            self.toggle_row(
                "settings_window_git_log_show_graph_gradient",
                "Show graph gradient",
                self.history_show_graph_gradient,
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.set_history_show_graph_gradient(!this.history_show_graph_gradient, cx);
                }),
            ),
        );
        git_log_card = git_log_card.child(highlight_commit_chain_row);
        git_log_card = git_log_card.child(files_follow_selected_commit_row);
        git_log_card = git_log_card.child(relative_dates_row);
        git_log_card = git_log_card.child(verify_commit_signatures_row);
        git_log_card.child(show_history_tags_row)
    }

    /// The "Hidden refs" summary row and, expanded, its presets and custom
    /// namespaces. A preset the product always hides shows locked on.
    fn git_log_hidden_refs_rows(
        &self,
        card: Stateful<gpui::Div>,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        use gitcomet_state::model::PresetVisibility;

        let presets = gitcomet_core::identity::current().history_ref_presets();
        let settings = &self.hidden_ref_settings;
        let expanded = self.expanded_section == Some(SettingsSection::GitLogHiddenRefs);
        let card = card.child(
            self.summary_row(
                "settings_window_git_log_hidden_refs",
                "Hidden refs",
                hidden_refs_summary(settings, presets, &self.fixed_hidden_refs),
                expanded,
                theme,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(|this, _e: &ClickEvent, _window, cx| {
                    this.toggle_section(SettingsSection::GitLogHiddenRefs, cx);
                }),
            ),
        );
        if !expanded {
            return card;
        }

        let mut detail = self
            .detail_container("settings_window_git_log_hidden_refs_container", theme)
            .child(
                self.toggle_row(
                    "settings_window_git_log_hidden_refs_enabled",
                    "Hide tool and bookkeeping refs",
                    settings.enabled,
                    theme,
                )
                .gitcomet_tooltip(theme, HIDDEN_REFS_TOOLTIP.into())
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(|this, _e: &ClickEvent, _window, cx| {
                        let mut next = this.hidden_ref_settings.clone();
                        next.enabled = !next.enabled;
                        this.set_hidden_ref_settings(next, cx);
                    }),
                ),
            );
        // Fixed presets stay listed with the switch off: the product still
        // hides them, and the summary counts them.
        for preset in presets {
            let id = format!("settings_window_git_log_hidden_ref_preset_{}", preset.id);
            let label = format!("{} ({})", preset.label, preset.prefixes.join(", "));
            let tooltip = SharedString::from(preset.description);
            let hidden = match settings.preset_visibility(preset, &self.fixed_hidden_refs) {
                PresetVisibility::Fixed => {
                    let reason = format!("This build always hides these refs. {tooltip}");
                    detail = detail.child(self.disabled_toggle_row(id, label, true, reason, theme));
                    continue;
                }
                _ if !settings.enabled => continue,
                PresetVisibility::Hidden => true,
                PresetVisibility::Shown => false,
            };
            detail = detail.child(
                self.toggle_row(id, label, hidden, theme)
                    .gitcomet_tooltip(theme, tooltip)
                    .on_activate(
                        false,
                        controls::ControlActivation::Action,
                        cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                            this.set_hidden_ref_preset(preset, !hidden, cx);
                        }),
                    ),
            );
        }
        if settings.enabled {
            detail = self.hidden_ref_custom_namespace_rows(detail, theme, cx);
        }
        card.child(
            detail.child(
                div()
                    .px_2()
                    .pb_2()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(
                        "Refs in these namespaces do not start the All branches walk. \
                         Commits that a shown branch reaches stay visible.",
                    ),
            ),
        )
    }

    /// The user's own namespaces, then the field that adds one.
    fn hidden_ref_custom_namespace_rows(
        &self,
        mut detail: Stateful<gpui::Div>,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        // Keyed by the prefix, so removing one never hands its row state on.
        for prefix in self.hidden_ref_settings.custom_prefixes() {
            let id = format!(
                "settings_window_git_log_hidden_ref_custom_{}",
                prefix.as_str()
            );
            let remove_prefix = prefix.clone();
            detail = detail.child(
                self.info_row(
                    id.clone(),
                    prefix.as_str().to_owned(),
                    components::Button::new(format!("{id}_remove"), "Remove")
                        .style(components::ButtonStyle::Outlined)
                        .on_click(theme, cx, move |this, _e, _window, cx| {
                            this.remove_hidden_ref_prefix(&remove_prefix, cx);
                        }),
                    theme,
                ),
            );
        }
        detail = detail.child(
            div()
                .px_2()
                .pt_1()
                .pb_1()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(self.hidden_ref_prefix_input.clone()),
                )
                .child(
                    components::Button::new("settings_window_git_log_hidden_ref_add", "Add")
                        .style(components::ButtonStyle::Outlined)
                        .on_click(theme, cx, |this, _e, _window, cx| {
                            this.add_hidden_ref_prefix(cx);
                        }),
                ),
        );
        if let Some(error) = self.hidden_ref_prefix_error {
            detail = detail.child(self.field_error(
                "settings_window_git_log_hidden_ref_error",
                error.to_string(),
                theme,
            ));
        }
        detail
    }

    fn remotes_card(&self, theme: AppTheme, cx: &mut gpui::Context<Self>) -> Stateful<gpui::Div> {
        let no_separator = gpui::rgba(0x00000000);
        self
            .card("settings_window_remotes_card", "Remotes", theme)
            .child(
                self.toggle_row(
                    "settings_window_auto_fetch_enabled",
                    "Automatically fetch repositories",
                    self.auto_fetch.enabled,
                    theme,
                )
                .on_activate(false, controls::ControlActivation::Action, cx.listener(
                    |this, _e: &ClickEvent, _window, cx| {
                        this.set_auto_fetch_enabled(!this.auto_fetch.enabled, cx);
                    },
                )),
            )
            .child(self.info_row(
                "settings_window_auto_fetch_interval",
                "Fetch interval (minutes)",
                div()
                    .w(ui_scale::design_px(NUMBER_INPUT_WIDTH_PX, cx))
                    .child(self.auto_fetch_interval_input.clone()),
                theme,
            ))
            .when_some(self.auto_fetch_interval_error, |card, error| {
                card.child(self.field_error(
                    "settings_window_auto_fetch_interval_error",
                    error,
                    theme,
                ))
            })
            .child(
                div()
                    .debug_selector(|| "settings_window_auto_fetch_help".to_string())
                    .px_2()
                    .pb_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .children(auto_fetch_help()),
            )
            .child(
                self.toggle_row(
                    "settings_window_pull_fetch_all_branches",
                    "Pull fetches every branch of the remote",
                    self.pull_fetch_scope == gitcomet_core::services::PullFetchScope::AllBranches,
                    theme,
                )
                .border_color(no_separator)
                .on_activate(false, controls::ControlActivation::Action, cx.listener(
                    |this, _e: &ClickEvent, _window, cx| {
                        let scope = match this.pull_fetch_scope {
                            gitcomet_core::services::PullFetchScope::UpstreamBranch => {
                                gitcomet_core::services::PullFetchScope::AllBranches
                            }
                            gitcomet_core::services::PullFetchScope::AllBranches => {
                                gitcomet_core::services::PullFetchScope::UpstreamBranch
                            }
                        };
                        this.set_pull_fetch_scope(scope, cx);
                    },
                )),
            )
            .child(
                div()
                    .px_2()
                    .pb_2()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(
                        "Off, Pull fetches only the upstream branch. On, it fetches every branch of the upstream's remote, as git pull does, and still merges or rebases only the upstream. Pull into current always fetches only its branch.",
                    ),
            )
            .child(
                self.toggle_row(
                    "settings_window_prune_deleted_remote_branches",
                    "Prune deleted remote branches during Fetch All",
                    self.prune_deleted_remote_branches_on_fetch,
                    theme,
                )
                .border_color(no_separator)
                .on_activate(false, controls::ControlActivation::Action, cx.listener(
                    |this, _e: &ClickEvent, _window, cx| {
                        this.set_prune_deleted_remote_branches_on_fetch(
                            !this.prune_deleted_remote_branches_on_fetch,
                            cx,
                        );
                    },
                )),
            )
            .child(
                div()
                    .px_2()
                    .pb_2()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(
                        "Fetch All unlinks local branches whose fetched upstream was deleted, but preserves local branches and tags. Pull and Pull into current never prune remote branches.",
                    ),
            )
            .child(
                self.toggle_row(
                    "settings_window_auto_fetch_tags",
                    "Automatically fetch tags",
                    self.history_tag_fetch_mode == GitLogTagFetchMode::OnRepositoryActivation,
                    theme,
                )
                .border_color(no_separator)
                .on_activate(false, controls::ControlActivation::Action, cx.listener(
                    |this, _e: &ClickEvent, _window, cx| {
                        this.set_history_tag_fetch_mode(
                            match this.history_tag_fetch_mode {
                                GitLogTagFetchMode::OnRepositoryActivation => {
                                    GitLogTagFetchMode::Disabled
                                }
                                GitLogTagFetchMode::Disabled => {
                                    GitLogTagFetchMode::OnRepositoryActivation
                                }
                            },
                            cx,
                        );
                    },
                )),
            )
            .child(
                div()
                    .debug_selector(|| "settings_window_auto_fetch_tags_help".to_string())
                    .px_2()
                    .pb_2()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(
                        "When a repository becomes active, ask each of its remotes which tags it has, so tag menus show whether a tag is pushed. This contacts every remote of the repository.",
                    ),
            )
    }

    fn large_files_card(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let large_files = self.large_file_settings;
        let large_file_toggle =
            |id: &'static str,
             label: &'static str,
             enabled: bool,
             update: fn(&mut gitcomet_state::model::LargeFileSettings)| {
                self.toggle_row(id, label, enabled, theme).on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                        let mut next = this.large_file_settings;
                        update(&mut next);
                        this.set_large_file_settings(next, cx);
                    }),
                )
            };
        let large_file_note = |text: &'static str| {
            div()
                .px_2()
                .pb_2()
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .child(text)
        };
        self.card("settings_window_large_files_card", "Large files", theme)
            .child(large_file_toggle(
                "settings_window_annex_hide_refs",
                "Hide git-annex bookkeeping branches",
                large_files.hide_annex_refs,
                |s| s.hide_annex_refs = !s.hide_annex_refs,
            ))
            .child(large_file_note(
                "The git-annex branch and synced/* branches are managed by git-annex itself.",
            ))
            .child(large_file_toggle(
                "settings_window_annex_pull_push",
                "Use git-annex pull and push on adjusted branches",
                large_files.annex_pull_push,
                |s| s.annex_pull_push = !s.annex_pull_push,
            ))
            .child(large_file_note(
                "A plain merge into an adjusted branch commits the adjusted files to the wrong branch; git-annex propagates changes to the base branch instead.",
            ))
            .child(large_file_toggle(
                "settings_window_annex_sync_content",
                "git-annex pull, push and sync also move file content",
                large_files.annex_sync_content,
                |s| s.annex_sync_content = !s.annex_sync_content,
            ))
    }

    fn maintenance_card(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let no_separator = gpui::rgba(0x00000000);
        self.card("settings_window_maintenance_card", "Maintenance", theme)
            .child(
                self.toggle_row(
                    "settings_window_recommend_maintenance",
                    "Recommend repository maintenance",
                    self.recommend_repo_maintenance,
                    theme,
                )
                .border_color(no_separator)
                .on_activate(false, controls::ControlActivation::Action, cx.listener(
                    |this, _e: &ClickEvent, _window, cx| {
                        this.set_recommend_repo_maintenance(
                            !this.recommend_repo_maintenance,
                            cx,
                        );
                    },
                )),
            )
            .child(
                div()
                    .px_2()
                    .pb_2()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(format!(
                        "Once a day {name} checks whether a repository has collected enough loose objects or packs to slow it down (gc.auto, gc.autoPackLimit), or has thousands of commits outside Git's commit-graph, and, if so, offers to run git maintenance and write the commit-graph. {name} never starts maintenance on its own. To skip one repository, set maintenance.auto to false in its Git config.",
                        name = crate::view::product_name()
                    )),
            )
    }

    fn sidebar_card(&self, theme: AppTheme, cx: &mut gpui::Context<Self>) -> Stateful<gpui::Div> {
        use crate::view::panes::hidden_sections;
        let order = &self.sidebar_sections.section_order;
        let hidden = &self.sidebar_sections.hidden_sections;
        let known = hidden_sections::known_contributed_sections(cx);
        let ordered = hidden_sections::ordered_sections(order, &known, hidden);
        let movable = ordered.len();
        let mut unordered: Vec<_> = known
            .into_iter()
            .filter(|section| section.placement.is_none())
            .collect();
        for key in hidden.iter() {
            if !ordered
                .iter()
                .chain(&unordered)
                .any(|section| section.key.as_ref() == key)
            {
                unordered.push(hidden_sections::HideableSection {
                    key: key.clone().into(),
                    title: key.clone().into(),
                    placement: None,
                });
            }
        }
        let last = movable + unordered.len() - 1;
        let sections = ordered
            .into_iter()
            .enumerate()
            .map(|(ix, section)| (section, Some(ix)))
            .chain(unordered.into_iter().map(|section| (section, None)));
        let no_separator = gpui::rgba(0x00000000);
        let mut card = self
            .card("settings_window_sidebar_card", "Sidebar", theme)
            .child(self.subsection_heading("settings_window_sidebar_sections", "Sections", theme));
        for (ix, (section, position)) in sections.enumerate() {
            let shown = !hidden.contains(section.key.as_ref());
            let key = section.key.clone();
            let toggle = self
                .toggle_row(
                    format!("settings_window_sidebar_section_{}", section.key),
                    section.title.clone(),
                    shown,
                    theme,
                )
                .flex_1()
                .min_w(px(0.0))
                .when(ix == last, |row| row.border_color(no_separator))
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                        this.set_sidebar_section_shown(&key, !shown, cx);
                    }),
                );
            card = card.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .child(self.sidebar_section_move_buttons(
                        &section,
                        position.map(|at| (at, movable)),
                        theme,
                        cx,
                    ))
                    .child(toggle),
            );
        }
        card.child(
            div()
                .px_2()
                .pb_2()
                .flex()
                .items_start()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child(
                            "Hiding a section removes it from the Branches tab and sidebar search in every repository. You can also hide a section from its header menu. The arrows set the order of the sections in the Branches tab and the minimized sidebar.",
                        ),
                )
                .child(
                    components::Button::new("settings_window_sidebar_reset_order", "Reset order")
                        .style(components::ButtonStyle::Outlined)
                        .disabled_when(order.is_default(), "The sections are in their default order.")
                        .on_click(theme, cx, |this, _, _window, cx| {
                            this.reset_sidebar_section_order(cx);
                        }),
                ),
        )
    }

    fn sidebar_section_move_buttons(
        &self,
        section: &crate::view::panes::hidden_sections::HideableSection,
        position: Option<(usize, usize)>,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let size = components::in_row_control_height(self.row_scale(theme));
        // As tall as the row beside it, whose label sits 4px above its middle
        // (pt_1, pb_3); the 8px at the bottom lifts the arrows to match.
        let column = div()
            .flex_none()
            .self_stretch()
            .flex()
            .items_center()
            .gap_1()
            .pl_1()
            .pb_2();
        let Some((ix, movable)) = position else {
            let blank = || div().flex_none().size(size);
            return column.child(blank()).child(blank());
        };
        let title = &section.title;
        let mut button = |way: SectionMove| {
            let key = section.key.clone();
            let (name, icon, label, blocked) = match way {
                SectionMove::Up => (
                    "up",
                    "icons/arrow_up.svg",
                    format!("Move {title} up"),
                    format!("{title} is already first."),
                ),
                SectionMove::Down => (
                    "down",
                    "icons/arrow_down.svg",
                    format!("Move {title} down"),
                    format!("{title} is already last."),
                ),
            };
            components::Button::new(format!("settings_window_sidebar_move_{name}_{key}"), "")
                .borderless()
                .square(size)
                .style(components::ButtonStyle::Subtle)
                .tooltip(label.clone())
                .disabled_when(way.neighbour(ix, movable).is_none(), blocked)
                .start_slot(svg_icon(
                    icon,
                    theme.colors.foreground.secondary,
                    self.row_scale(theme).px(12.0),
                ))
                .on_click(theme, cx, move |this, _, _window, cx| {
                    this.move_sidebar_section(&key, way, cx);
                })
                .flex_none()
                .aria_label(label)
        };
        column
            .child(button(SectionMove::Up))
            .child(button(SectionMove::Down))
    }

    fn git_activity_card(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        use gitcomet_state::model::GitActivityAutoOpen;
        let options = [
            (
                GitActivityAutoOpen::OnStart,
                "settings_window_git_activity_on_start",
                "When an operation starts",
                "Open the output as soon as an operation runs Git hooks or transfers files.",
            ),
            (
                GitActivityAutoOpen::OnFailure,
                "settings_window_git_activity_on_failure",
                "When an operation fails",
                "Show progress in a notice, and open the output when the operation fails.",
            ),
            (
                GitActivityAutoOpen::Never,
                "settings_window_git_activity_never",
                "Never",
                "Show progress and results in notices; open the output from them when needed.",
            ),
        ];
        let card = self
            .card("settings_window_git_activity_card", "Git activity", theme)
            .child(
                div()
                    .px_2()
                    .pt_1()
                    .pb_2()
                    .text_size(theme.ui_text(14.0))
                    .child("Open Git activity automatically"),
            );
        card.child(self.choice_list(
            "settings_window_git_activity_list",
            options,
            self.git_activity_auto_open,
            Self::set_git_activity_auto_open,
            theme,
            cx,
        ))
    }

    fn tags_card(&self, theme: AppTheme, cx: &mut gpui::Context<Self>) -> Stateful<gpui::Div> {
        let options = [
            (
                DefaultTagType::Lightweight,
                "settings_window_tags_default_lightweight",
                "Lightweight",
                "A simple tag pointing directly to a commit. No message, no GPG signing.",
            ),
            (
                DefaultTagType::Annotated,
                "settings_window_tags_default_annotated",
                "Annotated",
                "Stores tag author, date, and an optional message. Supports GPG signing.",
            ),
        ];
        self.card("settings_window_tags_card", "Tags", theme)
            .child(self.choice_list(
                "settings_window_tags_list",
                options,
                self.default_tag_type,
                Self::set_default_tag_type,
                theme,
                cx,
            ))
    }

    fn git_executable_choices(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let options = [
            (
                GitExecutableMode::SystemPath,
                "settings_window_git_executable_system",
                "System PATH",
                "Use the first `git` executable available in the current PATH.",
            ),
            (
                GitExecutableMode::Custom,
                "settings_window_git_executable_custom",
                "Custom executable",
                "Use a specific Git binary and add its directory when Git resolves helper tools.",
            ),
        ];
        self.choice_list(
            "settings_window_git_executable_list",
            options,
            self.git_executable_mode,
            Self::set_git_executable_mode,
            theme,
            cx,
        )
    }

    fn git_executable_card(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let mut git_executable_card = self
            .card("settings_window_git_executable", "Executables", theme)
            .child(
                div()
                    .id("settings_window_git_executable_scope_note")
                    .px_2()
                    .pb_1()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(git_executable_scope_note()),
            )
            .child(self.git_executable_choices(theme, cx))
            .child(
                components::Button::new("settings_window_recheck_executables", "Recheck")
                    .style(components::ButtonStyle::Outlined)
                    .on_click(theme, cx, |_this, _e, _window, cx| {
                        super::super::runtime_probe::request(cx, true);
                    }),
            );

        if self.git_executable_mode == GitExecutableMode::Custom {
            let browse_button =
                components::Button::new("settings_window_git_executable_browse", "Browse")
                    .style(components::ButtonStyle::Outlined)
                    .on_click(theme, cx, |this, _e, window, cx| {
                        let view = cx.weak_entity();
                        let directory = crate::view::path_prompt::folder_of_existing_entry(
                            this.git_executable_input.read(cx).text(),
                        );
                        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
                            files: true,
                            directories: false,
                            multiple: false,
                            prompt: Some("Select Git executable".into()),
                            directory,
                        });

                        window
                            .spawn(cx, async move |cx| {
                                let result = rx.await;
                                let paths = match result {
                                    Ok(Ok(Some(paths))) => paths,
                                    Ok(Ok(None)) => return,
                                    Ok(Err(_)) | Err(_) => return,
                                };
                                let Some(path) = paths.into_iter().next() else {
                                    return;
                                };
                                let _ = view.update(cx, |this, cx| {
                                    let next = path.display().to_string();
                                    this.git_custom_path_draft = next.clone();
                                    this.git_executable_input
                                        .update(cx, |input, cx| input.set_text(next, cx));
                                    this.apply_git_executable_settings(cx);
                                });
                            })
                            .detach();
                    });

            let use_path_button =
                components::Button::new("settings_window_git_executable_apply", "Use Path")
                    .style(components::ButtonStyle::Filled)
                    .on_click(theme, cx, |this, _e, _window, cx| {
                        this.apply_git_executable_settings(cx);
                    });

            git_executable_card = git_executable_card.child(
                self.detail_container("settings_window_git_executable_custom_container", theme)
                    .child(
                        div()
                            .px_2()
                            .pt_1()
                            .text_size(theme.ui_text(12.0))
                            .text_color(theme.colors.foreground.secondary)
                            .child("Custom Git executable"),
                    )
                    .child(
                        div()
                            .px_2()
                            .pb_1()
                            .w_full()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .child(self.git_executable_input.clone()),
                            )
                            .child(browse_button)
                            .child(use_path_button),
                    )
                    .child(
                        div()
                            .px_2()
                            .pb_1()
                            .text_size(theme.ui_text(12.0))
                            .text_color(theme.colors.foreground.secondary)
                            .child("Press Enter after editing the path to apply it immediately."),
                    ),
            );
        }

        git_executable_card = git_executable_card.child(self.git_runtime_row(theme));

        if let Some(detail) = self.runtime_info.git.detail.clone() {
            git_executable_card = git_executable_card.child(
                div()
                    .id("settings_window_git_runtime_detail")
                    .px_2()
                    .pb_1()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(detail),
            );
        }

        let signing_tools = self.runtime_info.signing_tools.as_ref();
        let large_file_tools = self.runtime_info.large_file_tools.as_ref();
        for (row_id, detail_id, label, description, info) in [
            (
                "settings_window_gpg_runtime",
                "settings_window_gpg_runtime_detail",
                "GPG",
                GPG_DESCRIPTION,
                gpg_info(signing_tools),
            ),
            (
                "settings_window_ssh_keygen_runtime",
                "settings_window_ssh_keygen_runtime_detail",
                "ssh-keygen",
                SSH_KEYGEN_DESCRIPTION,
                ssh_keygen_info(signing_tools),
            ),
            (
                "settings_window_git_lfs_runtime",
                "settings_window_git_lfs_runtime_detail",
                "Git LFS",
                GIT_LFS_DESCRIPTION,
                git_lfs_info(large_file_tools),
            ),
            (
                "settings_window_git_annex_runtime",
                "settings_window_git_annex_runtime_detail",
                "git-annex",
                GIT_ANNEX_DESCRIPTION,
                git_annex_info(large_file_tools),
            ),
        ] {
            git_executable_card = git_executable_card.child(self.signing_tool_row(
                row_id,
                label,
                description,
                &info,
                theme,
            ));
            if let Some(detail) = info.detail {
                git_executable_card = git_executable_card.child(
                    div()
                        .id(detail_id)
                        .px_2()
                        .pb_1()
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child(detail),
                );
            }
        }

        if let Some(url) = signature_guide_url() {
            git_executable_card = git_executable_card.child(
                self.link_row(
                    "settings_window_signature_guide",
                    "Signature verification guide",
                    "docs/commit-signatures.md".into(),
                    theme,
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    move |_, _, cx| {
                        crate::view::platform_open::open_url_later(&url, cx);
                    },
                ),
            );
        }
        git_executable_card
    }

    fn links_card(&self, theme: AppTheme, cx: &mut gpui::Context<Self>) -> Stateful<gpui::Div> {
        let no_separator = gpui::rgba(0x00000000);
        self.card("settings_window_links", "Links", theme)
            .when_some(themes_guide_url(), |card, url| {
                card.child(
                    self.link_row(
                        "settings_window_links_theme_guide",
                        "Theme guide",
                        "docs/themes.md".into(),
                        theme,
                    )
                    .on_activate(
                        false,
                        controls::ControlActivation::Action,
                        move |_, _, cx| {
                            crate::view::platform_open::open_url_later(&url, cx);
                        },
                    ),
                )
            })
            .when_some(repository_url(), |card, url| {
                let label = if url.contains("://github.com/") {
                    "GitHub"
                } else {
                    "Source code"
                };
                card.child(
                    self.link_row("settings_window_github", label, url_label(url), theme)
                        .on_activate(
                            false,
                            controls::ControlActivation::Action,
                            move |_, _, cx| {
                                crate::view::platform_open::open_url_later(url, cx);
                            },
                        ),
                )
            })
            .when_some(license_link(), |card, license| {
                card.child(
                    self.link_row(
                        "settings_window_license",
                        "License",
                        license.name.to_string().into(),
                        theme,
                    )
                    .on_activate(
                        false,
                        controls::ControlActivation::Action,
                        move |_, _, cx| {
                            crate::view::platform_open::open_url_later(&license.url, cx);
                        },
                    ),
                )
            })
            .when_some(crate::view::editions_url(), |card, url| {
                let host = url_label(url);
                let host: SharedString = host
                    .split(['/', '#'])
                    .next()
                    .unwrap_or_default()
                    .to_string()
                    .into();
                card.child(
                    self.link_row(
                        "settings_window_professional_edition_upgrade",
                        "Upgrade to Professional edition",
                        host,
                        theme,
                    )
                    .on_activate(
                        false,
                        controls::ControlActivation::Action,
                        move |_, _, cx| {
                            crate::view::platform_open::open_url_later(url, cx);
                        },
                    ),
                )
            })
            .child(
                self.link_row(
                    "settings_window_open_source_licenses",
                    "Open source licenses",
                    "Show".into(),
                    theme,
                )
                .border_color(no_separator)
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(|this, _e: &ClickEvent, _window, cx| {
                        this.show_open_source_licenses(cx);
                    }),
                ),
            )
    }
}

/// How automatic fetch schedules itself, and what it does to spare remote
/// servers. Kept in step with docs/automatic-fetch.md.
pub(super) fn auto_fetch_help() -> [String; 2] {
    [
        format!(
            "Fetches all remotes at this interval while {} is running, in every open \
             workspace, without pulling. Repositories fetched within the interval, including \
             from the command line, wait until it has passed. Worktrees of one repository \
             share a fetch.",
            crate::view::product_name()
        ),
        format!(
            "To limit load on remote servers, background tabs that find no new commits wait \
             up to {}× the interval, fetches to the same server are spaced out, unreachable \
             servers are retried with growing delays, and a failed sign-in pauses automatic \
             fetching from that server until you use Fetch all. Nothing is fetched while a \
             sign-in dialog is open.",
            gitcomet_state::model::AUTO_FETCH_QUIET_MAX_MULTIPLIER
        ),
    ]
}
