use super::{SettingsCategory, ThemeMode, layout, settings_window_options};
use crate::kit::window_chrome::{TitleBarState, TitledWindow};
use crate::menu_labels::REPOSITORY_SETTINGS;
use crate::theme::AppTheme;
use crate::ui_scale;
use crate::view::{GitCometTooltipExt, UiPreferences, components, path_display, repository_names};
use gitcomet_state::model::RepoState;
use gitcomet_state::store::repository_settings::{RepositorySettings, RepositorySettingsTarget};
use gpui::prelude::*;
use gpui::{
    App, Entity, FontWeight, Render, ScrollHandle, SharedString, Stateful, Window, div, px,
};
use std::path::{Path, PathBuf};

mod git_flow;
mod navigation;
#[cfg(test)]
mod tests;

use git_flow::GitFlowPage;
pub(super) use navigation::RepositorySection;

pub(crate) fn menu_path(repo: &RepoState) -> Option<&Path> {
    (!repo.is_provisional_external_drop_open()).then_some(&repo.spec.workdir)
}

pub(crate) fn open(path: PathBuf, origin: gpui::AnyWindowHandle, cx: &mut App) {
    open_section(path, RepositorySection::General, origin, cx)
}

pub(super) fn open_section(
    path: PathBuf,
    section: RepositorySection,
    origin: gpui::AnyWindowHandle,
    cx: &mut App,
) {
    let Some(settings) = crate::app::repository_settings(cx) else {
        return;
    };
    cx.spawn(async move |cx| {
        let reader = settings.clone();
        let result = crate::ui_runtime::background_compute(move || {
            reader
                .lookup()
                .resolve(&path)
                .map_err(|error| (path, error.to_string()))
        })
        .await;
        cx.update(move |cx| match result {
            Ok(target) => show_section(settings, target, section, cx),
            Err((path, reason)) => {
                let _ = origin.update(cx, |_, window, cx| {
                    window.prompt(
                        gpui::PromptLevel::Warning,
                        "Repository unavailable",
                        Some(&format!("{}\n{reason}", path.display())),
                        &[gpui::PromptButton::new("OK")],
                        cx,
                    )
                });
            }
        });
    })
    .detach();
}

pub(super) fn open_windows(
    cx: &App,
) -> impl Iterator<Item = gpui::WindowHandle<RepositoryWindow>> + use<> {
    cx.windows()
        .into_iter()
        .filter_map(|window| window.downcast::<RepositoryWindow>())
}

fn show_section(
    settings: RepositorySettings,
    target: RepositorySettingsTarget,
    section: RepositorySection,
    cx: &mut App,
) {
    let title: SharedString = format!(
        "{REPOSITORY_SETTINGS} — {}",
        path_display::path_display_string(&target.workdir)
    )
    .into();
    for handle in open_windows(cx) {
        if handle
            .read_with(cx, |view, _| view.target.key == target.key)
            .unwrap_or(false)
        {
            let _ = handle.update(cx, |view, window, cx| {
                window.activate();
                if view.target.workdir != target.workdir {
                    if view.dirty(cx) || view.saving() {
                        if section == RepositorySection::GitFlow {
                            drop(window.prompt(
                                gpui::PromptLevel::Warning,
                                "Another worktree has unsaved settings",
                                Some("Save or discard the changes in this window before opening Git Flow for another worktree."),
                                &[gpui::PromptButton::new("OK")],
                                cx,
                            ));
                        }
                        return;
                    }
                    view.target.workdir = target.workdir;
                    view.target.linked = target.linked;
                    view.title = title;
                    view.git_flow = GitFlowPage::default();
                    window.set_window_title(&view.title);
                }
                view.search_input.update(cx, |input, cx| input.set_text("", cx));
                view.select_section(section, window, cx);
                cx.notify();
            });
            cx.activate(true);
            return;
        }
    }

    let percent = ui_scale::default_percent(cx);
    let options = settings_window_options(title.clone(), percent, cx);
    let opened = cx.open_window(options, move |window, cx| {
        ui_scale::apply_to_window(window, percent);
        window.set_window_title(&title);
        window.on_window_should_close(cx, |window, cx| {
            if let Some(Some(view)) = window.root::<RepositoryWindow>() {
                view.update(cx, |view, cx| view.request_close(false, window, cx));
            }
            false
        });
        cx.new(|cx| {
            let mut view = RepositoryWindow::new(settings, target, title, window, cx);
            view.select_section(section, window, cx);
            view
        })
    });
    // As for the settings window: a refused window must not end the app.
    if let Err(err) = opened {
        eprintln!("Failed to open Repository Settings: {err:#}");
        return;
    }
    cx.activate(true);
}

