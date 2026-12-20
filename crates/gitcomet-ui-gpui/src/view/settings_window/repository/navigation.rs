use super::{RepositoryWindow, SettingsCategory, components, layout, ui_scale};
use crate::kit::interaction::{ControlActivation, ControlInteractionExt as _};
use crate::theme::AppTheme;
use gpui::{ClickEvent, Stateful, Window};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::view::settings_window) enum RepositorySection {
    General,
    GitFlow,
    Proxy,
}

impl RepositorySection {
    pub(super) const ALL: [Self; 3] = [Self::General, Self::GitFlow, Self::Proxy];

    pub(super) fn matches(self, query: &str) -> bool {
        let terms = match self {
            Self::General => {
                "general custom repository name display name custom name rename alias folder checkout worktree workspace"
            }
            Self::GitFlow => {
                "git flow git-flow gitflow .gitflow setup presets classic github gitlab base branches branch types feature release hotfix support prefix parent merge strategy squash rebase worktree tag team settings"
            }
            Self::Proxy => {
                "proxy http https socks socks5 network connection direct inherit bypass no proxy test connection remote fetch"
            }
        };
        query.split_whitespace().all(|word| terms.contains(word))
    }

    fn item(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::General => {
                let general = SettingsCategory::General;
                (general.nav_id(), general.icon(), general.label())
            }
            Self::GitFlow => (
                "settings_window_nav_git_flow",
                "icons/git_flow.svg",
                "Git Flow",
            ),
            Self::Proxy => ("settings_window_nav_proxy", "icons/cloud.svg", "Proxy"),
        }
    }
}

impl RepositoryWindow {
    pub(super) fn select_section(
        &mut self,
        section: RepositorySection,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.show_section(section, window, cx);
        match section {
            RepositorySection::General => window.focus(&self.input.read(cx).focus_handle(), cx),
            RepositorySection::GitFlow | RepositorySection::Proxy => window.blur(cx),
        }
    }

    pub(super) fn show_section(
        &mut self,
        section: RepositorySection,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.section = section;
        self.settings_window_scroll.set_offset(Default::default());
        if section == RepositorySection::GitFlow
            && !self.git_flow.dirty(cx)
            && !self.git_flow.busy()
        {
            self.load_git_flow(window, cx);
        }
        cx.notify();
    }

    pub(super) fn navigation(
        &self,
        theme: AppTheme,
        percent: u32,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let scale = ui_scale::UiScale::from_percent(percent).with_appearance(theme.metrics);
        let items = RepositorySection::ALL
            .into_iter()
            .filter(|section| section.matches(&self.search_query))
            .map(|section| {
                let (id, icon, label) = section.item();
                components::settings_nav_item(
                    id,
                    icon,
                    label,
                    self.section == section,
                    theme,
                    scale,
                )
                .on_activate(
                    false,
                    ControlActivation::Action,
                    cx.listener(move |view, _: &ClickEvent, window, cx| {
                        view.select_section(section, window, cx);
                    }),
                )
            })
            .collect();
        layout::navigation(&self.search_input, &self.nav_scroll, items, theme, scale)
    }
}
