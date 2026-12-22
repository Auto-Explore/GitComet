//! The card's last row: the branches and tags that contain the commit. Git is
//! asked only once the row is open.

use super::{
    AppTheme, CHIP_CHEVRON_ICON_PX, CHIP_HEIGHT_PX, CommitId, DetailsPaneView,
    PREVIOUS_COMMIT_REASON, REF_GAP, REF_LIST_ROW_HEIGHT_PX, REF_TOGGLE_SPACING, components,
    svg_icon,
};
use crate::view::commit_card_refs::{ContainingRefsRow, ContainingRows, ContainingRowsKey};
use crate::view::components::ControlInteractionExt as _;
use gitcomet_state::containing_refs::ContainingRefsMsg;
use gitcomet_state::model::RepoId;
use gitcomet_state::msg::Msg;
use gpui::prelude::*;
use gpui::{ClickEvent, Div, SharedString, Stateful, UniformListScrollHandle, Window, div, px};

impl DetailsPaneView {
    /// Asks the store for what the open row still lacks. Opening the row and
    /// Retry publish no state of their own, so they call this themselves.
    pub(in crate::view) fn ensure_containing_refs(&self, retry: bool) {
        let Some(open) = &self.commit_containing_open else {
            return;
        };
        let Some(repo) = self.active_repo().filter(|repo| repo.id == open.repo_id) else {
            return;
        };
        if retry || repo.needs_containing_refs(&open.commit_id) {
            self.store
                .dispatch(Msg::ContainingRefs(ContainingRefsMsg::Ensure {
                    repo_id: open.repo_id,
                    commit_id: open.commit_id.clone(),
                    retry,
                }));
        }
    }

    /// Folds the row and stops the query behind it. Returns whether it was open.
    pub(in crate::view) fn fold_containing_refs(&mut self) -> bool {
        let Some(open) = self.commit_containing_open.take() else {
            return false;
        };
        self.store
            .dispatch(Msg::ContainingRefs(ContainingRefsMsg::Forget {
                repo_id: open.repo_id,
            }));
        true
    }

    fn toggle_containing_refs(&mut self, repo_id: RepoId, commit_id: CommitId) {
        if self.fold_containing_refs() {
            return;
        }
        self.commit_containing_open = Some(ContainingRefsRow {
            repo_id,
            commit_id,
            scroll: UniformListScrollHandle::new(),
            rows: None,
        });
        self.ensure_containing_refs(false);
    }

    fn containing_rows(&mut self) -> Option<ContainingRows> {
        let repo = self.active_repo()?;
        let found = &repo.history_state.containing_refs;
        let answer = found.answer.as_ref()?;
        let key = ContainingRowsKey {
            answer: found.rev,
            head: repo.head_branch_rev,
            annex_refs_hidden: repo.annex_refs_hidden,
        };
        let open = self.commit_containing_open.as_ref()?;
        if let Some((built, rows)) = &open.rows
            && *built == key
        {
            return Some(rows.clone());
        }
        let rows = ContainingRows::new(repo, answer);
        self.commit_containing_open.as_mut()?.rows = Some((key, rows.clone()));
        Some(rows)
    }

