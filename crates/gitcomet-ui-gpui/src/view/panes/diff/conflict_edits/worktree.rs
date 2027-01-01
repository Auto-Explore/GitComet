use super::{DiffCommand, DiffRenderer, OperationId, RepoId, TextModelSnapshot, components};
use crate::view::{ConflictResolverUiState, conflict_resolver::ResolvedOutputBlockMap};
use gitcomet_core::domain::{DiffArea, DiffTarget};
use gitcomet_core::text_format::{SideTextFormat, TextFormat};
use gitcomet_state::model::ConflictLoadRequestId;
use gitcomet_state::msg::{Msg, WorktreeSaveBaseline, WorktreeSaveOutcome};
use gpui::Context;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Default)]
pub(super) enum Save {
    #[default]
    Idle,
    Pending(Box<SubmittedEdit>),
    Retained,
}

pub(super) struct SubmittedEdit {
    id: OperationId,
    repo_id: RepoId,
    lifetime: u64,
    path: PathBuf,
    snapshot: TextModelSnapshot,
    text: Arc<str>,
    bytes: Arc<[u8]>,
    load_request: ConflictLoadRequestId,
    chosen_format: Option<TextFormat>,
    format: Option<SideTextFormat>,
}

impl Save {
    pub(super) fn pending(&self) -> bool {
        matches!(self, Self::Pending(_))
    }
}

/// Keep the same conflict blocks, side coordinates and safety checks with
/// the editor. A draft can outlive the store's copy of the marker document.
pub(super) struct Draft {
    repo_id: RepoId,
    lifetime: u64,
    resolver: Box<ConflictResolverUiState>,
    blocks: ResolvedOutputBlockMap,
    current: TextModelSnapshot,
    saved: Option<TextModelSnapshot>,
    source_format: Option<SideTextFormat>,
    superseded: Option<ConflictLoadRequestId>,
    save: Save,
}

struct Output<'a> {
    resolver: &'a mut ConflictResolverUiState,
    current: &'a TextModelSnapshot,
    saved: &'a mut Option<TextModelSnapshot>,
    superseded: &'a mut Option<ConflictLoadRequestId>,
}

impl Output<'_> {
    fn modified(&self) -> bool {
        self.saved
            .as_ref()
            .is_some_and(|saved| saved != self.current)
    }
}

impl Save {
    fn matches(&self, id: OperationId) -> bool {
        matches!(self, Self::Pending(edit) if edit.id == id)
    }

    fn complete(&mut self, output: &mut Output<'_>, written: bool, warning: bool) {
        let Self::Pending(edit) = std::mem::take(self) else {
            return;
        };
        if written && let Some(file) = output.resolver.loaded_file.as_mut() {
            *output.superseded = Some(edit.load_request);
            file.current_bytes = Some(edit.bytes);
            file.current = Some(edit.text);
            *output.saved = Some(edit.snapshot);
            output.resolver.output_saved_format = edit.format;
            if output.resolver.output_save_format == edit.chosen_format {
                output.resolver.output_save_format = None;
            }
        }
        if warning || output.modified() || output.resolver.output_save_format.is_some() {
            *self = Self::Retained;
        }
    }
}

enum Receipt {
    Confirmed(WorktreeSaveOutcome),
    Disconnected { matches_disk: bool },
}

async fn receive_save(
    completed: smol::channel::Receiver<WorktreeSaveOutcome>,
    root: PathBuf,
    path: PathBuf,
    bytes: Arc<[u8]>,
) -> Receipt {
    match super::save_receipt(completed).await {
        Ok(outcome) => Receipt::Confirmed(outcome),
        Err(_) => Receipt::Disconnected {
            matches_disk: crate::ui_runtime::background_compute(move || {
                matches_disk(&root, &path, &bytes)
            })
            .await,
        },
    }
}

fn matches_disk(root: &Path, path: &Path, submitted: &[u8]) -> bool {
    matches!(
        gitcomet_core::filesystem::read_worktree_file_if_present(root, path),
        Ok(Some(bytes)) if bytes == submitted
    )
}

