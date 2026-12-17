use super::*;

impl SettingsWindowView {
    pub(super) fn persist_preferences(&self, cx: &mut gpui::Context<Self>) {
        let settings = self.preference_settings();

        cx.background_spawn(async move {
            let _ = crate::session_writes::persist_ui_settings(settings);
        })
        .detach();
    }

    pub(super) fn preference_settings(&self) -> session::UiSettings {
        let mut settings = session::UiSettings {
            repo_picker_sort: None,
            repo_picker_collapsed_sections: None,
            // Saved by `publish_hidden_sections`, which a sidebar menu also calls.
            sidebar_hidden_sections: None,
            window_width: None,
            window_height: None,
            sidebar_width: None,
            details_width: None,
            sidebar_collapsed: None,
            repo_sidebar_collapsed_items: None,
            repo_sidebar_pinned_branches: None,
            theme_mode: Some(self.theme_mode.key().to_string()),
            ui_scale_percent: Some(self.default_ui_scale_percent),
            image_sampling_mode: None,
            image_smooth_filter: None,
            window_controls_mode: Some(self.window_controls_mode.key().to_string()),
            // Renderer changes are persisted separately; ordinary preferences must not overwrite a fallback.
            windows_renderer: None,
            browser_open_target: Some(self.browser_open_target.key().to_string()),
            ui_density: Some(self.appearance_metrics.density.key().to_string()),
            ui_font_size_px: Some(self.appearance_metrics.ui_font_size_px),
            editor_font_size_px: Some(self.appearance_metrics.editor_font_size_px),
            markdown_preview_font_size_px: Some(
                self.appearance_metrics.markdown_preview_font_size_px,
            ),
            italic_comments: Some(self.appearance_metrics.italic_comments),
            ui_font_family: Some(self.ui_font_family.clone()),
            editor_font_family: Some(self.editor_font_family.clone()),
            use_font_ligatures: Some(self.use_font_ligatures),
            date_time_format: Some(self.date_time_format.key().to_string()),
            timezone: Some(self.timezone.key()),
            show_timezone: Some(self.show_timezone),
            show_repo_tab_close_button: Some(self.show_repo_tab_close_button),
            group_worktree_tabs: None,
            change_tracking_view: Some(self.change_tracking_view.key().to_string()),
            file_list_layout: Some(self.file_list_layout.key().to_string()),
            file_list_sort: Some(self.file_list_sort.key().to_string()),
            diff_scroll_sync: Some(self.diff_scroll_sync.key().to_string()),
            diff_content_mode: Some(self.diff_content_mode.key().to_string()),
            // Owned by the main window's Diff mode menu.
            diff_stream: None,
            diff_whitespace_mode: Some(self.diff_whitespace_mode.key().to_string()),
            diff_case_mode: Some(self.diff_case_mode.key().to_string()),
            diff_engine: Some(self.diff_engine.key().to_string()),
            diff_view_mode: Some(self.diff_view_mode.key().to_string()),
            // Annotate is toggled from the diff toolbar, not the settings window,
            // so leave it untouched here (None never overwrites the stored value).
            annotate_enabled: None,
            diff_reveal_whitespace_chars: Some(self.diff_reveal_whitespace_chars),
            diff_word_wrap: Some(self.diff_word_wrap),
            diff_tab_size: Some(self.diff_tab_size),
            diff_show_line_numbers: Some(self.diff_show_line_numbers),
            allowed_remote_protocols: Some(
                self.remote_url_policy
                    .allowed_protocols()
                    .map(|protocol| protocol.key().to_string())
                    .collect(),
            ),
            remote_markdown_image_policy: Some(self.remote_markdown_image_policy.key().to_string()),
            check_for_updates_on_startup: Some(self.check_for_updates_on_startup),
            auto_save_file_edits: Some(self.auto_save_file_edits),
            open_next_file_after_last_change: Some(self.open_next_file_after_last_change),
            // Merge tool settings are managed from the resolver's cog menu;
            // None never overwrites the stored values.
            mergetool_auto_advance: None,
            mergetool_collapse_unchanged: None,
            mergetool_output_scroll_sync: None,
            mergetool_show_line_numbers: None,
            mergetool_view_three_way: None,
            change_tracking_height: None,
            untracked_height: None,
            history_branch_names: Some(self.history_branch_names.key().to_string()),
            history_show_graph: Some(self.history_show_graph),
            history_show_graph_gradient: Some(self.history_show_graph_gradient),
            history_show_author: Some(self.history_show_author),
            history_show_date: Some(self.history_show_date),
            history_show_sha: Some(self.history_show_sha),
            history_relative_dates: Some(self.history_relative_dates),
            history_highlight_commit_chain: Some(self.history_highlight_commit_chain),
            file_browser_follow_selected_commit: Some(self.files_follow_selected_commit),
            history_show_tags: Some(self.history_show_tags),
            history_verify_commit_signatures: Some(self.history_verify_commit_signatures),
            history_tag_fetch_mode: Some(self.history_tag_fetch_mode),
            // Filled from `hidden_ref_settings` below.
            history_hidden_refs_enabled: None,
            history_hidden_ref_presets: None,
            history_hidden_ref_prefixes: None,
            default_history_mode: Some(self.default_history_mode),
            default_tag_type: Some(self.default_tag_type),
            git_activity_auto_open: Some(self.git_activity_auto_open),
            fetch_prune_deleted_remote_branches: Some(self.prune_deleted_remote_branches_on_fetch),
            pull_fetch_all_branches: Some(
                self.pull_fetch_scope == gitcomet_core::services::PullFetchScope::AllBranches,
            ),
            auto_fetch_enabled: Some(self.auto_fetch.enabled),
            auto_fetch_interval_minutes: Some(self.auto_fetch.interval),
            annex_hide_bookkeeping_refs: Some(self.large_file_settings.hide_annex_refs),
            annex_pull_push_on_adjusted: Some(self.large_file_settings.annex_pull_push),
            annex_sync_content: Some(self.large_file_settings.annex_sync_content),
            recommend_repo_maintenance: Some(self.recommend_repo_maintenance),
            git_executable_path: Some(applied_git_executable_path(&self.runtime_info.git.runtime)),
            terminal_external_mode: None,
            terminal_external_program: None,
            terminal_external_args: None,
            terminal_action_bar_target: None,
            external_code_editor: None,
            external_diff_command: None,
            external_merge_command: None,
        };
        self.terminal_preferences
            .apply_to_ui_settings(&mut settings);
        settings.set_hidden_ref_settings(&self.hidden_ref_settings);
        settings
    }

