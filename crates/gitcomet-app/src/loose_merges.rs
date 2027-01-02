//! Merges of files that are in no Git repository, as another version control
//! system asks for them.

use gitcomet_core::services::GitBackend;
use gitcomet_ui_gpui::FocusedMergetoolConfig;
use std::sync::Arc;

/// The merges that a window can open. Another file may come while it is open.
#[derive(Clone, Default)]
pub(crate) struct LooseMerges {
    #[cfg(feature = "gix")]
    backend: gitcomet_git_gix::LooseMergeBackend,
}

impl LooseMerges {
    /// Let the window open `file`, unless that is in a repository.
    pub(crate) fn add(&self, file: &FocusedMergetoolConfig) {
        #[cfg(feature = "gix")]
        if let Some(sides) = file.loose_sides.clone() {
            self.backend.add(gitcomet_git_gix::LooseMergeFiles {
                base: sides.base,
                local: sides.local,
                remote: sides.remote,
                directory: file.repo_path.clone(),
                output: file.conflicted_file_path.clone(),
            });
        }
        #[cfg(not(feature = "gix"))]
        let _ = file;
    }

    /// What opens `file` when it is in no repository.
    pub(crate) fn backend_for(&self, file: &FocusedMergetoolConfig) -> Option<Arc<dyn GitBackend>> {
        #[cfg(feature = "gix")]
        if file.loose_sides.is_some() {
            return Some(Arc::new(self.backend.clone()));
        }
        #[cfg(not(feature = "gix"))]
        let _ = file;
        None
    }
}
