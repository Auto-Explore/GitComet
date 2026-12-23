//! The first close guard: deletes still running when a window closes, its
//! workspace is deleted, or the app quits.
//!
//! One record lives per close attempt, in an app global, so a result
//! arriving in any window reaches the dialog. While the record is asking or
//! stopping, every close of its action is taken over and the dialog stays
//! up; only the dialog's button approves it, and only an approved record is
//! compared with what is running now.

use super::close_guards::retry_close_action;
use super::file_operations::service_identity;
use super::{GitCometView, PopoverKind, TerminalShutdownAction, UnsavedFileEditsAction};
use gitcomet_core::filesystem::{
    Cancellation, ItemOutcome, Operation, OperationId, OperationResult, Request,
};
use gitcomet_state::model::{WorktreeRemovalRecord, WorktreeRemovalStatus, WorktreeRemovals};
use gitcomet_state::session::WorkspaceId;
use gpui::prelude::*;
use gpui::{App, Entity, WeakEntity, Window};
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests;

/// The closes this guard asks about.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum CloseDeletesAction {
    QuitApp,
    CloseWindow(gpui::WindowId),
    DeleteWorkspace {
        window_id: gpui::WindowId,
        workspace_id: WorkspaceId,
    },
}

impl CloseDeletesAction {
    /// The same close as the later guards' prompts name it.
    fn shutdown_action(&self) -> TerminalShutdownAction {
        match self {
            Self::QuitApp => TerminalShutdownAction::QuitApp,
            Self::CloseWindow(_) => TerminalShutdownAction::CloseWindow,
            Self::DeleteWorkspace { workspace_id, .. } => TerminalShutdownAction::DeleteWorkspace {
                workspace_id: *workspace_id,
            },
        }
    }

    fn window(&self) -> Option<gpui::WindowId> {
        match self {
            Self::QuitApp => None,
            Self::CloseWindow(window_id) | Self::DeleteWorkspace { window_id, .. } => {
                Some(*window_id)
            }
        }
    }
}

