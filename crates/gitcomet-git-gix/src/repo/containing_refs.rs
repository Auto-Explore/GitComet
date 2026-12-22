use super::{GixRepo, history};
use crate::util::{run_git_background_capture_until_done, validate_hex_commit_id};
use gitcomet_core::domain::CommitId;
use gitcomet_core::services::{CancellationToken, Result};
use rustc_hash::FxHashSet;
use std::sync::Arc;

impl GixRepo {
    pub(super) fn tips_containing_impl(
        &self,
        commit_id: &CommitId,
        cancellation: &CancellationToken,
    ) -> Result<Arc<FxHashSet<CommitId>>> {
        validate_hex_commit_id(commit_id)?;
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("for-each-ref")
            .arg(format!("--contains={}", commit_id.as_ref()))
            .arg("--format=%(objectname)%00%(*objectname)%00%(*objecttype)")
            .args(["refs/heads", "refs/remotes", "refs/tags"]);
        let output = run_git_background_capture_until_done(
            cmd,
            "git for-each-ref --contains",
            cancellation,
        )?;
        let repo = self.repo();
        let mut tips = FxHashSet::default();
        for line in output.lines() {
            let mut fields = line.split('\0');
            let mut field = || fields.next().unwrap_or_default();
            let (object, target, target_kind) = (field(), field(), field());
            let tip = match target_kind {
                "" => object.into(),
                // Git before 2.45 follows a tag of a tag one step only.
                "tag" => history::peel_commit(&repo, target)?.id.to_string(),
                _ => target.into(),
            };
            tips.insert(CommitId(tip.into()));
        }
        Ok(Arc::new(tips))
    }
}
