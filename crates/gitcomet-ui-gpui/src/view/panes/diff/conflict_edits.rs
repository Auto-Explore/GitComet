use super::conflict_actions::Preparation;
use super::merge::MergeVersion;
use super::{DiffCommand, DiffRenderer};
use crate::MergeOutcome;
use crate::view::merge_files::{MergeFileId, MergeFiles};
use crate::view::pane_store::PaneStore;
use crate::view::{ConflictResolverUiState, RepoId, ThreeWayColumn, components};
use gitcomet_core::conflict_session::ConflictPayload;
use gitcomet_core::filesystem::{
    DiskVersion, ItemOutcome, MergeOutput, Operation, OperationId, OperationResult, Request,
    absolute_identity,
};
use gitcomet_core::services::{CancellationToken, GitRepository};
use gitcomet_core::text_format::{SideTextFormat, TextFormat};
use gitcomet_state::model::{ConflictLoadRequestId, RepoState};
use gitcomet_state::msg::Msg;
use gpui::{Context, PromptButton, PromptLevel, SharedString, Window};
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod reload;
mod worktree;

pub(super) async fn save_receipt(
    completed: smol::channel::Receiver<gitcomet_state::msg::WorktreeSaveOutcome>,
) -> Result<gitcomet_state::msg::WorktreeSaveOutcome, smol::channel::RecvError> {
    if crate::ui_runtime::current().uses_live_store_poller() {
        completed.recv().await
    } else {
        completed.recv_blocking()
    }
}

#[derive(Default)]
pub(super) struct ConflictEditSession {
    /// The merge as the file on disk has it.
    pub(super) saved: Option<MergeVersion>,
    pub(super) modified: bool,
    /// Unsaved work is on screen again, and the store has yet to read its file.
    pub(super) rejoining: bool,
    /// A long merge that is made ready to be shown.
    pub(super) preparation: Option<Preparation>,
    /// Format supplied by this conflict's session, before any pending conversion.
    pub(super) source_format: Option<SideTextFormat>,
    /// A load started before the last write can arrive afterwards.
    pub(super) superseded: Option<ConflictLoadRequestId>,
    focused: FocusedSave,
    pub(super) lifetime: Option<u64>,
    worktree: worktree::Save,
    reload: Option<reload::Reload>,
    drafts: Vec<worktree::Draft>,
}

/// What a save writes into the file, and the merge that it comes from.
#[derive(Clone)]
struct Written {
    text: Arc<str>,
    bytes: Arc<[u8]>,
    format: Option<SideTextFormat>,
    version: Option<MergeVersion>,
    /// The encoding that somebody chose for it.
    chosen_format: Option<TextFormat>,
}

impl Written {
    /// The save is done, and the file on disk says this now. Any other version
    /// of the merge is unsaved, also the one that the file had before.
    fn note(self, resolver: &mut ConflictResolverUiState, saved: &mut Option<MergeVersion>) {
        if let Some(file) = &mut resolver.loaded_file {
            file.current = Some(self.text);
            file.current_bytes = Some(self.bytes);
        }
        resolver.output_saved_format = self.format;
        if resolver.output_save_format == self.chosen_format {
            resolver.output_save_format = None;
        }
        *saved = self.version;
    }
}

#[derive(Clone, Eq, PartialEq)]
enum Action {
    Save,
    Checkout(ConflictPayload),
    Delete,
}

#[derive(Clone, Eq, PartialEq)]
struct Submission {
    repo_id: RepoId,
    lifetime: Option<u64>,
    path: PathBuf,
    /// Whose callers hear how it went. Another file can be on screen by then.
    file: Option<MergeFileId>,
    action: Action,
}

#[derive(Default)]
enum FocusedSave {
    #[default]
    Idle,
    Failed(Submission),
    Choosing(Submission),
    Pending {
        submission: Submission,
        id: OperationId,
        written: Option<Written>,
        exporting: bool,
    },
}

impl ConflictEditSession {
    /// Take out everything about the merge on screen. The drafts stay.
    fn take_active(&mut self) -> Self {
        let mut active = std::mem::take(self);
        self.drafts = std::mem::take(&mut active.drafts);
        active
    }
}