enum SaveState {
    Idle,
    Saving,
    Failed { name: String, error: String },
}

pub(crate) struct RepositoryWindow {
    toast_host: Entity<super::ToastHost>,
    title_bar: TitleBarState,
    title: SharedString,
    theme_mode: ThemeMode,
    theme: AppTheme,
    target: RepositorySettingsTarget,
    settings: RepositorySettings,
    search_input: Entity<components::TextInput>,
    search_query: String,
    nav_scroll: ScrollHandle,
    settings_window_scroll: ScrollHandle,
    section: RepositorySection,
    git_flow: GitFlowPage,
    input: Entity<components::TextInput>,
    save_state: SaveState,
    confirming: bool,
    proxy: super::proxy_editor::ProxyEditor,
}

const SAVING_NAME: &str = "Wait for the current save to finish.";

impl RepositoryWindow {
    fn new(
        settings: RepositorySettings,
        target: RepositorySettingsTarget,
        title: SharedString,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let theme_mode = UiPreferences::for_window(&crate::session_writes::load_for_window(cx), cx)
            .appearance
            .theme_mode;
        let theme = theme_mode.resolve_theme(window.appearance());
        let view = cx.weak_entity();
        let mut initial = true;
        window
            .observe_window_appearance(move |window, app| {
                if std::mem::take(&mut initial) {
                    return;
                }
                let _ = view.update(app, |view, cx| {
                    if view.theme_mode.is_automatic() {
                        view.apply_theme_mode(view.theme_mode.clone(), window, cx);
                    }
                });
            })
            .detach();
        cx.observe_window_activation(window, |_, window, cx| {
            crate::window_focus::reset_on_deactivation(window, cx);
        })
        .detach();
        let search_input = layout::search_input(cx);
        cx.observe_in(&search_input, window, |view, input, window, cx| {
            let query = input.read(cx).text().trim().to_lowercase();
            if view.search_query != query {
                view.search_query = query;
                if !view.section.matches(&view.search_query)
                    && let Some(section) = RepositorySection::ALL
                        .into_iter()
                        .find(|section| section.matches(&view.search_query))
                {
                    view.show_section(section, window, cx);
                }
                cx.notify();
            }
        })
        .detach();
        let input = cx.new(|cx| {
            let mut input = components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "Automatic name".into(),
                    ..Default::default()
                },
                cx,
            );
            input.set_text(target.custom_name.clone().unwrap_or_default(), cx);
            input
        });
        cx.observe(&input, |this, input, cx| {
            if let SaveState::Failed { name, .. } = &this.save_state
                && input.read(cx).text().trim() != name
            {
                this.save_state = SaveState::Idle;
            }
            if input.update(cx, |input, _| input.take_enter_pressed()) {
                this.save(cx);
            }
            cx.notify();
        })
        .detach();
        let proxy =
            super::proxy_editor::ProxyEditor::repository(settings.clone(), target.clone(), cx);
        Self {
            proxy,
            toast_host: cx.new(|cx| super::ToastHost::for_window(window, cx)),
            title_bar: TitleBarState::default(),
            title,
            theme,
            theme_mode,
            settings,
            target,
            search_input,
            search_query: String::new(),
            nav_scroll: ScrollHandle::default(),
            settings_window_scroll: ScrollHandle::default(),
            section: RepositorySection::General,
            git_flow: GitFlowPage::default(),
            input,
            save_state: SaveState::Idle,
            confirming: false,
        }
    }

    pub(super) fn apply_theme_mode(
        &mut self,
        mode: ThemeMode,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.theme = mode.resolve_theme(window.appearance());
        self.theme_mode = mode;
        cx.notify();
    }

    fn saving(&self) -> bool {
        matches!(self.save_state, SaveState::Saving) || self.git_flow.saving()
    }

    fn dirty(&self, cx: &App) -> bool {
        self.name_dirty(cx) || self.git_flow.dirty(cx) || self.proxy.dirty(cx)
    }

    fn name_dirty(&self, cx: &App) -> bool {
        self.input.read(cx).text().trim() != self.target.custom_name.as_deref().unwrap_or_default()
    }

    fn save(&mut self, cx: &mut gpui::Context<Self>) {
        if matches!(self.save_state, SaveState::Saving) || !self.name_dirty(cx) {
            return;
        }
        let name = self.input.read(cx).text().trim().to_owned();
        self.input.update(cx, |input, cx| {
            input.set_edit_disabled_reason(Some(SAVING_NAME), cx)
        });
        self.save_state = SaveState::Saving;
        let saved = self.settings.save_name(self.target.clone(), name.clone());
        cx.spawn(async move |view, cx| {
            // The store already runs the write on its own executor. Only the
            // deterministic UI runtime needs to wait for it before parking.
            let result = if crate::ui_runtime::current().uses_background_compute() {
                saved.recv().await
            } else {
                saved.recv_blocking()
            }
            .map_err(|error| error.to_string())
            .and_then(|result| result.map_err(|error| error.to_string()));
            let _ = view.update(cx, |this, cx| {
                this.input
                    .update(cx, |input, cx| input.set_read_only(false, cx));
                match result {
                    Ok(()) => {
                        this.target.custom_name = (!name.is_empty()).then(|| name.clone());
                        repository_names::saved(&this.target, cx);
                        this.input.update(cx, |input, cx| input.set_text(name, cx));
                        this.save_state = SaveState::Idle;
                    }
                    Err(error) => this.save_state = SaveState::Failed { name, error },
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn request_close(
        &mut self,
        quitting: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.confirming || self.saving() {
            if quitting {
                crate::view::close_deletes::cancel_quit(cx);
            }
            return;
        }
        if !self.dirty(cx) {
            crate::app::mark_clean_shutdown_if_last_window_from_view(cx);
            window.remove_window();
            return;
        }
        self.confirming = true;
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            if self.git_flow.dirty(cx) {
                "Discard unsaved repository settings?"
            } else {
                "Discard unsaved repository name?"
            },
            Some(&self.target.workdir.display().to_string()),
            &[
                gpui::PromptButton::cancel("Keep editing"),
                gpui::PromptButton::new("Discard"),
            ],
            cx,
        );
        cx.spawn_in(window, async move |view, cx| {
            let discard = answer.await.ok() == Some(1);
            let _ = view.update_in(cx, |this, window, cx| {
                this.confirming = false;
                if discard {
                    crate::app::mark_clean_shutdown_if_last_window_from_view(cx);
                    window.remove_window();
                    if quitting {
                        cx.defer(crate::app::quit_app_or_warn);
                    }
                } else if quitting {
                    crate::view::close_deletes::cancel_quit(cx);
                }
            });
        })
        .detach();
    }

    fn general_card(&self, theme: AppTheme, cx: &mut gpui::Context<Self>) -> Stateful<gpui::Div> {
        let target = &self.target;
        let name = repository_names::label(
            &target.workdir,
            target.custom_name.as_deref(),
            target.linked,
        );
        let path = path_display::home_relative_display(&target.workdir);
        let secondary = || {
            div()
                .text_size(theme.ui_text(13.0))
                .text_color(theme.colors.foreground.secondary)
        };
        let unchanged = (!self.name_dirty(cx)).then_some("The repository name has not changed.");
        let (button, reason) = match self.save_state {
            SaveState::Idle => ("Save", unchanged),
            SaveState::Saving => ("Saving…", Some(SAVING_NAME)),
            SaveState::Failed { .. } => ("Retry", unchanged),
        };
        let save = components::Button::new("repository_name_save", button)
            .style(components::ButtonStyle::Filled)
            .disabled_reason(reason)
            .on_click(theme, cx, |view, _, _, cx| view.save(cx));
        let header = div()
            .px_2()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .id("repository_settings_name")
                    .debug_selector(|| "repository_settings_name".into())
                    .text_size(theme.ui_text(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(name.clone())
                    .gitcomet_tooltip(theme, name),
            )
            .child(
                secondary()
                    .id("repository_settings_path")
                    .debug_selector(|| "repository_settings_path".into())
                    .truncate()
                    .text_ellipsis_start()
                    .child(path.clone())
                    .gitcomet_tooltip(theme, path),
            );
        components::settings_card("repository_general", SettingsCategory::General.label(), theme)
            .child(header)
            .child(
                div()
                    .px_2()
                    .pt_2()
                    .text_size(theme.ui_text(14.0))
                    .child("Repository name"),
            )
            .child(
                div()
                    .px_2()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div()
                        .debug_selector(|| "repository_name_input".into())
                        .flex_1().min_w(px(0.0)).child(self.input.clone()))
                    .child(save),
            )
            .child(
                secondary()
                    .px_2()
                    .child("All workspaces and linked worktrees share this name. Leave it empty to use the checkout folder name."),
            )
            .when_some(
                match &self.save_state {
                    SaveState::Failed { error, .. } => Some(error.clone()),
                    _ => None,
                },
                |content, error| {
                    content.child(
                        secondary()
                            .px_2()
                            .text_color(theme.colors.status.danger.foreground)
                            .child(format!("Could not save the name. {error}")),
                    )
                },
            )
    }
}

impl RepositoryWindow {
    fn proxy_card(
        &self,
        theme: AppTheme,
        percent: u32,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let scale = ui_scale::UiScale::from_percent(percent).with_appearance(theme.metrics);
        components::settings_card("repository_proxy", "Proxy", theme)
            .child(self.proxy.render(theme, scale, cx).pb_2())
    }
}

impl super::proxy_editor::ProxyHost for RepositoryWindow {
    fn proxy_editor(&mut self) -> &mut super::proxy_editor::ProxyEditor {
        &mut self.proxy
    }
}

pub(crate) fn guard_quit(cx: &mut App) -> bool {
    for handle in open_windows(cx) {
        if handle
            .read_with(cx, |view, cx| view.dirty(cx) || view.saving())
            .unwrap_or(false)
        {
            let _ = handle.update(cx, |view, window, cx| {
                window.activate();
                view.request_close(true, window, cx);
            });
            return true;
        }
    }
    false
}

impl TitledWindow for RepositoryWindow {
    fn title_bar_state(&mut self) -> &mut TitleBarState {
        &mut self.title_bar
    }

    fn close_window(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.request_close(false, window, cx);
    }
}

impl Render for RepositoryWindow {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let id = window.window_handle().window_id();
        let percent = ui_scale::percent_for_window(cx, id);
        let theme = self.theme.with_appearance(crate::appearance::current(cx));
        crate::theme::set_window_theme(cx, id, theme);
        let page = layout::page(
            self.navigation(theme, percent, cx),
            match self.section {
                RepositorySection::General => self.general_card(theme, cx),
                RepositorySection::GitFlow => self.git_flow_card(theme, percent, window, cx),
                RepositorySection::Proxy => self.proxy_card(theme, percent, cx),
            },
            &self.settings_window_scroll,
            theme,
        );
        layout::frame(self, self.title.clone(), page, theme, percent, window, cx)
            .child(super::ToastHost::layer(percent).child(self.toast_host.clone()))
    }
}
