//! Aborting a paused operation once extensions have stopped what they run
//! on the repository: the confirmation stays open while it waits, and the
//! abort runs when it closes itself. Closing or replacing it first cancels
//! the abort.

use super::PopoverHost;
use crate::theme::AppTheme;
use crate::view::GitCometView;
use crate::view::components;
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use futures::channel::oneshot;
use gitcomet_extension_api::{ABORT_HOOK_WAIT, AbortRequest};
use gitcomet_state::model::RepoId;
use gitcomet_state::msg::{GitFlowMsg, Msg};
use gpui::{App, Task, WeakEntity, Window};

const WAITING_REASON: &str = "Waiting for running work to stop";
const REPLACED_MESSAGE: &str = "The abort did not run: another prompt opened while GitComet \
     waited for running work to stop. Abort again to run it.";

/// What a confirmation aborts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AbortOperation {
    Merge,
    /// A rebase, patch apply, cherry-pick or revert.
    Sequencer,
    /// A Git Flow command that holds Git's own paused operation.
    GitFlow,
}

impl AbortOperation {
    fn msg(self, repo_id: RepoId) -> Msg {
        match self {
            Self::Merge => Msg::MergeAbort { repo_id },
            Self::Sequencer => Msg::RebaseAbort { repo_id },
            Self::GitFlow => Msg::GitFlow(GitFlowMsg::Abort { repo_id }),
        }
    }
}

/// A confirmed abort waiting for the abort hooks' tasks.
pub(super) struct AbortWait {
    repo_id: RepoId,
    task: Task<()>,
}

impl PopoverHost {
    /// Runs the confirmed abort of `operation`: at once when no extension
    /// registers an abort hook, else once the hooks' tasks have ended or
    /// [`ABORT_HOOK_WAIT`] has passed, the confirmation open until then.
    pub(super) fn confirm_abort(
        &mut self,
        repo_id: RepoId,
        operation: AbortOperation,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let hooked = crate::view::extension_host::registry(cx)
            .is_some_and(|registry| !registry.abort_hooks().is_empty());
        if !hooked {
            self.store.dispatch(operation.msg(repo_id));
            self.close_popover_and_restore_focus(window, cx);
            return;
        }
        let root_view = self.root_view.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let stopping = cx
                .update(|_, cx| run_abort_hooks(&root_view, repo_id, cx))
                .unwrap_or_default();
            if !stopping.is_empty() {
                // Detached, so giving up or cancelling the wait leaves the
                // hooks' tasks running: dropping one would cut its stop short.
                let (stopped, stops) = oneshot::channel::<()>();
                cx.spawn(async move |_| {
                    for task in stopping {
                        task.await;
                    }
                    let _ = stopped.send(());
                })
                .detach();
                let stopped = async {
                    let _ = stops.await;
                };
                let gave_up = cx.background_executor().timer(ABORT_HOOK_WAIT);
                smol::future::or(stopped, gave_up).await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(wait) = this.abort_wait.take() {
                    wait.task.detach();
                }
                this.store.dispatch(operation.msg(repo_id));
                this.close_popover_and_restore_focus(window, cx);
            });
        });
        self.abort_wait = Some(AbortWait { repo_id, task });
        cx.notify();
    }

    /// `button`, drawn busy while `repo_id`'s confirmed abort waits.
    pub(super) fn abort_button(
        &self,
        button: components::Button,
        repo_id: RepoId,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> components::Button {
        if !self.abort_waits_for(repo_id) {
            return button;
        }
        button
            .start_slot(components::ButtonSlot::spinner(
                ("abort_wait_spinner", repo_id.0),
                theme.colors.foreground.disabled,
                super::popover_ui_scale(cx).px(14.0),
            ))
            .disabled_reason(Some(WAITING_REASON))
    }

    fn abort_waits_for(&self, repo_id: RepoId) -> bool {
        self.abort_wait
            .as_ref()
            .is_some_and(|wait| wait.repo_id == repo_id)
    }

    /// Whether a confirmed abort waits for a repository that is no longer
    /// open.
    pub(super) fn abort_waits_for_closed_repository(&self) -> bool {
        self.abort_wait
            .as_ref()
            .is_some_and(|wait| !self.state.repos.iter().any(|repo| repo.id == wait.repo_id))
    }

    /// Closes the confirmation of an abort that waits, which cancels it.
    pub(in crate::view) fn dismiss_waiting_abort(&mut self, cx: &mut gpui::Context<Self>) {
        if self.abort_wait.is_some() {
            self.close_popover(cx);
        }
    }

    /// Says that the abort will not run, when one waits as another popover
    /// takes its confirmation's place. The root view may be the one opening
    /// that popover, so it is told once its update is over.
    pub(super) fn warn_of_displaced_abort(&self, cx: &mut gpui::Context<Self>) {
        if self.abort_wait.is_none() {
            return;
        }
        let root_view = self.root_view.clone();
        cx.defer(move |cx| {
            let _ = root_view.request(
                RootRequest::Toast(components::ToastKind::Warning, REPLACED_MESSAGE.to_owned()),
                None,
                cx,
            );
        });
    }
}

/// Runs every abort hook for `repo_id` in `root_view`'s window; the tasks
/// they returned.
fn run_abort_hooks(
    root_view: &WeakEntity<GitCometView>,
    repo_id: RepoId,
    cx: &mut App,
) -> Vec<Task<()>> {
    let Some(registry) = crate::view::extension_host::registry(cx) else {
        return Vec::new();
    };
    let Some(request) = root_view
        .read_with(cx, |root, _| root.abort_request(repo_id))
        .ok()
        .flatten()
    else {
        return Vec::new();
    };
    registry
        .abort_hooks()
        .iter()
        .filter_map(|(_, hook)| {
            crate::view::perf::extension_dispatch();
            hook(&request, cx)
        })
        .collect()
}

impl GitCometView {
    fn abort_request(&self, repo_id: RepoId) -> Option<AbortRequest> {
        let window = self.extension_window.as_ref()?.host();
        let repo = self.state.repos.iter().find(|repo| repo.id == repo_id)?;
        let repository =
            crate::view::extension_host::repository_handle(self.window_handle.window_id(), repo);
        Some(AbortRequest { window, repository })
    }
}
