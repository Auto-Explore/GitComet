mod apply;
mod checkout;
mod fetch;
mod journal;

use super::remotes::configured_upstream_for;
use super::{GixRepo, oid_to_arc_str};
use fetch::{Fetched, Sources};
use gitcomet_core::domain::{CommitId, Upstream};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::path_utils::strip_windows_verbatim_prefix;
use gitcomet_core::services::{CancellationToken, Result};
use gitcomet_core::workspace_sync::{
    BranchSyncPlan, BranchSyncStatus, BranchTarget, RepositorySyncPreview, SyncIssue,
};
use gix::bstr::{BStr, ByteSlice as _};

fn blocked(reason: impl Into<String>) -> Error {
    Error::new(ErrorKind::Backend(reason.into()))
}

fn common_dir(repo: &gix::Repository) -> Result<std::path::PathBuf> {
    Ok(strip_windows_verbatim_prefix(
        repo.common_dir().canonicalize()?,
    ))
}

fn require_repository_environment() -> Result<()> {
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_NAMESPACE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_REPLACE_REF_BASE",
        "GIT_GRAFT_FILE",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_PARAMETERS",
    ] {
        if std::env::var_os(key).is_some() {
            return Err(blocked(format!(
                "{key} overrides repository settings. Reopen the app outside that environment."
            )));
        }
    }
    Ok(())
}

fn require_original_history(repo: &gix::Repository) -> Result<()> {
    if repo.common_dir().join("info/grafts").try_exists()?
        || repo.objects.store_ref().replacements().next().is_some()
        || crate::refs::view(repo)?
            .prefixed(b"refs/replace/")?
            .next()
            .is_some()
    {
        return Err(blocked(
            "Local history replacements prevent verifying the original commits.",
        ));
    }
    Ok(())
}

fn configured(repo: &gix::Repository, name: &str) -> Result<Option<Upstream>> {
    let config = repo.config_snapshot();
    let config = config.plumbing();
    let branch = Some(BStr::new(name));
    let remote = config.raw_value_by("branch", branch, "remote").ok();
    let merges = config
        .raw_values_by("branch", branch, "merge")
        .unwrap_or_default();
    if remote.is_none() && merges.is_empty() {
        return Ok(None);
    }
    if merges.is_empty() || merges.iter().any(|entry| entry != &merges[0]) {
        return Err(blocked("Set a single upstream for this branch first."));
    }
    let full = format!("refs/heads/{name}");
    let upstream = configured_upstream_for(repo, full.as_bytes()).ok_or_else(|| {
        blocked("The upstream is incomplete or does not name a configured remote.")
    })?;
    if remote.as_ref().map(|value| value.as_slice()) != Some(upstream.remote.as_bytes())
        || merges[0].as_slice() != format!("refs/heads/{}", upstream.branch).as_bytes()
    {
        return Err(blocked("The upstream name cannot be represented safely."));
    }
    Ok(Some(upstream))
}

struct Inspection<'a> {
    handle: &'a GixRepo,
    repo: &'a gix::Repository,
    sources: &'a Sources,
    fetched: &'a Fetched,
    history: Result<()>,
    checkouts: checkout::Checkouts,
    cancellation: &'a CancellationToken,
}