    /// `None` for a stash, which no branch contains.
    pub(super) fn commit_containing_refs(
        &mut self,
        commit_id: &CommitId,
        repo_id: RepoId,
        current: bool,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<Div> {
        if self.commit_is_stash(commit_id) {
            return None;
        }
        let repo = self.active_repo()?;
        let error = repo.containing_refs_error().map(str::to_owned);
        let theme = AppTheme::current(cx);
        let ui_scale = self.ui_scale();
        let open = self
            .commit_containing_open
            .as_ref()
            .filter(|open| open.repo_id == repo_id && open.commit_id == *commit_id)
            .map(|open| open.scroll.clone());
        let toggle = self.commit_containing_toggle(commit_id, repo_id, open.is_some(), current, cx);
        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(REF_GAP)
            .text_size(theme.ui_text(12.0))
            .child(toggle);
        let section = div().flex().flex_col().gap(REF_GAP).w_full().min_w(px(0.0));
        let Some(scroll) = open else {
            return Some(section.child(header));
        };
        let line = |text: SharedString, color| {
            div()
                .min_w(px(0.0))
                .text_size(theme.ui_text(12.0))
                .text_color(color)
                .child(text)
        };
        let note = |text: SharedString, color| {
            line(text, color).debug_selector(|| "commit_containing_note".to_string())
        };
        let secondary = theme.colors.foreground.secondary;
        if let Some(error) = error {
            let retry = components::Button::new("commit_containing_retry", "Retry")
                .style(components::ButtonStyle::Outlined)
                .on_click(theme, cx, |this, _e, _window, _cx| {
                    this.ensure_containing_refs(true)
                })
                // The row keeps its height, so nothing moves under the pointer.
                .h(ui_scale.px(CHIP_HEIGHT_PX))
                .py_0()
                .text_size(theme.ui_text(12.0));
            let failed = "Couldn’t list the branches and tags that contain this commit.";
            let danger = theme.colors.status.danger.foreground;
            return Some(
                section
                    .child(header.child(retry))
                    .child(note(failed.into(), danger))
                    .child(line(error.into(), secondary)),
            );
        }
        let Some(rows) = self.containing_rows() else {
            return Some(section.child(header.child(note("Looking…".into(), secondary))));
        };
        let section = section.child(header.child(note(rows.summary, secondary)));
        if rows.refs.is_empty() {
            return Some(section);
        }
        let height = ui_scale.px(REF_LIST_ROW_HEIGHT_PX) * rows.refs.len() as f32;
        let height = height.min(self.commit_card_ref_list_max_height(window));
        let list = self.commit_card_ref_list(rows.refs, repo_id, current, &scroll, cx);
        Some(section.child(list.flex_none().h(height)))
    }

    fn commit_containing_toggle(
        &self,
        commit_id: &CommitId,
        repo_id: RepoId,
        open: bool,
        current: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<Div> {
        let theme = AppTheme::current(cx);
        let secondary = theme.colors.foreground.secondary;
        let commit_id = commit_id.clone();
        let icon = if open {
            "icons/chevron_down.svg"
        } else {
            "icons/chevron_right.svg"
        };
        div()
            .id("commit_containing_toggle")
            .debug_selector(|| "commit_containing_toggle".to_string())
            .flex()
            .flex_none()
            .items_center()
            .gap(REF_TOGGLE_SPACING)
            .px(REF_TOGGLE_SPACING)
            // The label lines up with the text of the row above.
            .ml(-REF_TOGGLE_SPACING)
            .h(self.ui_scale().px(CHIP_HEIGHT_PX))
            .rounded(px(theme.radii.control))
            .text_color(secondary)
            .control_interaction_with_help(
                theme,
                components::InteractionStyle::new(theme),
                components::InteractionState::default(),
                (!current).then(|| PREVIOUS_COMMIT_REASON.into()),
                // Open, the list says it, and the tooltip would cover it.
                (!open).then(|| {
                    let tooltip = "Branches and tags that contain this commit";
                    (tooltip.into(), Vec::new())
                }),
            )
            .child(svg_icon(
                icon,
                secondary,
                self.ui_scale().px(CHIP_CHEVRON_ICON_PX),
            ))
            .child("Contained in")
            .on_activate(
                !current,
                components::ControlActivation::Action,
                cx.listener(move |this, e: &ClickEvent, _window, cx| {
                    if e.standard_click() {
                        this.toggle_containing_refs(repo_id, commit_id.clone());
                        cx.notify();
                    }
                }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{ELSEWHERE, ON, local, local_ref, remote, remote_ref, repo};
    use super::*;
    use crate::view::Loadable;
    use crate::view::commit_card_refs::CardRef;
    use gitcomet_state::containing_refs::ContainingRefsState;
    use gitcomet_state::model::RepoState;
    use std::sync::Arc;

    fn rows(repo: &RepoState) -> (Vec<CardRef>, String) {
        let on = CommitId(ON.into());
        let state = ContainingRefsState::answered_for_test(repo, on.clone(), [on]);
        let rows = ContainingRows::new(repo, &state.answer.expect("an answer"));
        let refs = rows.refs.iter().map(|row| row.item.clone()).collect();
        (refs, rows.summary.to_string())
    }

    #[test]
    fn the_rows_follow_the_answer_and_the_annex_setting() {
        let mut repo = repo(
            "synced/main",
            vec![
                local("a", None, ON),
                local("git-annex", None, ON),
                local("other", None, ELSEWHERE),
                local("synced/main", None, ON),
            ],
            vec![remote("main", ON), remote("git-annex", ON)],
            None,
        );
        repo.tags = Loadable::Ready(Arc::new(Vec::new()));
        let (refs, summary) = rows(&repo);
        assert_eq!(
            refs,
            [
                local_ref("synced/main"),
                local_ref("a"),
                local_ref("git-annex"),
                remote_ref("main"),
                remote_ref("git-annex"),
            ]
        );
        assert_eq!(summary, "3 branches, 2 remote branches");

        repo.annex_refs_hidden = true;
        let (refs, summary) = rows(&repo);
        assert_eq!(
            refs,
            [local_ref("synced/main"), local_ref("a"), remote_ref("main")],
            "the checked-out branch stays"
        );
        assert_eq!(summary, "2 branches, 1 remote branch");

        repo.branches = Loadable::Ready(Arc::new(Vec::new()));
        repo.remote_branches = Loadable::Ready(Arc::new(Vec::new()));
        assert_eq!(rows(&repo).1, "No branch or tag contains this commit.");
    }
}
