//! Follows the store: which conflict is on screen, when its file is loaded,
//! and when a newer copy may take the place of the one that is shown.

use super::super::DiffRenderer;
use super::fingerprint::conflict_file_source_fingerprint;
use crate::view::{ConflictResolverUiState, conflict_file_is_binary};
use gitcomet_core::conflict_session::{ConflictResolverStrategy, ConflictSession};
use gitcomet_core::domain::FileConflictKind;
use gitcomet_state::model::{ConflictFile, ConflictFileLoadMode, ConflictState, Loadable, RepoId};
use gitcomet_state::msg::Msg;
use gpui::Context;
use std::path::PathBuf;

fn same_stages(loaded: &ConflictFile, file: &ConflictFile) -> bool {
    loaded.base == file.base
        && loaded.base_bytes == file.base_bytes
        && loaded.ours == file.ours
        && loaded.ours_bytes == file.ours_bytes
        && loaded.theirs == file.theirs
        && loaded.theirs_bytes == file.theirs_bytes
}

fn same_on_disk(loaded: &ConflictFile, file: &ConflictFile) -> bool {
    loaded.current == file.current
        && loaded.current_bytes == file.current_bytes
        && loaded.current_is_unreadable() == file.current_is_unreadable()
}

impl DiffRenderer {
    fn clear_conflict_resolver_state(&mut self, cx: &mut Context<Self>) {
        self.reset_conflict_image_preview_cache(cx);
        self.leave_resolution();
        self.merge = None;
        self.conflict_resolver = ConflictResolverUiState::default();
    }

    fn retain_active_conflict(&mut self, cx: &mut Context<Self>) -> bool {
        let current = self.active_repo().map(|repo| (repo.id, repo.lifetime()));
        if let Some(id) = self.conflict_resolver.repo_id
            && current != self.conflict_edits.lifetime.map(|lifetime| (id, lifetime))
        {
            self.clear_conflict_resolver_state(cx);
        }
        self.conflict_edits.lifetime = current.map(|(_, lifetime)| lifetime);
        if self.conflict_resolver.path.as_ref().is_some_and(|open| {
            self.conflicted_worktree_target()
                .is_none_or(|(path, _)| path != *open)
        }) {
            self.clear_conflict_resolver_state(cx);
            self.conflict_edits.lifetime = current.map(|(_, lifetime)| lifetime);
        }
        if self.accept_resolution_reload(cx) {
            self.clear_conflict_resolver_state(cx);
            self.conflict_edits.lifetime = current.map(|(_, lifetime)| lifetime);
        }
        if self.restore_resolution(cx) {
            self.conflict_edits.rejoining = true;
            self.note_merge_texts(cx);
            if let Some(repo) = self.active_repo()
                && let Some(path) = self.conflict_resolver.path.as_ref()
                && repo.conflict_state.conflict_file_path.as_ref() != Some(path)
            {
                // The merge that was kept is on screen already. Ask for the
                // file without clearing it like one that is opened first.
                self.store.dispatch(Msg::LoadConflictFile {
                    repo_id: repo.id,
                    path: path.clone(),
                    mode: ConflictFileLoadMode::Full,
                });
                return true;
            }
        }
        if self.holds_resolver_output() {
            self.conflict_resolver.refresh_deferred = true;
            return self.conflict_save_pending()
                || self.focused_mergetool_exit_code.is_some()
                || self.active_repo().is_none_or(|repo| {
                    repo.conflict_state.conflict_file_path != self.conflict_resolver.path
                });
        }
        false
    }

    /// Whether `file` is what was saved here last. A watcher that caught up
    /// with that save finds another source hash, but nothing new.
    fn confirms_worktree_save(&self, file: &ConflictFile) -> bool {
        if self.conflict_resolver.output_saved_format.is_none() {
            return false;
        }
        self.conflict_resolver
            .loaded_file
            .as_ref()
            .is_some_and(|loaded| {
                loaded.current_bytes.is_some()
                    && loaded.current_bytes.as_deref()
                        == file
                            .current_bytes
                            .as_deref()
                            .or_else(|| file.current.as_deref().map(str::as_bytes))
                    && same_stages(loaded, file)
            })
    }

