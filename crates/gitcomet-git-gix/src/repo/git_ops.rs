use super::divergence::Batch;
use super::remotes::{
    configured_upstream_for, configured_upstream_is_pending, configured_upstream_of,
    tracking_refs_for_remote_branch,
};
use super::{
    BranchTrackingConfigCacheEntry, DivergenceCache, GixRepo, ShallowSnapshot, TipTimeCache,
    UnpushedCache, object_id_from_commit_id, repo_file_stamp,
};
use crate::refs::files::{cached_commit_id, try_collect_loose_local_branches_fast};
use crate::util::GitOutput;
use crate::util::{bytes_to_text_preserving_utf8, run_git_capture, run_git_raw_output};
use gitcomet_core::domain::{
    Branch, BranchPublication, CommitId, DIVERGENCE_COUNT_CAP, HeadTracking, RefMetadata, Upstream,
    UpstreamDivergence,
};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, Result};
use gix::bstr::ByteSlice as _;
use rustc_hash::FxHashMap;
use std::path::Path;

const LOCAL_BRANCH_PREFIX: &[u8] = b"refs/heads/";

#[derive(Debug)]
enum BranchFallbackError {
    Current { gix: Error, cli: Error },
    List { cli: Error, gix: Error },
}

impl BranchFallbackError {
    fn into_error(self, workdir: &Path) -> Error {
        let operation = match &self {
            Self::Current { .. } => "read current branch",
            Self::List { .. } => "list local branches",
        };
        Error::new(ErrorKind::Backend(self.to_string()))
            .with_source(self)
            .with_context(operation, Some(workdir))
    }
}

impl std::fmt::Display for BranchFallbackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Current { gix, cli } => write!(
                f,
                "current branch: gix path failed ({gix}); cli fallback failed ({cli})"
            ),
            Self::List { cli, gix } => write!(
                f,
                "list branches: gix path failed ({gix}); git fallback failed ({cli})"
            ),
        }
    }
}

impl std::error::Error for BranchFallbackError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(match self {
            Self::Current { gix, .. } | Self::List { gix, .. } => gix,
        })
    }
}

pub(super) fn head_upstream_divergence(
    repo: &gix::Repository,
    cache: &DivergenceCache,
    cancellation: Option<&CancellationToken>,
) -> Result<Option<UpstreamDivergence>> {
    let Some(mut branch_ref) = crate::refs::view(repo)?.head_branch()? else {
        return Ok(None);
    };

    let local_tip = match branch_ref.peel_to_id() {
        Ok(id) => id.detach(),
        Err(_) => return Ok(None),
    };

    let Some(upstream) = configured_upstream_of(&branch_ref) else {
        return Ok(None);
    };
    upstream_divergence(repo, cache, &upstream, local_tip, cancellation)
}

pub(super) fn head_tracking(
    repo: &gix::Repository,
    cache: &DivergenceCache,
    cancellation: &CancellationToken,
) -> Result<HeadTracking> {
    cancellation.check_cancelled()?;
    let Some(name) = crate::refs::head_name(repo)? else {
        return Ok(HeadTracking::Detached);
    };
    let branch = local_branch_name(name.as_ref());
    let Some(upstream) = configured_upstream_for(repo, name.as_bstr()) else {
        return Ok(HeadTracking::Untracked { branch });
    };
    let divergence = match crate::refs::find(repo, name.as_bstr())? {
        Some(mut branch_ref) => match branch_ref.peel_to_id() {
            Ok(id) => upstream_divergence(repo, cache, &upstream, id.detach(), Some(cancellation))?,
            Err(_) => None,
        },
        None => None,
    };
    cancellation.check_cancelled()?;
    Ok(HeadTracking::Tracking {
        branch,
        upstream,
        divergence,
    })
}

impl GixRepo {
    pub(super) fn current_branch_impl(&self) -> Result<String> {
        if crate::refs::backend(&self.repo())? == crate::refs::RefBackend::Reftable {
            return self.current_branch_gix();
        }
        self.current_branch_gix().or_else(|gix_err| {
            self.current_branch_cli().map_err(|cli_err| {
                BranchFallbackError::Current {
                    gix: gix_err,
                    cli: cli_err,
                }
                .into_error(&self.spec.workdir)
            })
        })
    }

    fn branch_tracking_config_present(&self) -> Result<bool> {
        let repo = self.repo();
        let local_config = repo_file_stamp(repo.common_dir().join("config").as_path());
        let worktree_config = repo_file_stamp(repo.git_dir().join("config.worktree").as_path());

        {
            let cache = self
                .branch_tracking_config
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(cached) = cache.as_ref().filter(|cached| {
                cached.local_config == local_config && cached.worktree_config == worktree_config
            }) {
                return Ok(cached.has_branch_sections);
            }
        }

        let repo = self.reopen_repo()?;
        let has_branch_sections = repo_has_branch_tracking_config(&repo);

        *self
            .branch_tracking_config
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some(BranchTrackingConfigCacheEntry {
                local_config,
                worktree_config,
                has_branch_sections,
            });
        Ok(has_branch_sections)
    }