    pub(super) fn apply_terminal_preferences_change(
        &mut self,
        next: TerminalPreferences,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.terminal_preferences == next {
            return;
        }

        self.terminal_preferences = next.clone();
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::Terminal(next), cx);
        cx.notify();
    }

    pub(super) fn set_terminal_status(
        &mut self,
        is_error: bool,
        text: impl Into<SharedString>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.terminal_status = Some(TerminalSettingsStatus {
            is_error,
            text: text.into(),
        });
        cx.notify();
    }

    pub(super) fn external_terminal_preferences_with_drafts(
        &self,
        cx: &gpui::Context<Self>,
    ) -> TerminalPreferences {
        let mut preferences = self.terminal_preferences.clone();
        preferences.external_terminal_program = self
            .terminal_external_program_input
            .read_with(cx, |input, _| input.text().trim().to_string());
        let args_raw = self
            .terminal_external_args_input
            .read_with(cx, |input, _| input.text().to_string());
        preferences.external_terminal_args = parse_terminal_args_multiline(&args_raw);
        preferences
    }

    pub(super) fn set_external_terminal_mode(
        &mut self,
        mode: ExternalTerminalMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.terminal_preferences.external_terminal_mode == mode {
            return;
        }

        let mut next = self.terminal_preferences.clone();
        next.external_terminal_mode = mode;
        self.terminal_status = None;
        self.apply_terminal_preferences_change(next, cx);
    }

    pub(super) fn set_terminal_button_target(
        &mut self,
        target: TerminalButtonTarget,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.terminal_preferences.terminal_button_target == target {
            return;
        }

        let mut next = self.terminal_preferences.clone();
        next.terminal_button_target = target;
        self.terminal_status = None;
        self.apply_terminal_preferences_change(next, cx);
    }

    pub(super) fn save_terminal_external_draft(&mut self, cx: &mut gpui::Context<Self>) {
        let next = self.external_terminal_preferences_with_drafts(cx);
        self.apply_terminal_preferences_change(next, cx);
        self.set_terminal_status(false, "External terminal settings saved.", cx);
    }

    pub(super) fn reset_terminal_external_draft(&mut self, cx: &mut gpui::Context<Self>) {
        let program = self.terminal_preferences.external_terminal_program.clone();
        self.terminal_external_program_input
            .update(cx, |input, cx| input.set_text(program, cx));
        let args = self.terminal_preferences.external_args_multiline();
        self.terminal_external_args_input
            .update(cx, |input, cx| input.set_text(args, cx));
        self.set_terminal_status(false, "External terminal draft reset.", cx);
    }

    pub(super) fn browse_terminal_program_input(
        &mut self,
        target: TerminalProgramInputTarget,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let prompt = match target {
            TerminalProgramInputTarget::ExternalTerminal => "Select terminal launcher",
        };
        let allow_directories = cfg!(target_os = "macos");
        let typed = match target {
            TerminalProgramInputTarget::ExternalTerminal => &self.terminal_external_program_input,
        };
        let directory = crate::view::path_prompt::folder_of_existing_entry(typed.read(cx).text());
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: allow_directories,
            multiple: false,
            prompt: Some(prompt.into()),
            directory,
        });
        let view = cx.weak_entity();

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
                let rendered = path.display().to_string();
                let _ = view.update(cx, |this, cx| {
                    match target {
                        TerminalProgramInputTarget::ExternalTerminal => {
                            this.terminal_external_program_input
                                .update(cx, |input, cx| input.set_text(rendered.clone(), cx));
                        }
                    }
                    this.terminal_status = None;
                    cx.notify();
                });
            })
            .detach();
    }

    pub(super) fn preferred_terminal_launch_context(
        &self,
        cx: &gpui::Context<Self>,
    ) -> ExternalTerminalLaunchContext {
        for handle in cx
            .windows()
            .into_iter()
            .filter_map(|window| window.downcast::<GitCometView>())
        {
            if let Ok(Some(context)) = handle.read_with(cx, |view, _cx| {
                view.terminal_launch_context_for_active_repo()
            }) {
                return context;
            }
        }

        ExternalTerminalLaunchContext {
            cwd: std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from(".")),
            repo_name: None,
        }
    }

    pub(super) fn test_terminal_launch_from_draft(&mut self, cx: &mut gpui::Context<Self>) {
        let preferences = self.external_terminal_preferences_with_drafts(cx);
        let context = self.preferred_terminal_launch_context(cx);
        let spec = match resolve_external_terminal_launch_spec(&preferences, &context) {
            Ok(spec) => spec,
            Err(err) => {
                self.set_terminal_status(true, format!("Test launch failed: {err}"), cx);
                return;
            }
        };

        super::platform_open::spawn_launch(
            cx,
            move || spec.launch().map_err(|err| err.to_string()),
            |this, result, cx| match result {
                Ok(()) => this.set_terminal_status(false, "Launch request sent.", cx),
                Err(err) => {
                    this.set_terminal_status(true, format!("Test launch failed: {err}"), cx)
                }
            },
        );
    }

    pub(super) fn show_root(&mut self, cx: &mut gpui::Context<Self>) {
        if self.current_view == SettingsView::Root {
            return;
        }

        self.current_view = SettingsView::Root;
        cx.notify();
    }

    pub(super) fn show_open_source_licenses(&mut self, cx: &mut gpui::Context<Self>) {
        if self.current_view == SettingsView::OpenSourceLicenses {
            return;
        }

        self.current_view = SettingsView::OpenSourceLicenses;
        self.expanded_section = None;
        cx.notify();
    }

    pub(super) fn custom_theme_folder_detail(&self) -> SharedString {
        session::user_themes_dir()
            .map(|path| path.display().to_string().into())
            .unwrap_or_else(|| "Unavailable".into())
    }

    pub(super) fn push_main_window_toast(
        &self,
        kind: components::ToastKind,
        message: String,
        cx: &mut gpui::Context<Self>,
    ) {
        self.broadcast_preference(PreferenceChange::Toast(kind, message), cx);
    }

    pub(super) fn open_custom_theme_folder(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(path) = crate::theme::ensure_user_themes_dir_exists() else {
            self.push_main_window_toast(
                components::ToastKind::Error,
                "Custom theme folder is unavailable.".to_string(),
                cx,
            );
            return;
        };

        super::platform_open::spawn_launch(
            cx,
            move || super::platform_open::open_path_blocking(&path),
            |this, result, cx| {
                if let Err(err) = result {
                    this.push_main_window_toast(
                        components::ToastKind::Error,
                        format!("Failed to open custom theme folder: {err}"),
                        cx,
                    );
                }
            },
        );
    }

    pub(crate) fn apply_ui_scale_percent(
        &mut self,
        percent: u32,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let percent = ui_scale::sanitize_percent(Some(percent));
        if self.ui_scale_percent == percent {
            return;
        }

        self.ui_scale_percent = percent;
        apply_settings_window_scale(window, percent);
        cx.notify();
    }

    pub(super) fn broadcast_preference(
        &self,
        change: PreferenceChange,
        cx: &mut gpui::Context<Self>,
    ) {
        crate::view::preference_sync::apply_to_windows_after_this_update(change, cx);
    }
}