    /// Whether the merge has to be made from `file`, since it is another one
    /// or says something else now.
    fn should_show_conflict(
        &mut self,
        repo_id: RepoId,
        file: &ConflictFile,
        source_hash: u64,
        conflict: &ConflictState,
    ) -> bool {
        if self.conflict_edits.rejoining
            && self.request_conflict_file_load_mode(ConflictFileLoadMode::Full)
        {
            return false;
        }
        let same_target = self
            .conflict_resolver
            .matches_target(repo_id, file.path.as_path());
        let conflict_rev = conflict.conflict_rev;
        let new_revision = self.conflict_resolver.conflict_rev != conflict_rev;
        let confirmed = same_target && self.confirms_worktree_save(file);
        if confirmed {
            self.conflict_resolver.source_hash = Some(source_hash);
        }
        let before_write = same_target
            && !confirmed
            && self
                .conflict_edits
                .superseded
                .is_some_and(|last| conflict.load_request() <= last);
        let loaded = self.conflict_resolver.loaded_file.as_ref();
        let is_unchanged_on_disk = loaded.is_some_and(|loaded| same_on_disk(loaded, file));
        // The hash only reads samples of the texts. On a new load compare the
        // actual bytes too, while ignoring a delayed pre-write snapshot.
        let changed = !confirmed
            && (self.conflict_resolver.source_hash != Some(source_hash)
                || (!before_write
                    && new_revision
                    && !(is_unchanged_on_disk
                        && loaded.is_some_and(|loaded| same_stages(loaded, file)))));
        if same_target
            && new_revision
            && !changed
            && !before_write
            && let Some(loaded) = &mut self.conflict_resolver.loaded_file
        {
            loaded.disk_version.clone_from(&file.disk_version);
        }
        // Unsaved work moves along to a merge of the same file with other
        // sides, but not to a file that somebody else wrote.
        self.conflict_resolver.refresh_deferred = same_target
            && (self.conflict_save_pending()
                || (changed && before_write)
                || (changed
                    && self.conflict_resolved_output_is_modified()
                    && !is_unchanged_on_disk));
        if self.conflict_resolver.refresh_deferred {
            return false;
        }
        if changed || !same_target {
            self.conflict_edits.rejoining = false;
            self.conflict_edits.superseded = None;
            return true;
        }
        self.conflict_edits.rejoining = false;
        self.conflict_resolver.conflict_rev = conflict_rev;
        let session = conflict.conflict_session.as_ref();
        session.is_some_and(|session| {
            session.path == file.path
                && session.manual_alignments != self.conflict_resolver.manual_alignments
        })
    }

    pub(in crate::view::panes::diff) fn sync_conflict_resolver(&mut self, cx: &mut Context<Self>) {
        // What the merge says about its last change may still be on its way,
        // and unsaved work must not be taken for a merge nobody touched.
        self.note_merge_version(cx);
        if self.retain_active_conflict(cx) {
            return;
        }
        let input = self.input.clone();
        let (Some(repo), Some((path, conflict_kind))) =
            (input.repository(), self.conflicted_worktree_target())
        else {
            self.clear_conflict_resolver_state(cx);
            return;
        };
        let conflict = &repo.conflict_state;

        if conflict.conflict_file_path.as_ref() != Some(&path)
            && !matches!(conflict.conflict_file, Loadable::Loading)
        {
            self.start_conflict_file_load(repo.id, path, cx);
            return;
        }
        let Loadable::Ready(Some(file)) = &conflict.conflict_file else {
            return;
        };
        if file.path != path {
            return;
        }
        let source_hash = conflict_file_source_fingerprint(file);
        if self.should_show_conflict(repo.id, file, source_hash, conflict) {
            self.show_conflict(repo.id, file, source_hash, conflict_kind, conflict, cx);
        }
    }