impl From<CloseDeletesAction> for UnsavedFileEditsAction {
    fn from(action: CloseDeletesAction) -> Self {
        match action {
            CloseDeletesAction::QuitApp => Self::QuitApp,
            CloseDeletesAction::CloseWindow(window_id) => Self::CloseWindow(window_id),
            CloseDeletesAction::DeleteWorkspace {
                window_id,
                workspace_id,
            } => Self::DeleteWorkspace {
                window_id,
                workspace_id,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum ClosePhase {
    /// The dialog waits for an answer.
    Asking,
    /// Confirmed; cancelled file deletes are still running.
    Stopping,
    /// The close goes on past the deletes in `rows`.
    Approved,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::view) enum DeleteKey {
    /// One source path of a filesystem request.
    Filesystem {
        id: OperationId,
        path: PathBuf,
        form: FileDelete,
    },
    /// A worktree-removal record. Record ids are per store, so the window
    /// whose store holds it is part of the key.
    Worktree { window: gpui::WindowId, id: u64 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum DeleteStatus {
    Running,
    Finished,
    Failed,
    Stopped,
}

/// How a filesystem request deletes its sources.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::view) enum FileDelete {
    Trash,
    Permanent,
}

impl DeleteKey {
    /// What a row says its delete is doing, or did once it finished. A
    /// failed or stopped row keeps the running form beside its note.
    pub(in crate::view) fn label(&self, status: DeleteStatus) -> &'static str {
        let (doing, done) = match self {
            Self::Filesystem { form, .. } => match form {
                FileDelete::Trash => ("Moving to Trash", "Moved to Trash"),
                FileDelete::Permanent => ("Deleting", "Deleted"),
            },
            Self::Worktree { .. } => ("Removing worktree", "Removed worktree"),
        };
        if status == DeleteStatus::Finished {
            done
        } else {
            doing
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct DeleteRow {
    pub(in crate::view) key: DeleteKey,
    /// What is being deleted.
    pub(in crate::view) path: PathBuf,
    pub(in crate::view) status: DeleteStatus,
    /// Stops the row's request; a delete that cannot be stopped has none.
    cancellation: Option<Cancellation>,
}

impl DeleteRow {
    /// One row per source path of a running delete request; none for a
    /// request that deletes nothing.
    pub(in crate::view) fn for_request(request: &Request) -> Vec<Self> {
        let form = match request.operation {
            Operation::Trash { .. } | Operation::TrashWorktreeFiles { .. } => FileDelete::Trash,
            Operation::DeletePermanently { .. } => FileDelete::Permanent,
            Operation::CompleteOutbound { .. }
            | Operation::Save { .. }
            | Operation::ResolveConflict { .. }
            | Operation::CreateFile { .. }
            | Operation::CreateDirectory { .. }
            | Operation::Transfer { .. }
            | Operation::Duplicate { .. }
            | Operation::Rename { .. }
            | Operation::Undo
            | Operation::Redo => return Vec::new(),
        };
        // A path selected twice is one delete.
        let mut listed = FxHashSet::default();
        request
            .operation
            .sources()
            .iter()
            .filter(|path| listed.insert(path.as_path()))
            .map(|path| Self {
                key: DeleteKey::Filesystem {
                    id: request.id,
                    path: path.clone(),
                    form,
                },
                path: path.clone(),
                status: DeleteStatus::Running,
                cancellation: Some(request.cancellation.clone()),
            })
            .collect()
    }

    /// The row of a running worktree removal in `window`'s store. Git cannot
    /// be stopped half way, so a close that goes on leaves it running.
    fn for_worktree_removal(window: gpui::WindowId, removal: &WorktreeRemovalRecord) -> Self {
        Self {
            key: DeleteKey::Worktree {
                window,
                id: removal.id,
            },
            path: removal.path.clone(),
            status: DeleteStatus::Running,
            cancellation: None,
        }
    }

    /// A running delete the close waits for once it is cancelled.
    fn holds_the_close(&self) -> bool {
        self.status == DeleteStatus::Running && self.cancellation.is_some()
    }
}

/// One close attempt and the deletes it was asked about.
pub(in crate::view) struct CloseDeletes {
    pub(in crate::view) action: CloseDeletesAction,
    /// Whether the close ends the app, and with it the worktree removals
    /// that wait behind the one Git is running.
    pub(in crate::view) ends_app: bool,
    pub(in crate::view) rows: Vec<DeleteRow>,
    pub(in crate::view) phase: ClosePhase,
}

impl CloseDeletes {
    pub(in crate::view) fn any_running(&self) -> bool {
        self.rows
            .iter()
            .any(|row| row.status == DeleteStatus::Running)
    }

    /// The confirm button's label: what the close does, "anyway" while a
    /// delete still runs.
    pub(in crate::view) fn confirm_label(&self) -> &'static str {
        if self.phase == ClosePhase::Stopping {
            return "Stopping…";
        }
        match (&self.action, self.any_running()) {
            (CloseDeletesAction::QuitApp, true) => "Quit anyway",
            (CloseDeletesAction::QuitApp, false) => "Quit",
            (CloseDeletesAction::CloseWindow(_), true) => "Close anyway",
            (CloseDeletesAction::CloseWindow(_), false) => "Close window",
            (CloseDeletesAction::DeleteWorkspace { .. }, true) => "Delete anyway",
            (CloseDeletesAction::DeleteWorkspace { .. }, false) => "Delete workspace",
        }
    }

    /// The dialog's body: what the confirm button does to the deletes still
    /// running, or how the deletes ended once none runs.
    pub(in crate::view) fn body(&self) -> String {
        let count = |wanted: fn(&DeleteRow) -> bool| self.rows.iter().filter(|r| wanted(r)).count();
        let files = count(|row| row.holds_the_close());
        let removals = count(|row| row.status == DeleteStatus::Running) - files;
        if self.phase == ClosePhase::Stopping {
            let (deletes, they) = match files {
                1 => ("file delete", "it has"),
                _ => ("file deletes", "they have"),
            };
            let then = match self.action {
                CloseDeletesAction::QuitApp => "The app quits",
                CloseDeletesAction::CloseWindow(_) => "The window closes",
                CloseDeletesAction::DeleteWorkspace { .. } => "The workspace is deleted",
            };
            return format!("Stopping the {deletes}. {then} once {they} stopped.");
        }
        if files + removals > 0 {
            let closing = match self.action {
                CloseDeletesAction::QuitApp => "Quitting",
                CloseDeletesAction::CloseWindow(_) => "Closing the window",
                CloseDeletesAction::DeleteWorkspace { .. } => "Deleting the workspace",
            };
            // Removals run one at a time. Where the close ends the app, the
            // ones still waiting for their turn never start.
            if self.ends_app && removals > 1 {
                return match files {
                    0 => format!(
                        "The worktree removal Git is running cannot be stopped. \
                         {closing} drops the ones that have not started."
                    ),
                    files => format!(
                        "{closing} stops the file {} and drops worktree removals not yet \
                         started. The running one cannot be stopped.",
                        if files == 1 { "delete" } else { "deletes" }
                    ),
                };
            }
            let stops = match files {
                0 => None,
                1 => Some(format!(
                    "{closing} stops the file delete that is still running."
                )),
                _ => Some(format!(
                    "{closing} stops the file deletes that are still running."
                )),
            };
            let cannot = match removals {
                0 => None,
                1 => Some("The worktree removal cannot be stopped.".to_string()),
                _ => Some("Worktree removals cannot be stopped.".to_string()),
            };
            return stops
                .into_iter()
                .chain(cannot)
                .collect::<Vec<_>>()
                .join(" ");
        }
        let failed = count(|row| row.status == DeleteStatus::Failed);
        let stopped = count(|row| row.status == DeleteStatus::Stopped);
        let deletes = |n: usize| if n == 1 { "delete" } else { "deletes" };
        let was = |n: usize| if n == 1 { "was" } else { "were" };
        match (failed, stopped) {
            (0, 0) => "Deleting has finished.".to_string(),
            (failed, 0) => format!("{failed} {} failed.", deletes(failed)),
            (0, stopped) => {
                format!("{stopped} {} {} stopped.", deletes(stopped), was(stopped))
            }
            (failed, stopped) => format!(
                "{failed} {} failed and {stopped} {} stopped.",
                deletes(failed),
                was(stopped)
            ),
        }
    }

    /// A close of this record's action arrived with `running` deletes.
    /// Returns whether the record takes it over.
    fn meet(&mut self, running: Vec<DeleteRow>, cx: &mut gpui::Context<Self>) -> bool {
        match self.phase {
            // The open dialog is the answer to wait for, whatever runs now.
            ClosePhase::Asking | ClosePhase::Stopping => true,
            ClosePhase::Approved => {
                let asked: FxHashSet<&DeleteKey> = self.rows.iter().map(|row| &row.key).collect();
                let unasked: Vec<DeleteRow> = running
                    .into_iter()
                    .filter(|row| !asked.contains(&row.key))
                    .collect();
                if unasked.is_empty() {
                    return false;
                }
                self.rows.extend(unasked);
                self.phase = ClosePhase::Asking;
                cx.notify();
                true
            }
        }
    }
}

/// The current attempt, and the window root that shows its dialog.
#[derive(Default)]
struct CloseDeletesSlot(Option<Attempt>);
gitcomet_ui_kit::global_state!(CloseDeletesSlot);

struct Attempt {
    record: Entity<CloseDeletes>,
    shown_by: WeakEntity<GitCometView>,
    _observer: gpui::Subscription,
}

fn attempt(cx: &App) -> Option<(Entity<CloseDeletes>, WeakEntity<GitCometView>)> {
    let attempt = cx.try_read_global::<CloseDeletesSlot>()?.0.as_ref()?;
    // A record whose window is gone can show no dialog: it is over.
    attempt.shown_by.upgrade()?;
    Some((attempt.record.clone(), attempt.shown_by.clone()))
}

/// The record the dialog renders from.
pub(in crate::view) fn record(cx: &App) -> Option<Entity<CloseDeletes>> {
    attempt(cx).map(|(record, _)| record)
}

/// Whether dismissing the dialog cancels an application quit.
pub(in crate::view) fn closes_application(cx: &App) -> bool {
    record(cx).is_some_and(|record| record.read(cx).action == CloseDeletesAction::QuitApp)
}

/// The delete stage of a close. `running` is every delete the close would
/// cut short; `show_in` shows the dialog of a new attempt. Returns the root
/// showing the dialog when the close is taken over.
pub(crate) fn request(
    action: CloseDeletesAction,
    running: Vec<DeleteRow>,
    show_in: WeakEntity<GitCometView>,
    cx: &mut App,
) -> Option<WeakEntity<GitCometView>> {
    let ends_app = match action {
        CloseDeletesAction::QuitApp => true,
        CloseDeletesAction::CloseWindow(window_id) => {
            crate::app::closing_window_ends_app(cx, window_id)
        }
        // The last window stays, back on Home.
        CloseDeletesAction::DeleteWorkspace { .. } => false,
    };
    if let Some((record, shown_by)) = attempt(cx) {
        if record.read(cx).action == action {
            return record
                .update(cx, |record, cx| {
                    // Other windows may have come or gone since it was asked.
                    if record.ends_app != ends_app {
                        record.ends_app = ends_app;
                        cx.notify();
                    }
                    record.meet(running, cx)
                })
                .then_some(shown_by);
        }
        // Another close replaces the attempt, and a restart that rode on it.
        if record.read(cx).action == CloseDeletesAction::QuitApp {
            crate::app::cancel_pending_restart(cx);
        }
        end_attempt(cx);
    }
    if running.is_empty() {
        return None;
    }
    let record = cx.new(|_| CloseDeletes {
        action,
        ends_app,
        rows: running,
        phase: ClosePhase::Asking,
    });
    let observer = cx.observe(&record, {
        let show_in = show_in.clone();
        move |_, cx| {
            let _ = show_in.update(cx, |root, cx| root.close_deletes_changed(cx));
        }
    });
    gitcomet_ui_kit::globals::set(
        cx,
        CloseDeletesSlot(Some(Attempt {
            record: record.clone(),
            shown_by: show_in.clone(),
            _observer: observer,
        })),
    );
    // The showing root opens the dialog on its next render.
    record.update(cx, |_, cx| cx.notify());
    Some(show_in)
}

/// Drops the record; its dialog closes once the caller's update has ended.
fn end_attempt(cx: &mut App) {
    let Some(shown_by) = cx
        .try_read_global::<CloseDeletesSlot>()
        .and_then(|slot| slot.0.as_ref())
        .map(|attempt| attempt.shown_by.clone())
    else {
        return;
    };
    gitcomet_ui_kit::globals::set(cx, CloseDeletesSlot(None));
    cx.defer(move |cx| {
        let _ = shown_by.update(cx, |root, cx| root.close_stale_close_deletes_dialog(cx));
    });
}

/// The window closed or its workspace was deleted: its attempt is complete.
pub(crate) fn window_closed(window_id: gpui::WindowId, cx: &mut App) {
    if record(cx).is_some_and(|record| record.read(cx).action.window() == Some(window_id)) {
        end_attempt(cx);
    }
}

/// The app quits: whatever attempt there was is complete.
pub(crate) fn quit_finished(cx: &mut App) {
    end_attempt(cx);
}

/// A close prompt was dismissed unanswered. That ends the attempt it
/// belongs to, whichever guard asked; `root` is the window it was in.
pub(in crate::view) fn close_prompt_dismissed(
    kind: &PopoverKind,
    root: &WeakEntity<GitCometView>,
    cx: &mut App,
) {
    let Some((record, shown_by)) = attempt(cx) else {
        return;
    };
    let action = record.read(cx).action.clone();
    // A window's own close is asked in that window; a quit in any.
    let in_its_window = action == CloseDeletesAction::QuitApp || shown_by == *root;
    let of_this_attempt = match kind {
        PopoverKind::CloseDeletesConfirm => true,
        PopoverKind::UnsavedFileEditsConfirm(prompt) => {
            prompt.action == UnsavedFileEditsAction::from(action)
        }
        PopoverKind::TerminalShutdownConfirm(prompt) => {
            in_its_window && prompt.action == action.shutdown_action()
        }
        PopoverKind::CloseGuardConfirm(prompt) => {
            in_its_window && prompt.action == action.shutdown_action()
        }
        _ => false,
    };
    if of_this_attempt {
        end_attempt(cx);
    }
}

/// The dialog's confirm button: stop what can be stopped, then go on.
pub(in crate::view) fn confirm(cx: &mut App) {
    let Some(record) = record(cx) else {
        return;
    };
    record.update(cx, |record, cx| {
        if record.phase != ClosePhase::Asking {
            return;
        }
        for row in &record.rows {
            if let Some(cancellation) = row.cancellation.as_ref().filter(|_| row.holds_the_close())
            {
                cancellation.cancel();
            }
        }
        record.phase = ClosePhase::Stopping;
        cx.notify();
    });
    advance(cx);
}

/// Approves a stopping attempt once no cancelled delete is still running:
/// the dialog closes as answered and the close runs again.
fn advance(cx: &mut App) {
    let Some((record, shown_by)) = attempt(cx) else {
        return;
    };
    let approved = record.update(cx, |record, cx| {
        if record.phase != ClosePhase::Stopping
            || record.rows.iter().any(DeleteRow::holds_the_close)
        {
            return None;
        }
        record.phase = ClosePhase::Approved;
        cx.notify();
        Some(record.action.clone())
    });
    let Some(action) = approved else {
        return;
    };
    cx.defer(move |cx| {
        let _ = shown_by.update(cx, |root, cx| root.close_stale_close_deletes_dialog(cx));
        // Behind the dialog's own close, so its cleanup cannot undo a prompt
        // the re-run queues.
        cx.defer(move |cx| retry_close_action(action.into(), cx));
    });
}

/// A filesystem result arrived in some window: every row of that request
/// leaves Running.
pub(in crate::view) fn settle_filesystem(result: &OperationResult, cx: &mut App) {
    let Some(record) = record(cx) else {
        return;
    };
    record.update(cx, |record, cx| {
        let outcomes = FilesystemOutcomes::new(result);
        let mut settled = false;
        for row in &mut record.rows {
            let DeleteKey::Filesystem { id, path, .. } = &row.key else {
                continue;
            };
            if *id == result.id && row.status == DeleteStatus::Running {
                row.status = outcomes.of(path);
                settled = true;
            }
        }
        if settled {
            cx.notify();
        }
    });
    advance(cx);
}

/// `window`'s store reports removals that ended: their rows leave Running.
/// Read before the records are acknowledged, which drops them.
pub(in crate::view) fn settle_worktree_removals(
    window: gpui::WindowId,
    removals: &WorktreeRemovals,
    cx: &mut App,
) {
    let Some(record) = record(cx) else {
        return;
    };
    record.update(cx, |record, cx| {
        let mut settled = false;
        for row in &mut record.rows {
            let DeleteKey::Worktree { window: owner, id } = &row.key else {
                continue;
            };
            if *owner != window || row.status != DeleteStatus::Running {
                continue;
            }
            let status = match removals.records.iter().find(|removal| removal.id == *id) {
                Some(removal) => removal.status,
                None => continue,
            };
            row.status = match status {
                WorktreeRemovalStatus::Running => continue,
                WorktreeRemovalStatus::Finished => DeleteStatus::Finished,
                WorktreeRemovalStatus::Failed => DeleteStatus::Failed,
            };
            settled = true;
        }
        if settled {
            cx.notify();
        }
    });
}

/// How each source path of one request ended. The engine reports one item
/// per job, not per source: a path takes its own item, else the item of the
/// folder that covered it, else the request's result as a whole.
struct FilesystemOutcomes<'a> {
    by_source: FxHashMap<&'a Path, DeleteStatus>,
    /// For a path no item names.
    whole_request: DeleteStatus,
}

impl<'a> FilesystemOutcomes<'a> {
    fn new(result: &'a OperationResult) -> Self {
        let mut by_source = FxHashMap::default();
        let mut cancelled = false;
        for item in &result.items {
            let status = match item.outcome {
                ItemOutcome::Completed | ItemOutcome::Skipped => DeleteStatus::Finished,
                ItemOutcome::Cancelled => DeleteStatus::Stopped,
                ItemOutcome::Failed(_) | ItemOutcome::Conflict(_) => DeleteStatus::Failed,
            };
            cancelled |= status == DeleteStatus::Stopped;
            // A request that could not be planned reports one item with no path.
            if !item.source.as_os_str().is_empty() {
                by_source.entry(item.source.as_path()).or_insert(status);
            }
        }
        let whole_request = if result.succeeded() {
            DeleteStatus::Finished
        } else if cancelled {
            DeleteStatus::Stopped
        } else {
            DeleteStatus::Failed
        };
        Self {
            by_source,
            whole_request,
        }
    }

    /// The item of `path` or of its nearest listed ancestor.
    fn named(&self, path: &Path) -> Option<DeleteStatus> {
        path.ancestors()
            .find_map(|ancestor| self.by_source.get(ancestor).copied())
    }

    fn of(&self, path: &Path) -> DeleteStatus {
        if self.by_source.is_empty() {
            return self.whole_request;
        }
        self.named(path)
            // The engine names paths by their identity; resolving one reads
            // the disk, so only a path its own spelling did not find pays.
            .or_else(|| self.named(&service_identity(path)))
            .unwrap_or(self.whole_request)
    }
}

impl GitCometView {
    /// Every delete this window is running, as rows for the dialog.
    pub(crate) fn running_delete_rows(&self) -> Vec<DeleteRow> {
        let window = self.window_handle.window_id();
        let removals = self
            .state
            .worktree_removals
            .running()
            .map(|removal| DeleteRow::for_worktree_removal(window, removal));
        self.file_operations
            .running_requests()
            .flat_map(DeleteRow::for_request)
            .chain(removals)
            .collect()
    }

    /// The delete stage for a close of this window. Returns whether it took
    /// the close over.
    pub(in crate::view) fn request_close_deletes(
        &mut self,
        action: CloseDeletesAction,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let running = self.running_delete_rows();
        request(action, running, cx.weak_entity(), cx).is_some()
    }

    /// Whether this window shows the dialog of an unanswered attempt, on
    /// screen or from its next render.
    pub(in crate::view) fn close_deletes_asking(&self, cx: &App) -> bool {
        attempt(cx).is_some_and(|(record, shown_by)| {
            self.popover_host.read(cx).belongs_to(&shown_by)
                && record.read(cx).phase != ClosePhase::Approved
        })
    }

    /// Opens the dialog of an unanswered attempt. Another close confirmation
    /// on screen keeps its place; the dialog follows it.
    pub(in crate::view) fn open_pending_close_deletes(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.close_deletes_asking(cx) && !self.popover_host.read(cx).showing_close_confirmation()
        {
            self.open_popover_centered(PopoverKind::CloseDeletesConfirm, window, cx);
        }
    }

    /// The record changed: repaint its dialog, or open it.
    fn close_deletes_changed(&mut self, cx: &mut gpui::Context<Self>) {
        self.popover_host.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// Closes the dialog once its attempt is approved or over.
    fn close_stale_close_deletes_dialog(&mut self, cx: &mut gpui::Context<Self>) {
        if self.close_deletes_asking(cx) {
            return;
        }
        self.popover_host.update(cx, |host, cx| {
            if host.showing_close_deletes() {
                host.close_resolved_popover(cx);
            }
        });
    }
}
