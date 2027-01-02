//! The buttons that make `git mergetool` and `git difftool` open this program,
//! and take that back.

use super::SettingsWindowView;
use crate::git_tools::{GitToolSetup, GitToolUse, installed};
use crate::theme::AppTheme;
use crate::view::components::{Button, ButtonStyle};
use gpui::prelude::*;
use gpui::{Context, Div, Stateful, div, px};

const BOTH: GitToolUse = GitToolUse {
    merge: true,
    diff: true,
};
const NEITHER: GitToolUse = GitToolUse {
    merge: false,
    diff: false,
};

/// What the settings know about Git's tools.
#[derive(Clone, Debug, Default)]
pub(super) struct GitToolsInfo {
    /// `None` until Git has told.
    current: Option<Result<GitToolUse, String>>,
    /// Git is telling, or changes its settings.
    busy: bool,
}

impl GitToolsInfo {
    fn is_known_as(&self, tools: GitToolUse) -> bool {
        self.current == Some(Ok(tools))
    }

    pub(super) fn about(&self, product: &str) -> String {
        match &self.current {
            None => "Reading Git’s settings…".into(),
            Some(Err(error)) => error.clone(),
            Some(Ok(tools)) => match (tools.merge, tools.diff) {
                (true, true) => {
                    format!("Both open {product}. Remove brings back your settings from before.")
                }
                (true, false) => {
                    format!("git mergetool opens {product}, and git difftool does not.")
                }
                (false, true) => {
                    format!("git difftool opens {product}, and git mergetool does not.")
                }
                (false, false) => format!(
                    "Set up makes both open {product} in every repository. Remove brings back your settings from before."
                ),
            },
        }
    }
}

type Change = fn(&dyn GitToolSetup) -> Result<(), String>;

impl SettingsWindowView {
    /// Ask Git which tools it has. A terminal can change them too, so this is
    /// asked each time the page opens.
    pub(super) fn read_git_tools(&mut self, cx: &mut Context<Self>) {
        self.change_git_tools(|_| Ok(()), cx);
    }

    fn change_git_tools(&mut self, change: Change, cx: &mut Context<Self>) {
        let Some(setup) = installed(cx) else {
            return;
        };
        if std::mem::replace(&mut self.runtime_info.git_tools.busy, true) {
            return;
        }
        let run = move || change(&*setup).and_then(|()| setup.current());
        crate::ui_runtime::run_background_compute(cx, run, |this, cx, current| {
            this.runtime_info.git_tools = GitToolsInfo {
                current: Some(current),
                busy: false,
            };
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    /// Nothing in a program without the commands that the buttons stand for.
    pub(super) fn git_tools_row(
        &self,
        theme: AppTheme,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        installed(cx)?;
        let product = crate::view::product_name();
        let program = gitcomet_core::identity::current().executable_name();
        let info = &self.runtime_info.git_tools;
        let color = if matches!(info.current, Some(Err(_))) {
            theme.colors.status.danger.foreground
        } else {
            theme.colors.foreground.secondary
        };
        let mut button = |id, label, command, done: Option<String>, change: Change| {
            let busy = info.busy.then(|| "Git’s settings are in use.".to_string());
            Button::new(id, label)
                .style(ButtonStyle::Outlined)
                .tooltip(format!("Runs {program} {command}"))
                .disabled_reason(busy.or(done))
                .on_click(theme, cx, move |this, _, _, cx| {
                    this.change_git_tools(change, cx)
                })
        };
        let set_up = button(
            "settings_window_git_tools_set_up",
            "Set up",
            "setup",
            info.is_known_as(BOTH)
                .then(|| format!("Both open {product} already.")),
            |setup| setup.set_up(),
        );
        let remove = button(
            "settings_window_git_tools_remove",
            "Remove",
            "uninstall",
            info.is_known_as(NEITHER)
                .then(|| format!("Neither opens {product}.")),
            |setup| setup.remove(),
        );
        let row = self
            .detail_container("settings_window_git_tools", theme)
            .child(
                div()
                    .px_2()
                    .pt_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(theme.ui_text(14.0))
                            .child("git mergetool and git difftool"),
                    )
                    .child(set_up)
                    .child(remove),
            )
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_size(theme.ui_text(12.0))
                    .text_color(color)
                    .child(info.about(product)),
            );
        Some(row)
    }
}
