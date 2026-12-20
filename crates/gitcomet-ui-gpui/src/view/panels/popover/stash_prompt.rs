mod changes;
mod files;
mod menus;
mod preview;
mod selection;

use super::{
    AppTheme, CheckState, DiffArea, DiffRenderer, Entity, Loadable, Msg, PopoverHost, StashSeed,
    Window, cancel_button, components, dialog_size::DialogSize, div, popover_title, px,
};
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use crate::view::panes::diff::helpers::state::DiffEngineOverride;
use crate::view::preferences::DiffPreferences;
use crate::view::svg_icon;
use gitcomet_core::domain::DiffTarget;
use gitcomet_core::services::CancellationToken;
use gitcomet_core::stash::{CommitSelection, StashOutcome, StashRequest, StashSnapshot};
use gitcomet_state::model::{AppState, RepoId, RepoState};
use gitcomet_state::msg::StashSubmission;
use gpui::prelude::*;
pub(super) use menus::FileMenu;
use preview::Preview;
use selection::Selection;
use std::path::PathBuf;
use std::sync::Arc;

const STASH_IN_PROGRESS: &str = "Wait for the stash to finish.";

/// Set when the checklist picks changes to commit instead of to stash.
#[derive(Clone, Copy)]
struct CommitTarget {
    push_after: bool,
}

pub(super) struct StashPromptState {
    repo_id: RepoId,
    lifetime: u64,
    commit: Option<CommitTarget>,
    cancellation: CancellationToken,
    draft: Loadable<Draft>,
    pub(super) submitting: bool,
    pub(super) menu_index: Option<usize>,
    error: Option<String>,
}

impl Drop for StashPromptState {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

impl StashPromptState {
    fn repo<'a>(&self, state: &'a AppState) -> Option<&'a RepoState> {
        state
            .repos
            .iter()
            .find(|repo| repo.id == self.repo_id && repo.lifetime() == self.lifetime)
    }
}

struct Draft {
    snapshot: Arc<StashSnapshot>,
    watch: changes::Watch,
    selection: Selection,
    sections: Box<[files::Section]>,
    file_list: Entity<files::StashFileList>,
    checking: bool,
    active: Option<(PathBuf, DiffArea)>,
    diff_preferences: DiffPreferences,
    engine_override: Option<DiffEngineOverride>,
    preview: Loadable<Preview>,
    preview_cancel: CancellationToken,
    preview_queue: preview::PreviewQueue,
}

