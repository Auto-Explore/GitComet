//! Landing on a Deep search hit.
//!
//! Opening a hit asks the store for a file or a commit's change, which loads
//! later. The landing waits on the renderer until that target is the one on
//! screen, then arms the pane's own search with the hit's query and focuses the
//! match on the hit's line, so the reader sees the line and can step on from it.

use super::{DiffBody, DiffRenderer, DiffTarget, FileList, Loadable};
use gitcomet_core::domain::CommitId;
use gitcomet_core::text_search::TextSearchOptions;
use gitcomet_extension_api::{DiffLineSide, DiffScrollAnchor};
use gpui::SharedString;
use std::path::PathBuf;

/// What a landing waits for, and where it puts the reader.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::view) struct SearchLanding {
    /// The worktree the hit is in: a linked worktree opens as its own tab.
    pub(in crate::view) workdir: PathBuf,
    /// Relative to `workdir`.
    pub(in crate::view) path: PathBuf,
    /// The commit whose change holds the hit; `None` for the file on disk.
    pub(in crate::view) commit: Option<CommitId>,
    pub(in crate::view) side: DiffLineSide,
    /// 1-based.
    pub(in crate::view) line: u32,
    pub(in crate::view) query: SharedString,
    pub(in crate::view) options: TextSearchOptions,
}

impl SearchLanding {
    fn anchor(&self) -> DiffScrollAnchor {
        DiffScrollAnchor {
            side: self.side,
            line: self.line,
        }
    }

    fn names(&self, workdir: &std::path::Path, target: &DiffTarget) -> bool {
        if workdir != self.workdir {
            return false;
        }
        match (target, &self.commit) {
            (DiffTarget::WorkingTree { path, .. }, None) => *path == self.path,
            (
                DiffTarget::Commit {
                    commit_id, path, ..
                },
                Some(commit),
            ) => commit_id == commit && *path == self.path,
            _ => false,
        }
    }
}

impl DiffRenderer {
    /// Waits for `landing`'s file to be on screen, then lands on its line.
    pub(in crate::view) fn land_search_hit(
        &mut self,
        landing: SearchLanding,
        cx: &mut gpui::Context<Self>,
    ) {
        self.file_scroll.landing = Some(landing);
        // The target's own first-change jump must not win over the hit's line.
        self.diff_autoscroll_pending = false;
        cx.notify();
    }

    /// Run once a frame: lands a waiting hit once its rows are built.
    pub(in crate::view) fn apply_search_landing(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(landing) = self.file_scroll.landing.as_ref() else {
            return;
        };
        let (Some(repo), Some(target)) = (self.active_repo(), self.rendered_diff_target()) else {
            return;
        };
        if !landing.names(&repo.spec.workdir, target) {
            return;
        }
        let list = match self.diff_surface().body {
            DiffBody::FilePreview => FileList::Preview,
            DiffBody::FileDiff | DiffBody::Patch => FileList::DiffRows,
            // Still loading, or a body without lines (an image, a notice).
            _ => return,
        };
        if !self.search_landing_rows_ready(list) {
            return;
        }
        let Some(landing) = self.file_scroll.landing.take() else {
            return;
        };
        self.diff_search_reveal(landing.query.clone(), landing.options, landing.anchor(), cx);
        cx.notify();
    }

    fn search_landing_rows_ready(&self, list: FileList) -> bool {
        match list {
            FileList::Preview => {
                matches!(self.worktree_preview, Loadable::Ready(lines) if lines > 0)
            }
            FileList::DiffRows => {
                self.file_diff_cache_error.is_none() && self.diff_visible_len() > 0
            }
        }
    }
}