impl Inspection<'_> {
    fn plan(&self, name: String, local: CommitId) -> BranchSyncPlan {
        let worktrees = self.checkouts.paths(&name).to_vec();
        let mut upstream = None;
        let result = configured(self.repo, &name).and_then(|configured| {
            let matching = checkout::require_matching_source(
                self.handle,
                &name,
                &worktrees,
                configured.as_ref(),
                self.sources.stamp,
            );
            if matching.is_ok() {
                upstream = configured.clone();
            }
            self.checkouts.require_available(self.handle, &name)?;
            matching?;
            let set_upstream = configured.is_none();
            let source = match configured {
                Some(upstream) => upstream,
                None => self.fetched.suggestion(self.repo, self.sources, &name)?,
            };
            let status = self.classify(&local, &source, set_upstream)?;
            if let BranchSyncStatus::Ready(target) = &status {
                for path in &worktrees {
                    checkout::check_files(path, &local, &target.commit, self.cancellation)?;
                }
                upstream = Some(source);
            }
            Ok(status)
        });
        let status = result.unwrap_or_else(|error| BranchSyncStatus::Skipped(error.to_string()));
        BranchSyncPlan {
            name,
            local,
            worktrees,
            upstream,
            status,
        }
    }

    fn classify(
        &self,
        local: &CommitId,
        source: &Upstream,
        set_upstream: bool,
    ) -> Result<BranchSyncStatus> {
        let tracking_ref = fetch::tracking_ref(self.repo, source)?;
        let commit = self.fetched.verified_tip(source, &tracking_ref)?;
        fetch::confirm_tip(self.repo, source, &tracking_ref, commit, self.cancellation)?;
        if commit == local {
            if set_upstream {
                return Err(blocked("No upstream. The same-name branch is up to date."));
            }
            return Ok(BranchSyncStatus::Current);
        }
        self.history.clone()?;
        let counts = self
            .handle
            .ref_divergence_impl(local, commit, self.cancellation)?;
        if counts.behind == 0 {
            if set_upstream {
                return Err(blocked(format!(
                    "No upstream. {} ahead of {}/{}.",
                    counts.ahead, source.remote, source.branch
                )));
            }
            return Ok(BranchSyncStatus::Ahead(counts.ahead));
        }
        if counts.ahead > 0 {
            if set_upstream {
                return Err(blocked(format!(
                    "No upstream. Diverged from {}/{}.",
                    source.remote, source.branch
                )));
            }
            return Ok(BranchSyncStatus::Diverged(counts));
        }
        if !self.handle.sync_is_fast_forward(local, commit)? {
            return Err(blocked("Git could not verify a fast-forward."));
        }
        Ok(BranchSyncStatus::Ready(BranchTarget {
            commit: commit.clone(),
            tracking_ref,
            incoming: counts.behind,
            set_upstream,
            remote_stamp: self.sources.stamp,
            alternative_refs: if set_upstream {
                self.sources.alternatives(self.repo, source)?
            } else {
                Vec::new()
            },
        }))
    }
}

impl GixRepo {
    fn sync_is_fast_forward(&self, local: &CommitId, new: &CommitId) -> Result<bool> {
        Self::commit_is_ancestor_using(checkout::tree_command(&self.spec.workdir), local, new)
    }

    pub(super) fn preview_branch_sync_impl(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<RepositorySyncPreview> {
        cancellation.check_cancelled()?;
        require_repository_environment()?;
        let storage = journal::Storage::open(&self.common_dir_impl())?;
        if let Some(recovery) = storage.preview_recovery(self, cancellation)? {
            return Ok(recovery);
        }
        let sources = Sources::read(&self.reopen_repo()?)?;
        let fetched = Fetched::collect(self, &sources, cancellation)?;
        let repo = self.reopen_repo()?;
        if Sources::read(&repo)?.stamp != sources.stamp {
            return Err(blocked(
                "The remote settings changed during fetch. Preview again.",
            ));
        }
        let inspection = Inspection {
            handle: self,
            repo: &repo,
            sources: &sources,
            fetched: &fetched,
            history: require_original_history(&repo),
            checkouts: checkout::Checkouts::read(self, cancellation)?,
            cancellation,
        };
        let mut branches = Vec::new();
        let mut issues = Vec::new();
        let refs = crate::refs::view_cancellable(&repo, cancellation)?;
        for reference in refs.local_branches()? {
            cancellation.check_cancelled()?;
            let reference = reference.map_err(crate::refs::failure)?;
            let raw = reference.name().as_bstr();
            let Some(name) = raw
                .to_str()
                .ok()
                .and_then(|name| name.strip_prefix("refs/heads/"))
            else {
                issues.push(format!("Skipped unsupported branch name {raw:?}."));
                continue;
            };
            let gix::refs::TargetRef::Object(id) = reference.target() else {
                issues.push(format!("Skipped {name}. It is a symbolic reference."));
                continue;
            };
            let local = CommitId(oid_to_arc_str(id));
            branches.push(inspection.plan(name.to_owned(), local));
        }
        cancellation.check_cancelled()?;
        let notices = inspection.checkouts.issues;
        let fetch = if let Some(reason) = fetched.issues.values().next() {
            Some(Err(reason.clone()))
        } else {
            (!sources.eligible.is_empty()).then_some(Ok(()))
        };
        issues.extend(fetched.issues.into_values());
        let issues = issues
            .into_iter()
            .map(|reason| SyncIssue {
                worktree: None,
                reason,
            })
            .chain(notices)
            .collect();
        Ok(RepositorySyncPreview {
            common_dir: self.common_dir_impl(),
            fetch,
            branches,
            issues,
        })
    }
}