impl SettingsWindowView {
    pub(super) fn tool_input(
        placeholder: &'static str,
        value: String,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Entity<components::TextInput> {
        cx.new(|cx| {
            let mut input = components::TextInput::new(
                components::TextInputOptions {
                    placeholder: placeholder.into(),
                    ..Default::default()
                },
                window,
                cx,
            );
            input.set_text(value, cx);
            input
        })
    }

    pub(super) fn external_tool_input(
        kind: ExternalTool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> ExternalToolInput {
        let command = kind.current(cx).unwrap_or_default().to_owned();
        let input = Self::tool_input("Git default", command, window, cx);
        let subscription = cx.observe(&input, move |this, input, cx| {
            let command = input.read(cx).text().trim();
            let command = (!command.is_empty()).then_some(command);
            if kind.current(cx) != command {
                let command = command.map(str::to_owned);
                kind.set(command.clone(), cx);
                this.persist_external_command(kind, command, cx);
            }
        });
        ExternalToolInput {
            input,
            _subscription: subscription,
            save_error: None,
        }
    }

    fn external_command_error(&mut self, kind: ExternalTool) -> &mut Option<String> {
        match kind {
            ExternalTool::Diff => &mut self.external_diff.save_error,
            ExternalTool::Merge => &mut self.external_merge.save_error,
        }
    }

    fn persist_external_command(
        &mut self,
        kind: ExternalTool,
        command: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        static DIFF: OnceLock<PreferenceWriter> = OnceLock::new();
        static MERGE: OnceLock<PreferenceWriter> = OnceLock::new();
        let mut settings = session::UiSettings::default();
        let writer = match kind {
            ExternalTool::Diff => {
                settings.external_diff_command = Some(command);
                DIFF.get_or_init(Default::default)
            }
            ExternalTool::Merge => {
                settings.external_merge_command = Some(command);
                MERGE.get_or_init(Default::default)
            }
        };
        let sequence = writer.next();
        *self.external_command_error(kind) = None;
        cx.notify();
        let write = cx.background_spawn(async move {
            writer.persist(sequence, || {
                crate::session_writes::persist_ui_settings(settings)
            })
        });
        cx.spawn(async move |view, cx| {
            if let Err(error) = write.await
                && writer.is_current(sequence)
            {
                let _ = view.update(cx, |this, cx| {
                    *this.external_command_error(kind) =
                        Some(format!("Could not save command. {error}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn external_editor_is_custom(&self) -> bool {
        matches!(
            self.external_editor_setting,
            Some(ExternalCodeEditorSetting::Custom { .. })
        )
    }

    pub(super) fn custom_external_editor_setting_from_drafts(&self) -> ExternalCodeEditorSetting {
        let executable = self.external_editor_custom_path_draft.trim();
        let arguments = self.external_editor_custom_arguments_draft.trim();
        ExternalCodeEditorSetting::Custom {
            executable: if executable.is_empty() {
                PathBuf::new()
            } else {
                PathBuf::from(executable)
            },
            arguments: (!arguments.is_empty()).then(|| arguments.to_string()),
        }
    }

    pub(super) fn persist_external_editor_preference(&self, cx: &mut gpui::Context<Self>) {
        let setting = self.external_editor_setting.clone();
        crate::external_editor::set_configured_setting_override(setting.clone());
        let persist_queue = external_editor_preference_persist_queue().clone();
        let sequence = persist_queue.next();
        let setting_for_persist = setting.clone();
        cx.background_spawn(async move {
            let _ = persist_queue.persist(sequence, || {
                crate::session_writes::persist_ui_settings(external_editor_preference_settings(
                    setting_for_persist,
                ))
            });
        })
        .detach();
        cx.defer(move |cx| {
            crate::app::refresh_external_editor_app_surfaces_for_setting(setting.as_ref(), cx);
        });
    }

    pub(super) fn apply_browsed_external_editor_path(
        &mut self,
        path: PathBuf,
        cx: &mut gpui::Context<Self>,
    ) {
        let next = path.display().to_string();
        self.external_editor_custom_path_draft = next.clone();
        self.external_editor_custom_path_input
            .update(cx, |input, cx| input.set_text(next, cx));
        self.persist_external_editor_from_custom_drafts(cx);
        self.notify_after_external_editor_browse(cx);
    }

    pub(super) fn notify_after_external_editor_browse(&mut self, cx: &mut gpui::Context<Self>) {
        #[cfg(test)]
        {
            self.external_editor_browse_notify_count += 1;
        }
        cx.notify();
    }

    pub(super) fn persist_external_editor_from_custom_drafts(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let next = self.custom_external_editor_setting_from_drafts();
        if self.external_editor_setting.as_ref() == Some(&next) {
            return;
        }
        self.external_editor_setting = Some(next);
        self.persist_external_editor_preference(cx);
    }

    pub(super) fn set_external_editor_setting(
        &mut self,
        next: Option<ExternalCodeEditorSetting>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.external_editor_setting == next {
            self.expanded_section = None;
            cx.notify();
            return;
        }

        self.external_editor_setting = next;
        self.expanded_section = None;
        self.persist_external_editor_preference(cx);
        cx.notify();
    }

    pub(super) fn select_custom_external_editor(&mut self, cx: &mut gpui::Context<Self>) {
        self.set_external_editor_setting(
            Some(self.custom_external_editor_setting_from_drafts()),
            cx,
        );
    }

    pub(super) fn font_option_detail(&self, family: &str) -> Option<SharedString> {
        match family {
            crate::font_preferences::UI_SYSTEM_FONT_FAMILY => Some(
                format!(
                    "Use {}'s best match for the operating system UI font stack",
                    crate::view::product_name()
                )
                .into(),
            ),
            _ => None,
        }
    }

    pub(super) fn font_options_hint(&self, family: &str) -> SharedString {
        self.font_option_detail(family)
            .unwrap_or_else(|| "Choose from installed system fonts".into())
    }

    pub(super) fn font_option_row_for_family(
        &self,
        id_prefix: &'static str,
        ix: usize,
        family: &str,
        selected: bool,
        theme: AppTheme,
    ) -> Stateful<gpui::Div> {
        self.option_row(
            format!("{id_prefix}_{ix}"),
            crate::font_preferences::display_label(family),
            None,
            selected,
            theme,
        )
    }

    pub(super) fn set_ui_scale_percent(
        &mut self,
        percent: u32,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let percent = ui_scale::set_default(cx, percent).percent;
        if self.default_ui_scale_percent == percent {
            return;
        }

        self.default_ui_scale_percent = percent;
        self.expanded_section = None;
        if ui_scale::window_override(cx, window.window_handle().window_id()).is_none() {
            self.apply_ui_scale_percent(percent, window, cx);
        }
        self.persist_preferences(cx);
        // Other windows without their own zoom follow; deferred, since this
        // window is mid-update.
        cx.defer(crate::app::apply_ui_scale_to_windows);
        cx.notify();
    }

    pub(super) fn set_window_controls_mode(
        &mut self,
        mode: crate::kit::window_chrome::controls::WindowControlsMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.window_controls_mode == mode {
            return;
        }

        self.window_controls_mode = mode;
        self.expanded_section = None;
        crate::kit::window_chrome::controls::set_current(cx, mode);
        self.persist_preferences(cx);
        cx.defer(|cx| cx.refresh_windows());
        cx.notify();
    }

    pub(super) fn set_browser_open_target(
        &mut self,
        target: crate::app::BrowserOpenTarget,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.browser_open_target == target {
            return;
        }

        self.browser_open_target = target;
        self.expanded_section = None;
        self.persist_preferences(cx);
        cx.notify();
    }

    pub(super) fn set_theme_mode(
        &mut self,
        mode: ThemeMode,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.theme_mode == mode {
            return;
        }

        self.theme_mode = mode.clone();
        self.theme = mode
            .resolve_theme(window.appearance())
            .with_appearance(self.appearance_metrics);
        self.expanded_section = None;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::ThemeMode(mode.clone()), cx);
        for handle in repository::open_windows(cx) {
            let _ = handle.update(cx, |view, window, cx| {
                view.apply_theme_mode(mode.clone(), window, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn set_ui_font_family(&mut self, family: String, cx: &mut gpui::Context<Self>) {
        if self.ui_font_family == family {
            return;
        }

        self.ui_font_family = family;
        self.expanded_section = None;
        crate::font_preferences::set_current(
            cx,
            self.ui_font_family.clone(),
            self.editor_font_family.clone(),
            self.use_font_ligatures,
        );
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::Fonts, cx);
        cx.notify();
    }

    pub(super) fn set_editor_font_family(&mut self, family: String, cx: &mut gpui::Context<Self>) {
        if self.editor_font_family == family {
            return;
        }

        self.editor_font_family = family;
        self.expanded_section = None;
        crate::font_preferences::set_current(
            cx,
            self.ui_font_family.clone(),
            self.editor_font_family.clone(),
            self.use_font_ligatures,
        );
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::Fonts, cx);
        cx.notify();
    }

    pub(super) fn set_use_font_ligatures(&mut self, enabled: bool, cx: &mut gpui::Context<Self>) {
        if self.use_font_ligatures == enabled {
            return;
        }

        self.use_font_ligatures = enabled;
        crate::font_preferences::set_current(
            cx,
            self.ui_font_family.clone(),
            self.editor_font_family.clone(),
            self.use_font_ligatures,
        );
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::Fonts, cx);
        cx.notify();
    }

    pub(super) fn set_date_time_format(
        &mut self,
        format: DateTimeFormat,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.date_time_format == format {
            return;
        }

        self.date_time_format = format;
        self.expanded_section = None;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::DateTimeFormat(format), cx);
        cx.notify();
    }

    pub(super) fn set_timezone(&mut self, timezone: Timezone, cx: &mut gpui::Context<Self>) {
        if self.timezone == timezone {
            return;
        }

        self.timezone = timezone;
        self.expanded_section = None;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::Timezone(timezone), cx);
        cx.notify();
    }

    pub(super) fn set_show_timezone(&mut self, enabled: bool, cx: &mut gpui::Context<Self>) {
        if self.show_timezone == enabled {
            return;
        }

        self.show_timezone = enabled;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::ShowTimezone(enabled), cx);
        cx.notify();
    }

    pub(super) fn set_group_worktree_tabs(&mut self, enabled: bool, cx: &mut gpui::Context<Self>) {
        if self.group_worktree_tabs == enabled {
            return;
        }
        self.group_worktree_tabs = enabled;
        crate::view::preference_sync::publish_tab_grouping(enabled, cx);
        cx.notify();
    }

    pub(super) fn set_show_repo_tab_close_button(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.show_repo_tab_close_button == enabled {
            return;
        }

        self.show_repo_tab_close_button = enabled;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::ShowRepoTabCloseButton(enabled), cx);
        cx.notify();
    }

    pub(super) fn set_change_tracking_view(
        &mut self,
        next: ChangeTrackingView,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.change_tracking_view == next {
            return;
        }

        self.change_tracking_view = next;
        self.expanded_section = None;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::ChangeTrackingView(next), cx);
        cx.notify();
    }

    pub(super) fn set_file_list_layout(
        &mut self,
        next: FileListLayout,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.file_list_layout == next {
            return;
        }

        self.file_list_layout = next;
        self.expanded_section = None;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::FileListLayout(next), cx);
        cx.notify();
    }

    pub(super) fn set_file_list_sort(
        &mut self,
        next: crate::view::rows::CommitFileSort,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.file_list_sort == next {
            return;
        }

        self.file_list_sort = next;
        self.expanded_section = None;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::FileListSort(next), cx);
        cx.notify();
    }

    pub(super) fn set_diff_scroll_sync(
        &mut self,
        next: DiffScrollSync,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_scroll_sync == next {
            return;
        }

        self.diff_scroll_sync = next;
        self.expanded_section = None;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::DiffScrollSync(next), cx);
        cx.notify();
    }

    pub(super) fn set_diff_content_mode(
        &mut self,
        next: DiffContentMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_content_mode == next {
            return;
        }

        self.diff_content_mode = next;
        self.expanded_section = None;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::DiffContentMode(next), cx);
        cx.notify();
    }

    pub(super) fn set_diff_whitespace_mode(
        &mut self,
        next: DiffWhitespaceMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_whitespace_mode == next {
            return;
        }

        self.diff_whitespace_mode = next;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::DiffWhitespaceMode(next), cx);
        cx.notify();
    }