impl DiffRenderer {
    pub(in crate::view) fn has_pending_resolution(
        &self,
        closing: &impl Fn(RepoId) -> bool,
    ) -> bool {
        (self.conflict_save_pending() && self.conflict_resolver.repo_id.is_some_and(closing))
            || self
                .conflict_edits
                .drafts
                .iter()
                .any(|draft| draft.save.pending() && closing(draft.repo_id))
    }

    pub(in crate::view) fn unsaved_resolutions(
        &self,
    ) -> impl Iterator<Item = (RepoId, PathBuf)> + '_ {
        let visible = self
            .conflict_resolver
            .repo_id
            .zip(self.conflict_resolver.path.as_ref())
            .filter(|_| self.conflict_resolved_output_is_modified())
            .map(|(id, path)| (id, path.clone()));
        visible.into_iter().chain(
            self.conflict_edits
                .drafts
                .iter()
                .filter_map(|draft| Some((draft.repo_id, draft.resolver.path.clone()?))),
        )
    }

    pub(in crate::view::panes::diff) fn prune_resolution_drafts(&mut self) {
        let mut drafts = std::mem::take(&mut self.conflict_edits.drafts);
        drafts.retain(|draft| {
            self.repositories()
                .iter()
                .any(|repo| repo.id == draft.repo_id && repo.lifetime() == draft.lifetime)
        });
        self.conflict_edits.drafts = drafts;
    }

    pub(in crate::view::panes::diff) fn leave_resolution(&mut self, cx: &mut Context<Self>) {
        let mut session = self.conflict_edits.take_active();
        let (Some(repo_id), Some(lifetime)) = (self.conflict_resolver.repo_id, session.lifetime)
        else {
            return;
        };
        if self.focused_mergetool_exit_code.is_some()
            || self.conflict_resolver.uses_side_picker()
            || !self
                .repositories()
                .iter()
                .any(|repo| repo.id == repo_id && repo.lifetime() == lifetime)
        {
            return;
        }
        let current = self.conflict_resolver_input.read(cx).text_snapshot();
        let has_edits = session
            .saved_snapshot
            .as_ref()
            .is_some_and(|saved| *saved != current);
        // A conversion belongs to this editor while switching files or
        // repositories. Explicitly clearing a resolved target ends it.
        let keep_format = self.conflict_resolver.output_save_format.is_some()
            && (matches!(session.worktree, Save::Retained)
                || self.active_repo_id() != Some(repo_id)
                || self
                    .input
                    .diff()
                    .is_some_and(|diff| diff.diff_target.is_some()));
        if !session.worktree.pending() && !has_edits && !keep_format {
            return;
        }
        let mut resolver = Box::new(std::mem::take(&mut self.conflict_resolver));
        resolver.resolved_outline = Default::default();
        resolver.resolved_output_visible = None;
        resolver.markdown_preview = Default::default();
        resolver.hovered_conflict = None;
        resolver.row_selection = None;
        resolver.two_way_split_visual_kind_cache = Default::default();
        resolver.two_way_split_word_highlight_cache = Default::default();
        self.conflict_edits.drafts.push(Draft {
            repo_id,
            lifetime,
            resolver,
            blocks: session.blocks,
            current,
            saved: session.saved_snapshot.take(),
            source_format: session.source_format,
            superseded: session.superseded,
            save: session.worktree,
        });
    }

    pub(in crate::view::panes::diff) fn restore_resolution(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.conflict_edits.drafts.is_empty() {
            return false;
        }
        let Some(repo) = self.active_repo() else {
            return false;
        };
        let Some(DiffTarget::WorkingTree {
            path,
            area: DiffArea::Unstaged,
            ..
        }) = &self.bound_diff_state(repo).diff_target
        else {
            return false;
        };
        let Some(index) = self.conflict_edits.drafts.iter().position(|draft| {
            draft.repo_id == repo.id
                && draft.lifetime == repo.lifetime()
                && draft.resolver.path.as_ref() == Some(path)
        }) else {
            return false;
        };
        let draft = self.conflict_edits.drafts.swap_remove(index);
        self.conflict_resolver = *draft.resolver;
        self.conflict_resolver.refresh_deferred = true;
        self.conflict_edits.blocks = draft.blocks;
        self.clear_conflict_diff_style_caches();
        self.conflict_resolver_invalidate_resolved_outline();
        self.fill_conflict_resolved_output_buffer(draft.current.as_shared_string(), cx);
        let path = self.conflict_resolver.path.clone();
        self.recompute_conflict_resolved_outline_and_provenance(path.as_ref(), cx);
        // Installing the saved draft creates a new editor revision. Only
        // translate references that pointed to the exact parked revision.
        let restored = self.conflict_resolver_input.read(cx).text_snapshot();
        let edits = &mut self.conflict_edits;
        edits.lifetime = Some(draft.lifetime);
        edits.worktree = draft.save;
        edits.source_format = draft.source_format;
        edits.superseded = draft.superseded;
        if let Save::Pending(edit) = &mut edits.worktree
            && edit.snapshot == draft.current
        {
            edit.snapshot = restored.clone();
        }
        edits.saved_snapshot = draft.saved.map(|saved| {
            if saved == draft.current {
                restored.clone()
            } else {
                saved
            }
        });
        edits.modified = edits
            .saved_snapshot
            .as_ref()
            .is_some_and(|saved| *saved != restored);
        self.diff_surface_memo.get_mut().take();
        true
    }

    pub(super) fn holds_worktree_output(&self) -> bool {
        if matches!(self.conflict_edits.worktree, Save::Idle)
            && !self.conflict_resolved_output_is_modified()
        {
            return false;
        }
        let Some(repo) = self.active_repo() else {
            return false;
        };
        if self.conflict_edits.lifetime != Some(repo.lifetime())
            || self.conflict_resolver.repo_id != Some(repo.id)
        {
            return false;
        }
        matches!(&self.bound_diff_state(repo).diff_target,
            Some(DiffTarget::WorkingTree { path, area: DiffArea::Unstaged, .. })
                if self.conflict_resolver.matches_target(repo.id, path)
        )
    }

    pub(in crate::view) fn save_worktree_resolution(
        &mut self,
        repo_id: RepoId,
        path: PathBuf,
        stage: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.store.admits_save(stage) || self.conflict_save_pending() {
            return;
        }
        let Some(repo) = self.active_repo().filter(|repo| repo.id == repo_id) else {
            return;
        };
        let lifetime = repo.lifetime();
        // A watcher read may already be in the store but not yet in the pane.
        // Supersede those reads on success, keeping the displayed bytes as
        // the guard against overwriting an external edit.
        let load_request = self
            .store
            .snapshot()
            .and_then(|state| {
                state
                    .repos
                    .iter()
                    .find(|live| live.id == repo_id && live.lifetime() == lifetime)
                    .map(|live| live.conflict_state.load_request())
            })
            .unwrap_or_else(|| repo.conflict_state.load_request());
        let root = repo.spec.workdir.clone();
        let Some(file) = self
            .conflict_resolver
            .cached_loaded_file_for_target(repo_id, &path)
        else {
            return;
        };
        let previous = file
            .current_bytes
            .clone()
            .or_else(|| file.current.as_ref().map(|text| Arc::from(text.as_bytes())));
        let expected_contents = WorktreeSaveBaseline::Resolver {
            lifetime,
            contents: previous,
        };
        self.ensure_conflict_resolved_output_materialized(cx);
        let text = self.current_conflict_resolved_output_text(cx);
        let text = self.conflict_resolver_save_contents_from_text(text);
        let text = self.conflict_output_text_for_save(repo_id, &path, text);
        let saved_text = Arc::from(text.as_str());
        let Some(contents) = self.conflict_output_bytes_for_save(text, cx) else {
            return;
        };
        let id = OperationId::allocate();
        let bytes = contents.clone().into_bytes();
        self.conflict_edits.lifetime = Some(lifetime);
        self.conflict_edits.reload = None;
        self.conflict_edits.worktree = Save::Pending(Box::new(SubmittedEdit {
            id,
            repo_id,
            lifetime,
            path: path.clone(),
            snapshot: self.conflict_resolver_input.read(cx).text_snapshot(),
            text: saved_text,
            bytes: bytes.clone(),
            load_request,
            chosen_format: self.conflict_resolver.output_save_format,
            format: self.conflict_output_text_format(),
        }));
        let (completion, completed) = smol::channel::bounded(1);
        self.store.dispatch(Msg::SaveWorktreeFile {
            repo_id,
            path: path.clone(),
            contents,
            expected_contents,
            stage,
            completion: Some(completion),
        });
        cx.notify();
        cx.spawn(async move |view, cx| {
            let receipt = receive_save(completed, root, path, bytes).await;
            let _ = view.update(cx, |this, cx| {
                this.finish_worktree_resolution(id, receipt, cx)
            });
        })
        .detach();
    }

    fn finish_worktree_resolution(
        &mut self,
        id: OperationId,
        receipt: Receipt,
        cx: &mut Context<Self>,
    ) {
        let (written, warning) = match receipt {
            Receipt::Confirmed(WorktreeSaveOutcome::WriteFailed) => (
                false,
                Some("The resolution was not saved. Your edits are still open."),
            ),
            Receipt::Confirmed(WorktreeSaveOutcome::WrittenButStageFailed) => (
                true,
                Some("Saved but unstaged. Choose Save & stage to retry."),
            ),
            Receipt::Confirmed(
                WorktreeSaveOutcome::Written | WorktreeSaveOutcome::WrittenAndStaged,
            ) => (true, None),
            Receipt::Disconnected { matches_disk: true } => (
                true,
                Some("The submitted bytes are on disk. Check Git status before retrying staging."),
            ),
            Receipt::Disconnected {
                matches_disk: false,
            } => (
                false,
                Some("Save could not be confirmed on disk. Your edits are still open."),
            ),
        };
        if let Save::Pending(edit) = &self.conflict_edits.worktree
            && edit.id == id
        {
            if self
                .active_repo()
                .is_none_or(|repo| repo.id != edit.repo_id || repo.lifetime() != edit.lifetime)
                || !self
                    .conflict_resolver
                    .matches_target(edit.repo_id, &edit.path)
            {
                self.conflict_edits.worktree = Save::Idle;
                return;
            }
            let current = self.conflict_resolver_input.read(cx).text_snapshot();
            let edits = &mut self.conflict_edits;
            let mut output = Output {
                resolver: &mut self.conflict_resolver,
                current: &current,
                saved: &mut edits.saved_snapshot,
                superseded: &mut edits.superseded,
            };
            edits
                .worktree
                .complete(&mut output, written, warning.is_some());
            edits.modified = output.modified();
            self.diff_surface_memo.get_mut().take();
            if !self.holds_resolver_output() {
                self.sync_conflict_resolver(cx);
            }
        } else if let Some(index) = self
            .conflict_edits
            .drafts
            .iter()
            .position(|draft| draft.save.matches(id))
        {
            let draft = &mut self.conflict_edits.drafts[index];
            let mut output = Output {
                resolver: &mut draft.resolver,
                current: &draft.current,
                saved: &mut draft.saved,
                superseded: &mut draft.superseded,
            };
            draft.save.complete(&mut output, written, warning.is_some());
            if !output.modified() && output.resolver.output_save_format.is_none() {
                self.conflict_edits.drafts.swap_remove(index);
            }
        } else {
            return;
        }
        cx.notify();
        if let Some(message) = warning {
            self.commands.defer(
                DiffCommand::Toast(components::ToastKind::Warning, message.into()),
                cx,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Receipt, receive_save};
    use std::sync::Arc;

    #[test]
    fn disconnected_resolver_save_recognizes_only_the_submitted_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("a.txt");
        let submitted: Arc<[u8]> = Arc::from(b"ours\n".as_slice());
        let reconcile = || {
            let (send, receive) = smol::channel::bounded(1);
            drop(send);
            let result = smol::block_on(receive_save(
                receive,
                directory.path().to_owned(),
                "a.txt".into(),
                submitted.clone(),
            ));
            let Receipt::Disconnected { matches_disk } = result else {
                panic!("no receipt was sent")
            };
            matches_disk
        };
        assert!(!reconcile());
        std::fs::write(&file, b"them\n").unwrap();
        assert!(!reconcile());
        std::fs::write(file, &submitted).unwrap();
        assert!(reconcile());
    }
}
