use super::*;
use crate::view::branch_sidebar::section_order::{SectionMove, SectionOrder};
use crate::view::panes::{hidden_sections, section_preferences};
use crate::view::preferences::SidebarPreferences;

impl SettingsWindowView {
    pub(super) fn save_and_broadcast(
        &self,
        change: PreferenceChange,
        cx: &mut gpui::Context<Self>,
    ) {
        crate::view::preferences::patch::enqueue(change.settings_patch(), cx);
        self.broadcast_preference(change, cx);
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
        self.save_and_broadcast(PreferenceChange::Terminal(next), cx);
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
        cx: &mut gpui::Context<Self>,
    ) -> Entity<components::TextInput> {
        cx.new(|cx| {
            let mut input = components::TextInput::new(
                components::TextInputOptions {
                    placeholder: placeholder.into(),
                    ..Default::default()
                },
                cx,
            );
            input.set_text(value, cx);
            input
        })
    }

    pub(super) fn external_tool_input(
        kind: ExternalTool,
        cx: &mut gpui::Context<Self>,
    ) -> ExternalToolInput {
        let command = kind.current(cx).unwrap_or_default().to_owned();
        let input = Self::tool_input("Git default", command, cx);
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
            draft: Default::default(),
        }
    }

    fn command_input(&mut self, kind: ExternalTool) -> &mut ExternalToolInput {
        match kind {
            ExternalTool::Diff => &mut self.external_diff,
            ExternalTool::Merge => &mut self.external_merge,
        }
    }

    fn persist_external_command(
        &mut self,
        kind: ExternalTool,
        command: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut settings = session::UiSettings::default();
        match kind {
            ExternalTool::Diff => settings.external_diff_command = Some(command),
            ExternalTool::Merge => settings.external_merge_command = Some(command),
        }
        let input = self.command_input(kind);
        input.save_error = None;
        cx.notify();
        let Some(receipt) = input.draft.enqueue(settings) else {
            return;
        };
        let revision = input.draft.revision();
        cx.spawn(async move |view, cx| {
            if let Ok(Err(error)) = receipt.recv().await {
                let _ = view.update(cx, |this, cx| {
                    let input = this.command_input(kind);
                    if input.draft.revision() == revision {
                        input.save_error = Some(format!("Could not save command. {error}"));
                        cx.notify();
                    }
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

    pub(super) fn persist_external_editor_preference(&mut self, cx: &mut gpui::Context<Self>) {
        let setting = self.external_editor_setting.clone();
        crate::external_editor::set_configured_setting_override(setting.clone());
        let _ = self
            .external_editor_draft
            .enqueue(external_editor_preference_settings(setting.clone()));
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
        crate::view::preferences::patch::enqueue(
            session::UiSettings {
                ui_scale_percent: Some(percent),
                ..Default::default()
            },
            cx,
        );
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
        crate::view::preferences::patch::enqueue(
            session::UiSettings {
                window_controls_mode: Some(mode.key().to_owned()),
                ..Default::default()
            },
            cx,
        );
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
        crate::view::preferences::patch::enqueue(
            session::UiSettings {
                browser_open_target: Some(target.key().to_owned()),
                ..Default::default()
            },
            cx,
        );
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
        self.save_and_broadcast(PreferenceChange::ThemeMode(mode.clone()), cx);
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
        crate::view::preferences::patch::enqueue(
            session::UiSettings {
                ui_font_family: Some(self.ui_font_family.clone()),
                ..Default::default()
            },
            cx,
        );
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
        crate::view::preferences::patch::enqueue(
            session::UiSettings {
                editor_font_family: Some(self.editor_font_family.clone()),
                ..Default::default()
            },
            cx,
        );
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
        crate::view::preferences::patch::enqueue(
            session::UiSettings {
                use_font_ligatures: Some(enabled),
                ..Default::default()
            },
            cx,
        );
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
        self.save_and_broadcast(PreferenceChange::DateTimeFormat(format), cx);
        cx.notify();
    }

    pub(super) fn set_timezone(&mut self, timezone: Timezone, cx: &mut gpui::Context<Self>) {
        if self.timezone == timezone {
            return;
        }

        self.timezone = timezone;
        self.expanded_section = None;
        self.save_and_broadcast(PreferenceChange::Timezone(timezone), cx);
        cx.notify();
    }

    pub(super) fn set_show_timezone(&mut self, enabled: bool, cx: &mut gpui::Context<Self>) {
        if self.show_timezone == enabled {
            return;
        }

        self.show_timezone = enabled;
        self.save_and_broadcast(PreferenceChange::ShowTimezone(enabled), cx);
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
        self.save_and_broadcast(PreferenceChange::ShowRepoTabCloseButton(enabled), cx);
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
        self.save_and_broadcast(PreferenceChange::ChangeTrackingView(next), cx);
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
        self.save_and_broadcast(PreferenceChange::FileListLayout(next), cx);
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
        self.save_and_broadcast(PreferenceChange::FileListSort(next), cx);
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
        self.save_and_broadcast(PreferenceChange::DiffScrollSync(next), cx);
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
        self.save_and_broadcast(PreferenceChange::DiffContentMode(next), cx);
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
        self.save_and_broadcast(PreferenceChange::DiffWhitespaceMode(next), cx);
        cx.notify();
    }

    pub(super) fn set_diff_case_mode(&mut self, next: DiffCaseMode, cx: &mut gpui::Context<Self>) {
        if self.diff_case_mode == next {
            return;
        }

        self.diff_case_mode = next;
        self.save_and_broadcast(PreferenceChange::DiffCaseMode(next), cx);
        cx.notify();
    }

    pub(super) fn set_diff_view_mode(&mut self, next: DiffViewMode, cx: &mut gpui::Context<Self>) {
        if self.diff_view_mode == next {
            return;
        }

        self.diff_view_mode = next;
        self.expanded_section = None;
        self.save_and_broadcast(PreferenceChange::DiffViewMode(next), cx);
        cx.notify();
    }

    pub(super) fn set_diff_engine(&mut self, next: DiffEngine, cx: &mut gpui::Context<Self>) {
        if self.diff_engine == next {
            return;
        }
        self.diff_engine = next;
        self.expanded_section = None;
        self.save_and_broadcast(PreferenceChange::DiffEngine(next), cx);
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
        self.save_and_broadcast(PreferenceChange::DiffRevealWhitespaceChars(next), cx);
        cx.notify();
    }

    pub(super) fn set_diff_word_wrap(&mut self, next: bool, cx: &mut gpui::Context<Self>) {
        if self.diff_word_wrap == next {
            return;
        }

        self.diff_word_wrap = next;
        self.save_and_broadcast(PreferenceChange::DiffWordWrap(next), cx);
        cx.notify();
    }

    pub(super) fn set_diff_lens(&mut self, next: bool, cx: &mut gpui::Context<Self>) {
        if self.diff_lens == next {
            return;
        }

        self.diff_lens = next;
        self.save_and_broadcast(PreferenceChange::DiffLens(next), cx);
        cx.notify();
    }

    pub(super) fn set_diff_tab_size(&mut self, next: u8, cx: &mut gpui::Context<Self>) {
        if self.diff_tab_size == next {
            return;
        }

        self.diff_tab_size = next;
        self.save_and_broadcast(PreferenceChange::DiffTabSize(next), cx);
        cx.notify();
    }

    pub(super) fn set_diff_show_line_numbers(&mut self, next: bool, cx: &mut gpui::Context<Self>) {
        if self.diff_show_line_numbers == next {
            return;
        }

        self.diff_show_line_numbers = next;
        self.save_and_broadcast(PreferenceChange::DiffShowLineNumbers(next), cx);
        cx.notify();
    }

    pub(super) fn set_auto_save_file_edits(&mut self, next: bool, cx: &mut gpui::Context<Self>) {
        if self.auto_save_file_edits == next {
            return;
        }

        self.auto_save_file_edits = next;
        self.save_and_broadcast(PreferenceChange::AutoSaveFileEdits(next), cx);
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
        self.save_and_broadcast(PreferenceChange::OpenNextFileAfterLastChange(next), cx);
        cx.notify();
    }

    pub(super) fn apply_commit_limits(&mut self, cx: &mut gpui::Context<Self>) {
        let [Some(summary), Some(line)] = [
            &self.commit_summary_warning_input,
            &self.commit_line_limit_input,
        ]
        .map(|input| {
            input
                .read(cx)
                .text()
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|n| *n > 0)
        }) else {
            self.commit_limit_error = Some("Enter a positive whole number for each column limit.");
            cx.notify();
            return;
        };
        let Some(limits) = CommitMessageLimits::new(summary, line) else {
            self.commit_limit_error = Some("The summary warning cannot exceed the line limit.");
            cx.notify();
            return;
        };
        if self.commit_message_limits != limits {
            self.commit_message_limits = limits;
            self.save_and_broadcast(PreferenceChange::CommitMessageLimits(limits), cx);
        }
        self.reset_commit_limit_inputs(cx);
    }

    pub(super) fn reset_commit_limit_inputs(&mut self, cx: &mut gpui::Context<Self>) {
        self.commit_limit_error = None;
        let limits = self.commit_message_limits;
        for (input, value) in [
            (&self.commit_summary_warning_input, limits.summary_warning),
            (&self.commit_line_limit_input, limits.line_limit),
        ] {
            input.update(cx, |input, cx| input.set_text(value.to_string(), cx));
        }
        cx.notify();
    }

    pub(super) fn set_commit_message_auto_wrap(
        &mut self,
        next: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.commit_message_auto_wrap == next {
            return;
        }

        self.commit_message_auto_wrap = next;
        self.save_and_broadcast(PreferenceChange::CommitMessageAutoWrap(next), cx);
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
        self.save_and_broadcast(PreferenceChange::RemoteMarkdownImagePolicy(next), cx);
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
        self.save_and_broadcast(PreferenceChange::RemoteUrlPolicy(next), cx);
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
        self.save_and_broadcast(PreferenceChange::CheckForUpdatesOnStartup(next), cx);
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
        self.save_and_broadcast(PreferenceChange::HistoryBranchNames(next), cx);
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
        self.save_and_broadcast(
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
        self.save_and_broadcast(PreferenceChange::HistoryHighlightCommitChain(enabled), cx);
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
        self.save_and_broadcast(PreferenceChange::HistoryShowGraphGradient(enabled), cx);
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
        self.save_and_broadcast(PreferenceChange::FilesFollowSelectedCommit(enabled), cx);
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
        self.save_and_broadcast(PreferenceChange::HistoryRelativeDates(enabled), cx);
        cx.notify();
    }

    pub(super) fn set_history_show_tags(&mut self, enabled: bool, cx: &mut gpui::Context<Self>) {
        if self.history_show_tags == enabled {
            return;
        }

        self.history_show_tags = enabled;
        let tag_fetch_mode = self.history_tag_fetch_mode;
        self.save_and_broadcast(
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
        self.save_and_broadcast(PreferenceChange::VerifyCommitSignatures(enabled), cx);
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
        self.save_and_broadcast(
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
        self.save_and_broadcast(PreferenceChange::DefaultHistoryMode(mode), cx);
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
        self.save_and_broadcast(PreferenceChange::DefaultTagType(tag_type), cx);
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
        self.save_and_broadcast(PreferenceChange::GitActivityAutoOpen(mode), cx);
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
        self.save_and_broadcast(PreferenceChange::HiddenRefSettings(settings), cx);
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
        self.save_and_broadcast(PreferenceChange::LargeFileSettings(settings), cx);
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
        self.save_and_broadcast(PreferenceChange::RemotePrune(enabled), cx);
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
        self.save_and_broadcast(PreferenceChange::PullFetchScope(scope), cx);
        cx.notify();
    }

    /// The sidebar preferences a change starts from: the latest published
    /// ones, which this window may not have applied yet.
    fn latest_sidebar_sections(&self, cx: &gpui::App) -> SidebarPreferences {
        section_preferences::current_sidebar_preferences(cx)
            .unwrap_or_else(|| self.sidebar_sections.clone())
    }

    fn publish_sidebar_sections(
        &mut self,
        sidebar: SidebarPreferences,
        cx: &mut gpui::Context<Self>,
    ) {
        self.sidebar_sections = sidebar.clone();
        section_preferences::publish_sidebar_preferences(sidebar, cx);
        cx.notify();
    }

    /// Shows or hides one sidebar section in every repository and window.
    pub(super) fn set_sidebar_section_shown(
        &mut self,
        key: &str,
        shown: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut sidebar = self.latest_sidebar_sections(cx);
        let hidden = Arc::make_mut(&mut sidebar.hidden_sections);
        let changed = if shown {
            hidden.remove(key)
        } else {
            hidden.insert(key.to_owned())
        };
        if changed {
            self.publish_sidebar_sections(sidebar, cx);
        }
    }

    pub(super) fn move_sidebar_section(
        &mut self,
        key: &str,
        way: SectionMove,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut sidebar = self.latest_sidebar_sections(cx);
        let moved = hidden_sections::move_section(
            &sidebar.section_order,
            key,
            way,
            &hidden_sections::known_contributed_sections(cx),
            &sidebar.hidden_sections,
        );
        if moved != sidebar.section_order {
            sidebar.section_order = moved;
            self.publish_sidebar_sections(sidebar, cx);
        }
    }

    pub(super) fn reset_sidebar_section_order(&mut self, cx: &mut gpui::Context<Self>) {
        let mut sidebar = self.latest_sidebar_sections(cx);
        if !sidebar.section_order.is_default() {
            sidebar.section_order = SectionOrder::default();
            self.publish_sidebar_sections(sidebar, cx);
        }
    }

    /// Takes a change a main window can make as well as this window. Every
    /// other preference changes only here, and is already applied.
    pub(in crate::view) fn apply_preference_change(
        &mut self,
        change: &PreferenceChange,
        cx: &mut gpui::Context<Self>,
    ) {
        if let PreferenceChange::SidebarSections = change
            && let Some(sidebar) = section_preferences::current_sidebar_preferences(cx)
            && self.sidebar_sections != sidebar
        {
            self.sidebar_sections = sidebar;
            cx.notify();
        }
    }

    pub(super) fn set_follow_submodule_pointers(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.follow_submodule_pointers == enabled {
            return;
        }

        self.follow_submodule_pointers = enabled;
        self.save_and_broadcast(
            PreferenceChange::SubmoduleSettings(gitcomet_state::model::SubmoduleSettings {
                follow_pointers: enabled,
            }),
            cx,
        );
        cx.notify();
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
        self.save_and_broadcast(PreferenceChange::MaintenanceRecommendations(enabled), cx);
        cx.notify();
    }

    pub(super) fn set_auto_fetch_enabled(&mut self, enabled: bool, cx: &mut gpui::Context<Self>) {
        if self.auto_fetch.enabled == enabled {
            return;
        }
        self.auto_fetch.enabled = enabled;
        self.save_and_broadcast(PreferenceChange::AutoFetch(self.auto_fetch), cx);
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
            self.save_and_broadcast(PreferenceChange::AutoFetch(self.auto_fetch), cx);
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
        let mut next = crate::appearance::current(cx);
        if next.italic_comments == enabled {
            return;
        }
        next.italic_comments = enabled;
        self.appearance_metrics = next;
        self.publish_appearance(cx);
    }

    pub(super) fn set_diff_palette(&mut self, palette: DiffPalette, cx: &mut gpui::Context<Self>) {
        let mut next = crate::appearance::current(cx);
        if next.diff_palette == palette {
            return;
        }
        next.diff_palette = palette;
        self.appearance_metrics = next;
        self.expanded_section = None;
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
        let mut next = crate::appearance::current(cx);
        if next.size(role) == value {
            return;
        }
        next.set_size(role, value);
        self.appearance_metrics = next;
        self.publish_appearance(cx);
    }

    pub(super) fn set_density(&mut self, density: UiDensity, cx: &mut gpui::Context<Self>) {
        let mut next = crate::appearance::current(cx);
        if next.density == density {
            return;
        }
        next.density = density;
        self.appearance_metrics = next;
        self.publish_appearance(cx);
    }
}
