//! The action bar's controls for an operation paused part-way: a Git Flow
//! finish, a merge, a rebase, apply, cherry-pick or revert, each with its
//! Abort and Continue.

use super::super::GitFlowResume;
use super::super::popover::git_flow::availability::{
    GitFlowPause, git_flow_holds_git_operation, git_flow_pause,
};
use super::ActionBarView;
use crate::theme::AppTheme;
use crate::view::GitFlowPopoverKind;
use crate::view::components;
use crate::view::{Msg, PopoverKind, RepoState, active_sequencer_state, merge_in_progress};
use gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE;
use gitcomet_core::services::SequencerState;
use gitcomet_ui_kit::tooltip::GitCometTooltipExt as _;
use gpui::prelude::*;
use gpui::{ClickEvent, FontWeight, Pixels, SharedString, div};

const SEQUENCER_BUSY_TOOLTIP: &str = "Wait for the running Git operation to finish";

/// Label and control ids for a paused rebase, apply, cherry-pick, or revert.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SequencerBanner {
    label: &'static str,
    abort_id: &'static str,
    continue_id: &'static str,
    continue_tooltip: &'static str,
}

fn sequencer_banner(state: SequencerState) -> Option<SequencerBanner> {
    let (label, abort_id, continue_id, continue_tooltip) = match state {
        SequencerState::None => return None,
        SequencerState::RebaseOrApply => (
            "APPLY/REBASE",
            "abort_rebase_or_apply",
            "continue_rebase_or_apply",
            "Continue the in-progress rebase or apply",
        ),
        SequencerState::CherryPick => (
            "CHERRY-PICKING",
            "abort_cherry_pick",
            "continue_cherry_pick",
            "Continue the in-progress cherry-pick",
        ),
        SequencerState::Revert => (
            "REVERTING",
            "abort_revert",
            "continue_revert",
            "Continue the in-progress revert",
        ),
    };
    Some(SequencerBanner {
        label,
        abort_id,
        continue_id,
        continue_tooltip,
    })
}

fn banner_label(theme: AppTheme, label: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(theme.ui_text(12.0))
        .text_color(theme.colors.status.warning.foreground)
        .font_weight(FontWeight::BOLD)
        .child(label.into())
}

/// "FINISHING <branch>", or the paused command's own word, with Abort, which
/// asks first, and Continue, or Retry push once only the push failed. After
/// an Abort that stopped part-way it reads "ABORTING <branch>" and offers
/// only Abort, and a record that can't be read offers only its discard.
fn git_flow_controls(
    repo: &RepoState,
    pause: GitFlowPause<'_>,
    theme: AppTheme,
    cx: &mut gpui::Context<ActionBarView>,
) -> gpui::Div {
    let repo_id = repo.id;
    let is_bare = repo.is_bare();
    let busy = repo.local_actions_in_flight > 0;
    let (label, paused) = match pause {
        GitFlowPause::Paused {
            branch: Some(branch),
            resume,
            command,
            ..
        } => {
            let gerund = match resume {
                Some(_) => command.gerund().to_uppercase(),
                None => "ABORTING".to_owned(),
            };
            (format!("{gerund} {branch}"), Some((resume, command)))
        }
        GitFlowPause::Paused {
            branch: None,
            target,
            resume,
            command,
            ..
        } => {
            let gerund = command.gerund().to_uppercase();
            (
                target.map_or_else(|| gerund.clone(), |t| format!("{gerund} INTO {t}")),
                Some((resume, command)),
            )
        }
        GitFlowPause::Unreadable(_) => ("GIT FLOW RECORD UNREADABLE".to_owned(), None),
    };
    let abort_label = if paused.is_some() {
        "Abort"
    } else {
        "Discard…"
    };
    let mut row = div()
        .debug_selector(|| "git_flow_pause_controls".to_string())
        .flex()
        .flex_none()
        .items_center()
        .gap_1()
        .child(banner_label(theme, label))
        .child(
            components::Button::new("git_flow_abort", abort_label)
                .style(components::ButtonStyle::Danger)
                .disabled(is_bare || busy)
                .on_click(theme, cx, move |this, e: &ClickEvent, window, cx| {
                    this.open_popover_at(
                        PopoverKind::git_flow(repo_id, GitFlowPopoverKind::AbortConfirm),
                        e.position(),
                        window,
                        cx,
                    );
                })
                .when(is_bare, |button| {
                    button.gitcomet_tooltip(theme, WORKING_TREE_REQUIRED_MESSAGE.into())
                }),
        );
    if let Some((Some(resume), command)) = paused {
        let (id, text, tooltip) = match resume {
            GitFlowResume::RetryPush => (
                "git_flow_retry_push",
                "Retry push",
                "Push the branches and tag again".to_owned(),
            ),
            GitFlowResume::Continue => (
                "git_flow_continue",
                "Continue",
                format!("Continue the paused {}", command.noun()),
            ),
        };
        let conflicts = resume == GitFlowResume::Continue && repo.has_unstaged_conflicts;
        row = row.child(
            components::Button::new(id, text)
                .style(components::ButtonStyle::Outlined)
                .disabled(is_bare || busy || conflicts)
                .on_click(theme, cx, move |this, _e, _w, _cx| {
                    this.store.dispatch(Msg::GitFlow(resume.message(repo_id)));
                })
                .gitcomet_tooltip(
                    theme,
                    if is_bare {
                        WORKING_TREE_REQUIRED_MESSAGE.into()
                    } else if busy {
                        SEQUENCER_BUSY_TOOLTIP.into()
                    } else if conflicts {
                        "Resolve all conflicts before continuing".into()
                    } else {
                        tooltip.into()
                    },
                ),
        );
    }
    row
}