    pub(super) fn list_branches_impl(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Vec<Branch>> {
        let mut branches = self.list_branches_unmeasured(cancellation)?;
        let repo = self.repo_with_current_replacements()?;
        let git_history = crate::refs::requires_git_history(&repo, Some(cancellation))?;
        let replaced = git_history
            || (!repo.objects.ignore_replacements
                && repo.objects.store_ref().replacements().next().is_some());
        fill_tip_times_best_effort(
            &repo,
            &self.tip_time_cache,
            &mut branches,
            replaced,
            cancellation,
        );
        measure_unpushed_best_effort(
            &repo,
            &self.unpushed_cache,
            &mut branches,
            git_history,
            cancellation,
        );
        Ok(branches)
    }

    fn list_branches_unmeasured(&self, cancellation: &CancellationToken) -> Result<Vec<Branch>> {
        let has_branch_tracking = self.branch_tracking_config_present()?;
        if has_branch_tracking {
            // Upstream tracking is config-driven (`branch.*`) and can change while the backend
            // stays open, e.g. after `push -u`. Re-open only while those sections exist so branch
            // listing reflects config edits without paying the reopen cost for ref-only repos.
            let repo = self.reopen_repo()?;
            if crate::refs::requires_git_history(&repo, Some(cancellation))? {
                return self.list_branches_cli_with_tracking(cancellation);
            }
            return collect_local_branches(&repo, &self.divergence_cache, true, cancellation)
                .or_else(|gix| {
                    cancellation.check_cancelled()?;
                    self.list_branches_cli_with_tracking(cancellation)
                        .map_err(|cli| {
                            BranchFallbackError::List { gix, cli }.into_error(&self.spec.workdir)
                        })
                });
        }

        let repo = self.repo();
        if let Some(branches) = try_collect_loose_local_branches_fast(&repo)? {
            return Ok(branches);
        }
        collect_local_branches(&repo, &self.divergence_cache, false, cancellation)
    }

    fn current_branch_gix(&self) -> Result<String> {
        let repo = self.repo();
        Ok(match crate::refs::head_name(&repo)? {
            Some(referent) => referent.shorten().to_str_lossy().into_owned(),
            None => "HEAD".to_string(),
        })
    }

    fn current_branch_cli(&self) -> Result<String> {
        let mut symbolic = self.git_workdir_cmd();
        symbolic
            .arg("symbolic-ref")
            .arg("--quiet")
            .arg("--short")
            .arg("HEAD");
        let symbolic_label = "git symbolic-ref --short HEAD";
        let symbolic_output = run_git_raw_output(symbolic, symbolic_label)?;

        if symbolic_output.status.success() {
            let branch = bytes_to_text_preserving_utf8(&symbolic_output.stdout)
                .trim()
                .to_string();
            if !branch.is_empty() {
                return Ok(branch);
            }
        }

        let mut verify = self.git_workdir_cmd();
        verify.arg("rev-parse").arg("--verify").arg("HEAD");
        let verify_label = "git rev-parse --verify HEAD";
        let verify_output = run_git_raw_output(verify, verify_label)?;
        if verify_output.status.success() {
            return Ok("HEAD".to_string());
        }

        let symbolic_reason = probe_failure_reason(symbolic_label, &symbolic_output);
        let verify_reason = probe_failure_reason(verify_label, &verify_output);
        Err(Error::new(ErrorKind::Backend(format!(
            "{symbolic_reason}; {verify_reason}"
        ))))
    }

    fn list_branches_cli_with_tracking(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Vec<Branch>> {
        let mut cmd = self.git_workdir_cmd();
        // `%(upstream:track)` contains words such as "ahead", "behind", and
        // "gone". Keep this machine-parsed command independent of the user's
        // Git locale.
        cmd.env("LC_ALL", "C");
        cmd.arg("for-each-ref")
            .arg("--format=%(refname:lstrip=2)\t%(objectname)\t%(upstream:lstrip=2)\t%(upstream:track)\t%(upstream:remotename)\t%(upstream:remoteref)")
            .arg("refs/heads");
        let output = run_git_capture(
            cmd,
            "git for-each-ref --format=%(refname:lstrip=2)\\t%(objectname)\\t%(upstream:lstrip=2)\\t%(upstream:track)\\t%(upstream:remotename)\\t%(upstream:remoteref) refs/heads",
        )?;
        let mut branches = parse_local_branches_for_each_ref(&output)?;
        let repo = self.reopen_repo()?;
        let refs = crate::refs::view_cancellable(&repo, cancellation)?;
        let mut tracking = Tracking::new(&repo, &self.divergence_cache, cancellation);
        for branch in &mut branches {
            cancellation.check_cancelled()?;
            let ref_name = format!("refs/heads/{}", branch.name);
            let Some(branch_ref) = refs.find(ref_name.as_str()).map_err(|e| {
                Error::new(ErrorKind::Backend(format!("gix try_find_reference: {e}")))
                    .with_source(e)
            })?
            else {
                continue;
            };
            tracking.complete(&refs, &branch_ref, branch, true)?;
        }
        Ok(branches)
    }

    pub(super) fn list_ref_metadata_impl(
        &self,
    ) -> Result<std::sync::Arc<FxHashMap<String, RefMetadata>>> {
        let repo = self.repo_with_current_config()?;
        let fingerprint = ref_namespace_fingerprint(&repo)?;
        if let Some(hit) = self
            .ref_metadata_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .filter(|(cached, _)| *cached == fingerprint)
        {
            return Ok(std::sync::Arc::clone(&hit.1));
        }
        let metadata =
            std::sync::Arc::new(self.list_ref_metadata_uncached()?.into_iter().collect());
        *self
            .ref_metadata_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some((fingerprint, std::sync::Arc::clone(&metadata)));
        Ok(metadata)
    }

    fn list_ref_metadata_uncached(&self) -> Result<Vec<(String, RefMetadata)>> {
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("for-each-ref")
            .arg(
                "--format=%(refname:lstrip=2)%00%(authorname)%00%(committerdate:unix)%00%(contents:subject)",
            )
            .arg("refs/heads")
            .arg("refs/remotes");
        let output = run_git_capture(
            cmd,
            "git for-each-ref --format=%(refname:lstrip=2)%00%(authorname)%00%(committerdate:unix)%00%(contents:subject) refs/heads refs/remotes",
        )?;
        Ok(parse_ref_metadata_for_each_ref(&output))
    }
}

/// Hashes a reference's identity: its name and raw target, plus the object a
/// symbolic chain ends at. Ref lookups only, no object lookups. The resolved
/// id matters because the chain may end in a namespace the caller skips (a
/// tag, say): moving that ref changes what this one resolves to.
pub(super) fn hash_reference_identity(
    hasher: &mut rustc_hash::FxHasher,
    reference: &mut crate::refs::Reference<'_>,
) {
    use gix::bstr::ByteSlice as _;
    use std::hash::Hash as _;
    reference.name().as_bstr().as_bytes().hash(hasher);
    match reference.target() {
        gix::refs::TargetRef::Object(id) => id.as_bytes().hash(hasher),
        gix::refs::TargetRef::Symbolic(name) => {
            name.as_bstr().as_bytes().hash(hasher);
            let resolved = reference.follow_to_object().ok().map(|id| id.detach());
            resolved.hash(hasher);
        }
    }
}

/// A replacement changes the displayed commit without moving the branch.
fn ref_namespace_fingerprint(repo: &gix::Repository) -> Result<u64> {
    use std::hash::Hasher as _;
    let refs = crate::refs::view(repo).map_err(|e| {
        Error::new(ErrorKind::Backend(format!("gix references: {e}"))).with_source(e)
    })?;
    let mut hasher = rustc_hash::FxHasher::default();
    let prefix = crate::refs::replacement_prefix(repo);
    if repo.config_snapshot().boolean("core.useReplaceRefs") != Some(false) {
        for reference in refs.prefixed(&prefix)? {
            hash_reference_identity(&mut hasher, &mut reference?);
        }
    }
    for iter in [
        refs.local_branches().map_err(|e| {
            Error::new(ErrorKind::Backend(format!("gix local_branches: {e}"))).with_source(e)
        })?,
        refs.remote_branches().map_err(|e| {
            Error::new(ErrorKind::Backend(format!("gix remote_branches: {e}"))).with_source(e)
        })?,
    ] {
        for reference in iter {
            let mut reference = reference.map_err(|e| {
                Error::new(ErrorKind::Backend(format!("gix ref iter: {e}"))).with_source(e)
            })?;
            hash_reference_identity(&mut hasher, &mut reference);
        }
    }
    Ok(hasher.finish())
}

fn collect_local_branches(
    repo: &gix::Repository,
    divergence_cache: &DivergenceCache,
    has_branch_tracking: bool,
    cancellation: &CancellationToken,
) -> Result<Vec<Branch>> {
    let mut tracking = Tracking::new(repo, divergence_cache, cancellation);
    let refs = crate::refs::view_cancellable(repo, cancellation).map_err(|e| {
        Error::new(ErrorKind::Backend(format!("gix references: {e}"))).with_source(e)
    })?;
    let iter = refs.local_branches().map_err(|e| {
        Error::new(ErrorKind::Backend(format!("gix local_branches: {e}"))).with_source(e)
    })?;

    let (branch_count_lower_bound, _) = iter.size_hint();
    let mut branches = Vec::with_capacity(branch_count_lower_bound);
    let mut target_ids = FxHashMap::default();
    let mut last_target = None;
    for reference in iter {
        let mut reference = reference.map_err(|e| {
            Error::new(ErrorKind::Backend(format!("gix ref iter: {e}"))).with_source(e)
        })?;
        let target_id = branch_target_id(&mut reference)?;
        let name = local_branch_name(reference.name());
        let target = cached_commit_id(&mut target_ids, &mut last_target, target_id);

        let mut branch = Branch {
            name,
            target,
            upstream: None,
            divergence: None,
            publication: BranchPublication::NotMeasured,
            committed_at: None,
        };
        if has_branch_tracking {
            cancellation.check_cancelled()?;
            tracking.complete(&refs, &reference, &mut branch, false)?;
        }
        branches.push(branch);
    }
    Ok(branches)
}

/// Parses `%(refname:lstrip=2)%00%(authorname)%00%(committerdate:unix)%00%(contents:subject)`
/// records. Malformed lines are skipped rather than failing the call: this data
/// is decorative, and losing one row is better than losing the whole picker.
fn parse_ref_metadata_for_each_ref(output: &str) -> Vec<(String, RefMetadata)> {
    let mut entries = Vec::with_capacity(memchr::memchr_iter(b'\n', output.as_bytes()).count());

    for line in output.lines() {
        if line.is_empty() {
            continue;
        }

        // `splitn` so a stray NUL inside the subject cannot shift the fields.
        let mut fields = line.splitn(4, '\0');
        let name = fields.next().unwrap_or_default();
        let author = fields.next().unwrap_or_default();
        let committed_at = fields.next().unwrap_or_default();
        let summary = fields.next().unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let Ok(committed_at) = committed_at.trim().parse::<i64>() else {
            continue;
        };

        entries.push((
            name.to_owned(),
            RefMetadata {
                author: author.to_owned(),
                committed_at,
                summary: summary.to_owned(),
            },
        ));
    }

    entries
}

fn parse_local_branches_for_each_ref(output: &str) -> Result<Vec<Branch>> {
    let mut branches = Vec::new();
    let mut target_ids = FxHashMap::default();
    let mut last_target = None;

    for (line_ix, line) in output.lines().enumerate() {
        if line.is_empty() {
            continue;
        }

        let mut fields = line.split('\t');
        let name = fields.next().unwrap_or_default();
        let target_hex = fields.next().unwrap_or_default();
        let upstream_short = fields.next().unwrap_or_default();
        let upstream_track = fields.next().unwrap_or_default();
        let upstream_remote = fields.next().unwrap_or_default();
        let upstream_remote_ref = fields.next().unwrap_or_default();
        if fields.next().is_some() || name.is_empty() || target_hex.is_empty() {
            return Err(Error::new(ErrorKind::Backend(format!(
                "git for-each-ref branches line {} malformed: {line}",
                line_ix + 1
            ))));
        }

        let target_id = gix::ObjectId::from_hex(target_hex.as_bytes()).map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "git for-each-ref branch target {} invalid: {e}",
                target_hex
            )))
        })?;
        // Git keeps branch.<name>.remote/merge after fetch --prune removes the
        // corresponding remote-tracking ref and reports that configuration as
        // `[gone]`.  The domain model's upstream is operational: callers use
        // `Some` to decide whether Pull and Push can target a real tracking
        // branch.  Do not expose a configured-but-missing ref as live.
        let upstream_gone = matches!(upstream_track.trim(), "[gone]" | "gone");
        let upstream = (!upstream_gone && !upstream_short.trim().is_empty())
            .then(|| parse_upstream_identity(upstream_remote, upstream_remote_ref))
            .flatten();
        let divergence = upstream.as_ref().and_then(|_| {
            if upstream_track.trim().is_empty() {
                Some(UpstreamDivergence {
                    ahead: 0,
                    behind: 0,
                })
            } else {
                parse_upstream_track_divergence(upstream_track)
            }
        });

        branches.push(Branch {
            name: name.to_string(),
            target: cached_commit_id(&mut target_ids, &mut last_target, target_id),
            upstream,
            divergence,
            publication: BranchPublication::NotMeasured,
            committed_at: None,
        });
    }

    Ok(branches)
}

