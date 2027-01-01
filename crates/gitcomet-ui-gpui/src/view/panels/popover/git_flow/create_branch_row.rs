//! The Create branch dialog's "Git Flow" row: one pill per branch type, each
//! switching to the Start dialog with the name typed so far.

use super::super::{PopoverAnchor, PopoverHost};
use super::availability::flow_config;
use super::type_pills::type_pills;
use crate::theme::AppTheme;
use crate::view::{GitFlowPopoverKind, PopoverKind};
use gitcomet_state::model::RepoId;
use gpui::prelude::*;
use gpui::{Window, div};

impl PopoverHost {
    fn switch_to_git_flow_start(
        &mut self,
        repo_id: RepoId,
        type_id: String,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(topic) = self
            .state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .and_then(flow_config)
            .and_then(|config| config.topics.iter().find(|topic| topic.id == type_id))
            .cloned()
        else {
            return;
        };
        let typed = self.create_branch_input.read(cx).text().trim().to_owned();
        let name = typed
            .strip_prefix(topic.prefix.as_str())
            .unwrap_or(&typed)
            .to_owned();
        let kind = PopoverKind::git_flow(repo_id, GitFlowPopoverKind::start(&topic, name));
        let anchor = self
            .popover_anchor
            .clone()
            .unwrap_or(PopoverAnchor::Centered);
        self.open_popover(kind, anchor, window, cx);
    }
}

/// `None` outside a Git Flow repository.
pub(in crate::view::panels::popover) fn create_branch_row(
    this: &PopoverHost,
    repo_id: RepoId,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> Option<gpui::Div> {
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id)?;
    let config = flow_config(repo)?;
    let pills = type_pills(
        "create_branch_git_flow",
        config,
        None,
        repo.is_bare(),
        theme,
        cx,
        move |this, type_id, window, cx| {
            this.switch_to_git_flow_start(repo_id, type_id, window, cx)
        },
    );
    Some(
        div()
            .debug_selector(|| "create_branch_git_flow_row".to_owned())
            .px_2()
            .py_1()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child("Git Flow"),
            )
            .child(pills),
    )
}