impl ActionBarView {
    /// The paused operation's label and controls; `None` when nothing is
    /// paused. `dense` shortens "Abort merge" to "Abort" unless Git Flow's own
    /// Abort shows beside it.
    pub(super) fn operation_controls(
        &self,
        dense: bool,
        gap: Pixels,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Div> {
        let repo = self.active_repo()?;
        let theme = AppTheme::current(cx);
        let git_flow = git_flow_pause(repo).map(|pause| git_flow_controls(repo, pause, theme, cx));
        let git_flow_paused = git_flow.is_some();
        // Wider than the gap inside a group, so beside Git's controls the two
        // read as separate groups.
        let controls = div()
            .flex()
            .items_center()
            .gap(gap * 3.0)
            .children(git_flow);
        // A command paused in Git's merge or rebase names it; Git's operation
        // beside any other pause keeps its own controls.
        if git_flow_holds_git_operation(repo) {
            return Some(controls);
        }
        let is_merging = merge_in_progress(repo);
        let banner = sequencer_banner(active_sequencer_state(repo));
        if !is_merging && banner.is_none() {
            return git_flow_paused.then_some(controls);
        }
        let is_bare = repo.is_bare();
        let rebase_has_unstaged_conflicts = repo.has_unstaged_conflicts;
        // A revert shows REVERT_HEAD while its commit step still runs; the
        // reducer also refuses Continue/Abort until it finishes. A merge tool
        // or submodule clone does not count.
        let sequencer_step_busy = repo.sequencer_actions_in_flight > 0;
        // Beside Git Flow's own Abort, the merge's names what it stops.
        let merge_abort_label = if dense && !git_flow_paused {
            "Abort"
        } else {
            "Abort merge"
        };
        if is_merging {
            return Some(
                controls.child(
                    div()
                        .debug_selector(|| "merge_controls".to_string())
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .child(banner_label(theme, "MERGING"))
                        .child(
                            components::Button::new("abort_merge", merge_abort_label)
                                .style(components::ButtonStyle::Danger)
                                .disabled(is_bare)
                                .on_click(theme, cx, |this, e: &ClickEvent, window, cx| {
                                    if let Some(repo_id) = this.active_repo_id() {
                                        this.open_popover_at(
                                            PopoverKind::MergeAbortConfirm { repo_id },
                                            e.position(),
                                            window,
                                            cx,
                                        );
                                    }
                                })
                                .when(is_bare, |button| {
                                    button.gitcomet_tooltip(
                                        theme,
                                        WORKING_TREE_REQUIRED_MESSAGE.into(),
                                    )
                                }),
                        ),
                ),
            );
        }
        let banner = banner?;
        Some(
            controls.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .child(banner_label(theme, banner.label))
                    .child(
                        components::Button::new(banner.abort_id, "Abort")
                            .style(components::ButtonStyle::Danger)
                            .disabled(is_bare || sequencer_step_busy)
                            .on_click(theme, cx, |this, e: &ClickEvent, window, cx| {
                                if let Some(repo_id) = this.active_repo_id() {
                                    this.open_popover_at(
                                        PopoverKind::MergeAbortConfirm { repo_id },
                                        e.position(),
                                        window,
                                        cx,
                                    );
                                }
                            })
                            .when(is_bare || sequencer_step_busy, |button| {
                                button.gitcomet_tooltip(
                                    theme,
                                    if is_bare {
                                        WORKING_TREE_REQUIRED_MESSAGE.into()
                                    } else {
                                        SEQUENCER_BUSY_TOOLTIP.into()
                                    },
                                )
                            }),
                    )
                    .child(
                        components::Button::new(banner.continue_id, "Continue")
                            .style(components::ButtonStyle::Outlined)
                            .disabled(
                                is_bare || rebase_has_unstaged_conflicts || sequencer_step_busy,
                            )
                            .on_click(theme, cx, |this, _e, _w, _cx| {
                                if let Some(repo_id) = this.active_repo_id() {
                                    this.store.dispatch(Msg::RebaseContinue { repo_id });
                                }
                            })
                            .gitcomet_tooltip(
                                theme,
                                if is_bare {
                                    WORKING_TREE_REQUIRED_MESSAGE.into()
                                } else if sequencer_step_busy {
                                    SEQUENCER_BUSY_TOOLTIP.into()
                                } else if rebase_has_unstaged_conflicts {
                                    "Resolve all conflicts before continuing".into()
                                } else {
                                    banner.continue_tooltip.into()
                                },
                            ),
                    ),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::sequencer_banner;
    use gitcomet_core::services::SequencerState;

    #[test]
    fn sequencer_banner_names_each_paused_operation() {
        assert_eq!(sequencer_banner(SequencerState::None), None);
        for (state, label, abort_id, continue_id) in [
            (
                SequencerState::RebaseOrApply,
                "APPLY/REBASE",
                "abort_rebase_or_apply",
                "continue_rebase_or_apply",
            ),
            (
                SequencerState::CherryPick,
                "CHERRY-PICKING",
                "abort_cherry_pick",
                "continue_cherry_pick",
            ),
            (
                SequencerState::Revert,
                "REVERTING",
                "abort_revert",
                "continue_revert",
            ),
        ] {
            let banner = sequencer_banner(state).expect("paused operation has a banner");
            assert_eq!(
                (banner.label, banner.abort_id, banner.continue_id),
                (label, abort_id, continue_id)
            );
        }
    }
}