fn probe_failure_reason(label: &str, output: &GitOutput) -> String {
    if output.status.success() {
        return format!("{label} returned empty stdout");
    }
    let detail = String::from_utf8_lossy(&output.stderr);
    let detail = detail.trim();
    if detail.is_empty() {
        format!("{label} failed")
    } else {
        format!("{label} failed: {detail}")
    }
}

fn parse_upstream_identity(remote: &str, remote_ref: &str) -> Option<Upstream> {
    let remote = remote.trim();
    let branch = remote_ref.trim().strip_prefix("refs/heads/")?;
    if remote.is_empty() || branch.is_empty() {
        return None;
    }
    Some(Upstream {
        remote: remote.to_string(),
        branch: branch.to_string(),
    })
}

fn repo_has_branch_tracking_config(repo: &gix::Repository) -> bool {
    repo.config_snapshot()
        .plumbing()
        .sections_by_name("branch")
        .is_some_and(|mut sections| sections.next().is_some())
}

fn local_branch_name(name: &gix::refs::FullNameRef) -> String {
    name.as_bstr()
        .strip_prefix(LOCAL_BRANCH_PREFIX)
        .unwrap_or_else(|| name.as_bstr())
        .to_str_lossy()
        .into_owned()
}

fn branch_target_id(reference: &mut crate::refs::Reference<'_>) -> Result<gix::ObjectId> {
    if let Some(id) = reference.try_id() {
        return Ok(id.detach());
    }
    reference
        .peel_to_id()
        .map(|id| id.detach())
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix peel branch: {e}"))))
}

