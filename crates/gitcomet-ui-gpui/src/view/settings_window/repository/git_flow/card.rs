use super::super::RepositoryWindow;
use super::{GitFlowPage, SaveStatus, check, settings, setup, shared, shared_config, table};
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use crate::view::components::{self, SettingsNoteTone};
use gpui::prelude::*;
use gpui::{Stateful, Window, div};

const CARD: &str = "repository_git_flow";
const TITLE: &str = "Git Flow";

fn notice(
    theme: AppTheme,
    tone: SettingsNoteTone,
    text: impl Into<gpui::SharedString>,
) -> gpui::Div {
    components::settings_note(text, tone, theme).px_2()
}

fn reload(
    theme: AppTheme,
    cx: &mut gpui::Context<RepositoryWindow>,
    label: &'static str,
) -> Stateful<gpui::Div> {
    components::Button::new("git_flow_reload", label)
        .style(components::ButtonStyle::Outlined)
        .on_click(theme, cx, |view, _, window, cx| {
            view.load_git_flow(window, cx)
        })
}

fn actions(
    form: &super::SettingsForm,
    dirty: bool,
    can_save: bool,
    theme: AppTheme,
    cx: &mut gpui::Context<RepositoryWindow>,
) -> gpui::Div {
    let setup = form.data.snapshot.config.is_none();
    let (id, label) = if setup {
        ("git_flow_setup_submit", "Set up")
    } else {
        ("git_flow_settings_submit", "Save")
    };
    let save = components::Button::new(id, label)
        .style(components::ButtonStyle::Filled)
        .disabled(!can_save)
        .on_click(theme, cx, |view, _, window, cx| {
            view.submit_git_flow_settings(window, cx)
        });
    div()
        .flex()
        .items_center()
        .gap_2()
        .when(!setup, |row| {
            row.child(
                components::Button::new("git_flow_presets", "Presets")
                    .style(components::ButtonStyle::Subtle)
                    .selected(form.show_presets)
                    .on_click(theme, cx, |view, _, _, cx| {
                        if let Some(form) = view.git_flow.form_mut() {
                            form.show_presets = !form.show_presets;
                            cx.notify();
                        }
                    }),
            )
        })
        .when(
            dirty || matches!(form.status, SaveStatus::Failed(_)),
            |row| row.child(reload(theme, cx, if dirty { "Revert" } else { "Reload" })),
        )
        .child(save)
}

impl RepositoryWindow {
    pub(in super::super) fn git_flow_card(
        &self,
        theme: AppTheme,
        percent: u32,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let scale = UiScale::from_percent(percent).with_appearance(theme.metrics);
        let empty = || components::settings_card(CARD, TITLE, theme);
        let form = match &self.git_flow {
            GitFlowPage::Loading | GitFlowPage::Unloaded => {
                return empty().child(notice(
                    theme,
                    SettingsNoteTone::Secondary,
                    "Loading Git Flow settings…",
                ));
            }
            GitFlowPage::Failed(reason) => {
                return empty()
                    .child(notice(theme, SettingsNoteTone::Danger, reason.clone()))
                    .child(div().px_2().flex().child(reload(theme, cx, "Retry")));
            }
            GitFlowPage::NoCommits => {
                return empty()
                    .child(
                        notice(
                            theme,
                            SettingsNoteTone::Secondary,
                            "Make the first commit, then set up Git Flow.",
                        )
                        .debug_selector(|| "git_flow_no_commits".into()),
                    )
                    .child(div().px_2().flex().child(reload(theme, cx, "Reload")));
            }
            GitFlowPage::Ready(form) => form,
        };
        if self.git_flow.saving() {
            return empty().child(notice(
                theme,
                SettingsNoteTone::Secondary,
                "Saving Git Flow settings…",
            ));
        }
        let data = &form.data;
        let config = form.config(cx);
        let dirty = config != form.initial;
        let check = check::check(&config, data);
        let mut problems = data.snapshot.problems.clone();
        let setup = data.snapshot.config.is_none();
        if let Some(saved) = &data.snapshot.config {
            problems.extend(saved.missing_bases(data.local.iter().map(String::as_str)));
        }
        let actions = actions(form, dirty, check.can_save, theme, cx);
        let mut card = components::settings_card_with_action(CARD, TITLE, actions, theme).when(
            form.merge_menu.is_some(),
            |card| {
                card.capture_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape"
                        && let Some(form) = view.git_flow.form_mut()
                    {
                        form.merge_menu = None;
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
            },
        );
        match &form.status {
            SaveStatus::Saved(message) if !dirty => {
                card = card.child(
                    notice(theme, SettingsNoteTone::Secondary, *message)
                        .debug_selector(|| "git_flow_saved".into()),
                )
            }
            SaveStatus::Failed(error) => {
                card = card.child(
                    notice(theme, SettingsNoteTone::Danger, error.clone())
                        .debug_selector(|| "git_flow_save_failed".into()),
                )
            }
            _ => {}
        }
        if !problems.is_empty() {
            card = card.child(settings::problems(&problems, dirty, theme, cx));
        }
        if !setup && data.can_share() {
            card = card.child(shared::section(form, dirty, theme, scale, cx));
        }
        if form.show_presets {
            card = card
                .child(notice(
                    theme,
                    SettingsNoteTone::Secondary,
                    if setup {
                        "Choose a preset and adjust the branches for this repository."
                    } else {
                        "Choosing a preset replaces the branch definitions below. Save to apply it."
                    },
                ))
                .child(setup::preset_picker(
                    form.preset,
                    setup && shared_config(data).is_some(),
                    theme,
                    cx,
                ));
        }
        if !check.errors.is_empty() {
            card = card.child(
                notice(theme, SettingsNoteTone::Danger, check.errors.join("\n"))
                    .debug_selector(|| "git_flow_errors".into()),
            );
        }
        if !check.creations.is_empty() {
            card = card.child(
                notice(
                    theme,
                    SettingsNoteTone::Secondary,
                    check.creations.join("\n"),
                )
                .debug_selector(|| "git_flow_creations".into()),
            );
        }
        let width = crate::view::settings_window::layout::card_width(window, percent);
        card.child(table::branches(form, width, theme, scale, cx))
            .child(table::topics(
                form, &config, width, window, theme, scale, cx,
            ))
    }
}
