use super::GixRepo;
use gitcomet_core::domain::DiffTarget;
use gitcomet_core::services::Result;
use std::borrow::Cow;

impl GixRepo {
    pub(super) fn checked_diff_target<'a>(
        &self,
        target: &'a DiffTarget,
    ) -> Result<Cow<'a, DiffTarget>> {
        match target {
            DiffTarget::WorkingTree { .. }
            | DiffTarget::CommitRange {
                to_commit_id: None, ..
            } => self.require_working_tree()?,
            DiffTarget::Commit {
                commit_id, path, ..
            } => {
                if let Some(source) = self.stash_untracked_file_source(commit_id, path)? {
                    return Ok(Cow::Owned(DiffTarget::commit(source, path.clone())));
                }
            }
            DiffTarget::CommitRange {
                to_commit_id: Some(_),
                ..
            } => {}
        }
        Ok(Cow::Borrowed(target))
    }
}