impl DiffRenderer {
    /// Which file of the merge window the one at `path` is, as long as it is
    /// not done. The list can have another one open already whose merge is not
    /// on screen yet.
    fn merge_file_at(&self, repo_id: RepoId, path: &Path, cx: &gpui::App) -> Option<MergeFileId> {
        let files = self.merge_files.as_ref()?.read(cx);
        let repo = self.repositories().iter().find(|repo| repo.id == repo_id);
        match repo.and_then(|repo| files.file_at(&repo.spec.workdir, path)) {
            Some(file) => file.pending_id(),
            None => files.open_id(),
        }
    }

    /// The file of the merge window that is on screen.
    pub(in crate::view) fn merge_file_on_screen(&self, cx: &gpui::App) -> Option<MergeFileId> {
        let resolver = &self.conflict_resolver;
        match (resolver.repo_id, &resolver.path) {
            (Some(repo_id), Some(path)) => self.merge_file_at(repo_id, path, cx),
            _ => self.merge_files.as_ref()?.read(cx).open_id(),
        }
    }

    /// Whether the merge window is done with the file on screen. It stays there
    /// until the next one is loaded, but nothing of it is saved or kept.
    fn is_merge_file_done(&self, cx: &gpui::App) -> bool {
        self.merge_files.is_some() && self.merge_file_on_screen(cx).is_none()
    }

    /// Whether a file of the merge window has unsaved work, on screen or in a
    /// draft.
    pub(in crate::view) fn has_unsaved_merge(&self, file: MergeFileId, cx: &gpui::App) -> bool {
        let Some(files) = &self.merge_files else {
            return false;
        };
        let files = files.read(cx);
        self.unsaved_resolutions().any(|(repo_id, path)| {
            let mut repos = self.repositories().iter();
            let repo = repos.find(|repo| repo.id == repo_id);
            repo.and_then(|repo| files.pending_at(&repo.spec.workdir, &path)) == Some(file)
        })
    }

    /// The merge window is done with a file. Its callers hear how it ended, and
    /// its unsaved work goes.
    pub(in crate::view) fn finish_merge_file(
        &mut self,
        file: MergeFileId,
        outcome: MergeOutcome,
        cx: &mut Context<Self>,
    ) {
        if let Some(files) = &self.merge_files {
            files.update(cx, |files, cx| files.finish(file, outcome, cx));
        }
    }

    /// The buttons that save and the list of files say what the merge window
    /// does next.
    pub(super) fn follow_merge_files(
        files: Option<&gpui::Entity<MergeFiles>>,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(files) = files {
            cx.observe(files, |pane, _, cx| {
                pane.leave_failed_save(cx);
                cx.notify();
            })
            .detach();
        }
    }

    /// A save that failed keeps its merge on screen, but not once somebody goes
    /// on with another file. That merge is unsaved work then, like any other.
    fn leave_failed_save(&mut self, cx: &gpui::App) {
        if let FocusedSave::Failed(submission) = &self.conflict_edits.focused
            && let Some(files) = &self.merge_files
            && files.read(cx).open_id() != submission.file
        {
            self.conflict_edits.focused = FocusedSave::Idle;
        }
    }

    /// What a window that merges `files` may ask for. Nobody knows who wrote
    /// the lines of files that are in no repository.
    pub(super) fn store_for_merging(
        mut store: PaneStore,
        files: Option<&gpui::Entity<MergeFiles>>,
        cx: &gpui::App,
    ) -> PaneStore {
        if files.is_some_and(|files| files.read(cx).are_loose()) {
            let mut policy = store.policy;
            policy.allow_annotate = false;
            store.set_policy(policy);
        }
        store
    }

    /// Whether the merge window opens another file after the one on screen.
    pub(in crate::view) fn merge_window_goes_on(&self, cx: &gpui::App) -> bool {
        self.merge_files
            .as_ref()
            .is_some_and(|files| files.read(cx).goes_on(self.active_repo()))
    }