    pub(super) fn set_diff_case_mode(&mut self, next: DiffCaseMode, cx: &mut gpui::Context<Self>) {
        if self.diff_case_mode == next {
            return;
        }

        self.diff_case_mode = next;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::DiffCaseMode(next), cx);
        cx.notify();
    }

    pub(super) fn set_diff_view_mode(&mut self, next: DiffViewMode, cx: &mut gpui::Context<Self>) {
        if self.diff_view_mode == next {
            return;
        }

        self.diff_view_mode = next;
        self.expanded_section = None;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::DiffViewMode(next), cx);
        cx.notify();
    }

    pub(super) fn set_diff_engine(&mut self, next: DiffEngine, cx: &mut gpui::Context<Self>) {
        if self.diff_engine == next {
            return;
        }
        self.diff_engine = next;
        self.expanded_section = None;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::DiffEngine(next), cx);
        cx.notify();
    }

    pub(super) fn set_diff_reveal_whitespace_chars(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_reveal_whitespace_chars == next {
            return;
        }

        self.diff_reveal_whitespace_chars = next;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::DiffRevealWhitespaceChars(next), cx);
        cx.notify();
    }

    pub(super) fn set_diff_word_wrap(&mut self, next: bool, cx: &mut gpui::Context<Self>) {
        if self.diff_word_wrap == next {
            return;
        }

        self.diff_word_wrap = next;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::DiffWordWrap(next), cx);
        cx.notify();
    }

    pub(super) fn set_diff_tab_size(&mut self, next: u8, cx: &mut gpui::Context<Self>) {
        if self.diff_tab_size == next {
            return;
        }

        self.diff_tab_size = next;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::DiffTabSize(next), cx);
        cx.notify();
    }

    pub(super) fn set_diff_show_line_numbers(&mut self, next: bool, cx: &mut gpui::Context<Self>) {
        if self.diff_show_line_numbers == next {
            return;
        }

        self.diff_show_line_numbers = next;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::DiffShowLineNumbers(next), cx);
        cx.notify();
    }

    pub(super) fn set_auto_save_file_edits(&mut self, next: bool, cx: &mut gpui::Context<Self>) {
        if self.auto_save_file_edits == next {
            return;
        }

        self.auto_save_file_edits = next;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::AutoSaveFileEdits(next), cx);
        cx.notify();
    }

    pub(super) fn set_open_next_file_after_last_change(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.open_next_file_after_last_change == next {
            return;
        }

        self.open_next_file_after_last_change = next;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::OpenNextFileAfterLastChange(next), cx);
        cx.notify();
    }

    pub(super) fn set_remote_markdown_image_policy(
        &mut self,
        next: RemoteMarkdownImagePolicy,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.remote_markdown_image_policy == next {
            return;
        }
        self.remote_markdown_image_policy = next;
        self.expanded_section = None;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::RemoteMarkdownImagePolicy(next), cx);
        cx.notify();
    }

    pub(super) fn toggle_remote_protocol(
        &mut self,
        protocol: RemoteProtocol,
        cx: &mut gpui::Context<Self>,
    ) {
        let allowed = !self.remote_url_policy.allows(protocol);
        self.remote_url_policy.set_allowed(protocol, allowed);
        let next = self.remote_url_policy;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::RemoteUrlPolicy(next), cx);
        cx.notify();
    }

    pub(super) fn set_check_for_updates_on_startup(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if crate::view::update_checks_disabled_by_environment()
            || self.check_for_updates_on_startup == next
        {
            return;
        }
        self.check_for_updates_on_startup = next;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::CheckForUpdatesOnStartup(next), cx);
        cx.notify();
    }

    pub(super) fn set_history_branch_names(
        &mut self,
        next: HistoryBranchNamesMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.history_branch_names == next {
            return;
        }
        self.history_branch_names = next;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::HistoryBranchNames(next), cx);
        cx.notify();
    }

    pub(super) fn set_history_column_preferences(
        &mut self,
        show_graph: bool,
        show_author: bool,
        show_date: bool,
        show_sha: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.history_show_graph == show_graph
            && self.history_show_author == show_author
            && self.history_show_date == show_date
            && self.history_show_sha == show_sha
        {
            return;
        }

        self.history_show_graph = show_graph;
        self.history_show_author = show_author;
        self.history_show_date = show_date;
        self.history_show_sha = show_sha;
        self.persist_preferences(cx);
        self.broadcast_preference(
            PreferenceChange::HistoryColumns {
                graph: show_graph,
                author: show_author,
                date: show_date,
                sha: show_sha,
            },
            cx,
        );
        cx.notify();
    }

    pub(super) fn set_history_highlight_commit_chain(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.history_highlight_commit_chain == enabled {
            return;
        }
        self.history_highlight_commit_chain = enabled;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::HistoryHighlightCommitChain(enabled), cx);
        cx.notify();
    }

    pub(super) fn set_history_show_graph_gradient(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.history_show_graph_gradient == enabled {
            return;
        }
        self.history_show_graph_gradient = enabled;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::HistoryShowGraphGradient(enabled), cx);
        cx.notify();
    }

    pub(super) fn set_files_follow_selected_commit(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.files_follow_selected_commit == enabled {
            return;
        }
        self.files_follow_selected_commit = enabled;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::FilesFollowSelectedCommit(enabled), cx);
        cx.notify();
    }

    pub(super) fn set_history_relative_dates(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.history_relative_dates == enabled {
            return;
        }

        self.history_relative_dates = enabled;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::HistoryRelativeDates(enabled), cx);
        cx.notify();
    }

    pub(super) fn set_history_show_tags(&mut self, enabled: bool, cx: &mut gpui::Context<Self>) {
        if self.history_show_tags == enabled {
            return;
        }

        self.history_show_tags = enabled;
        let tag_fetch_mode = self.history_tag_fetch_mode;
        self.persist_preferences(cx);
        self.broadcast_preference(
            PreferenceChange::HistoryTags {
                show: enabled,
                fetch_mode: tag_fetch_mode,
            },
            cx,
        );
        cx.notify();
    }

    pub(super) fn set_verify_commit_signatures(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.history_verify_commit_signatures == enabled {
            return;
        }

        self.history_verify_commit_signatures = enabled;
        if enabled {
            self.refresh_signing_tools(cx);
        } else {
            self.cancel_signing_tools_probe();
        }
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::VerifyCommitSignatures(enabled), cx);
        cx.notify();
    }

    pub(super) fn set_history_tag_fetch_mode(
        &mut self,
        mode: GitLogTagFetchMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.history_tag_fetch_mode == mode {
            return;
        }

        self.history_tag_fetch_mode = mode;
        let show_tags = self.history_show_tags;
        self.persist_preferences(cx);
        self.broadcast_preference(
            PreferenceChange::HistoryTags {
                show: show_tags,
                fetch_mode: mode,
            },
            cx,
        );
        cx.notify();
    }

    pub(super) fn set_default_history_mode(
        &mut self,
        mode: HistoryMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.default_history_mode == mode {
            return;
        }

        self.default_history_mode = mode;
        self.expanded_section = None;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::DefaultHistoryMode(mode), cx);
        cx.notify();
    }

    pub(super) fn set_default_tag_type(
        &mut self,
        tag_type: DefaultTagType,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.default_tag_type == tag_type {
            return;
        }

        self.default_tag_type = tag_type;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::DefaultTagType(tag_type), cx);
        cx.notify();
    }

    pub(super) fn set_git_activity_auto_open(
        &mut self,
        mode: gitcomet_state::model::GitActivityAutoOpen,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.git_activity_auto_open == mode {
            return;
        }

        self.git_activity_auto_open = mode;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::GitActivityAutoOpen(mode), cx);
        cx.notify();
    }

    pub(super) fn set_hidden_ref_settings(
        &mut self,
        settings: gitcomet_state::model::HiddenRefSettings,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.hidden_ref_settings == settings {
            return;
        }
        self.hidden_ref_settings = settings.clone();
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::HiddenRefSettings(settings), cx);
        cx.notify();
    }

    pub(super) fn set_hidden_ref_preset(
        &mut self,
        preset: &gitcomet_core::identity::HistoryRefPreset,
        hidden: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut next = self.hidden_ref_settings.clone();
        next.set_preset_hidden(preset, hidden);
        self.set_hidden_ref_settings(next, cx);
    }

    pub(super) fn add_hidden_ref_prefix(&mut self, cx: &mut gpui::Context<Self>) {
        let text = self.hidden_ref_prefix_input.read(cx).text().to_owned();
        let prefix = match gitcomet_state::model::HiddenRefPrefix::parse(&text) {
            Ok(prefix) => prefix,
            Err(error) => {
                self.hidden_ref_prefix_error = Some(error);
                cx.notify();
                return;
            }
        };
        let mut next = self.hidden_ref_settings.clone();
        next.add_custom_prefix(prefix);
        self.clear_hidden_ref_prefix_input(cx);
        self.set_hidden_ref_settings(next, cx);
    }

    pub(super) fn remove_hidden_ref_prefix(
        &mut self,
        prefix: &gitcomet_state::model::HiddenRefPrefix,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut next = self.hidden_ref_settings.clone();
        next.remove_custom_prefix(prefix);
        self.set_hidden_ref_settings(next, cx);
    }

    pub(super) fn clear_hidden_ref_prefix_input(&mut self, cx: &mut gpui::Context<Self>) {
        self.hidden_ref_prefix_error = None;
        self.hidden_ref_prefix_input.update(cx, |input, cx| {
            if !input.text().is_empty() {
                input.set_text(String::new(), cx);
            }
        });
        cx.notify();
    }

    pub(super) fn set_large_file_settings(
        &mut self,
        settings: gitcomet_state::model::LargeFileSettings,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.large_file_settings == settings {
            return;
        }
        self.large_file_settings = settings;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::LargeFileSettings(settings), cx);
        cx.notify();
    }

    pub(super) fn set_prune_deleted_remote_branches_on_fetch(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.prune_deleted_remote_branches_on_fetch == enabled {
            return;
        }

        self.prune_deleted_remote_branches_on_fetch = enabled;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::RemotePrune(enabled), cx);
        cx.notify();
    }

    pub(super) fn set_pull_fetch_scope(
        &mut self,
        scope: gitcomet_core::services::PullFetchScope,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.pull_fetch_scope == scope {
            return;
        }

        self.pull_fetch_scope = scope;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::PullFetchScope(scope), cx);
        cx.notify();
    }

    /// Shows or hides one sidebar section in every repository and window.
    pub(super) fn set_sidebar_section_shown(
        &mut self,
        key: &str,
        shown: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut hidden = crate::view::panes::hidden_sections::current_hidden_sections(cx)
            .unwrap_or_else(|| Arc::clone(&self.sidebar_hidden_sections));
        let sections = Arc::make_mut(&mut hidden);
        let changed = if shown {
            sections.remove(key)
        } else {
            sections.insert(key.to_owned())
        };
        if !changed {
            return;
        }
        self.sidebar_hidden_sections = Arc::clone(&hidden);
        crate::view::panes::hidden_sections::publish_hidden_sections(hidden, cx);
        cx.notify();
    }

    /// Takes a change a main window can make as well as this window. Every
    /// other preference changes only here, and is already applied.
    pub(in crate::view) fn apply_preference_change(
        &mut self,
        change: &PreferenceChange,
        cx: &mut gpui::Context<Self>,
    ) {
        if let PreferenceChange::SidebarHiddenSections = change
            && let Some(hidden) = crate::view::panes::hidden_sections::current_hidden_sections(cx)
            && self.sidebar_hidden_sections != hidden
        {
            self.sidebar_hidden_sections = hidden;
            cx.notify();
        }
    }

    pub(super) fn set_recommend_repo_maintenance(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.recommend_repo_maintenance == enabled {
            return;
        }

        self.recommend_repo_maintenance = enabled;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::MaintenanceRecommendations(enabled), cx);
        cx.notify();
    }

    pub(super) fn set_auto_fetch_enabled(&mut self, enabled: bool, cx: &mut gpui::Context<Self>) {
        if self.auto_fetch.enabled == enabled {
            return;
        }
        self.auto_fetch.enabled = enabled;
        self.persist_preferences(cx);
        self.broadcast_preference(PreferenceChange::AutoFetch(self.auto_fetch), cx);
        cx.notify();
    }

    pub(super) fn commit_auto_fetch_interval(&mut self, cx: &mut gpui::Context<Self>) {
        let interval = self
            .auto_fetch_interval_input
            .read(cx)
            .text()
            .trim()
            .parse::<u16>()
            .ok()
            .and_then(AutoFetchInterval::new);
        let Some(interval) = interval else {
            self.auto_fetch_interval_error = Some("Enter a whole number from 5 to 1,440 minutes.");
            cx.notify();
            return;
        };
        let changed = self.auto_fetch.interval != interval;
        self.auto_fetch.interval = interval;
        self.reset_auto_fetch_interval_input(cx);
        if changed {
            self.persist_preferences(cx);
            self.broadcast_preference(PreferenceChange::AutoFetch(self.auto_fetch), cx);
        }
    }

    pub(super) fn reset_auto_fetch_interval_input(&mut self, cx: &mut gpui::Context<Self>) {
        self.auto_fetch_interval_error = None;
        let value = self.auto_fetch.interval.minutes().to_string();
        self.auto_fetch_interval_input.update(cx, |input, cx| {
            if input.text() != value {
                input.set_text(value, cx);
            }
        });
        cx.notify();
    }
}