impl PopoverHost {
    pub(super) fn open_stash_prompt(
        &mut self,
        seed: StashSeed,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.popover_anchor = Some(super::PopoverAnchor::Centered);
        let (commit, message) = match &seed {
            StashSeed::Commit {
                push_after,
                message,
                ..
            } => (
                Some(CommitTarget {
                    push_after: *push_after,
                }),
                message.clone(),
            ),
            _ => (None, String::new()),
        };
        self.stash_message_input.update(cx, |input, cx| {
            input.set_read_only(false, cx);
            input.clear_transient_key_presses();
            input.set_placeholder(
                if commit.is_some() {
                    "Commit message"
                } else {
                    "Stash name"
                },
                cx,
            );
            input.set_text(message, cx);
            cx.notify();
        });
        let focus = self
            .stash_message_input
            .read_with(cx, |i, _| i.focus_handle());
        window.focus(&focus, cx);
        let Some(repo_id) = seed.repository(self.state.active_repo) else {
            return;
        };
        let Some(repo) = self.state.repos.iter().find(|r| r.id == repo_id) else {
            return;
        };
        let lifetime = repo.lifetime();
        let revision = repo.external_checkout_rev;
        let cancellation = CancellationToken::new();
        self.stash_prompt = Some(Box::new(StashPromptState {
            repo_id,
            lifetime,
            commit,
            cancellation: cancellation.clone(),
            draft: Loadable::Loading,
            submitting: false,
            menu_index: None,
            error: None,
        }));
        let request = self.store.repository_read(repo_id, lifetime);
        cx.spawn(async move |host, cx| {
            let Some(result) = request
                .run(cancellation.clone(), move |repo, token| {
                    let repo = repo.ok_or_else(|| "Repository unavailable.".to_string())?;
                    match commit {
                        Some(_) => repo.commit_selection_snapshot(token),
                        None => repo.stash_snapshot(token),
                    }
                    .map_err(|error| error.to_string())
                })
                .await
            else {
                return;
            };
            let _ = host.update(cx, |host, cx| {
                if cancellation.is_cancelled() {
                    return;
                }
                let draft = match result {
                    Ok(snapshot) => Loadable::Ready(Draft::new(
                        host,
                        repo_id,
                        seed,
                        snapshot,
                        revision,
                        &cancellation,
                        cx,
                    )),
                    Err(error) => Loadable::Error(error),
                };
                let Some(state) = host.stash_prompt.as_mut() else {
                    return;
                };
                state.draft = draft;
                host.sync_stash_changes(cx);
                host.check_stash_sides(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn editing_stash(&mut self) -> Option<&mut Draft> {
        let state = self.stash_prompt.as_mut()?;
        if state.submitting {
            return None;
        }
        let Loadable::Ready(draft) = &mut state.draft else {
            return None;
        };
        state.error = None;
        Some(draft)
    }

    fn stash_disabled_reason(&self, cx: &gpui::App) -> Option<&'static str> {
        let Some(state) = self.stash_prompt.as_deref() else {
            return Some("Reopen the stash dialog.");
        };
        if state.submitting {
            return Some(STASH_IN_PROGRESS);
        }
        let repo = match self.stash_repository(state.repo_id) {
            Ok(repo) => repo,
            Err(reason) => return Some(reason),
        };
        if repo.lifetime() != state.lifetime {
            return Some("Reopen the stash dialog in the original repository.");
        }
        if repo.local_actions_in_flight != 0 || repo.git_operation_in_flight() {
            return Some("Wait for the current Git operation to finish.");
        }
        let commit = state.commit.is_some();
        if commit
            && let Some(reason) = crate::view::panels::layout::selected_commit_unavailable(repo)
        {
            return Some(reason);
        }
        let draft = match &state.draft {
            Loadable::Loading | Loadable::NotLoaded => return Some("Wait for changes to load."),
            Loadable::Error(_) => {
                return Some("Changes could not be loaded. Reopen the stash dialog to retry.");
            }
            Loadable::Ready(draft) => draft,
        };
        if let Some(reason) = draft.stale_selection_reason() {
            return Some(reason);
        }
        if draft.snapshot.files.is_empty() {
            return Some(if commit {
                "There are no changes to commit."
            } else {
                "There are no changes to stash."
            });
        }
        let selection = draft
            .selection
            .disabled_reason()
            .map(|reason| match reason {
                "Select changes." if commit => "Select changes to commit.",
                "Select changes." => "Select changes to stash.",
                reason => reason,
            });
        selection.or_else(|| {
            let empty = self.stash_message_input.read(cx).text().trim().is_empty();
            empty.then_some(if commit {
                "Enter a commit message."
            } else {
                "Enter a stash message."
            })
        })
    }

    pub(super) fn can_submit_stash(&self, cx: &gpui::App) -> bool {
        self.stash_disabled_reason(cx).is_none()
    }

    fn clear_stashed_diff(&self, repo_id: RepoId) {
        let Some(repo) = self.active_repo().filter(|repo| repo.id == repo_id) else {
            return;
        };
        let Some(DiffTarget::WorkingTree {
            path,
            area,
            worktree: None,
            ..
        }) = &repo.diff_state.diff_target
        else {
            return;
        };
        let Some(draft) = self
            .stash_prompt
            .as_ref()
            .and_then(|state| state.draft.ready())
        else {
            return;
        };
        if draft.selection.area_state(path, *area) == CheckState::Checked {
            self.store.dispatch(Msg::ClearDiffSelection { repo_id });
        }
    }

    pub(super) fn submit_stash(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if !self.can_submit_stash(cx) {
            return;
        }
        let Some(state) = self.stash_prompt.as_mut() else {
            return;
        };
        let Some(draft) = state.draft.ready() else {
            return;
        };
        let repo_id = state.repo_id;
        if let Some(path) = self
            .primary_diff_renderer
            .read(cx)
            .unsaved_file_edit_paths(repo_id)
            .into_iter()
            .find(|path| {
                draft.selection.file_state(path) != CheckState::Clear
                    || draft.selection.paths().any(|selected| {
                        draft.snapshot.files[selected].rename_from.as_ref() == Some(path)
                    })
            })
        {
            state.error = Some(format!(
                "Save or discard unsaved edits to {} before {}.",
                path.display(),
                if state.commit.is_some() {
                    "committing"
                } else {
                    "stashing"
                }
            ));
            cx.notify();
            return;
        }
        let Some(selected) = draft.selection.selected() else {
            return;
        };
        if let Some(target) = state.commit {
            let request = RootRequest::CommitSelected {
                repo_id,
                push_after: target.push_after,
                message: self.stash_message_input.read(cx).text().trim().to_owned(),
                selection: Arc::new(CommitSelection {
                    snapshot: Arc::clone(&draft.snapshot),
                    selected,
                }),
            };
            let root_view = self.root_view.clone();
            self.close_popover_and_restore_focus(window, cx);
            cx.defer(move |cx| {
                let _ = root_view.request(request, None, cx);
            });
            return;
        }
        let request = Arc::new(StashRequest {
            message: self.stash_message_input.read(cx).text().trim().to_owned(),
            snapshot: Arc::clone(&draft.snapshot),
            selected,
        });
        let (completion, result) = smol::channel::bounded(1);
        let cancellation = state.cancellation.clone();
        state.submitting = true;
        state.error = None;
        self.stash_message_input.update(cx, |input, cx| {
            input.set_edit_disabled_reason(Some(STASH_IN_PROGRESS), cx)
        });
        self.store.dispatch(Msg::Stash {
            repo_id,
            submission: StashSubmission::Selected {
                lifetime: state.lifetime,
                request,
                completion,
            },
        });
        cx.notify();
        cx.spawn_in(window, async move |host, cx| {
            let outcome =
                crate::ui_runtime::background_compute(move || result.recv_blocking()).await;
            let _ = host.update_in(cx, |host, window, cx| {
                if cancellation.is_cancelled() {
                    return;
                }
                let Some(state) = host.stash_prompt.as_mut() else {
                    return;
                };
                state.submitting = false;
                host.stash_message_input
                    .update(cx, |input, cx| input.set_read_only(false, cx));
                match outcome {
                    Ok(Ok(StashOutcome::Created)) => {
                        host.clear_stashed_diff(repo_id);
                        host.clear_status_multi_selection(repo_id, cx);
                        host.dismiss_inline_popover(window, cx);
                    }
                    Ok(Ok(StashOutcome::CleanupIncomplete { stash, detail })) => {
                        state.draft = Loadable::Error(format!(
                            "Stash {} was saved. Local cleanup failed. {detail}",
                            stash.short()
                        ));
                    }
                    Ok(Err(error)) => {
                        state.error = Some(error.to_string());
                        host.recheck_stash_changes(cx);
                    }
                    Err(_) => {
                        state.error = Some(
                            "The stash request did not complete. Check repository status.".into(),
                        )
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
impl PopoverHost {
    pub(super) fn stash_file_state(&self, path: &str) -> CheckState {
        let draft = self.stash_prompt.as_ref().unwrap().draft.ready().unwrap();
        draft.selection.file_state(std::path::Path::new(path))
    }

    pub(super) fn stash_area_state(&self, path: &str, area: DiffArea) -> CheckState {
        let draft = self.stash_prompt.as_ref().unwrap().draft.ready().unwrap();
        draft.selection.area_state(std::path::Path::new(path), area)
    }

    pub(super) fn stash_file_list_renders(&self, cx: &gpui::App) -> usize {
        let draft = self.stash_prompt.as_ref().unwrap().draft.ready().unwrap();
        draft.file_list.read(cx).render_count
    }

    pub(super) fn stash_draft_error(&self) -> Option<&str> {
        let state = self.stash_prompt.as_ref()?;
        state.error.as_deref().or_else(|| {
            if let Loadable::Error(error) = &state.draft.ready()?.preview {
                Some(error.as_str())
            } else {
                None
            }
        })
    }
}

const SIZE: DialogSize = DialogSize::large(0.9, 0.9);

pub(super) fn panel(
    this: &mut PopoverHost,
    window: &Window,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let disabled_reason = this.stash_disabled_reason(cx);
    let (width, height) = SIZE.resolve(window, cx);
    let state = this.stash_prompt.as_deref();
    let submitting = state.is_some_and(|state| state.submitting);
    let commit = state.and_then(|state| state.commit);
    let (title, go_label) = match commit {
        Some(target) => (
            "Commit selected changes",
            this.details_pane
                .read(cx)
                .commit_options_for(target.push_after)
                .button_text()
                .0,
        ),
        None => (
            "Create stash",
            if submitting { "Stashing…" } else { "Stash" },
        ),
    };
    let body = match state.map(|state| (state, &state.draft)) {
        Some((state, Loadable::Ready(draft))) => {
            if let Some(repo) = state.repo(&this.state) {
                draft.fill_line_stats(repo, cx);
            }
            draft.body(theme, width, cx)
        }
        Some((_, Loadable::Error(error))) => super::popover_detail(theme, error.clone()),
        Some((_, Loadable::Loading)) => super::popover_detail(theme, "Loading changes…"),
        _ => super::popover_detail(theme, "No repository selected."),
    };

    div()
        .debug_selector(|| "stash_panel".to_string())
        .flex()
        .flex_col()
        .w(width)
        .h(height)
        .capture_key_down(cx.listener(PopoverHost::stash_menu_keys))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .pr_1()
                .child(popover_title(theme, title))
                .child(
                    components::Button::new("stash_close", "")
                        .start_slot(svg_icon(
                            "icons/generic_close.svg",
                            theme.colors.foreground.secondary,
                            super::popover_ui_scale(cx).px(14.0),
                        ))
                        .style(components::ButtonStyle::Transparent)
                        .disabled_when(submitting, STASH_IN_PROGRESS)
                        .tooltip("Close")
                        .on_click(theme, cx, |this, _, window, cx| {
                            this.dismiss_prompt_popover(window, cx);
                        }),
                ),
        )
        .child(super::popover_rule(theme))
        .child(
            div()
                .px_2()
                .py_1()
                .w_full()
                .min_w(px(0.0))
                .child(this.stash_message_input.clone()),
        )
        .children(this.stash_change_notice(theme, cx))
        .child(div().flex().flex_col().flex_1().min_h(px(0.0)).child(body))
        .when_some(
            state.and_then(|state| state.error.as_ref()),
            |panel, error| {
                panel.child(
                    super::popover_detail(theme, error.clone())
                        .text_color(theme.colors.status.danger.foreground),
                )
            },
        )
        .child(super::popover_rule(theme))
        .child(
            super::prompt_footer_row()
                .child(
                    cancel_button("stash_cancel", "stash_cancel_hint", theme)
                        .disabled_when(submitting, STASH_IN_PROGRESS)
                        .focus_handle(this.stash_focus.cancel.clone())
                        .on_click(theme, cx, |this, _e, window, cx| {
                            this.dismiss_prompt_popover(window, cx);
                        }),
                )
                .child(
                    components::Button::new("stash_go", go_label)
                        .focus_handle(this.stash_focus.submit.clone())
                        .separated_end_slot(super::hotkey_hint(theme, "stash_go_hint", "Enter"))
                        .style(components::ButtonStyle::Filled)
                        .disabled_reason(disabled_reason)
                        .on_click(theme, cx, |this, _e, window, cx| {
                            this.submit_stash(window, cx);
                        }),
                ),
        )
}
