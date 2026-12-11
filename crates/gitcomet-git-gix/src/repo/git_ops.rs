use super::remotes::{
    configured_upstream_for, configured_upstream_is_pending, configured_upstream_of,
    tracking_refs_for_remote_branch,
};
use super::{
    BranchTrackingConfigCacheEntry, DIVERGENCE_CACHE_LIMIT, DivergenceCache, GixRepo,
    ShallowSnapshot, TipTimeCache, UnpushedCache, object_id_from_commit_id, repo_file_stamp,
    with_object_cache,
};
use crate::refs::files::{cached_commit_id, try_collect_loose_local_branches_fast};
use crate::util::GitOutput;
use crate::util::{bytes_to_text_preserving_utf8, run_git_capture, run_git_raw_output};
use gitcomet_core::domain::{
    Branch, BranchPublication, CommitId, HeadTracking, RefMetadata, Upstream, UpstreamDivergence,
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
                "list branches: git fallback failed ({cli}); gix fallback failed ({gix})"
            ),
        }
    }
}

impl std::error::Error for BranchFallbackError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(match self {
            Self::Current { gix, .. } => gix,
            Self::List { cli, .. } => cli,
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

    let (_upstream, divergence) =
        branch_upstream_and_divergence(repo, cache, &branch_ref, local_tip, cancellation)?;
    Ok(divergence)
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
            Ok(id) => {
                let (_, divergence) = branch_upstream_and_divergence(
                    repo,
                    cache,
                    &branch_ref,
                    id.detach(),
                    Some(cancellation),
                )?;
                divergence
            }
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

    pub(super) fn list_branches_impl(&self) -> Result<Vec<Branch>> {
        let mut branches = self.list_branches_unmeasured()?;
        let repo = self.repo();
        fill_tip_times_best_effort(&repo, &self.tip_time_cache, &mut branches);
        measure_unpushed_best_effort(&repo, &self.unpushed_cache, &mut branches);
        Ok(branches)
    }

    fn list_branches_unmeasured(&self) -> Result<Vec<Branch>> {
        let has_branch_tracking = self.branch_tracking_config_present()?;
        if has_branch_tracking {
            // Upstream tracking is config-driven (`branch.*`) and can change while the backend
            // stays open, e.g. after `push -u`. Re-open only while those sections exist so branch
            // listing reflects config edits without paying the reopen cost for ref-only repos.
            return match self.list_branches_cli_with_tracking() {
                Ok(branches) => Ok(branches),
                Err(cli_err) => {
                    let repo = self.reopen_repo()?;
                    collect_local_branches(&repo, &self.divergence_cache, true).map_err(|gix_err| {
                        BranchFallbackError::List {
                            cli: cli_err,
                            gix: gix_err,
                        }
                        .into_error(&self.spec.workdir)
                    })
                }
            };
        }

        let repo = self.repo();
        if let Some(branches) = try_collect_loose_local_branches_fast(&repo)? {
            return Ok(branches);
        }
        collect_local_branches(&repo, &self.divergence_cache, false)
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

    fn list_branches_cli_with_tracking(&self) -> Result<Vec<Branch>> {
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
        let refs = crate::refs::view(&repo)?;
        for branch in &mut branches {
            let ref_name = format!("refs/heads/{}", branch.name);
            let Some(branch_ref) = refs.find(ref_name.as_str()).map_err(|e| {
                Error::new(ErrorKind::Backend(format!("gix try_find_reference: {e}")))
                    .with_source(e)
            })?
            else {
                continue;
            };
            let configured = configured_upstream_of(&branch_ref);
            let pending = configured.is_some() && configured_upstream_is_pending(&branch_ref);
            if branch.upstream.is_some() {
                branch.upstream = configured;
                if branch.upstream.is_none() {
                    branch.divergence = None;
                }
                continue;
            }

            if pending {
                branch.upstream = configured;
                branch.divergence = None;
                branch.publication = BranchPublication::NotMeasured;
                continue;
            }

            // If Git's formatted tracking fields cannot resolve a configured
            // target, the exact remote still gives us one authoritative
            // refspec to try. Recover liveness and divergence through it.
            if configured.is_some() {
                let Some(local_tip) = branch_ref.try_id().map(|id| id.detach()) else {
                    continue;
                };
                let (upstream, divergence) = branch_upstream_and_divergence_best_effort(
                    &repo,
                    &self.divergence_cache,
                    &branch_ref,
                    local_tip,
                )?;
                if upstream.is_some() {
                    branch.publication = BranchPublication::NotMeasured;
                }
                branch.upstream = upstream;
                branch.divergence = divergence;
            }
        }
        Ok(branches)
    }

    pub(super) fn list_ref_metadata_impl(
        &self,
    ) -> Result<std::sync::Arc<FxHashMap<String, RefMetadata>>> {
        // Metadata is a function of the refs and their (immutable) commits, so
        // the namespace fingerprint is an exact cache key.
        let repo = self.repo();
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

/// Fingerprint of every branch and remote-tracking ref (tags excluded, as
/// `for-each-ref refs/heads refs/remotes` excludes them).
fn ref_namespace_fingerprint(repo: &gix::Repository) -> Result<u64> {
    use std::hash::Hasher as _;
    let refs = crate::refs::view(repo).map_err(|e| {
        Error::new(ErrorKind::Backend(format!("gix references: {e}"))).with_source(e)
    })?;
    let mut hasher = rustc_hash::FxHasher::default();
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
) -> Result<Vec<Branch>> {
    let refs = crate::refs::view(repo).map_err(|e| {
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

        let (upstream, divergence) = if has_branch_tracking {
            branch_upstream_and_divergence_best_effort(
                repo,
                divergence_cache,
                &reference,
                target_id,
            )?
        } else {
            (None, None)
        };
        let upstream_gone = has_branch_tracking
            && upstream.is_none()
            && configured_upstream_of(&reference).is_some()
            && !configured_upstream_is_pending(&reference);

        branches.push(Branch {
            name,
            target,
            upstream,
            divergence,
            publication: if upstream_gone {
                BranchPublication::UpstreamGone
            } else {
                BranchPublication::NotMeasured
            },
            committed_at: None,
        });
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
            publication: if upstream_gone && !upstream_short.trim().is_empty() {
                BranchPublication::UpstreamGone
            } else {
                BranchPublication::NotMeasured
            },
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

/// Commits reachable from `tip` but not from `hidden_tip`, saturating at
/// [`DIVERGENCE_COUNT_CAP`]: past that the exact figure is not worth walking
/// the rest of an unrelated or enormous history for.
fn count_unique_commits(
    repo: &gix::Repository,
    tip: gix::ObjectId,
    hidden_tip: gix::ObjectId,
    cancellation: Option<&CancellationToken>,
) -> Result<usize> {
    let walk = repo
        .rev_walk([tip])
        .with_hidden([hidden_tip])
        .all()
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix rev_walk: {e}"))))?;

    let mut count = 0usize;
    for info in walk {
        if let Some(cancellation) = cancellation {
            cancellation.check_cancelled()?;
        }
        info.map_err(|e| Error::new(ErrorKind::Backend(format!("gix rev_walk item: {e}"))))?;
        count += 1;
        if count >= DIVERGENCE_COUNT_CAP {
            break;
        }
    }
    Ok(count)
}

const DIVERGENCE_COUNT_CAP: usize = 100_000;

impl GixRepo {
    pub(super) fn ref_divergence_impl(
        &self,
        left: &CommitId,
        right: &CommitId,
        cancellation: &CancellationToken,
    ) -> Result<UpstreamDivergence> {
        let repo = self.repo();
        let oid = |id: &CommitId| {
            super::object_id_from_commit_id(id, repo.object_hash()).ok_or_else(|| {
                Error::new(ErrorKind::Backend(format!("not a full commit id: {id}")))
            })
        };
        let divergence = divergence_between(
            &repo,
            &self.divergence_cache,
            oid(left)?,
            oid(right)?,
            Some(cancellation),
        )?;
        cancellation.check_cancelled()?;
        Ok(divergence)
    }
}

fn divergence_between(
    repo: &gix::Repository,
    cache: &DivergenceCache,
    local_tip: gix::ObjectId,
    upstream_tip: gix::ObjectId,
    cancellation: Option<&CancellationToken>,
) -> Result<UpstreamDivergence> {
    if local_tip == upstream_tip {
        return Ok(UpstreamDivergence::default());
    }
    let key = (local_tip, upstream_tip, super::log::shallow_snapshot(repo)?);
    if let Some(hit) = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
    {
        return Ok(*hit);
    }

    // Both walks visit the commits between the tips, so the second one reads
    // them out of the cache.
    let repo = with_object_cache(repo);
    let ahead = count_unique_commits(&repo, local_tip, upstream_tip, cancellation)?;
    let behind = count_unique_commits(&repo, upstream_tip, local_tip, cancellation)?;
    let divergence = UpstreamDivergence { ahead, behind };

    let mut cache = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if cache.len() >= DIVERGENCE_CACHE_LIMIT {
        cache.clear();
    }
    cache.insert(key, divergence);
    Ok(divergence)
}

/// Each branch's tip commit date, read once per tip commit. Decoration only:
/// a tip whose commit cannot be read keeps `None`.
fn fill_tip_times_best_effort(
    repo: &gix::Repository,
    cache: &TipTimeCache,
    branches: &mut [Branch],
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
        .filter(|old| old.remote_fingerprint == remote_fingerprint && old.shallow == shallow)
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
        && let Ok(counts) = count_unpushed(&with_object_cache(repo), &missing, &remote_tips)
    {
        by_tip.extend(counts);
    }
    for branch in branches.iter_mut().filter(|branch| unmeasured(branch)) {
        if let Some(&commits) = tip_of(branch).and_then(|tip| by_tip.get(&tip)) {
            branch.publication = BranchPublication::Unpushed { commits };
        }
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
) -> Result<FxHashMap<gix::ObjectId, usize>> {
    let walk = repo
        .rev_walk(tips.iter().copied())
        .with_hidden(remote_tips.iter().copied())
        .all()
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix rev_walk: {e}"))))?;
    let mut unpushed: FxHashMap<gix::ObjectId, gix::traverse::commit::ParentIds> =
        FxHashMap::default();
    for info in walk {
        let info =
            info.map_err(|e| Error::new(ErrorKind::Backend(format!("gix rev_walk item: {e}"))))?;
        unpushed.insert(info.id, info.parent_ids);
        if unpushed.len() >= DIVERGENCE_COUNT_CAP {
            return Err(Error::new(ErrorKind::Backend(format!(
                "more than {DIVERGENCE_COUNT_CAP} commits are on no remote branch"
            ))));
        }
    }

    let mut seen = rustc_hash::FxHashSet::default();
    let mut pending = Vec::new();
    Ok(tips
        .iter()
        .map(|&tip| {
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
            (tip, seen.len())
        })
        .collect())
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

fn branch_upstream_and_divergence(
    repo: &gix::Repository,
    cache: &DivergenceCache,
    branch_ref: &crate::refs::Reference<'_>,
    local_tip: gix::ObjectId,
    cancellation: Option<&CancellationToken>,
) -> Result<(Option<Upstream>, Option<UpstreamDivergence>)> {
    let Some((upstream, upstream_tip)) = branch_upstream_target(repo, branch_ref)? else {
        return Ok((None, None));
    };

    let divergence =
        divergence_between(repo, cache, local_tip, upstream_tip, cancellation).map(Some)?;

    Ok((Some(upstream), divergence))
}

fn branch_upstream_and_divergence_best_effort(
    repo: &gix::Repository,
    cache: &DivergenceCache,
    branch_ref: &crate::refs::Reference<'_>,
    local_tip: gix::ObjectId,
) -> Result<(Option<Upstream>, Option<UpstreamDivergence>)> {
    let Some((upstream, upstream_tip)) = branch_upstream_target(repo, branch_ref)? else {
        return Ok((None, None));
    };

    let divergence = divergence_between(repo, cache, local_tip, upstream_tip, None).ok();
    Ok((Some(upstream), divergence))
}

fn branch_upstream_target(
    repo: &gix::Repository,
    branch_ref: &crate::refs::Reference<'_>,
) -> Result<Option<(Upstream, gix::ObjectId)>> {
    let Some(upstream) = configured_upstream_of(branch_ref) else {
        return Ok(None);
    };
    let tracking_refs = tracking_refs_for_remote_branch(repo, &upstream)?;
    let [tracking_ref_name] = tracking_refs.as_slice() else {
        return Ok(None);
    };

    let Some(mut tracking_ref) =
        crate::refs::find(repo, tracking_ref_name.as_str()).map_err(|e| {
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

    Ok(Some((upstream, upstream_tip)))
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
                "list branches: git fallback failed (Git launch failed); gix fallback failed (reference read failed)",
                13,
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
