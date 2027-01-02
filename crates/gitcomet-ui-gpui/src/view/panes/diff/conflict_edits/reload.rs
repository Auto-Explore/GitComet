//! An explicit reload must not discard edits made after confirmation.

use super::{DiffRenderer, MergeVersion, Msg, OperationId, RepoId, worktree::Save};
use gitcomet_core::text_format::TextFormat;
use gitcomet_state::model::{ConflictFileLoadMode, Loadable};
use gpui::{App, Context, PromptButton, PromptLevel, Window};
use std::path::PathBuf;

pub(super) struct Reload {
    id: OperationId,
    repo_id: RepoId,
    lifetime: u64,
    path: PathBuf,
    version: Option<MergeVersion>,
    format: Option<TextFormat>,
}

impl Reload {
    fn still_current(&self, pane: &DiffRenderer, cx: &App) -> bool {
        pane.can_reload_resolution()
            && pane
                .active_repo()
                .is_some_and(|repo| repo.id == self.repo_id && repo.lifetime() == self.lifetime)
            && pane
                .conflict_resolver
                .matches_target(self.repo_id, &self.path)
            && pane.conflict_resolver.output_save_format == self.format
            && pane.merge_version(cx) == self.version
    }
}

impl DiffRenderer {
    /// Whether somebody gave up the merge on screen, and the store reads its
    /// file for that. Nothing else takes the place of the merge until then.
    pub(in crate::view::panes::diff) fn is_reloading_resolution(&self) -> bool {
        self.conflict_edits.reload.is_some()
    }

    pub(in crate::view) fn can_reload_resolution(&self) -> bool {
        self.merge_files.is_none()
            && !self.conflict_save_pending()
            && (matches!(self.conflict_edits.worktree, Save::Retained)
                || self.conflict_resolved_output_is_modified())
            && self.text_conflict_save_target().is_some()
    }

    pub(in crate::view) fn prompt_reload_resolution(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_reload_resolution() {
            return;
        }
        let Some((repo_id, path)) = self.text_conflict_save_target() else {
            return;
        };
        let Some(lifetime) = self.conflict_edits.lifetime else {
            return;
        };
        let reload = Reload {
            id: OperationId::allocate(),
            repo_id,
            lifetime,
            path,
            version: self.merge_version(cx),
            format: self.conflict_resolver.output_save_format,
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            "Discard this resolution and reload from disk?",
            Some("This discards unsaved edits, side choices and encoding changes. The file on disk stays unchanged."),
            &[PromptButton::cancel("Cancel"), PromptButton::new("Reload")],
            cx,
        );
        cx.spawn_in(window, async move |view, cx| {
            if answer.await.ok() != Some(1) {
                return;
            }
            let _ = view.update_in(cx, |this, _, cx| {
                if !reload.still_current(this, cx) {
                    return;
                }
                this.store.dispatch(Msg::LoadConflictFile {
                    repo_id,
                    path: reload.path.clone(),
                    mode: ConflictFileLoadMode::ReloadFromDisk {
                        lifetime,
                        id: reload.id,
                    },
                });
                this.conflict_edits.reload = Some(reload);
            });
        })
        .detach();
    }

    /// The caller can now tear down this editor and bootstrap the new file.
    /// On read failure, keep the old buffer and its save guard intact.
    pub(in crate::view::panes::diff) fn accept_resolution_reload(&mut self, cx: &App) -> bool {
        let Some(reload) = self.conflict_edits.reload.as_ref() else {
            return false;
        };
        let Some(repo) = self.active_repo() else {
            return false;
        };
        let conflict = &repo.conflict_state;
        if conflict.confirmed_reload() != Some(reload.id) || conflict.conflict_file.is_loading() {
            return false;
        }
        let loaded = matches!(
            &conflict.conflict_file,
            Loadable::Ready(Some(file)) if file.path == reload.path
        );
        let resolved = conflict.conflict_file_path.is_none()
            && matches!(conflict.conflict_file, Loadable::NotLoaded);
        let discard = (loaded || resolved) && reload.still_current(self, cx);
        self.conflict_edits.reload = None;
        if !discard {
            self.conflict_edits.rejoining = loaded;
            return false;
        }
        self.conflict_edits.worktree = Save::Idle;
        self.conflict_edits.saved = None;
        self.conflict_edits.modified = false;
        self.conflict_resolver.output_save_format = None;
        self.diff_surface_memo.get_mut().take();
        true
    }
}