fn parse_upstream_track_divergence(raw: &str) -> Option<UpstreamDivergence> {
    let raw = raw.trim();
    if raw.is_empty() || raw == "[gone]" || raw == "gone" {
        return None;
    }

    let inner = raw
        .strip_prefix('[')
        .and_then(|raw| raw.strip_suffix(']'))
        .unwrap_or(raw);

    let mut ahead = 0usize;
    let mut behind = 0usize;
    let mut saw_count = false;
    for component in inner
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        if let Some(value) = component.strip_prefix("ahead ") {
            ahead = value.parse().ok()?;
            saw_count = true;
            continue;
        }
        if let Some(value) = component.strip_prefix("behind ") {
            behind = value.parse().ok()?;
            saw_count = true;
            continue;
        }
        return None;
    }

    saw_count.then_some(UpstreamDivergence { ahead, behind })
}

impl GixRepo {
    pub(super) fn ref_divergence_impl(
        &self,
        left: &CommitId,
        right: &CommitId,
        cancellation: &CancellationToken,
    ) -> Result<UpstreamDivergence> {
        cancellation.check_cancelled()?;
        let repo = self.repo_with_current_replacements()?;
        let oid = |id: &CommitId| {
            super::object_id_from_commit_id(id, repo.object_hash()).ok_or_else(|| {
                Error::new(ErrorKind::Backend(format!("not a full commit id: {id}")))
            })
        };
        let divergence = Batch::new(&repo, &self.divergence_cache, Some(cancellation))
            .between(oid(left)?, oid(right)?)?;
        cancellation.check_cancelled()?;
        Ok(divergence)
    }
}