impl SettingsWindowView {
    fn publish_appearance(&mut self, cx: &mut gpui::Context<Self>) {
        self.theme = self.theme.with_appearance(self.appearance_metrics);
        crate::view::preference_sync::publish_appearance(self.appearance_metrics, cx);
        cx.notify();
    }

    pub(super) fn set_italic_comments(&mut self, enabled: bool, cx: &mut gpui::Context<Self>) {
        if self.appearance_metrics.italic_comments == enabled {
            return;
        }
        self.appearance_metrics.italic_comments = enabled;
        self.publish_appearance(cx);
    }

    pub(super) fn set_font_size(
        &mut self,
        role: FontRole,
        value: u32,
        cx: &mut gpui::Context<Self>,
    ) {
        if !role.range().contains(&value) {
            return;
        }
        self.font_size_inputs[role.index()].update(cx, |input, cx| {
            if input.text() != value.to_string() {
                input.set_text(value.to_string(), cx);
            }
        });
        if self.appearance_metrics.size(role) == value {
            return;
        }
        self.appearance_metrics.set_size(role, value);
        self.publish_appearance(cx);
    }

    pub(super) fn set_density(&mut self, density: UiDensity, cx: &mut gpui::Context<Self>) {
        if self.appearance_metrics.density == density {
            return;
        }
        self.appearance_metrics.density = density;
        self.publish_appearance(cx);
    }
}
