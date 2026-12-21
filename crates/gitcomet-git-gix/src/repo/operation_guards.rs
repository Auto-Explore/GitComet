use super::GixRepo;
use gitcomet_core::domain::DiffTarget;
use gitcomet_core::services::Result;
use std::borrow::Cow;
use std::path::{Component, Path, PathBuf};

pub(super) fn relative(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

impl GixRepo {
    /// Git uses slashes. Windows callers can also join components with a
    /// backslash. Only reinterpret it if the literal name is absent from
    /// the specified revision, or from the worktree, index and HEAD for
    /// a working copy read. Keep the Git spelling on any lookup error.
    pub(super) fn windows_joined_path(
        &self,
        path: &Path,
        revision: Option<&str>,
    ) -> Option<PathBuf> {
        let raw = path.to_str()?;
        if !raw.contains('\\') || (cfg!(windows) && self.wsl_location().is_none()) {
            return None;
        }
        let joined = PathBuf::from(raw.replace('\\', "/"));
        if !relative(&joined) {
            return None;
        }
        let git = self.repo();
        let id = if let Some(rev) = revision {
            crate::refs::resolve_required(&git, rev).ok()?.detach()
        } else {
            let file = crate::util::worktree_file_path(&self.spec.workdir, path);
            if !matches!(file.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
                || git
                    .index_or_empty()
                    .ok()?
                    .entry_by_path(raw.as_bytes().into())
                    .is_some()
            {
                return None;
            }
            let Some(head) = crate::refs::head_oid(&git).ok()? else {
                return Some(joined);
            };
            head
        };
        let tree = git.find_object(id).ok()?.peel_to_tree().ok()?;
        tree.lookup_entry(raw.split('/').map(str::as_bytes))
            .ok()?
            .is_none()
            .then_some(joined)
    }

    pub(super) fn checked_diff_target<'a>(
        &self,
        target: &'a DiffTarget,
    ) -> Result<Cow<'a, DiffTarget>> {
        match target {
            DiffTarget::WorkingTree { path, .. } => {
                self.require_working_tree()?;
                if cfg!(windows)
                    && let Some(joined) = self.windows_joined_path(path, None)
                {
                    let mut target = target.clone();
                    if let DiffTarget::WorkingTree { path, .. } = &mut target {
                        *path = joined;
                    }
                    return Ok(Cow::Owned(target));
                }
            }
            DiffTarget::CommitRange {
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