/// Each branch's tip commit date, read once per tip commit. Decoration only:
/// a tip whose commit cannot be read keeps `None`.
fn fill_tip_times_best_effort(
    repo: &gix::Repository,
    cache: &TipTimeCache,
    branches: &mut [Branch],
    replaced: bool,
    cancellation: &CancellationToken,
) {
    // Taken out so the reads run unlocked; a listing racing this one reads
    // its tips again, which is harmless.
    let known = std::mem::take(
        &mut *cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    );
    let mut current = FxHashMap::with_capacity_and_hasher(branches.len(), Default::default());
    for branch in branches.iter_mut() {
        let Some(tip) = object_id_from_commit_id(&branch.target, repo.object_hash()) else {
            continue;
        };
        let tip = if replaced {
            let Ok(id) = crate::refs::resolve_replacement(repo, tip, cancellation) else {
                continue;
            };
            id
        } else {
            tip
        };
        let seconds = known
            .get(&tip)
            .copied()
            .or_else(|| Some(repo.find_commit(tip).ok()?.time().ok()?.seconds));
        if let Some(seconds) = seconds {
            current.insert(tip, seconds);
            branch.committed_at = Some(seconds);
        }
    }
    *cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = current;
}

/// Commits on no remote branch for some branch tips, and what they were
/// counted against: counts stay right only while both are unchanged.
pub(super) struct UnpushedCounts {
    remote_fingerprint: u64,
    shallow: ShallowSnapshot,
    by_tip: FxHashMap<gix::ObjectId, usize>,
}

/// Counts the commits on no remote branch for each branch with no upstream.
/// Decoration only: a branch whose walk fails, and every branch when the
/// remote refs cannot be read, stays [`BranchPublication::NotMeasured`].
fn measure_unpushed_best_effort(
    repo: &gix::Repository,
    cache: &UnpushedCache,
    branches: &mut [Branch],
    git_history: bool,
    cancellation: &CancellationToken,
) {
    let unmeasured = |branch: &Branch| {
        branch.upstream.is_none() && branch.publication == BranchPublication::NotMeasured
    };
    if !branches.iter().any(unmeasured) {
        return;
    }
    let Ok(remote_tips) = remote_branch_tips(repo) else {
        return;
    };
    if remote_tips.is_empty() {
        return;
    }
    let Ok(shallow) = super::log::shallow_snapshot(repo) else {
        return;
    };
    let remote_fingerprint = {
        use std::hash::{Hash as _, Hasher as _};
        let mut hasher = rustc_hash::FxHasher::default();
        remote_tips.hash(&mut hasher);
        if !repo.objects.ignore_replacements {
            for entry in repo.objects.store_ref().replacements() {
                entry.hash(&mut hasher);
            }
        }
        hasher.finish()
    };
    let tip_of = |branch: &Branch| object_id_from_commit_id(&branch.target, repo.object_hash());
    let mut tips: Vec<_> = branches
        .iter()
        .filter(|branch| unmeasured(branch))
        .filter_map(tip_of)
        .collect();
    tips.sort_unstable();
    tips.dedup();

    // Counts made against these remote tips, taken out so the walk runs
    // unlocked; a listing racing this one counts again, which is harmless.
    let previous = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take();
    let mut by_tip: FxHashMap<gix::ObjectId, usize> = previous
        .filter(|old| {
            !git_history && old.remote_fingerprint == remote_fingerprint && old.shallow == shallow
        })
        .map(|old| {
            tips.iter()
                .filter_map(|tip| Some((*tip, *old.by_tip.get(tip)?)))
                .collect()
        })
        .unwrap_or_default();
    let missing: Vec<_> = tips
        .iter()
        .filter(|tip| !by_tip.contains_key(*tip))
        .copied()
        .collect();
    if !missing.is_empty()
        && let Ok(counts) = count_unpushed(repo, &missing, &remote_tips, git_history, cancellation)
    {
        by_tip.extend(counts);
    }
    for branch in branches.iter_mut().filter(|branch| unmeasured(branch)) {
        if let Some(&commits) = tip_of(branch).and_then(|tip| by_tip.get(&tip)) {
            branch.publication = BranchPublication::Unpushed { commits };
        }
    }
    // Neither legacy grafts nor reftable replacements are in the store key.
    if git_history {
        return;
    }
    *cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(UnpushedCounts {
        remote_fingerprint,
        shallow,
        by_tip,
    });
}

