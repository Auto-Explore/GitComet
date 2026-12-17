use super::{SettingsCategory, SettingsWindowView, ThemeMode, layout, settings_window_options};
use crate::kit::interaction::{ControlActivation, ControlInteractionExt as _};
use crate::kit::window_chrome::{TitleBarState, TitledWindow};
use crate::menu_labels::REPOSITORY_SETTINGS;
use crate::theme::AppTheme;
use crate::ui_scale;
use crate::view::{GitCometTooltipExt, UiPreferences, components, path_display, repository_names};
use gitcomet_state::model::RepoState;
use gitcomet_state::session;
use gitcomet_state::store::repository_settings::{RepositorySettings, RepositorySettingsTarget};
use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Entity, FontWeight, Render, ScrollHandle, SharedString, Stateful, Window, div,
    px,
};
use std::path::{Path, PathBuf};

mod git_flow;
#[cfg(test)]
mod tests;

#[derive(Clone)]
struct WorkspaceSource {
    id: session::WorkspaceId,
    path: PathBuf,
}

pub(crate) fn menu_path(repo: &RepoState) -> Option<&Path> {
    (!repo.is_provisional_external_drop_open()).then_some(&repo.spec.workdir)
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
                if view.target.workdir == target.workdir
                    || (!view.dirty(cx) && matches!(view.save_state, SaveState::Idle))
                {
                    view.target.workdir = target.workdir;
                    view.target.linked = target.linked;
                    view.title = title;
                    window.set_window_title(&view.title);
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
    let options = settings_window_options(title.clone(), percent, cx);
    cx.open_window(options, move |window, cx| {
        ui_scale::apply_to_window(window, percent);
        window.set_window_title(&title);
        window.on_window_should_close(cx, |window, cx| {
            if let Some(Some(view)) = window.root::<RepositoryWindow>() {
                view.update(cx, |view, cx| view.request_close(false, window, cx));
            }
            false
        });
        cx.new(|cx| RepositoryWindow::new(settings, target, title, source, window, cx))
    })
    .expect("failed to open Repository Settings");
    cx.activate(true);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RepositoryCategory {
    General,
    GitFlow,
}

impl RepositoryCategory {
    const ALL: [Self; 2] = [Self::General, Self::GitFlow];

    fn matches_query(self, query: &str) -> bool {
        let terms = match self {
            Self::General => {
                "general custom repository name display name custom name rename alias folder checkout worktree workspace"
            }
            Self::GitFlow => {
                "git flow git-flow gitflow set up setup branches prefixes features releases hotfixes"
            }
        };
        terms.contains(query)
    }
}

enum SaveState {
    Idle,
    Saving,
    Failed { name: String, error: String },
}

pub(crate) struct RepositoryWindow {
    title_bar: TitleBarState,
    title: SharedString,
    theme_mode: ThemeMode,
    theme: AppTheme,
    target: RepositorySettingsTarget,
    settings: RepositorySettings,
    search_input: Entity<components::TextInput>,
    search_query: String,
    selected_category: RepositoryCategory,
    nav_scroll: ScrollHandle,
    settings_window_scroll: ScrollHandle,
    input: Entity<components::TextInput>,
    save_state: SaveState,
    confirming: bool,
    flow: git_flow::GitFlowSection,
}

impl RepositoryWindow {
    fn new(
        settings: RepositorySettings,
        target: RepositorySettingsTarget,
        title: SharedString,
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
        Self::observe_git_flow(cx);
        cx.observe_window_activation(window, |this, window, cx| {
            crate::window_focus::reset_on_deactivation(window, cx);
            if window.is_window_active() {
                this.bind_git_flow(cx);
            }
        })
        .detach();
        let search_input = layout::search_input(window, cx);
        cx.observe(&search_input, |view, input, cx| {
            let query = input.read(cx).text().trim().to_lowercase();
            if view.search_query != query {
                if !view.selected_category.matches_query(&query)
                    && let Some(category) = RepositoryCategory::ALL
                        .into_iter()
                        .find(|category| category.matches_query(&query))
                {
                    view.select_category(category);
                }
                view.search_query = query;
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
            title,
            theme,
            theme_mode,
            settings,
            target,
            search_input,
            search_query: String::new(),
            selected_category: RepositoryCategory::General,
            nav_scroll: ScrollHandle::default(),
            settings_window_scroll: ScrollHandle::default(),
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

    fn select_category(&mut self, category: RepositoryCategory) {
        self.selected_category = category;
        self.settings_window_scroll
            .set_offset(gpui::point(px(0.), px(0.)));
    }

    fn navigation(
        &self,
        theme: AppTheme,
        percent: u32,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let scale = ui_scale::UiScale::from_percent(percent).with_appearance(theme.metrics);
        let mut items = Vec::new();
        for category in RepositoryCategory::ALL {
            if !category.matches_query(&self.search_query) {
                continue;
            }
            let (id, icon, label) = match category {
                RepositoryCategory::General => {
                    let general = SettingsCategory::General;
                    (general.nav_id(), general.icon(), general.label())
                }
                RepositoryCategory::GitFlow => (
                    "settings_window_nav_git_flow",
                    "icons/git_flow.svg",
                    "Git Flow",
                ),
            };
            items.push(
                components::settings_nav_item(
                    id,
                    icon,
                    label,
                    category == self.selected_category,
                    theme,
                    scale,
                )
                .on_activate(
                    false,
                    ControlActivation::Action,
                    cx.listener(move |view, _: &ClickEvent, window, cx| {
                        view.select_category(category);
                        match category {
                            RepositoryCategory::General => {
                                window.focus(&view.input.read(cx).focus_handle(), cx)
                            }
                            RepositoryCategory::GitFlow => window.blur(cx),
                        }
                        cx.notify();
                    }),
                ),
            );
        }
        layout::navigation(&self.search_input, &self.nav_scroll, items, theme, scale)
    }

    fn checkout_header(&self, theme: AppTheme) -> gpui::Div {
        let target = &self.target;
        let name = repository_names::label(
            &target.workdir,
            target.custom_name.as_deref(),
            target.linked,
        );
        let path = path_display::home_relative_display(&target.workdir);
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
                    .text_size(theme.ui_text(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(name.clone())
                    .gitcomet_tooltip(theme, name),
            )
            .child(
                div()
                    .text_size(theme.ui_text(13.0))
                    .text_color(theme.colors.foreground.secondary)
                    .id("repository_settings_path")
                    .debug_selector(|| "repository_settings_path".into())
                    .truncate()
                    .text_ellipsis_start()
                    .child(path.clone())
                    .gitcomet_tooltip(theme, path),
            )
    }

    fn general_card(&self, theme: AppTheme, cx: &mut gpui::Context<Self>) -> Stateful<gpui::Div> {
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
        components::settings_card("repository_general", SettingsCategory::General.label(), theme)
            .child(self.checkout_header(theme))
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
        let mut card = match self.selected_category {
            RepositoryCategory::General => self.general_card(theme, cx),
            RepositoryCategory::GitFlow => self.git_flow_card(theme, cx),
        };
        if let SaveState::Failed { error, .. } = &self.save_state {
            let retry = match self.selected_category {
                RepositoryCategory::General => "",
                RepositoryCategory::GitFlow => " Return to General to retry.",
            };
            card = card.child(
                div()
                    .debug_selector(|| "repository_name_save_error".into())
                    .px_2()
                    .text_size(theme.ui_text(13.0))
                    .text_color(theme.colors.status.danger.foreground)
                    .child(format!("Could not save the name. {error}{retry}")),
            );
        }
        let page = layout::page(
            self.navigation(theme, percent, cx),
            card,
            &self.settings_window_scroll,
            theme,
        );
        layout::frame(self, self.title.clone(), page, theme, percent, window, cx)
    }
}
