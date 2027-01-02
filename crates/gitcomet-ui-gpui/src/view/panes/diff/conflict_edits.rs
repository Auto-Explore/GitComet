use super::helpers::{build_focused_mergetool_save_payload, focused_mergetool_save_exit_code};
use super::{
    DiffCommand, DiffRenderer, FOCUSED_MERGETOOL_EXIT_ERROR, FOCUSED_MERGETOOL_EXIT_SUCCESS,
};
use crate::kit::text_model::TextModelSnapshot;
use crate::view::{RepoId, ThreeWayColumn, components, conflict_resolver};
use gitcomet_core::conflict_session::ConflictPayload;
use gitcomet_core::filesystem::{
    DiskVersion, ItemOutcome, MergeOutput, Operation, OperationId, OperationResult, Request,
    absolute_identity,
};
use gitcomet_core::services::{CancellationToken, GitRepository};
use gitcomet_state::msg::{ContentBytes, Msg};
use gpui::Context;
use std::path::{Path, PathBuf};

mod output;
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
    pub(super) preview: output::OutputPreview,
    /// Byte ownership for displayed conflict blocks in the live output.
    pub(super) blocks: conflict_resolver::ResolvedOutputBlockMap,
    pub(super) saved_snapshot: Option<TextModelSnapshot>,
    pub(super) modified: bool,
    /// Reselecting a file can create a store session with no choices yet.
    pub(super) rejoining: bool,
    /// Format supplied by this conflict's session, before any pending conversion.
    pub(super) source_format: Option<gitcomet_core::text_format::SideTextFormat>,
    /// A watcher load started before the last write can arrive afterwards.
    pub(super) superseded: Option<gitcomet_state::model::ConflictLoadRequestId>,
    focused: FocusedSave,
    pub(super) lifetime: Option<u64>,
    worktree: worktree::Save,
    reload: Option<reload::Reload>,
    drafts: Vec<worktree::Draft>,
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
        snapshot: TextModelSnapshot,
        format: Option<gitcomet_core::text_format::TextFormat>,
        exporting: bool,
    },
}

impl DiffRenderer {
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
        self.begin_focused_save(
            Submission {
                repo_id,
                lifetime: self.active_repo().map(|repo| repo.lifetime()),
                path,
                action: Action::Save,
            },
            None,
            cx,
        );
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
        self.begin_focused_save(
            Submission {
                repo_id,
                lifetime: self.active_repo().map(|repo| repo.lifetime()),
                path: path.to_owned(),
                action: Action::Checkout(payload),
            },
            None,
            cx,
        );
    }

    pub(in crate::view) fn focused_mergetool_delete_and_exit(
        &mut self,
        repo_id: RepoId,
        path: &Path,
        cx: &mut Context<Self>,
    ) {
        self.begin_focused_save(
            Submission {
                repo_id,
                lifetime: self.active_repo().map(|repo| repo.lifetime()),
                path: path.to_owned(),
                action: Action::Delete,
            },
            None,
            cx,
        );
    }

    fn focused_bytes(
        &mut self,
        repo_id: RepoId,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> Option<gitcomet_state::msg::ContentBytes> {
        use gitcomet_core::conflict_output::ConflictMarkerLabels;
        let labels = self.focused_mergetool_labels_or_default();
        let materialized_output = (!self.conflict_resolved_output_is_streamed()).then(|| {
            self.conflict_resolver_input
                .read_with(cx, |input, _| input.text().to_string())
        });
        let save_payload = build_focused_mergetool_save_payload(
            &self.conflict_resolver.marker_segments,
            &self.conflict_resolver.conflict_region_indices,
            &self.conflict_edits.blocks,
            materialized_output.as_deref(),
            ConflictMarkerLabels {
                local: labels.local.as_str(),
                remote: labels.remote.as_str(),
                base: labels.base.as_str(),
            },
        );
        if focused_mergetool_save_exit_code(
            save_payload.total_conflicts,
            save_payload.resolved_conflicts,
        ) != FOCUSED_MERGETOOL_EXIT_SUCCESS
            || conflict_resolver::text_contains_conflict_markers(&save_payload.output)
        {
            cx.notify();
            return None;
        }

        let output = self.conflict_output_text_for_save(repo_id, path, save_payload.output);
        self.conflict_output_bytes_for_save(output, cx)
    }

    fn begin_focused_save(
        &mut self,
        submission: Submission,
        export: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if self.conflict_save_pending() || !self.store.admits_save(false) {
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
        let (repo_id, lifetime) = (repo.id, repo.lifetime());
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
        let contents = if submission.action == Action::Save {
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
            let Some(contents) = self.focused_bytes(submission.repo_id, &submission.path, cx)
            else {
                return;
            };
            Some(contents)
        } else {
            None
        };
        let id = OperationId::allocate();
        self.conflict_edits.focused = FocusedSave::Pending {
            submission: submission.clone(),
            id,
            snapshot: self.conflict_resolver_input.read(cx).text_snapshot(),
            format: self.conflict_resolver.output_save_format,
            exporting: export.is_some(),
        };
        cx.notify();
        let request = self.store.repository_read(repo_id, lifetime);
        cx.spawn(async move |view, cx| {
            let operation = request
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
                    this.conflict_edits.focused = FocusedSave::Idle;
                    this.set_focused_mergetool_exit_code(FOCUSED_MERGETOOL_EXIT_ERROR);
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
            snapshot,
            format,
            exporting,
        } = &self.conflict_edits.focused
        else {
            return false;
        };
        if *id != result.id {
            return false;
        }
        if !self.holds_focused_output() {
            self.conflict_edits.focused = FocusedSave::Idle;
            self.set_focused_mergetool_exit_code(FOCUSED_MERGETOOL_EXIT_ERROR);
            cx.notify();
            return true;
        }
        let submission = submission.clone();
        let changed = *snapshot != self.conflict_resolver_input.read(cx).text_snapshot()
            || *format != self.conflict_resolver.output_save_format;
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
        } else if changed {
            if let Some(file) = &mut self.conflict_resolver.loaded_file {
                file.disk_version = Ok(result.saved_version.clone());
            }
            self.focused_save_failed(submission, "Newer edits are still unsaved.", cx);
        } else {
            self.conflict_edits.focused = FocusedSave::Idle;
            self.set_focused_mergetool_exit_code(FOCUSED_MERGETOOL_EXIT_SUCCESS);
            cx.quit();
        }
        true
    }

    fn focused_save_failed(
        &mut self,
        request: Submission,
        error: impl std::fmt::Display,
        cx: &mut Context<Self>,
    ) {
        // Only the first paragraph fits in the notice. Keep the path in the details.
        let message = format!(
            "{error}\n\nCould not finish merging {}.",
            request.path.display()
        );
        self.set_focused_mergetool_exit_code(FOCUSED_MERGETOOL_EXIT_ERROR);
        self.conflict_edits.focused = FocusedSave::Failed(request);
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
    contents: Option<ContentBytes>,
    export: Option<PathBuf>,
    repo: Option<&dyn GitRepository>,
) -> std::io::Result<Operation> {
    let relative = gitcomet_core::path_utils::validated_repo_relative_path(&submission.path)?;
    let path = worktree.join(&relative);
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
            let written = repo
                .checked_out_conflict_side(&relative, bytes)
                .map_err(std::io::Error::other)?;
            MergeOutput::Write(written.into())
        }
        Action::Save => MergeOutput::Write(
            contents
                .ok_or_else(|| std::io::Error::other("Missing resolved output"))?
                .into_bytes(),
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