/// Commits on no remote branch for each of `tips`. One walk collects every
/// such commit, hidden behind all remote tips once, then each tip counts what
/// it reaches among them in memory. Past [`DIVERGENCE_COUNT_CAP`] such commits
/// the counts would be partial, so that is an error.
fn count_unpushed(
    repo: &gix::Repository,
    tips: &[gix::ObjectId],
    remote_tips: &[gix::ObjectId],
    git_history: bool,
    cancellation: &CancellationToken,
) -> Result<FxHashMap<gix::ObjectId, usize>> {
    if git_history {
        let root = repo.workdir().unwrap_or_else(|| repo.git_dir());
        let count = |tips: &[&str]| super::divergence::git_count(root, tips, true, cancellation);
        let mut counts = FxHashMap::default();
        if let Some(remote) = count(&[])? {
            for &tip in tips {
                if let Some(n) = count(&[&tip.to_string()])?.and_then(|n| n.checked_sub(remote))
                    && n < DIVERGENCE_COUNT_CAP
                {
                    counts.insert(tip, n);
                }
            }
        }
        return Ok(counts);
    }
    let unpushed = super::divergence::unpushed_parents(repo, tips, remote_tips, cancellation)?;
    let mut seen = rustc_hash::FxHashSet::default();
    let mut pending = Vec::new();
    tips.iter()
        .map(|&tip| {
            cancellation.check_cancelled()?;
            seen.clear();
            pending.clear();
            pending.push(tip);
            while let Some(id) = pending.pop() {
                let Some(parents) = unpushed.get(&id) else {
                    continue;
                };
                if seen.insert(id) {
                    pending.extend(parents.iter().copied());
                }
            }
            Ok((tip, seen.len()))
        })
        .collect()
}

/// Every remote branch's commit, sorted and deduplicated.
fn remote_branch_tips(repo: &gix::Repository) -> Result<Vec<gix::ObjectId>> {
    let refs = crate::refs::view(repo)?;
    let iter = refs.remote_branches().map_err(|e| {
        Error::new(ErrorKind::Backend(format!("gix remote_branches: {e}"))).with_source(e)
    })?;
    let mut tips = Vec::new();
    for reference in iter {
        let mut reference = reference.map_err(|e| {
            Error::new(ErrorKind::Backend(format!("gix ref iter: {e}"))).with_source(e)
        })?;
        tips.push(branch_target_id(&mut reference)?);
    }
    tips.sort_unstable();
    tips.dedup();
    Ok(tips)
}

/// Reuse both the resolved destination and the revision graph across branches
/// tracking the same remote ref. The scope ends with this single ref listing.
struct Tracking<'r> {
    batch: Batch<'r>,
    tips: FxHashMap<Upstream, Option<gix::ObjectId>>,
}

impl<'r> Tracking<'r> {
    fn new(
        repo: &'r gix::Repository,
        cache: &'r DivergenceCache,
        cancellation: &'r CancellationToken,
    ) -> Self {
        Self {
            batch: Batch::new(repo, cache, Some(cancellation)),
            tips: FxHashMap::default(),
        }
    }

    fn complete(
        &mut self,
        refs: &crate::refs::RefsView<'_>,
        reference: &crate::refs::Reference<'_>,
        branch: &mut Branch,
        cli: bool,
    ) -> Result<()> {
        let Some(configured) = configured_upstream_of(reference) else {
            branch.upstream = None;
            branch.divergence = None;
            return Ok(());
        };
        if branch.upstream.is_some() {
            branch.upstream = Some(configured);
            return Ok(());
        }
        let tip = if let Some(tip) = self.tips.get(&configured) {
            *tip
        } else {
            let tracking = tracking_refs_for_remote_branch(reference.repo, &configured)?;
            // Git can still report an existing upstream excluded by a
            // negative fetch spec. It also picks a destination for multiple
            // mappings. Defer the whole listing in either ambiguous case.
            if tracking.len() != 1 && !cli {
                return Err(Error::new(ErrorKind::Backend(
                    "no unique fetch destination for upstream".into(),
                )));
            }
            let tip = tracking_target(refs, &tracking)?;
            self.tips.insert(configured.clone(), tip);
            tip
        };
        if let Some(tip) = tip {
            branch.upstream = Some(configured);
            if let Some(local) =
                object_id_from_commit_id(&branch.target, reference.repo.object_hash())
            {
                let counts = self.batch.between(local, tip);
                branch.divergence = if cli { counts.ok() } else { Some(counts?) };
            }
        } else if configured_upstream_is_pending(reference) {
            branch.upstream = Some(configured);
        } else {
            branch.publication = BranchPublication::UpstreamGone(configured.into());
        }
        Ok(())
    }
}

