use super::{
    SettingsWindowView, ThemeMode, settings_window_client_inset_for_scale, settings_window_frame,
    settings_window_options_for_scale,
};
use crate::kit::window_chrome::{self, TitleBarState, TitledWindow};
use crate::theme::AppTheme;
use crate::ui_scale;
use crate::view::{GitCometTooltipExt, UiPreferences, components, path_display, repository_names};
use gitcomet_state::session;
use gitcomet_state::store::repository_settings::{RepositorySettings, RepositorySettingsTarget};
use gpui::prelude::*;
use gpui::{App, Bounds, Entity, FontWeight, Render, Stateful, Window, WindowOptions, div, px};
use std::path::PathBuf;

const TITLE: &str = "Repository Settings";
const DEFAULT_WIDTH: f32 = 560.0;
const DEFAULT_HEIGHT: f32 = 448.0;
const MIN_WIDTH: f32 = 360.0;
const MIN_HEIGHT: f32 = 320.0;

mod git_flow;
#[cfg(test)]
mod tests;

#[derive(Clone)]
struct WorkspaceSource {
    id: session::WorkspaceId,
    path: PathBuf,
}

pub(crate) fn open(path: PathBuf, origin: gpui::AnyWindowHandle, cx: &mut App) {
    let Some(settings) = crate::app::repository_settings(cx) else {
        return;
    };
    let workspace = origin
        .downcast::<SettingsWindowView>()
        .and_then(|window| {
            window
                .read_with(cx, |view, _| view.selected_workspace)
                .ok()
                .flatten()
        })
        .or_else(|| {
            crate::workspaces::with_workspace_for_window(cx, origin.window_id(), |workspace| {
                workspace.id
            })
        });
    let source = workspace.map(|id| WorkspaceSource {
        id,
        path: path.clone(),
    });
    cx.spawn(async move |cx| {
        let reader = settings.clone();
        let result = crate::ui_runtime::background_compute(move || {
            let path = crate::app::normalize_repository_open_path(path);
            reader
                .lookup()
                .resolve(&path)
                .map_err(|error| (path, error.to_string()))
        })
        .await;
        cx.update(move |cx| match result {
            Ok(target) => show(settings, target, source, cx),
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

fn show(
    settings: RepositorySettings,
    target: RepositorySettingsTarget,
    source: Option<WorkspaceSource>,
    cx: &mut App,
) {
    for handle in open_windows(cx) {
        if handle
            .read_with(cx, |view, _| view.target.key == target.key)
            .unwrap_or(false)
        {
            let _ = handle.update(cx, |view, window, cx| {
                if view.target.workdir == target.workdir
                    || (!view.dirty(cx) && matches!(view.save_state, SaveState::Idle))
                {
                    view.target.workdir = target.workdir;
                    view.target.linked = target.linked;
                    view.flow.source = source;
                    view.bind_git_flow(cx);
                }
                window.activate();
                cx.notify();
            });
            cx.activate(true);
            return;
        }
    }

    let percent = ui_scale::default_percent(cx);
    let minimum = ui_scale::design_size_from_percent(MIN_WIDTH, MIN_HEIGHT, percent);
    let bounds = Bounds::centered(
        None,
        crate::app::fit_default_window_size(
            ui_scale::design_size_from_percent(DEFAULT_WIDTH, DEFAULT_HEIGHT, percent),
            minimum,
            cx,
        ),
        cx,
    );
    let options = WindowOptions {
        titlebar: Some(window_chrome::titlebar_options(TITLE)),
        window_min_size: Some(minimum),
        ..settings_window_options_for_scale(bounds, percent)
    };
    cx.open_window(options, move |window, cx| {
        ui_scale::apply_to_window(window, percent);
        window.set_window_title(TITLE);
        window.on_window_should_close(cx, |window, cx| {
            if let Some(Some(view)) = window.root::<RepositoryWindow>() {
                view.update(cx, |view, cx| view.request_close(false, window, cx));
            }
            false
        });
        cx.new(|cx| RepositoryWindow::new(settings, target, source, window, cx))
    })
    .expect("failed to open Repository Settings");
    cx.activate(true);
}

enum SaveState {
    Idle,
    Saving,
    Failed { name: String, error: String },
}

pub(crate) struct RepositoryWindow {
    title_bar: TitleBarState,
    theme_mode: ThemeMode,
    theme: AppTheme,
    target: RepositorySettingsTarget,
    settings: RepositorySettings,
    input: Entity<components::TextInput>,
    save_state: SaveState,
    confirming: bool,
    flow: git_flow::GitFlowSection,
}

impl RepositoryWindow {
    fn new(
        settings: RepositorySettings,
        target: RepositorySettingsTarget,
        source: Option<WorkspaceSource>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let theme_mode = UiPreferences::from_session(&session::load())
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
        cx.observe_global::<crate::app::GitCometWindowRegistry>(Self::bind_git_flow)
            .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            crate::window_focus::reset_on_deactivation(window, cx);
            if window.is_window_active() {
                this.bind_git_flow(cx);
            }
        })
        .detach();
        let input = cx.new(|cx| {
            let mut input = components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "Automatic name".into(),
                    ..Default::default()
                },
                window,
                cx,
            );
            input.set_text(target.custom_name.clone().unwrap_or_default(), cx);
            input
        });
        window.focus(&input.read(cx).focus_handle(), cx);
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
        let mut this = Self {
            title_bar: TitleBarState::default(),
            theme,
            theme_mode,
            settings,
            target,
            input,
            save_state: SaveState::Idle,
            confirming: false,
            flow: git_flow::GitFlowSection::new(source),
        };
        this.bind_git_flow(cx);
        this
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

    fn dirty(&self, cx: &App) -> bool {
        self.input.read(cx).text().trim() != self.target.custom_name.as_deref().unwrap_or_default()
    }

    fn save(&mut self, cx: &mut gpui::Context<Self>) {
        if matches!(self.save_state, SaveState::Saving) || !self.dirty(cx) {
            return;
        }
        let name = self.input.read(cx).text().trim().to_owned();
        self.input
            .update(cx, |input, cx| input.set_read_only(true, cx));
        self.save_state = SaveState::Saving;
        let result = self.settings.save_name(self.target.clone(), name.clone());
        cx.spawn(async move |view, cx| {
            let result = crate::ui_runtime::background_compute(move || result.recv_blocking())
                .await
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
        if self.confirming || matches!(self.save_state, SaveState::Saving) {
            if quitting {
                crate::app::cancel_pending_restart(cx);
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
            "Discard unsaved repository name?",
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
                    crate::app::cancel_pending_restart(cx);
                }
            });
        })
        .detach();
    }

    fn content(&self, theme: AppTheme, cx: &mut gpui::Context<Self>) -> Stateful<gpui::Div> {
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
        let (button, enabled) = match self.save_state {
            SaveState::Idle => ("Save", self.dirty(cx)),
            SaveState::Saving => ("Saving…", false),
            SaveState::Failed { .. } => ("Retry", self.dirty(cx)),
        };
        let save = components::Button::new("repository_name_save", button)
            .style(components::ButtonStyle::Filled)
            .disabled(!enabled)
            .on_click(theme, cx, |view, _, _, cx| view.save(cx));
        let general = components::settings_card("repository_general", "General", theme)
            .child(
                div()
                    .px_2()
                    .text_size(theme.ui_text(14.0))
                    .child("Display name"),
            )
            .child(
                div()
                    .px_2()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w(px(0.0)).child(self.input.clone()))
                    .child(save),
            )
            .child(
                secondary()
                    .px_2()
                    .child("Leave empty to use the checkout folder name."),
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
            );
        let header =
            div()
                .px_2()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .id("repository_settings_name")
                        .debug_selector(|| "repository_settings_name".into())
                        .text_size(theme.ui_text(18.0))
                        .font_weight(FontWeight::BOLD)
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
                )
                .child(secondary().pt_1().child(
                    "All workspaces and linked worktrees on this computer share this name.",
                ));
        let content = div()
            .p_4()
            .w_full()
            .flex()
            .flex_col()
            .gap_5()
            .child(header)
            .child(general)
            .child(self.git_flow_card(theme, cx));
        div()
            .id("repository_settings_content")
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .child(content)
    }
}

pub(crate) fn guard_quit(cx: &mut App) -> bool {
    for handle in open_windows(cx) {
        if handle
            .read_with(cx, |view, cx| {
                view.dirty(cx) || matches!(view.save_state, SaveState::Saving)
            })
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
        let rounding = window_chrome::client_frame_corner_rounding(theme, window);
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.colors.surface.canvas)
            .font(crate::font_preferences::current_ui_font(cx))
            .text_color(theme.colors.foreground.primary)
            .when_some(rounding, |body, rounding| {
                body.when(rounding.bottom_left, |d| d.rounded_bl(rounding.radius))
                    .when(rounding.bottom_right, |d| d.rounded_br(rounding.radius))
            })
            .when(
                !crate::linux_gui_env::LinuxGuiEnvironment::has_native_title_bar(window),
                |body| body.child(window_chrome::title_bar(TITLE, theme, window, cx)),
            )
            .child(self.content(theme, cx));
        let root = div().size_full().relative();
        window_chrome::resizable_frame(
            self,
            root,
            settings_window_client_inset_for_scale(percent),
            window,
            cx,
        )
        .child(settings_window_frame(
            theme,
            window.window_decorations(),
            body.into_any_element(),
            percent,
        ))
    }
}