    /// What the merge window does once the file on screen is done, as the
    /// buttons that end it say.
    pub(in crate::view) fn next_or_close(&self, cx: &gpui::App) -> &'static str {
        if self.merge_window_goes_on(cx) {
            "next"
        } else {
            "close"
        }
    }

    /// Give up the file on screen for the one that waits. Like closing the
    /// window, this asks first when there is unsaved work. Returns whether
    /// there is another file.
    pub(super) fn cancel_merge_file(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_waiting = |files: &gpui::Entity<MergeFiles>| {
            let files = files.read(cx);
            files.next_waiting().is_some()
        };
        if !self.merge_files.as_ref().is_some_and(is_waiting) {
            return false;
        }
        let Some(file) = self.merge_file_on_screen(cx) else {
            // It is done, and the next one is about to come.
            return true;
        };
        if !self.conflict_resolved_output_is_modified() {
            self.finish_merge_file(file, MergeOutcome::Cancelled, cx);
            return true;
        }
        let given_up = self.merge_version(cx);
        let answer = window.prompt(
            PromptLevel::Warning,
            "Close this file without saving?",
            Some("This discards unsaved edits and decisions. The file on disk stays unchanged."),
            &[
                PromptButton::cancel("Cancel"),
                PromptButton::new("Close without saving"),
            ],
            cx,
        );
        cx.spawn(async move |pane, cx| {
            if answer.await.ok() != Some(1) {
                return;
            }
            let _ = pane.update(cx, |pane, cx| {
                if pane.merge_version(cx) == given_up {
                    pane.finish_merge_file(file, MergeOutcome::Cancelled, cx);
                }
            });
        })
        .detach();
        true
    }

    /// What the callers of a file hear once the window closes.
    pub(super) fn merge_file_closes_as(
        &mut self,
        file: Option<MergeFileId>,
        outcome: MergeOutcome,
        cx: &mut Context<Self>,
    ) {
        if let Some((files, file)) = self.merge_files.as_ref().zip(file) {
            files.update(cx, |files, _| files.close_as(file, outcome));
        }
    }

    /// Whether the merge on screen differs from its file on disk, in its text
    /// or in how that is written.
    pub(in crate::view) fn conflict_resolved_output_is_modified(&self) -> bool {
        self.conflict_edits.modified || self.conflict_resolver.output_save_format.is_some()
    }

    /// Take what is on screen for what the file on disk says.
    #[cfg(test)]
    pub(in crate::view) fn mark_conflict_resolved_output_saved(&mut self, cx: &mut Context<Self>) {
        if self.conflict_resolver.output_save_format.is_some() {
            self.conflict_resolver.output_saved_format = self.conflict_output_text_format();
            self.conflict_resolver.output_save_format = None;
        }
        self.conflict_edits.saved = self.merge_version(cx);
        self.conflict_edits.modified = false;
    }

    pub(super) fn holds_resolver_output(&self) -> bool {
        if self.holds_worktree_output() {
            return true;
        }
        self.holds_focused_output()
    }

    fn holds_focused_output(&self) -> bool {
        let submission = match &self.conflict_edits.focused {
            FocusedSave::Idle => return false,
            FocusedSave::Failed(job)
            | FocusedSave::Choosing(job)
            | FocusedSave::Pending {
                submission: job, ..
            } => job,
        };
        self.active_repo().is_some_and(|repo| {
            repo.id == submission.repo_id
                && Some(repo.lifetime()) == submission.lifetime
                && self
                    .conflict_resolver
                    .matches_target(repo.id, &submission.path)
        })
    }

    pub(in crate::view) fn conflict_save_pending(&self) -> bool {
        self.conflict_edits.worktree.pending()
            || matches!(
                self.conflict_edits.focused,
                FocusedSave::Pending { .. } | FocusedSave::Choosing(_)
            )
    }

    pub(in crate::view) fn focused_retry_available(&self) -> Option<bool> {
        match &self.conflict_edits.focused {
            FocusedSave::Failed(request) => Some(request.action != Action::Delete),
            _ => None,
        }
    }

    pub(in crate::view) fn retry_focused_save(&mut self, cx: &mut Context<Self>) {
        if let FocusedSave::Failed(request) = &self.conflict_edits.focused {
            self.begin_focused_save(request.clone(), None, cx);
        }
    }

    pub(in crate::view) fn export_focused_save(&mut self, cx: &mut Context<Self>) {
        let FocusedSave::Failed(request) = &self.conflict_edits.focused else {
            return;
        };
        let Some(repo) = self
            .repositories()
            .iter()
            .find(|repo| repo.id == request.repo_id)
        else {
            return;
        };
        let original = repo.spec.workdir.join(&request.path);
        let answer = cx.prompt_for_new_path(original.parent().unwrap_or(&repo.spec.workdir), None);
        self.conflict_edits.focused = FocusedSave::Choosing(request.clone());
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = answer.await;
            let _ = view.update(cx, |this, cx| {
                let FocusedSave::Choosing(request) = &this.conflict_edits.focused else {
                    return;
                };
                let request = request.clone();
                this.conflict_edits.focused = FocusedSave::Failed(request.clone());
                match result {
                    Ok(Ok(Some(path))) => this.begin_focused_save(request, Some(path), cx),
                    Ok(Ok(None)) => cx.notify(),
                    Ok(Err(err)) => this.focused_save_failed(request, err, cx),
                    Err(err) => this.focused_save_failed(request, err, cx),
                }
            });
        })
        .detach();
    }

    pub(in crate::view) fn focused_mergetool_save_and_exit(
        &mut self,
        repo_id: RepoId,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        self.begin_focused_save(self.submission(repo_id, path, Action::Save, cx), None, cx);
    }

    fn submission(
        &self,
        repo_id: RepoId,
        path: PathBuf,
        action: Action,
        cx: &gpui::App,
    ) -> Submission {
        Submission {
            repo_id,
            lifetime: self.active_repo().map(|repo| repo.lifetime()),
            file: self.merge_file_at(repo_id, &path, cx),
            path,
            action,
        }
    }

    pub(in crate::view) fn focused_mergetool_write_side_and_exit(
        &mut self,
        repo_id: RepoId,
        path: &Path,
        side: ThreeWayColumn,
        cx: &mut Context<Self>,
    ) {
        let payload = self
            .conflict_resolver
            .cached_loaded_file_for_target(repo_id, path)
            .map(|file| {
                let (bytes, text) = match side {
                    ThreeWayColumn::Base => (&file.base_bytes, &file.base),
                    ThreeWayColumn::Ours => (&file.ours_bytes, &file.ours),
                    ThreeWayColumn::Theirs => (&file.theirs_bytes, &file.theirs),
                };
                ConflictPayload::from_stage_parts(bytes.clone(), text.clone())
            })
            .unwrap_or(ConflictPayload::Absent);
        let submission = self.submission(repo_id, path.to_owned(), Action::Checkout(payload), cx);
        self.begin_focused_save(submission, None, cx);
    }

    pub(in crate::view) fn focused_mergetool_delete_and_exit(
        &mut self,
        repo_id: RepoId,
        path: &Path,
        cx: &mut Context<Self>,
    ) {
        let submission = self.submission(repo_id, path.to_owned(), Action::Delete, cx);
        self.begin_focused_save(submission, None, cx);
    }

    fn focused_text(
        &mut self,
        repo_id: RepoId,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> Option<Written> {
        if self.conflict_save_check(cx).blocks_save() {
            cx.notify();
            return None;
        }
        let text = self.finished_merge_text(cx)?;
        self.text_to_write(repo_id, path, text, cx)
    }

    /// The result as the file at `path` gets it.
    fn text_to_write(
        &mut self,
        repo_id: RepoId,
        path: &Path,
        result: String,
        cx: &mut Context<Self>,
    ) -> Option<Written> {
        let text = self.conflict_output_text_for_save(repo_id, path, result);
        let text = SharedString::from(text);
        let bytes = self.conflict_output_bytes_for_save(text.clone(), cx)?;
        Some(Written {
            text: text.into(),
            bytes: bytes.into_bytes(),
            format: self.conflict_output_text_format(),
            version: self.merge_version(cx),
            chosen_format: self.conflict_resolver.output_save_format,
        })
    }

    /// The last load of the conflict in `repo`. The store can have started one
    /// that this pane has not heard of.
    fn newest_load(&self, repo: &RepoState) -> ConflictLoadRequestId {
        let state = self.store.snapshot();
        let is_same = |live: &&RepoState| live.id == repo.id && live.lifetime() == repo.lifetime();
        let live = state.as_ref();
        let live = live.and_then(|state| state.repos.iter().find(is_same));
        live.unwrap_or(repo).conflict_state.load_request()
    }

    fn begin_focused_save(
        &mut self,
        submission: Submission,
        export: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if self.conflict_save_pending()
            || self.is_merge_file_done(cx)
            || !self.store.admits_save(false)
        {
            return;
        }
        let Some(repo) = self.repositories().iter().find(|repo| {
            repo.id == submission.repo_id
                && Some(repo.lifetime()) == submission.lifetime
                && !repo.is_bare()
        }) else {
            self.focused_save_failed(submission, "The repository is no longer available.", cx);
            return;
        };
        let workdir = repo.spec.workdir.clone();
        let read = self.store.repository_read(repo.id, repo.lifetime());
        let expected = if export.is_some() {
            None
        } else {
            let Some(file) = self
                .conflict_resolver
                .cached_loaded_file_for_target(submission.repo_id, &submission.path)
            else {
                self.focused_save_failed(
                    submission,
                    "Reload the conflict to check the original file.",
                    cx,
                );
                return;
            };
            match file.disk_version.clone() {
                Ok(version) => version,
                Err(error) => {
                    self.focused_save_failed(submission, error, cx);
                    return;
                }
            }
        };
        let written = if submission.action == Action::Save {
            if export.is_none()
                && (self
                    .text_conflict_save_target()
                    .is_none_or(|(id, path)| id != submission.repo_id || path != submission.path)
                    || self.conflict_save_check(cx).blocks_save())
            {
                self.focused_save_failed(
                    submission,
                    "Check the selected conflict and resolve all remaining regions before saving.",
                    cx,
                );
                return;
            }
            let Some(text) = self.focused_text(submission.repo_id, &submission.path, cx) else {
                return;
            };
            Some(text)
        } else {
            None
        };
        let id = OperationId::allocate();
        let contents = written.as_ref().map(|written| written.bytes.clone());
        self.conflict_edits.focused = FocusedSave::Pending {
            submission: submission.clone(),
            id,
            written,
            exporting: export.is_some(),
        };
        cx.notify();
        cx.spawn(async move |view, cx| {
            let operation = read
                .run(CancellationToken::new(), move |repo, _| {
                    prepare_focused_output(workdir, &submission, expected, contents, export, repo)
                })
                .await
                .unwrap_or_else(|| Err(std::io::Error::other("The save was cancelled.")));
            let _ = view.update(cx, |this, cx| {
                let FocusedSave::Pending {
                    submission,
                    id: pending,
                    ..
                } = &this.conflict_edits.focused
                else {
                    return;
                };
                if *pending != id {
                    return;
                }
                if !this.holds_focused_output() {
                    let file = submission.file;
                    this.conflict_edits.focused = FocusedSave::Idle;
                    this.merge_file_closes_as(file, MergeOutcome::Failed, cx);
                    cx.notify();
                    return;
                }
                match operation {
                    Ok(operation) => {
                        let request = Request::with_id(id, operation);
                        this.store.dispatch(Msg::FilesystemRequest(request));
                    }
                    Err(error) => this.focused_save_failed(submission.clone(), error, cx),
                }
            });
        })
        .detach();
    }

    pub(super) fn finish_focused_save(
        &mut self,
        result: &OperationResult,
        cx: &mut Context<Self>,
    ) -> bool {
        let FocusedSave::Pending {
            submission,
            id,
            written,
            exporting,
        } = &self.conflict_edits.focused
        else {
            return false;
        };
        if *id != result.id {
            return false;
        }
        if !self.holds_focused_output() {
            let file = submission.file;
            self.conflict_edits.focused = FocusedSave::Idle;
            self.merge_file_closes_as(file, MergeOutcome::Failed, cx);
            cx.notify();
            return true;
        }
        let submission = submission.clone();
        // Where somebody only picks a side, there is nothing to go on with.
        let overtaken = written.as_ref().filter(|written| {
            written.version != self.merge_version(cx)
                || written.chosen_format != self.conflict_resolver.output_save_format
        });
        if !matches!(result.items.as_slice(), [item] if matches!(item.outcome, ItemOutcome::Completed))
            || (submission.action != Action::Delete && result.saved_version.is_none())
        {
            let error = result
                .items
                .iter()
                .find_map(|item| match &item.outcome {
                    ItemOutcome::Failed(error) => Some(error.as_str()),
                    _ => None,
                })
                .unwrap_or("The operation was cancelled or not completed.");
            self.focused_save_failed(submission, error, cx);
        } else if *exporting {
            self.conflict_edits.focused = FocusedSave::Failed(submission);
            self.commands.defer(
                DiffCommand::Toast(
                    components::ToastKind::Success,
                    "Copy saved. The original conflict is still open.".into(),
                ),
                cx,
            );
            cx.notify();
        } else if let Some(written) = overtaken.cloned() {
            // Any load until now can have read the file as it was before.
            let load = self.active_repo().map(|repo| self.newest_load(repo));
            self.conflict_edits.superseded = load;
            written.note(&mut self.conflict_resolver, &mut self.conflict_edits.saved);
            if let Some(file) = &mut self.conflict_resolver.loaded_file {
                file.disk_version = Ok(result.saved_version.clone());
            }
            self.note_merge_version(cx);
            self.invalidate_diff_surface();
            self.request_sides_after_save();
            // The file is merged, whatever becomes of the newer edits.
            self.merge_file_closes_as(submission.file, MergeOutcome::Saved, cx);
            self.offer_another_save(submission, "Newer edits are still unsaved.", cx);
        } else {
            self.conflict_edits.focused = FocusedSave::Idle;
            if let Some(file) = submission.file {
                self.finish_merge_file(file, MergeOutcome::Saved, cx);
            }
        }
        true
    }

    fn focused_save_failed(
        &mut self,
        request: Submission,
        error: impl std::fmt::Display,
        cx: &mut Context<Self>,
    ) {
        self.merge_file_closes_as(request.file, MergeOutcome::Failed, cx);
        self.offer_another_save(request, error, cx);
    }

    /// The file stays open, and `reason` tells why.
    fn offer_another_save(
        &mut self,
        request: Submission,
        reason: impl std::fmt::Display,
        cx: &mut Context<Self>,
    ) {
        // Only the first paragraph fits in the notice. Keep the path in the details.
        let message = format!(
            "{reason}\n\nCould not finish merging {}.",
            request.path.display()
        );
        self.conflict_edits.focused = FocusedSave::Failed(request);
        self.leave_failed_save(cx);
        self.commands.defer(
            DiffCommand::Toast(components::ToastKind::Error, message.into()),
            cx,
        );
        cx.notify();
    }
}