fn upstream_divergence(
    repo: &gix::Repository,
    cache: &DivergenceCache,
    upstream: &Upstream,
    local_tip: gix::ObjectId,
    cancellation: Option<&CancellationToken>,
) -> Result<Option<UpstreamDivergence>> {
    let Some(tip) = branch_upstream_target(repo, upstream)? else {
        return Ok(None);
    };
    Batch::new(repo, cache, cancellation)
        .between(local_tip, tip)
        .map(Some)
}

fn branch_upstream_target(
    repo: &gix::Repository,
    upstream: &Upstream,
) -> Result<Option<gix::ObjectId>> {
    let tracking_refs = tracking_refs_for_remote_branch(repo, upstream)?;
    tracking_target(&crate::refs::view(repo)?, &tracking_refs)
}

fn tracking_target(
    refs: &crate::refs::RefsView<'_>,
    tracking_refs: &[String],
) -> Result<Option<gix::ObjectId>> {
    let [tracking_ref_name] = tracking_refs else {
        return Ok(None);
    };

    let Some(mut tracking_ref) = refs.find(tracking_ref_name.as_str()).map_err(|e| {
        Error::new(ErrorKind::Backend(format!("gix try_find_reference: {e}"))).with_source(e)
    })?
    else {
        return Ok(None);
    };

    let upstream_tip = match tracking_ref.try_id() {
        Some(id) => id.detach(),
        None => match tracking_ref.peel_to_id() {
            Ok(id) => id.detach(),
            Err(_) => return Ok(None),
        },
    };

    Ok(Some(upstream_tip))
}

#[cfg(test)]
mod tests {
    use super::{
        BranchFallbackError, LOCAL_BRANCH_PREFIX, cached_commit_id, local_branch_name,
        parse_local_branches_for_each_ref, parse_ref_metadata_for_each_ref,
        parse_upstream_identity, parse_upstream_track_divergence,
    };
    use gitcomet_core::domain::UpstreamDivergence;
    use gitcomet_core::error::{Error, ErrorKind};
    use rustc_hash::FxHashMap;
    use std::error::Error as _;
    use std::path::Path;
    use std::sync::Arc;

    #[test]
    fn branch_fallback_failure_keeps_both_causes_and_attempt_order() {
        let gix = Error::new(ErrorKind::Backend("reference read failed".into()))
            .with_source(std::io::Error::from_raw_os_error(5));
        let cli = Error::new(ErrorKind::Backend("Git launch failed".into()))
            .with_source(std::io::Error::from_raw_os_error(13));
        for (cause, message, first_code) in [
            (
                BranchFallbackError::Current {
                    gix: gix.clone(),
                    cli: cli.clone(),
                },
                "current branch: gix path failed (reference read failed); cli fallback failed (Git launch failed)",
                5,
            ),
            (
                BranchFallbackError::List { cli, gix },
                "list branches: gix path failed (reference read failed); git fallback failed (Git launch failed)",
                5,
            ),
        ] {
            let workdir = Path::new("branch-workdir");
            let error = cause.into_error(workdir);
            assert!(matches!(error.kind(), ErrorKind::Backend(actual) if actual == message));
            assert_eq!(error.context().unwrap().path(), Some(workdir));
            let cause = error
                .source()
                .unwrap()
                .downcast_ref::<BranchFallbackError>()
                .unwrap();
            let (BranchFallbackError::Current { gix, cli }
            | BranchFallbackError::List { cli, gix }) = cause;
            for (error, expected) in [(gix, 5), (cli, 13)] {
                assert_eq!(
                    error
                        .source()
                        .unwrap()
                        .downcast_ref::<std::io::Error>()
                        .unwrap()
                        .raw_os_error(),
                    Some(expected)
                );
            }
            assert_eq!(
                cause
                    .source()
                    .unwrap()
                    .source()
                    .unwrap()
                    .downcast_ref::<std::io::Error>()
                    .unwrap()
                    .raw_os_error(),
                Some(first_code)
            );
        }
    }

    #[test]
    fn parse_upstream_identity_requires_an_exact_remote_and_head_ref() {
        assert!(parse_upstream_identity("", "refs/heads/main").is_none());
        assert!(parse_upstream_identity("origin", "").is_none());
        assert!(parse_upstream_identity("origin", "refs/tags/v1").is_none());
        assert_eq!(
            parse_upstream_identity("origin", "refs/heads/main")
                .map(|upstream| (upstream.remote, upstream.branch)),
            Some(("origin".to_string(), "main".to_string()))
        );
    }

    #[test]
    fn parse_upstream_identity_preserves_slashes_on_both_sides() {
        assert_eq!(
            parse_upstream_identity("forks/alice", "refs/heads/feature/topic")
                .map(|upstream| (upstream.remote, upstream.branch)),
            Some(("forks/alice".to_string(), "feature/topic".to_string()))
        );
    }