    fn show_conflict(
        &mut self,
        repo_id: RepoId,
        file: &ConflictFile,
        source_hash: u64,
        conflict_kind: Option<FileConflictKind>,
        conflict: &ConflictState,
        cx: &mut Context<Self>,
    ) {
        let session = conflict
            .conflict_session
            .as_ref()
            .filter(|session| session.path == file.path);
        let (strategy, is_binary_conflict) =
            Self::conflict_file_strategy(session, file, conflict_kind);
        let is_same_conflict = self.conflict_resolver.matches_target(repo_id, &file.path);
        self.reset_conflict_image_preview_cache(cx);
        let previous = std::mem::take(&mut self.conflict_resolver);
        self.conflict_resolver = ConflictResolverUiState {
            repo_id: Some(repo_id),
            path: Some(file.path.to_path_buf()),
            loaded_file: Some(file.clone()),
            source_hash: Some(source_hash),
            is_binary_conflict,
            strategy: Some(strategy),
            conflict_kind,
            conflict_rev: conflict.conflict_rev,
            ..ConflictResolverUiState::default()
        };
        let is_text = !self.conflict_resolver.uses_side_picker();
        if is_text && is_same_conflict {
            self.conflict_resolver.output_save_format = previous.output_save_format;
            self.conflict_resolver.resolver_preview_mode = previous.resolver_preview_mode;
            self.conflict_resolver.marker_style = previous.marker_style;
        }
        if is_text && strategy == ConflictResolverStrategy::FullTextResolver {
            self.show_merge(session, file, is_same_conflict, cx);
        } else {
            self.merge = None;
            self.conflict_edits.saved = None;
            self.conflict_edits.modified = false;
        }
        // Opening a file reads what is on disk first, which has the conflicts
        // in it. The sides follow, with everything that differs between them.
        if file.base.is_none() && file.ours.is_none() && file.theirs.is_none() {
            self.request_conflict_file_load_mode(ConflictFileLoadMode::Full);
        }
        // A merge asks for its search itself once it shows the new texts.
        if self.merge.is_none() && self.diff_search_has_query() {
            self.diff_search_recompute_matches_preserving_current();
        }
    }

    /// Clear the resolver and request the fast CurrentOnly conflict file load.
    fn start_conflict_file_load(&mut self, repo_id: RepoId, path: PathBuf, cx: &mut Context<Self>) {
        self.clear_conflict_resolver_state(cx);
        self.store.dispatch(Msg::LoadConflictFile {
            repo_id,
            path,
            mode: ConflictFileLoadMode::CurrentOnly,
        });
    }

    /// Resolver strategy and binary flag for a loaded conflict file.
    fn conflict_file_strategy(
        session: Option<&ConflictSession>,
        file: &ConflictFile,
        conflict_kind: Option<FileConflictKind>,
    ) -> (ConflictResolverStrategy, bool) {
        if file.current_is_unreadable()
            && Self::conflict_resolver_strategy(conflict_kind, false)
                == ConflictResolverStrategy::FullTextResolver
        {
            return (
                ConflictResolverStrategy::BinarySidePick,
                conflict_file_is_binary(file),
            );
        }
        if let Some(session) = session {
            let binary =
                session.base.is_binary() || session.ours.is_binary() || session.theirs.is_binary();
            (session.strategy, binary)
        } else {
            let binary = conflict_file_is_binary(file);
            (
                Self::conflict_resolver_strategy(conflict_kind, binary),
                binary,
            )
        }
    }

    pub(in crate::view) fn request_conflict_file_load_mode(
        &mut self,
        mode: ConflictFileLoadMode,
    ) -> bool {
        let Some(repo) = self.active_repo() else {
            return false;
        };
        let Some(path) = self.conflict_resolver.path.clone() else {
            return false;
        };
        let conflict = &repo.conflict_state;
        if conflict.conflict_file_path.as_ref() != Some(&path)
            || conflict.conflict_file_load_mode == mode
            || matches!(conflict.conflict_file, Loadable::Loading)
        {
            return false;
        }
        self.store.dispatch(Msg::LoadConflictFile {
            repo_id: repo.id,
            path,
            mode,
        });
        true
    }
}