fn prepare_focused_output(
    worktree: PathBuf,
    submission: &Submission,
    expected: Option<DiskVersion>,
    contents: Option<Arc<[u8]>>,
    export: Option<PathBuf>,
    repo: Option<&dyn GitRepository>,
) -> std::io::Result<Operation> {
    let relative = gitcomet_core::path_utils::validated_repo_relative_path(&submission.path)?;
    let path = worktree.join(&relative);
    let expected = expected.map(|loaded| match DiskVersion::read_file(&path, u64::MAX) {
        // Git puts the conflicted file back when it stops waiting for a merge:
        // the same text in another file.
        Ok(now) if now.same_contents(&loaded) => now,
        // The save says what is wrong.
        _ => loaded,
    });
    let copy = export
        .map(|copy| {
            let copy = absolute_identity(&copy)?;
            if copy == path {
                return Err(std::io::Error::other(
                    "Choose a different name for the copy.",
                ));
            }
            let version = match DiskVersion::read_file(&copy, u64::MAX) {
                Ok(version) => Some(version),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(error),
            };
            Ok((copy, version))
        })
        .transpose()?;
    let output = match &submission.action {
        Action::Checkout(payload) => {
            let bytes = payload.as_bytes().ok_or_else(|| {
                std::io::Error::other("The selected side is unavailable. Reload the conflict.")
            })?;
            let repo = repo
                .ok_or_else(|| std::io::Error::other("The repository is no longer available."))?;
            let checked_out = repo.checked_out_conflict_side(&relative, bytes);
            MergeOutput::Write(checked_out.map_err(std::io::Error::other)?.into())
        }
        Action::Save => MergeOutput::Write(
            contents.ok_or_else(|| std::io::Error::other("Missing resolved output"))?,
        ),
        Action::Delete => MergeOutput::Delete,
    };
    if let Some((copy, expected)) = copy {
        let MergeOutput::Write(contents) = output else {
            return Err(std::io::Error::other("No output to export"));
        };
        return Ok(Operation::Save {
            path: copy,
            worktree: None,
            contents,
            expected,
            overwrite: false,
        });
    }
    Ok(Operation::ResolveConflict {
        path,
        worktree,
        output,
        expected,
    })
}