    #[test]
    fn cached_commit_id_reuses_existing_arc_for_same_object_id() {
        let oid = gix::ObjectId::from_hex(b"0123456789abcdef0123456789abcdef01234567")
            .expect("valid object id");
        let mut cache = FxHashMap::default();
        let mut last_target = None;

        let first = cached_commit_id(&mut cache, &mut last_target, oid);
        let second = cached_commit_id(&mut cache, &mut last_target, oid);

        assert_eq!(first, second);
        assert!(Arc::ptr_eq(&first.0, &second.0));
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn local_branch_name_strips_heads_prefix() {
        let full_name = gix::refs::FullName::try_from(format!(
            "{}feature/topic",
            std::str::from_utf8(LOCAL_BRANCH_PREFIX).expect("utf8 prefix")
        ))
        .expect("valid ref name");

        assert_eq!(local_branch_name(full_name.as_ref()), "feature/topic");
    }

    #[test]
    fn parse_upstream_track_divergence_supports_ahead_and_behind_counts() {
        assert_eq!(
            parse_upstream_track_divergence("[ahead 3, behind 2]"),
            Some(UpstreamDivergence {
                ahead: 3,
                behind: 2,
            })
        );
        assert_eq!(
            parse_upstream_track_divergence("[ahead 4]"),
            Some(UpstreamDivergence {
                ahead: 4,
                behind: 0,
            })
        );
        assert_eq!(
            parse_upstream_track_divergence("[behind 5]"),
            Some(UpstreamDivergence {
                ahead: 0,
                behind: 5,
            })
        );
        assert_eq!(parse_upstream_track_divergence("[gone]"), None);
        assert_eq!(parse_upstream_track_divergence(""), None);
    }

    #[test]
    fn parse_ref_metadata_for_each_ref_parses_local_and_remote_refs() {
        let entries = parse_ref_metadata_for_each_ref(
            "main\x00Sampo Kivistö\x001754870400\x00improve font loading\norigin/main\x00Roope Airinen\x001754784000\x00made divs draggable\n",
        );

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].0, "main");
        assert_eq!(entries[0].1.author, "Sampo Kivistö");
        assert_eq!(entries[0].1.committed_at, 1_754_870_400);
        assert_eq!(entries[0].1.summary, "improve font loading");
        assert_eq!(entries[1].0, "origin/main");
        assert_eq!(entries[1].1.author, "Roope Airinen");
    }

    #[test]
    fn parse_ref_metadata_for_each_ref_keeps_nul_bytes_inside_the_subject() {
        // `splitn(4, ..)` means a stray NUL in the subject cannot shift fields.
        let entries =
            parse_ref_metadata_for_each_ref("main\x00Sampo\x001754870400\x00odd\x00subject\n");

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].1.summary, "odd\x00subject");
    }

    #[test]
    fn parse_ref_metadata_for_each_ref_skips_malformed_rows_without_failing() {
        let entries = parse_ref_metadata_for_each_ref(
            "\x00Sampo\x001754870400\x00no name\nmain\x00Sampo\x00not-a-timestamp\x00bad date\ntruncated\nkept\x00Sampo\x001754870400\x00fine\n",
        );

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, "kept");
    }

    #[test]
    fn parse_ref_metadata_for_each_ref_allows_empty_author_and_subject() {
        let entries = parse_ref_metadata_for_each_ref("main\x00\x001754870400\x00\n");

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].1.author, "");
        assert_eq!(entries[0].1.summary, "");
    }

    #[test]
    fn parse_local_branches_for_each_ref_parses_upstream_metadata() {
        let branches = parse_local_branches_for_each_ref(
            "feature\t0123456789abcdef0123456789abcdef01234567\torigin/feature\t[ahead 1, behind 2]\torigin\trefs/heads/feature\nmain\t89abcdef0123456789abcdef0123456789abcdef\t\t\t\t\n",
        )
        .expect("parse branch output");

        assert_eq!(branches.len(), 2);
        assert_eq!(branches[0].name, "feature");
        assert_eq!(
            branches[0]
                .upstream
                .as_ref()
                .map(|upstream| (upstream.remote.as_str(), upstream.branch.as_str(),)),
            Some(("origin", "feature"))
        );
        assert_eq!(
            branches[0].divergence,
            Some(UpstreamDivergence {
                ahead: 1,
                behind: 2,
            })
        );
        assert_eq!(branches[1].name, "main");
        assert_eq!(branches[1].upstream, None);
        assert_eq!(branches[1].divergence, None);
    }

    #[test]
    fn parse_local_branches_for_each_ref_treats_empty_track_as_in_sync() {
        let branches = parse_local_branches_for_each_ref(
            "main\t0123456789abcdef0123456789abcdef01234567\torigin/main\t\torigin\trefs/heads/main\n",
        )
        .expect("parse branch output");

        assert_eq!(
            branches[0].divergence,
            Some(UpstreamDivergence {
                ahead: 0,
                behind: 0,
            })
        );
    }

    #[test]
    fn parse_local_branches_for_each_ref_treats_gone_upstream_as_untracked() {
        let branches = parse_local_branches_for_each_ref(
            "feature\t0123456789abcdef0123456789abcdef01234567\torigin/feature\t[gone]\torigin\trefs/heads/feature\n",
        )
        .expect("parse branch output");

        assert_eq!(branches[0].upstream, None);
        assert_eq!(branches[0].divergence, None);
    }
}
