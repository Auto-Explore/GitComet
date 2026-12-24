use super::porcelain::edit_local_config_strict;
use super::{GixRepo, oid_to_arc_str};
use crate::util::{
    bytes_to_text_preserving_utf8, describe_path_list, run_git_with_output, validate_ref_like_arg,
};
use gitcomet_core::branch_cleanup::CleanupReason;
use gitcomet_core::domain::{Branch, CommitId, Remote, RemoteBranch, Upstream};
use gitcomet_core::error::{Error, ErrorKind, GitFailure, GitFailureId};
use gitcomet_core::remote_url::{RemoteUrlPolicy, validate_remote_url_with_policy};
use gitcomet_core::services::{
    CancellationToken, CommandOutput, MergeOptions, RemoteUrlKind, Result,
};
use gitcomet_core::tag_push::{PushDestinations, RemoteListing};
use gitcomet_core::text_utils::redact_url_userinfo;
use gix::bstr::ByteSlice as _;
use rustc_hash::{FxHashMap, FxHashSet};
use std::process::Command;
use std::str;

const PENDING_UPSTREAM_CONFIG_KEY: &str = "gitcometPendingUpstream";
const DELETED_UPSTREAM_CONFIG_KEY: &str = "gitcometDeletedUpstream";

/// Whether the remote has the branch an upstream names yet.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum UpstreamBranch {
    Published,
    FirstPush,
    /// A later push creates it.
    Pending,
}

/// Whether `branch.autoSetupRebase` asks an upstream on a remote to rebase.
/// Git applies it to every upstream it writes.
fn auto_setup_rebase(config: &gix::config::Snapshot<'_>) -> bool {
    config
        .string("branch.autoSetupRebase")
        .is_some_and(|value| matches!(&value[..], b"remote" | b"always"))
}

pub(super) fn write_branch_upstream_config(
    repo: &gix::Repository,
    branch: &str,
    upstream: &Upstream,
    upstream_branch: UpstreamBranch,
) -> Result<()> {
    let merge_ref = format!("refs/heads/{}", upstream.branch);
    let rebase = auto_setup_rebase(&repo.config_snapshot());
    edit_local_config_strict(repo, |config| {
        if upstream_branch == UpstreamBranch::FirstPush
            && ["remote", "merge"].iter().any(|key| {
                config
                    .raw_value_by("branch", Some(gix::bstr::BStr::new(branch)), key)
                    .is_ok()
            })
        {
            return Err(Error::new(ErrorKind::Backend(
                "The upstream changed during the push.".into(),
            )));
        }
        if let Ok(mut merges) =
            config.raw_values_mut_by("branch", Some(gix::bstr::BStr::new(branch)), "merge")
        {
            merges.delete_all();
        }
        if rebase
            && let Ok(mut rebases) =
                config.raw_values_mut_by("branch", Some(gix::bstr::BStr::new(branch)), "rebase")
        {
            rebases.delete_all();
        }

        let mut section = config
            .section_mut_or_create_new("branch", Some(gix::bstr::BStr::new(branch)))
            .map_err(|e| {
                Error::new(ErrorKind::Backend(format!(
                    "create local config section for branch {branch}: {e}"
                )))
            })?;
        section
            .set("remote", upstream.remote.as_str())
            .map_err(|e| {
                Error::new(ErrorKind::Backend(format!(
                    "set local config upstream remote for branch {branch}: {e}"
                )))
            })?;
        section.set("merge", merge_ref.as_str()).map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "set local config upstream merge ref for branch {branch}: {e}"
            )))
        })?;
        if rebase {
            section.set("rebase", "true").map_err(|e| {
                Error::new(ErrorKind::Backend(format!(
                    "set local config rebase for branch {branch}: {e}"
                )))
            })?;
        }
        while section.remove(PENDING_UPSTREAM_CONFIG_KEY).is_some() {}
        while section.remove(DELETED_UPSTREAM_CONFIG_KEY).is_some() {}
        if upstream_branch == UpstreamBranch::Pending {
            section
                .set(PENDING_UPSTREAM_CONFIG_KEY, "true")
                .map_err(|e| {
                    Error::new(ErrorKind::Backend(format!(
                        "mark new upstream for branch {branch}: {e}"
                    )))
                })?;
        }
        Ok(true)
    })
}

/// Uncoloured output for the diffstat a pull, merge or squash prints:
/// `color.ui` alone loses to a user's `color.diff=always`.
pub(super) const NO_COLOR_CONFIG: [&str; 4] = ["-c", "color.ui=false", "-c", "color.diff=false"];

struct FetchRemotes {
    names: Vec<String>,
    /// Fetch exactly `names` with --multiple instead of --all.
    explicit: bool,
}

pub(super) fn push_destinations(remote: &gix::Remote<'_>) -> PushDestinations {
    PushDestinations::from_urls(
        remote
            .urls(gix::remote::Direction::Push)
            .map(|url| url.to_bstring()),
    )
}

/// Display label for `git remote add`; the URL is masked because the label
/// ends up in the command log and error toasts, unlike the argv.
fn remote_add_label(name: &str, url: &str) -> String {
    format!("git remote add {name} {}", redact_url_userinfo(url))
}

fn remote_set_url_label(name: &str, url: &str, kind: RemoteUrlKind) -> String {
    let url = redact_url_userinfo(url);
    match kind {
        RemoteUrlKind::Fetch => format!("git remote set-url {name} {url}"),
        RemoteUrlKind::Push => format!("git remote set-url --push {name} {url}"),
    }
}

fn remote_default_branch(refs: &crate::refs::RefsView<'_>, remote: &str) -> Option<String> {
    let head = refs
        .find_exact(format!("refs/remotes/{remote}/HEAD"))
        .ok()
        .flatten()?;
    let gix::refs::Target::Symbolic(target) = head.target else {
        return None;
    };
    let prefix = format!("refs/remotes/{remote}/");
    let branch = target
        .as_bstr()
        .strip_prefix(prefix.as_bytes())
        .filter(|branch| !branch.is_empty())
        .and_then(|branch| str::from_utf8(branch).ok())?;
    refs.find_exact(target.as_bstr())
        .ok()??
        .target
        .try_id()
        .map(|_| branch.to_owned())
}

/// Forward-map an exact remote branch through that remote's fetch refspecs.
/// This deliberately does not inspect any other remote, even when another
/// remote maps to the same local tracking ref.
pub(super) fn tracking_refs_for_remote_branch(
    repo: &gix::Repository,
    upstream: &Upstream,
) -> Result<Vec<String>> {
    let remote = repo.find_remote(upstream.remote.as_str()).map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "gix find_remote {}: {e}",
            upstream.remote
        )))
    })?;
    let source_ref = format!("refs/heads/{}", upstream.branch);
    let matches = gix::refspec::MatchGroup::from_fetch_specs(
        remote
            .refspecs(gix::remote::Direction::Fetch)
            .iter()
            .map(|spec| spec.to_ref()),
    )
    .match_lhs(
        Some(gix::refspec::match_group::Item {
            full_ref_name: source_ref.as_bytes().as_bstr(),
            target: None,
            object: None,
        })
        .into_iter(),
    );

    let mut tracking_refs = matches
        .mappings
        .into_iter()
        .filter_map(|mapping| mapping.rhs)
        .map(|name| name.to_str_lossy().into_owned())
        .collect::<Vec<_>>();
    tracking_refs.sort_unstable();
    tracking_refs.dedup();
    Ok(tracking_refs)
}

pub(super) fn configured_upstream_of(reference: &crate::refs::Reference<'_>) -> Option<Upstream> {
    configured_upstream_for(reference.repo, reference.name().as_bstr())
}

pub(super) fn configured_upstream_for(
    repo: &gix::Repository,
    full_name: &[u8],
) -> Option<Upstream> {
    let local_branch = full_name.strip_prefix(b"refs/heads/")?.as_bstr();
    let config = repo.config_snapshot();
    // Subsection-indexed lookups avoid scanning every branch section for
    // each local branch during refresh. Merge is multi-valued: Git uses its
    // first entry, while remote uses the last value across matching sections.
    let remote = config
        .plumbing()
        .raw_value_by("branch", Some(local_branch), "remote")
        .ok()?
        .to_str_lossy()
        .into_owned();
    let configured_merge = config
        .plumbing()
        .raw_values_by("branch", Some(local_branch), "merge")
        .ok()?
        .into_iter()
        .next()?;
    // A branch remote may also be `.` or a URL. Only a named, configured
    // remote can own one of the remote-tracking branches this API exposes.
    repo.find_remote(remote.as_str()).ok()?;
    let branch = configured_merge
        .as_bstr()
        .strip_prefix(b"refs/heads/")
        .map(|name| name.to_str_lossy().into_owned())
        .filter(|name| !name.is_empty())?;
    Some(Upstream { remote, branch })
}

/// Whether GitComet intentionally configured this upstream before the remote
/// branch existed. This distinguishes a future branch from a formerly-live
/// upstream that disappeared and remains eligible for fetch cleanup.
pub(super) fn configured_upstream_is_pending(reference: &crate::refs::Reference<'_>) -> bool {
    let local_branch = match reference.name().as_bstr().strip_prefix(b"refs/heads/") {
        Some(branch) => branch.as_bstr(),
        None => return false,
    };
    let config = reference.repo.config_snapshot();
    config
        .plumbing()
        .raw_values_with_sections_by("branch", Some(local_branch), PENDING_UPSTREAM_CONFIG_KEY)
        .unwrap_or_default()
        .into_iter()
        .rev()
        .filter_map(|(_, section)| section.value(PENDING_UPSTREAM_CONFIG_KEY))
        .find_map(|value| gix::config::Boolean::try_from(value).ok().map(bool::from))
        .unwrap_or(false)
}

fn normalize_remote_url(url: &str) -> String {
    let Some(path) = url.strip_prefix("file://") else {
        return url.to_string();
    };
    let path_bytes = path.as_bytes();
    if path.starts_with('/')
        || path_bytes.len() < 3
        || !path_bytes[0].is_ascii_alphabetic()
        || path_bytes[1] != b':'
        || !matches!(path_bytes[2], b'/' | b'\\')
    {
        return url.to_string();
    }

    // gix serializes Windows drive-letter file remotes as `file://C:/...`.
    let normalized_path = path.replace('\\', "/");
    format!("file:///{normalized_path}")
}

/// What [`GixRepo::run_integrating_git`] runs.
#[derive(Clone, Copy)]
pub(super) enum Integration {
    MergeOrRebase,
    /// `merge --squash`, which leaves no operation in progress.
    Squash,
}

/// What a conflict stopped.
#[derive(Clone, Copy)]
enum Stopped {
    Merge,
    Rebase,
    Squash,
}

/// The index's unmerged paths, read fresh: the cached index may predate the
/// merge on a filesystem whose timestamps are too coarse to show the rewrite.
fn unmerged_paths(repo: &gix::Repository) -> Vec<Vec<u8>> {
    repo.open_index()
        .map(|index| {
            let mut paths: Vec<Vec<u8>> = index
                .entries()
                .iter()
                .filter(|entry| entry.stage_raw() != 0)
                .map(|entry| entry.path(&index).to_vec())
                .collect();
            paths.dedup();
            paths
        })
        .unwrap_or_default()
}

/// `Some(is_rebase)` while a merge or rebase is in progress. An unreadable ref
/// store counts as neither.
fn integration_in_progress(repo: &gix::Repository) -> Option<bool> {
    match crate::refs::operation_state(repo).ok().flatten()? {
        gix::state::InProgress::Merge => Some(false),
        gix::state::InProgress::Rebase | gix::state::InProgress::RebaseInteractive => Some(true),
        _ => None,
    }
}

/// The paths under the `Conflicts:` comment git adds to MERGE_MSG when a merge
/// or pick stops at conflicts. They outlive rerere staging the resolutions.
fn merge_msg_conflict_paths(git_dir: &std::path::Path) -> Vec<Vec<u8>> {
    let message = std::fs::read(git_dir.join("MERGE_MSG")).unwrap_or_default();
    let mut lines = message.split(|byte| *byte == b'\n');
    // The comment prefix follows core.commentChar, so take it from the header.
    let Some(prefix) = lines.by_ref().find_map(|line| {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let prefix = line.strip_suffix(b"Conflicts:")?;
        let comment = prefix.trim_ascii_end();
        (!comment.is_empty()).then_some(comment)
    }) else {
        return Vec::new();
    };
    lines
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .skip_while(|line| line.trim_ascii() == prefix)
        .map_while(|line| line.strip_prefix(prefix)?.strip_prefix(b"\t"))
        .filter(|path| !path.is_empty())
        .map(<[u8]>::to_vec)
        .collect()
}

/// A remote's configured fetch refspecs, grouped by destination namespace.
#[derive(Debug, Default)]
struct RemoteFetchRefspecs {
    /// Positive refspecs whose destination is under `refs/remotes/`.
    tracking: Vec<String>,
    /// Negative refspecs, which Git applies to the whole positive set.
    exclusions: Vec<String>,
    /// Whether a positive refspec writes outside `refs/remotes/`, such as the
    /// explicit `+refs/tags/*:refs/tags/*` some mirrors configure.
    has_non_tracking_destination: bool,
}

impl RemoteFetchRefspecs {
    /// Refspecs to hand `git fetch --prune` so that it can only delete
    /// remote-tracking refs. Git applies negative refspecs to the complete
    /// positive set regardless of their configuration order, so appending them
    /// preserves the remote's exclusions. Negative-only command lines are
    /// invalid and cannot prune anything.
    fn into_prune_command_refspecs(mut self) -> Vec<String> {
        if self.tracking.is_empty() {
            return Vec::new();
        }
        self.tracking.extend(self.exclusions);
        self.tracking
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ConfiguredRemoteUpstream {
    local_branch: String,
    remote: String,
    remote_branch: String,
    tracking_ref: Option<String>,
    pending: bool,
}

enum UpstreamCleanupScope<'a> {
    All,
    Remotes(&'a [String]),
    RemoteBranches {
        remote: &'a str,
        branches: &'a [String],
    },
}

impl UpstreamCleanupScope<'_> {
    fn includes(&self, upstream: &ConfiguredRemoteUpstream) -> bool {
        match self {
            Self::All => true,
            Self::Remotes(remotes) => remotes.contains(&upstream.remote),
            Self::RemoteBranches { remote, branches } => {
                upstream.remote == *remote
                    && branches
                        .iter()
                        .any(|branch| branch == &upstream.remote_branch)
            }
        }
    }
}

/// Outcome of unlinking configured upstreams. Cleanup runs after the remote has
/// already changed, so what it could not do belongs in the command output: an
/// error here would report an operation that already succeeded as a failure.
#[derive(Debug, Default)]
struct UnlinkedUpstreams {
    branches: Vec<String>,
    failures: Vec<String>,
}

impl UnlinkedUpstreams {
    fn failed(failure: String) -> Self {
        Self {
            branches: Vec::new(),
            failures: vec![failure],
        }
    }
}

fn append_unlinked_upstreams(
    mut output: CommandOutput,
    unlinked: &UnlinkedUpstreams,
) -> CommandOutput {
    if !unlinked.branches.is_empty() {
        if !output.stdout.is_empty() && !output.stdout.ends_with('\n') {
            output.stdout.push('\n');
        }
        output
            .stdout
            .push_str("Unlinked deleted upstream branches:\n");
        for branch in &unlinked.branches {
            output.stdout.push_str("- ");
            output.stdout.push_str(branch);
            output.stdout.push('\n');
        }
    }
    if !unlinked.failures.is_empty() {
        if !output.stderr.is_empty() && !output.stderr.ends_with('\n') {
            output.stderr.push('\n');
        }
        output.stderr.push_str(&format!(
            "Could not unlink some deleted upstreams: {}\n",
            unlinked.failures.join("; ")
        ));
    }
    output
}

/// A remote name can be interpolated into a `remote.<name>.<key>` config key -
/// on a `git -c` argument or in a lookup - only when it cannot be mistaken for
/// the start of the value.
pub(super) fn remote_name_is_config_key_safe(remote: &str) -> bool {
    !remote.is_empty() && !remote.contains(['=', '\n', '\r'])
}

/// A `[remote]` section git-annex wrote for a special remote (S3, directory,
/// httpalso, ...): it carries `annex-uuid` but no URL, so Git cannot fetch it.
fn is_annex_special_remote(config: &gix::config::Snapshot<'_>, remote_name: &str) -> bool {
    let has = |key: &str| {
        config
            .sections_by_name("remote")
            .into_iter()
            .flatten()
            .filter(|section| {
                section.header().subsection_name() == Some(remote_name.as_bytes().as_bstr())
            })
            .any(|section| section.value(key).is_some())
    };
    has("annex-uuid") && !has("url")
}

/// Read a boolean directly from the matching `[remote "..."]` sections. This
/// avoids interpolating the remote name into a dotted config key, where names
/// containing `=` can be parsed as part of the value instead. Aliases share
/// one setting in Git, so the last occurrence of any alias wins.
fn remote_config_boolean(
    config: &gix::config::Snapshot<'_>,
    remote_name: &str,
    value_names: &[&str],
) -> Option<bool> {
    let remote_name = remote_name.as_bytes().as_bstr();
    let value = config
        .sections_by_name("remote")?
        .filter(|section| section.header().subsection_name() == Some(remote_name))
        .filter_map(|section| {
            let name = section
                .value_names()
                .filter(|name| {
                    value_names
                        .iter()
                        .any(|alias| name.eq_ignore_ascii_case(alias))
                })
                .last()?;
            section.value_implicit(&name)
        })
        .last()?;
    match value {
        // A key without `=` is Git's implicit true spelling.
        None => Some(true),
        Some(value) => gix::config::Boolean::try_from(value).ok().map(Into::into),
    }
}

/// The `branch.<name>.remote`/`merge` pair a local branch reference configures.
/// `tracking_ref` is populated only when the remote's positive and negative
/// fetch refspecs map this upstream locally.
fn configured_remote_upstream_of(
    reference: &crate::refs::Reference<'_>,
) -> Option<ConfiguredRemoteUpstream> {
    let local_branch = reference.name().shorten().to_str_lossy().into_owned();
    let Upstream {
        remote,
        branch: remote_branch,
    } = configured_upstream_of(reference)?;
    let tracking_ref = tracking_refs_for_remote_branch(
        reference.repo,
        &Upstream {
            remote: remote.clone(),
            branch: remote_branch.clone(),
        },
    )
    .ok()
    .and_then(|refs| match refs.as_slice() {
        [tracking_ref] => Some(tracking_ref.clone()),
        _ => None,
    });

    Some(ConfiguredRemoteUpstream {
        local_branch,
        remote,
        remote_branch,
        tracking_ref,
        pending: configured_upstream_is_pending(reference),
    })
}

fn deletion_still_applies(
    repo: &gix::Repository,
    refs: &crate::refs::RefsView<'_>,
    branch: &Branch,
    value: &[u8],
) -> Result<bool> {
    let Some(value) = str::from_utf8(value).ok() else {
        return Ok(false);
    };
    let mut fields = value.split(' ');
    let (Some(tip), Some(local), Some(remote), Some(source), Some(tracking), None) = (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
    ) else {
        return Ok(false);
    };
    if local != branch.name
        || tip != branch.target.as_ref()
        || !tracking.starts_with("refs/remotes/")
    {
        return Ok(false);
    }
    let upstream = Upstream {
        remote: remote.to_owned(),
        branch: source.to_owned(),
    };
    Ok(
        tracking_refs_for_remote_branch(repo, &upstream).is_ok_and(|refs| refs == [tracking])
            && refs.find_exact(tracking)?.is_none(),
    )
}

fn local_branch_name(head: String) -> Option<String> {
    match head.trim() {
        "" | "HEAD" => None,
        name if name.len() == head.len() => Some(head),
        name => Some(name.to_owned()),
    }
}

impl GixRepo {
    /// One open for the whole batch: each open re-parses every config file.
    fn best_effort_delete_references<'a>(&self, ref_names: impl IntoIterator<Item = &'a str>) {
        let Ok(repo) = self.reopen_repo() else {
            return;
        };
        if crate::refs::backend(&repo).ok() == Some(crate::refs::RefBackend::Reftable) {
            let names: Vec<_> = ref_names.into_iter().collect();
            let _ = crate::refs::delete_batch(&repo, &names);
            return;
        }
        for ref_name in ref_names {
            let Ok(Some(reference)) = crate::refs::find(&repo, ref_name) else {
                continue;
            };
            let _ = crate::refs::delete(reference);
        }
    }

    fn remote_fetch_and_push_urls_match(&self, remote_name: &str) -> bool {
        let Ok(repo) = self.reopen_repo() else {
            return false;
        };
        let Ok(remote) = repo.find_remote(remote_name) else {
            return false;
        };
        let fetch_urls = remote
            .urls(gix::remote::Direction::Fetch)
            .map(|url| url.to_bstring())
            .collect::<Vec<_>>();
        let push_urls = remote
            .urls(gix::remote::Direction::Push)
            .map(|url| url.to_bstring())
            .collect::<Vec<_>>();
        !fetch_urls.is_empty() && fetch_urls == push_urls
    }

    pub(super) fn preferred_remote_name(&self) -> Result<Option<String>> {
        let remotes = self.list_remotes_impl()?;
        if remotes.is_empty() {
            return Ok(None);
        }
        if remotes.iter().any(|r| r.name == "origin") {
            return Ok(Some("origin".to_string()));
        }
        Ok(Some(remotes[0].name.clone()))
    }

    pub(super) fn current_branch_name(&self) -> Result<Option<String>> {
        self.current_branch_impl().map(local_branch_name)
    }

    /// A remote's configured fetch refspecs, grouped by what `--prune` would be
    /// allowed to delete through them.
    fn remote_fetch_refspecs(&self, remote_name: &str) -> Result<RemoteFetchRefspecs> {
        let repo = self.reopen_repo()?;
        let remote = repo.find_remote(remote_name).map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "gix find_remote {remote_name}: {e}"
            )))
        })?;
        let mut refspecs = RemoteFetchRefspecs::default();

        for refspec in remote.refspecs(gix::remote::Direction::Fetch) {
            let refspec = refspec.to_ref();
            let serialized = refspec.to_bstring();
            if serialized.starts_with(b"^") {
                refspecs
                    .exclusions
                    .push(serialized.to_str_lossy().into_owned());
                continue;
            }
            match refspec.destination() {
                Some(destination) if destination.starts_with(b"refs/remotes/") => refspecs
                    .tracking
                    .push(serialized.to_str_lossy().into_owned()),
                // A refspec without a destination only writes FETCH_HEAD, so it
                // maps nothing `--prune` could delete.
                Some(_) => refspecs.has_non_tracking_destination = true,
                None => {}
            }
        }

        Ok(refspecs)
    }

    /// Return only configured fetch refspecs whose destinations are in the
    /// remote-tracking namespace, plus the negative refspecs that constrain
    /// them. Supplying these refspecs explicitly keeps `--prune` from applying
    /// to configured destinations such as `refs/tags/*` or `refs/notes/*`.
    fn remote_tracking_fetch_refspecs(&self, remote_name: &str) -> Result<Vec<String>> {
        Ok(self
            .remote_fetch_refspecs(remote_name)?
            .into_prune_command_refspecs())
    }

    /// Whether `git fetch --prune <remote>` can only delete remote-tracking
    /// refs. A remote that also fetches into `refs/tags/*` (or, when mirroring,
    /// `refs/*`) would have its local tags and branches pruned along with them.
    fn remote_prunes_only_tracking_refs(&self, remote_name: &str) -> Result<bool> {
        Ok(!self
            .remote_fetch_refspecs(remote_name)?
            .has_non_tracking_destination)
    }

    /// Remotes `git fetch --all` contacts, in Git's own order. A remote it
    /// skips says nothing about whether that remote's branches still exist.
    fn fetch_all_remotes(&self) -> Result<FetchRemotes> {
        let repo = self.repo_with_current_config()?;
        let config = repo.config_snapshot();
        let mut names = Vec::new();
        let mut explicit = false;
        for name in repo.remote_names() {
            let name = name.to_str_lossy().into_owned();
            let skipped =
                remote_config_boolean(&config, &name, &["skipFetchAll", "skipDefaultUpdate"])
                    .unwrap_or(false);
            if skipped {
                continue;
            }
            if is_annex_special_remote(&config, &name) {
                explicit = true;
            } else {
                names.push(name);
            }
        }
        Ok(FetchRemotes { names, explicit })
    }

    pub(super) fn fetch_all_remote_names_impl(&self) -> Result<Vec<String>> {
        self.fetch_all_remotes().map(|remotes| remotes.names)
    }

    /// Configured branch upstreams. `tracking_ref` is populated only when the
    /// remote's positive and negative fetch refspecs map this upstream locally.
    fn configured_remote_upstreams(
        &self,
        scope: UpstreamCleanupScope<'_>,
    ) -> Result<Vec<ConfiguredRemoteUpstream>> {
        let repo = self.reopen_repo()?;
        let refs = crate::refs::view(&repo).map_err(|e| {
            Error::new(ErrorKind::Backend(format!("gix references: {e}"))).with_source(e)
        })?;
        let iter = refs.local_branches().map_err(|e| {
            Error::new(ErrorKind::Backend(format!("gix local_branches: {e}"))).with_source(e)
        })?;
        let mut upstreams = Vec::new();

        for reference in iter {
            let reference = reference.map_err(|e| {
                Error::new(ErrorKind::Backend(format!("gix ref iter: {e}"))).with_source(e)
            })?;
            let Some(upstream) = configured_remote_upstream_of(&reference) else {
                continue;
            };
            if !scope.includes(&upstream) {
                continue;
            }
            upstreams.push(upstream);
        }

        upstreams.sort_unstable_by(|left, right| left.local_branch.cmp(&right.local_branch));
        Ok(upstreams)
    }

    fn configured_upstreams_with_tracking_presence(
        &self,
        upstreams: Vec<ConfiguredRemoteUpstream>,
        expected_to_exist: bool,
    ) -> Result<Vec<ConfiguredRemoteUpstream>> {
        let repo = self.reopen_repo()?;
        let refs = crate::refs::view(&repo)?;
        let mut matching = Vec::new();
        for mut upstream in upstreams {
            // Without a matching fetch refspec, a fetch was not authoritative
            // for this configured upstream. It is neither present nor missing
            // for automatic cleanup purposes.
            let Some(tracking_ref) = upstream.tracking_ref.as_deref() else {
                continue;
            };
            let tracking_exists = refs
                .find_exact(tracking_ref)
                .map_err(|e| {
                    Error::new(ErrorKind::Backend(format!(
                        "gix try_find upstream reference: {e}"
                    )))
                    .with_source(e)
                })?
                .is_some();
            if tracking_exists && upstream.pending {
                self.clear_pending_upstream_if_matches(
                    &upstream.local_branch,
                    &Upstream {
                        remote: upstream.remote.clone(),
                        branch: upstream.remote_branch.clone(),
                    },
                );
                upstream.pending = false;
            }
            if !expected_to_exist && upstream.pending {
                continue;
            }
            if tracking_exists == expected_to_exist {
                matching.push(upstream);
            }
        }
        Ok(matching)
    }

    fn best_effort_unlink_upstreams_pruned_during_failed_fetch(
        &self,
        tracked_before_fetch: Vec<ConfiguredRemoteUpstream>,
    ) {
        if tracked_before_fetch.is_empty() {
            return;
        }
        if let Ok(disappeared) =
            self.configured_upstreams_with_tracking_presence(tracked_before_fetch, false)
        {
            self.unlink_remote_upstreams(disappeared);
        }
    }

    /// Configured branch upstreams whose authoritative remote-tracking
    /// destination no longer exists locally.
    fn missing_configured_remote_upstreams(
        &self,
        scope: UpstreamCleanupScope<'_>,
    ) -> Result<Vec<ConfiguredRemoteUpstream>> {
        let upstreams = self.configured_remote_upstreams(scope)?;
        self.configured_upstreams_with_tracking_presence(upstreams, false)
    }

    fn unlink_remote_upstreams(
        &self,
        upstreams: Vec<ConfiguredRemoteUpstream>,
    ) -> UnlinkedUpstreams {
        let mut result = UnlinkedUpstreams {
            branches: Vec::with_capacity(upstreams.len()),
            failures: Vec::new(),
        };

        for upstream in upstreams {
            if let Err(error) = validate_ref_like_arg(&upstream.local_branch, "branch name") {
                result
                    .failures
                    .push(format!("{}: {error}", upstream.local_branch));
                continue;
            }
            match self.unlink_deleted_upstream(&upstream) {
                Ok(()) => result.branches.push(upstream.local_branch),
                Err(error) => result
                    .failures
                    .push(format!("{}: {error}", upstream.local_branch)),
            }
        }

        result
    }

    /// Drops the branch's upstream and records it as deleted, in one edit so
    /// that neither can be lost without the other.
    fn unlink_deleted_upstream(&self, upstream: &ConfiguredRemoteUpstream) -> Result<()> {
        let branch = upstream.local_branch.as_bytes().as_bstr();
        let repo = self.reopen_repo()?;
        edit_local_config_strict(&repo, |config| {
            let snapshot = repo.config_snapshot();
            let merge = format!("refs/heads/{}", upstream.remote_branch);
            for (key, expected) in [
                ("remote", upstream.remote.as_str()),
                ("merge", merge.as_str()),
            ] {
                let effective = snapshot
                    .plumbing()
                    .raw_values_with_sections_by("branch", Some(branch), key)
                    .unwrap_or_default();
                let local = config
                    .raw_values_by("branch", Some(branch), key)
                    .unwrap_or_default();
                if !matches!(effective.as_slice(), [(value, section)]
                    if value.as_slice() == expected.as_bytes()
                        && section.meta().source == gix::config::Source::Local
                        && section.meta().level == 0)
                    || !matches!(local.as_slice(), [value] if value.as_slice() == expected.as_bytes())
                {
                    return Err(Error::new(ErrorKind::Backend(format!(
                        "branch {key} has changed or is not a single local setting"
                    ))));
                }
            }
            for key in [
                "remote",
                "merge",
                PENDING_UPSTREAM_CONFIG_KEY,
                DELETED_UPSTREAM_CONFIG_KEY,
            ] {
                if let Ok(mut values) = config.raw_values_mut_by("branch", Some(branch), key) {
                    values.delete_all();
                }
            }
            let Some(tracking_ref) = upstream.tracking_ref.as_deref() else {
                return Ok(true);
            };
            let local = &upstream.local_branch;
            let refs = crate::refs::view(&repo)?;
            let Some(gix::refs::Target::Object(tip)) = refs
                .find_exact(format!("refs/heads/{local}"))?
                .map(|record| record.target)
            else {
                return Err(Error::new(ErrorKind::Backend(
                    "The local branch changed.".into(),
                )));
            };
            if refs.find_exact(tracking_ref)?.is_some() {
                return Err(Error::new(ErrorKind::Backend(
                    "The upstream is present again.".into(),
                )));
            }
            let marker = format!(
                "{tip} {local} {} {} {tracking_ref}",
                upstream.remote, upstream.remote_branch
            );
            config
                .section_mut_or_create_new("branch", Some(branch))
                .map_err(|e| Error::new(ErrorKind::Backend(e.to_string())))?
                .set(DELETED_UPSTREAM_CONFIG_KEY, marker.as_str())
                .map_err(|e| Error::new(ErrorKind::Backend(e.to_string())))?;
            Ok(true)
        })
    }

    pub(super) fn cleanup_upstreams(
        &self,
        repo: &gix::Repository,
        branches: &[Branch],
    ) -> Result<FxHashMap<String, CleanupReason>> {
        let missing = self.missing_configured_remote_upstreams(UpstreamCleanupScope::All)?;
        let mut reasons: FxHashMap<_, _> = missing
            .into_iter()
            .map(|upstream| (upstream.local_branch, CleanupReason::UpstreamMissing))
            .collect();
        let refs = crate::refs::view(repo)?;
        let config = repo.config_snapshot();
        let mut expired = Vec::new();
        for branch in branches {
            let name = branch.name.as_bytes().as_bstr();
            let values = config
                .plumbing()
                .raw_values_with_sections_by("branch", Some(name), DELETED_UPSTREAM_CONFIG_KEY)
                .unwrap_or_default();
            let [(value, section)] = values.as_slice() else {
                continue;
            };
            if section.meta().source != gix::config::Source::Local || section.meta().level != 0 {
                continue;
            }
            let has_upstream = ["remote", "merge"].iter().any(|key| {
                config
                    .plumbing()
                    .raw_value_by("branch", Some(name), key)
                    .is_ok()
            });
            if !has_upstream && deletion_still_applies(repo, &refs, branch, value)? {
                reasons.insert(branch.name.clone(), CleanupReason::RemoteDeleted);
            } else {
                expired.push((name, value.clone()));
            }
        }
        if !expired.is_empty() {
            edit_local_config_strict(repo, |config| {
                let mut changed = false;
                for (name, marker) in expired {
                    let values =
                        config.raw_values_by("branch", Some(name), DELETED_UPSTREAM_CONFIG_KEY);
                    if values.is_ok_and(|values| values == [marker])
                        && let Ok(mut values) = config.raw_values_mut_by(
                            "branch",
                            Some(name),
                            DELETED_UPSTREAM_CONFIG_KEY,
                        )
                    {
                        values.delete_all();
                        changed = true;
                    }
                }
                Ok(changed)
            })?;
        }
        Ok(reasons)
    }

    fn unlink_missing_remote_upstreams(
        &self,
        scope: UpstreamCleanupScope<'_>,
    ) -> UnlinkedUpstreams {
        match self.missing_configured_remote_upstreams(scope) {
            Ok(missing) => self.unlink_remote_upstreams(missing),
            Err(error) => {
                UnlinkedUpstreams::failed(format!("could not read configured upstreams: {error}"))
            }
        }
    }

    /// Unlink an exact, explicitly deleted remote destination. Unlike fetch
    /// pruning, a successful delete (or an `ls-remote` confirmation) remains
    /// authoritative even when a narrow fetch refspec excludes the branch.
    fn unlink_configured_remote_upstreams(
        &self,
        scope: UpstreamCleanupScope<'_>,
    ) -> UnlinkedUpstreams {
        match self.configured_remote_upstreams(scope) {
            Ok(configured) => self.unlink_remote_upstreams(configured),
            Err(error) => {
                UnlinkedUpstreams::failed(format!("could not read configured upstreams: {error}"))
            }
        }
    }

    /// Return branches confirmed absent from the endpoint represented by the
    /// remote-tracking refs, removing those refs as a side effect. A successful
    /// push is sufficient proof only when fetch and push resolve to the same
    /// endpoint; otherwise query the fetch endpoint before unlinking anything.
    fn prune_tracking_refs_after_successful_push_delete(
        &self,
        remote: &str,
        branches: &[String],
    ) -> Vec<String> {
        if self.remote_fetch_and_push_urls_match(remote) {
            let ref_names: Vec<String> = branches
                .iter()
                .map(|branch| format!("refs/remotes/{remote}/{branch}"))
                .collect();
            self.best_effort_delete_references(ref_names.iter().map(String::as_str));
            return branches.to_vec();
        }

        self.prune_missing_remote_tracking_refs(remote, branches)
    }

    /// The upstream `branch.<name>.remote`/`merge` configures, whether or not
    /// its remote-tracking ref still exists locally. Callers deciding what to
    /// merge need the configured intent: treating a branch whose upstream was
    /// deleted as unconfigured would silently retarget it at another branch.
    pub(super) fn configured_branch_upstream(&self, branch_name: &str) -> Result<Option<Upstream>> {
        validate_ref_like_arg(branch_name, "branch name")?;

        let repo = self.reopen_repo()?;
        let ref_name = format!("refs/heads/{branch_name}");
        let Some(reference) = crate::refs::find(&repo, ref_name.as_str()).map_err(|e| {
            Error::new(ErrorKind::Backend(format!("gix try_find_reference: {e}"))).with_source(e)
        })?
        else {
            return Ok(None);
        };

        Ok(
            configured_remote_upstream_of(&reference).map(|upstream| Upstream {
                remote: upstream.remote,
                branch: upstream.remote_branch,
            }),
        )
    }

    /// The configured upstream, but only while its remote-tracking ref is still
    /// present and resolvable.
    pub(super) fn branch_upstream(&self, branch_name: &str) -> Result<Option<Upstream>> {
        validate_ref_like_arg(branch_name, "branch name")?;

        let repo = self.reopen_repo()?;
        let ref_name = format!("refs/heads/{branch_name}");
        let Some(reference) = crate::refs::find(&repo, ref_name.as_str()).map_err(|e| {
            Error::new(ErrorKind::Backend(format!("gix try_find_reference: {e}"))).with_source(e)
        })?
        else {
            return Ok(None);
        };

        let Some(upstream) = configured_upstream_of(&reference) else {
            return Ok(None);
        };
        let tracking_refs = tracking_refs_for_remote_branch(&repo, &upstream)?;
        let [tracking_ref_name] = tracking_refs.as_slice() else {
            return Ok(None);
        };

        let Some(mut tracking_ref) =
            crate::refs::find(&repo, tracking_ref_name.as_str()).map_err(|e| {
                Error::new(ErrorKind::Backend(format!(
                    "gix try_find upstream reference: {e}"
                )))
                .with_source(e)
            })?
        else {
            return Ok(None);
        };
        if tracking_ref.peel_to_id().is_err() {
            return Ok(None);
        }

        Ok(Some(upstream))
    }

    /// Clear the future-upstream marker after a successful push to that exact
    /// destination. Best effort is deliberate: the network operation already
    /// succeeded, so a transient config-lock failure must not report the push
    /// itself as failed.
    pub(super) fn clear_pending_upstream_if_matches(
        &self,
        local_branch: &str,
        upstream: &Upstream,
    ) {
        let Ok(repo) = self.reopen_repo() else {
            return;
        };
        let _ = edit_local_config_strict(&repo, |config| {
            let Ok(mut section) =
                config.section_mut("branch", Some(gix::bstr::BStr::new(local_branch)))
            else {
                return Ok(false);
            };
            let remote_matches = section
                .value("remote")
                .is_some_and(|value| value.as_bstr() == upstream.remote.as_bytes().as_bstr());
            let merge_ref = format!("refs/heads/{}", upstream.branch);
            let branch_matches = section
                .value("merge")
                .is_some_and(|value| value.as_bstr() == merge_ref.as_bytes().as_bstr());
            if !remote_matches || !branch_matches {
                return Ok(false);
            }
            Ok(section.remove(PENDING_UPSTREAM_CONFIG_KEY).is_some())
        });
    }

    pub(super) fn list_remotes_impl(&self) -> Result<Vec<Remote>> {
        self.remote_listing(None)
    }

    pub(super) fn remote_listing_with_push_destinations(&self) -> Result<RemoteListing> {
        let mut listing = RemoteListing::default();
        listing.remotes = self.remote_listing(Some(&mut listing.push_destinations))?;
        Ok(listing)
    }

    fn remote_listing(
        &self,
        mut targets: Option<&mut std::collections::BTreeMap<String, PushDestinations>>,
    ) -> Result<Vec<Remote>> {
        let repo = self.reopen_repo()?;
        let refs = crate::refs::view(&repo).ok();
        let mut remotes = Vec::new();

        for name in repo.remote_names() {
            let remote = repo.find_remote(&name).map_err(|e| {
                Error::new(ErrorKind::Backend(format!(
                    "gix find_remote {}: {e}",
                    name.to_str_lossy()
                )))
            })?;

            let url = remote
                .url(gix::remote::Direction::Fetch)
                .map(|url| {
                    normalize_remote_url(&bytes_to_text_preserving_utf8(url.to_bstring().as_ref()))
                })
                .filter(|url| !url.is_empty());

            let name = name.to_str_lossy().into_owned();
            if let Some(targets) = &mut targets {
                targets.insert(name.clone(), push_destinations(&remote));
            }
            let default_branch = refs
                .as_ref()
                .and_then(|refs| remote_default_branch(refs, &name));
            remotes.push(Remote {
                name,
                url,
                default_branch,
            });
        }

        remotes.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        Ok(remotes)
    }

    pub(super) fn tracking_stamp_impl(&self, cancellation: &CancellationToken) -> Result<u64> {
        use std::hash::{Hash, Hasher};

        let mut stamp = std::hash::DefaultHasher::new();
        self.refs_fingerprint_impl(cancellation)?.hash(&mut stamp);
        let repo = self.repo_with_current_config()?;
        let head = crate::refs::head_name(&repo)?;
        head.as_ref()
            .map(|name| name.as_bstr().to_vec())
            .hash(&mut stamp);
        crate::refs::head_oid(&repo)?
            .map(|id| id.to_string())
            .hash(&mut stamp);
        if let Some(branch) = head
            .as_ref()
            .and_then(|name| name.as_bstr().strip_prefix(b"refs/heads/"))
        {
            let config = repo.config_snapshot();
            let branch = branch.to_str_lossy();
            for key in ["remote", "merge"] {
                config
                    .string(format!("branch.{branch}.{key}").as_str())
                    .map(|value| value.to_vec())
                    .hash(&mut stamp);
            }
        }
        Ok(stamp.finish())
    }

    pub(super) fn refs_fingerprint_impl(&self, cancellation: &CancellationToken) -> Result<u64> {
        use std::hash::{Hash, Hasher};

        cancellation.check_cancelled()?;
        // Fetch runs through the Git CLI; reopen so packed-refs is read fresh.
        let repo = self.reopen_repo()?;
        let refs = crate::refs::view(&repo).map_err(|e| {
            Error::new(ErrorKind::Backend(format!("gix references: {e}"))).with_source(e)
        })?;
        let mut fingerprint = std::hash::DefaultHasher::new();
        let references = refs.all().map_err(|e| {
            Error::new(ErrorKind::Backend(format!("gix references: {e}"))).with_source(e)
        })?;
        for reference in references {
            cancellation.check_cancelled()?;
            let reference = reference.map_err(|e| {
                Error::new(ErrorKind::Backend(format!("gix ref iter: {e}"))).with_source(e)
            })?;
            reference.name().as_bstr().hash(&mut fingerprint);
            match reference.target() {
                gix::refs::TargetRef::Object(id) => id.as_bytes().hash(&mut fingerprint),
                gix::refs::TargetRef::Symbolic(name) => name.as_bstr().hash(&mut fingerprint),
            }
        }
        Ok(fingerprint.finish())
    }

    pub(super) fn fetch_config_signature_impl(&self) -> Result<u64> {
        use std::hash::{Hash, Hasher};

        let repo = self.repo_with_current_config()?;
        let config = repo.config_snapshot();
        let mut signature = std::hash::DefaultHasher::new();
        for section in config.plumbing().sections() {
            let header = section.header();
            let name = header.name();
            if !["remote", "fetch", "url"]
                .iter()
                .any(|fetch_section| name.eq_ignore_ascii_case(fetch_section.as_bytes()))
            {
                continue;
            }
            name.to_ascii_lowercase().hash(&mut signature);
            header.subsection_name().hash(&mut signature);
            for value_name in section.value_names() {
                value_name.to_ascii_lowercase().hash(&mut signature);
                section.values(&value_name).hash(&mut signature);
            }
        }
        // Git resolves a relative path URL from the worktree, so worktrees
        // sharing `../remote` can fetch different repositories.
        for name in repo.remote_names() {
            let Ok(remote) = repo.find_remote(name.as_bstr()) else {
                continue;
            };
            if let Some(url) = remote
                .url(gix::remote::Direction::Fetch)
                .filter(|url| url.scheme == gix::url::Scheme::File)
            {
                match url.canonicalized(&self.spec.workdir) {
                    Ok(url) => url.to_bstring().hash(&mut signature),
                    Err(_) => self.spec.workdir.hash(&mut signature),
                }
            }
        }
        Ok(signature.finish())
    }

    pub(super) fn list_remote_branches_cancellable_impl(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Vec<RemoteBranch>> {
        cancellation.check_cancelled()?;
        // Fetch and prune run through the Git CLI, outside gix. Reopen the
        // repository so this refresh cannot reuse a packed-refs snapshot from
        // before the command and resurrect already-pruned tracking branches in
        // the UI. The open object store looks again for new packs when a tip
        // is missing.
        let repo = self.reopen_repo()?;
        let refs = crate::refs::view(&repo).map_err(|e| {
            Error::new(ErrorKind::Backend(format!("gix references: {e}"))).with_source(e)
        })?;
        let iter = refs.remote_branches().map_err(|e| {
            Error::new(ErrorKind::Backend(format!("gix remote_branches: {e}"))).with_source(e)
        })?;

        let mut tracking_refs = Vec::with_capacity(iter.size_hint().0);
        for reference in iter {
            cancellation.check_cancelled()?;
            let mut reference = reference.map_err(|e| {
                Error::new(ErrorKind::Backend(format!("gix ref iter: {e}"))).with_source(e)
            })?;

            let target = match reference.try_id() {
                Some(id) => id.detach(),
                None => reference
                    .peel_to_id()
                    .map_err(|e| Error::new(ErrorKind::Backend(format!("gix peel branch: {e}"))))?
                    .detach(),
            };
            // Existence only: decoding every tip would inflate one object per
            // remote-tracking ref, and this list is rebuilt after every fetch.
            if !repo.has_object(target) {
                continue;
            }
            tracking_refs.push((reference.name().to_owned(), target));
        }

        // A local ref can legitimately produce more than one row when remote
        // namespaces overlap; the remote and branch boundary remains explicit
        // in every result.
        let mut branches = Vec::with_capacity(tracking_refs.len());
        for owner in tracking_ref_owners(&repo, &tracking_refs, cancellation)? {
            let Some(name) = owner.source.strip_prefix(b"refs/heads/") else {
                continue;
            };
            let name = name.to_str_lossy();
            if name.is_empty() || name == "HEAD" {
                continue;
            }
            branches.push(RemoteBranch {
                remote: owner.remote,
                name: name.into_owned(),
                target: CommitId(oid_to_arc_str(&tracking_refs[owner.tracking_ix].1)),
            });
        }

        // Stable sort: dedup keeps the first row, so ties must stay in
        // remote-iteration order.
        branches.sort_by(|a, b| a.remote.cmp(&b.remote).then_with(|| a.name.cmp(&b.name)));
        branches.dedup_by(|a, b| a.remote == b.remote && a.name == b.name);
        cancellation.check_cancelled()?;
        Ok(branches)
    }

    fn fetch_remotes_command_impl(
        &self,
        remotes: &FetchRemotes,
        prune: bool,
    ) -> Result<CommandOutput> {
        if remotes.explicit && remotes.names.len() > 1 && self.names_a_remote_group(&remotes.names)
        {
            return self.fetch_remotes_one_by_one(remotes, prune);
        }
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("fetch").arg("--progress");
        // `--all` would also try a git-annex special remote left without
        // `skipFetchAll`, and fail. Name the fetchable remotes instead. One
        // remote goes without `--multiple`, which would expand a remote group
        // of the same name instead.
        let scope = match (remotes.explicit, remotes.names.len()) {
            (false, _) => Some("--all"),
            (true, 1) => None,
            (true, _) => Some("--multiple"),
        };
        let prune_arg = if prune { "--prune" } else { "--no-prune" };
        cmd.args(scope).arg(prune_arg);
        cmd.arg("--no-prune-tags");
        if remotes.explicit {
            if remotes.names.is_empty() {
                return Ok(CommandOutput::empty_success("git fetch"));
            }
            cmd.arg("--").args(&remotes.names);
        }
        let mut label = [
            "git fetch",
            scope.unwrap_or_default(),
            prune_arg,
            "--no-prune-tags",
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
        if remotes.explicit {
            label = format!("{label} -- {}", remotes.names.join(" "));
        }
        run_git_with_output(cmd, &label)
    }

    /// `git fetch --multiple` resolves a remote group before a remote of the
    /// same name, so a list holding one would fetch the group instead.
    fn names_a_remote_group(&self, names: &[String]) -> bool {
        self.repo_with_current_config().is_ok_and(|repo| {
            let config = repo.config_snapshot();
            names
                .iter()
                .any(|name| config.string(format!("remotes.{name}").as_str()).is_some())
        })
    }

    /// Fetches each remote by itself. The output keeps Git's own multi-remote
    /// shape, each failure followed by `error: could not fetch <name>`, so a
    /// failure can still be traced to its remote.
    fn fetch_remotes_one_by_one(
        &self,
        remotes: &FetchRemotes,
        prune: bool,
    ) -> Result<CommandOutput> {
        let label = format!(
            "git fetch {} --no-prune-tags -- {}",
            if prune { "--prune" } else { "--no-prune" },
            remotes.names.join(" ")
        );
        let mut outputs = Vec::new();
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut auth = None;
        let mut failed = false;
        for name in &remotes.names {
            let one = FetchRemotes {
                names: vec![name.clone()],
                explicit: true,
            };
            match self.fetch_remotes_command_impl(&one, prune) {
                Ok(output) => {
                    stdout.extend_from_slice(output.stdout.as_bytes());
                    stderr.extend_from_slice(output.stderr.as_bytes());
                    outputs.push(output);
                }
                Err(error) => {
                    let ErrorKind::Git(failure) = error.kind() else {
                        return Err(error);
                    };
                    failed = true;
                    stdout.extend_from_slice(failure.stdout());
                    stderr.extend_from_slice(failure.stderr());
                    if !stderr.ends_with(b"\n") && !stderr.is_empty() {
                        stderr.push(b'\n');
                    }
                    stderr.extend_from_slice(format!("error: could not fetch {name}\n").as_bytes());
                    auth = auth.or_else(|| failure.auth_outcome().cloned());
                }
            }
        }
        if !failed {
            return Ok(CommandOutput::combine(label, &outputs));
        }
        let detail = String::from_utf8_lossy(&stderr).trim().to_string();
        let mut failure = GitFailure::new(
            label,
            GitFailureId::CommandFailed,
            Some(1),
            stdout,
            stderr,
            Some(detail),
        );
        if let Some(auth) = auth {
            failure = failure.with_auth_outcome(auth);
        }
        Err(Error::new(ErrorKind::Git(failure)))
    }

    fn fetch_remotes_command_with_output_impl(
        &self,
        remotes: &FetchRemotes,
        prune: bool,
    ) -> Result<CommandOutput> {
        if !prune {
            return self.fetch_remotes_command_impl(remotes, false);
        }

        // `--prune` deletes every destination the remote's own refspecs map, so
        // a remote that also fetches into refs/tags/* (or refs/* when it
        // mirrors) would lose local tags and branches along with stale
        // remote-tracking refs. A remote whose refspecs cannot be read takes
        // the same scoped path rather than risk the broad prune.
        let needs_scoped_prune = remotes.names.iter().any(|remote| {
            !self
                .remote_prunes_only_tracking_refs(remote)
                .unwrap_or(false)
        });
        if !needs_scoped_prune {
            return self.fetch_remotes_command_impl(remotes, true);
        }

        let mut outputs = vec![self.fetch_remotes_command_impl(remotes, false)?];
        for remote in &remotes.names {
            outputs.push(self.prune_remote_tracking_refs_command_with_output_impl(remote)?);
        }
        Ok(CommandOutput::combine(
            format!("{} && git fetch --prune per remote", outputs[0].command),
            &outputs,
        ))
    }

    pub(super) fn fetch_all_with_output_impl(
        &self,
        prune: bool,
        skipped: &[String],
    ) -> Result<CommandOutput> {
        // Only the remotes this fetch contacts are authoritative about their
        // upstreams. A remote it skips can have a configured upstream with no
        // remote-tracking ref for reasons this fetch says nothing about.
        let mut remotes = self.fetch_all_remotes()?;
        if !skipped.is_empty() {
            remotes.names.retain(|name| !skipped.contains(name));
            remotes.explicit = true;
        }
        self.fetch_remotes_with_output_impl(&remotes, prune)
    }

    fn fetch_remotes_with_output_impl(
        &self,
        remotes: &FetchRemotes,
        prune: bool,
    ) -> Result<CommandOutput> {
        let tracked_before_fetch = if prune {
            let configured =
                self.configured_remote_upstreams(UpstreamCleanupScope::Remotes(&remotes.names))?;
            self.configured_upstreams_with_tracking_presence(configured, true)?
        } else {
            Vec::new()
        };
        let output = match self.fetch_remotes_command_with_output_impl(remotes, prune) {
            Ok(output) => output,
            Err(error) => {
                self.best_effort_unlink_upstreams_pruned_during_failed_fetch(tracked_before_fetch);
                return Err(error);
            }
        };
        if !prune {
            return Ok(output);
        }
        let unlinked =
            self.unlink_missing_remote_upstreams(UpstreamCleanupScope::Remotes(&remotes.names));
        Ok(append_unlinked_upstreams(output, &unlinked))
    }

    /// `git fetch <remote> <refspec>...`: exactly the refspecs asked for, with
    /// pruning off whatever the configuration says.
    pub(super) fn fetch_refspecs_with_output_impl(
        &self,
        remote: &str,
        refspecs: &[String],
    ) -> Result<CommandOutput> {
        validate_ref_like_arg(remote, "remote name")?;
        if refspecs.is_empty() {
            return Err(Error::new(ErrorKind::Backend(
                "a refspec fetch needs at least one refspec".to_string(),
            )));
        }
        for refspec in refspecs {
            validate_ref_like_arg(refspec, "refspec")?;
        }
        let label = format!("git fetch {remote} {}", refspecs.join(" "));
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("fetch")
            .arg("--no-prune")
            .arg("--no-prune-tags")
            .arg("--")
            .arg(remote)
            .args(refspecs);
        run_git_with_output(cmd, &label)
    }

    fn prune_remote_tracking_refs_command_with_output_impl(
        &self,
        remote: &str,
    ) -> Result<CommandOutput> {
        validate_ref_like_arg(remote, "remote name")?;
        let label = format!("git fetch {remote} --prune --no-prune-tags");
        let refspecs = self.remote_tracking_fetch_refspecs(remote)?;
        if refspecs.is_empty() {
            // With no configured destination under refs/remotes, this remote
            // cannot authoritatively prune a remote-tracking ref.
            return Ok(CommandOutput::empty_success(label));
        }

        let mut cmd = self.git_workdir_cmd();
        cmd.arg("fetch")
            .arg("--progress")
            .arg("--prune")
            .arg("--no-prune-tags")
            .arg("--")
            .arg(remote);
        for refspec in refspecs {
            cmd.arg(refspec);
        }
        run_git_with_output(cmd, &label)
    }

    pub(super) fn fetch_remote_with_output_impl(
        &self,
        remote: &str,
        prune: bool,
    ) -> Result<CommandOutput> {
        validate_ref_like_arg(remote, "remote name")?;
        let remotes = FetchRemotes {
            names: vec![remote.to_owned()],
            explicit: true,
        };
        self.fetch_remotes_with_output_impl(&remotes, prune)
    }

    pub(super) fn merge_ref_with_output_impl(
        &self,
        reference: &str,
        options: &MergeOptions,
        require_commit: bool,
    ) -> Result<CommandOutput> {
        validate_ref_like_arg(reference, "reference")?;
        let reference_arg = crate::refs::local_branch_rev_arg(&self.repo(), reference)?;

        let ff_flag = options.fast_forward.git_flag();
        let mut command_str = format!("git merge {ff_flag} --no-edit");
        let mut cmd = self.git_workdir_cmd();
        cmd.args(NO_COLOR_CONFIG)
            .arg("--no-pager")
            .arg("merge")
            .arg(ff_flag)
            .arg("--no-edit");
        if require_commit {
            cmd.args(["--no-squash", "--commit"]);
            command_str.push_str(" --no-squash --commit");
        }
        if options.hooks.skipped() {
            cmd.arg("--no-verify");
            command_str.push_str(" --no-verify");
        }
        if let Some(message) = &options.message {
            cmd.arg("-m").arg(message);
            command_str.push_str(" -m <message>");
        }
        cmd.arg("--").arg(reference_arg);
        command_str.push(' ');
        command_str.push_str(reference);
        self.run_integrating_git(cmd, &command_str, Integration::MergeOrRebase)
    }

    /// Runs a pull, merge or squash. A failure that leaves a new merge or
    /// rebase, or a squash, stopped at conflicts says so, instead of echoing
    /// git's fetch output.
    pub(super) fn run_integrating_git(
        &self,
        cmd: Command,
        label: &str,
        integration: Integration,
    ) -> Result<CommandOutput> {
        // A merge or rebase already in progress makes git refuse, as do
        // unmerged files; that stays a failure.
        let repo = self.repo();
        let integrating_before =
            integration_in_progress(&repo).is_some() || !unmerged_paths(&repo).is_empty();
        drop(repo);
        run_git_with_output(cmd, label).map_err(|error| {
            if integrating_before {
                error
            } else {
                self.stopped_at_conflicts_error(error, integration)
            }
        })
    }

    fn stopped_at_conflicts_error(&self, error: Error, integration: Integration) -> Error {
        let ErrorKind::Git(failure) = error.kind() else {
            return error;
        };
        let repo = self.repo();
        let stopped = match integration {
            Integration::MergeOrRebase => match integration_in_progress(&repo) {
                Some(true) => Stopped::Rebase,
                Some(false) => Stopped::Merge,
                None => return error,
            },
            Integration::Squash => Stopped::Squash,
        };
        if failure.id() != GitFailureId::CommandFailed {
            return error;
        }
        let unmerged = unmerged_paths(&repo);
        // rerere with autoUpdate stages the recorded resolutions, leaving no
        // unmerged entries, only MERGE_MSG's conflict list.
        let (paths, rerere) = match (unmerged.is_empty(), stopped) {
            (false, _) => (unmerged, false),
            (true, Stopped::Squash) => return error,
            (true, _) => (merge_msg_conflict_paths(repo.path()), true),
        };
        if paths.is_empty() {
            return error;
        }
        let files = describe_path_list(&paths);
        let one = paths.len() == 1;
        let (them, it_conflicts) = if one {
            ("it", "a conflict")
        } else {
            ("them", "conflicts")
        };
        let conflicts = if one { "conflict" } else { "conflicts" };
        let lead = match (stopped, rerere) {
            (Stopped::Merge, false) => format!(
                "Merge {conflicts} in {files}. Resolve {them}, then commit, or abort the merge."
            ),
            (Stopped::Merge, true) => format!(
                "Merge conflicts in {files} were resolved from recorded resolutions. Review them, then commit, or abort the merge."
            ),
            (Stopped::Rebase, false) => format!(
                "Rebase stopped at {it_conflicts} in {files}. Resolve {them} and continue the rebase, or abort it."
            ),
            (Stopped::Rebase, true) => format!(
                "Rebase stopped at conflicts in {files}, resolved from recorded resolutions. Review them and continue the rebase, or abort it."
            ),
            (Stopped::Squash, _) => format!(
                "Squash {conflicts} in {files}. Resolve {them}, then commit, or reset the changes."
            ),
        };
        let output = [failure.stdout(), failure.stderr()]
            .into_iter()
            .map(|bytes| bytes_to_text_preserving_utf8(bytes).trim().to_string())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let detail = if output.is_empty() {
            lead
        } else {
            format!("{lead}\n\n{output}")
        };
        let mut conflict_failure = GitFailure::new(
            failure.command(),
            GitFailureId::StoppedAtConflicts,
            failure.exit_code(),
            failure.stdout().to_vec(),
            failure.stderr().to_vec(),
            Some(detail),
        );
        if let Some(auth_outcome) = failure.auth_outcome() {
            conflict_failure = conflict_failure.with_auth_outcome(auth_outcome.clone());
        }
        Error::new(ErrorKind::Git(conflict_failure))
    }

    pub(super) fn squash_ref_with_output_impl(&self, reference: &str) -> Result<CommandOutput> {
        validate_ref_like_arg(reference, "reference")?;
        let reference_arg = crate::refs::local_branch_rev_arg(&self.repo(), reference)?;

        let command_str = format!("git merge --squash --no-commit {reference}");
        let mut cmd = self.git_workdir_cmd();
        cmd.args(NO_COLOR_CONFIG)
            .arg("--no-pager")
            .arg("merge")
            .arg("--squash")
            .arg("--no-commit")
            .arg("--")
            .arg(reference_arg);
        self.run_integrating_git(cmd, &command_str, Integration::Squash)
    }

    pub(super) fn prepared_squash_message_impl(&self) -> Result<String> {
        let path = self.repo().path().join("SQUASH_MSG");
        std::fs::read_to_string(&path)
            .map_err(|error| Error::from(error).with_context("read squash message", Some(&path)))
    }

    pub(super) fn add_remote_with_output_impl(
        &self,
        name: &str,
        url: &str,
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<CommandOutput> {
        validate_ref_like_arg(name, "remote name")?;
        validate_remote_url_with_policy(url, remote_url_policy)?;

        let mut cmd = self.git_workdir_cmd();
        cmd.arg("remote").arg("add").arg("--").arg(name).arg(url);
        run_git_with_output(cmd, &remote_add_label(name, url))
    }

    pub(super) fn remove_remote_with_output_impl(&self, name: &str) -> Result<CommandOutput> {
        validate_ref_like_arg(name, "remote name")?;

        let mut cmd = self.git_workdir_cmd();
        cmd.arg("remote").arg("remove").arg("--").arg(name);
        run_git_with_output(cmd, &format!("git remote remove {name}"))
    }

    pub(super) fn set_remote_url_with_output_impl(
        &self,
        name: &str,
        url: &str,
        kind: RemoteUrlKind,
        remote_url_policy: RemoteUrlPolicy,
    ) -> Result<CommandOutput> {
        validate_ref_like_arg(name, "remote name")?;
        validate_remote_url_with_policy(url, remote_url_policy)?;

        let mut cmd = self.git_workdir_cmd();
        cmd.arg("remote").arg("set-url");
        match kind {
            RemoteUrlKind::Fetch => {}
            RemoteUrlKind::Push => {
                cmd.arg("--push");
            }
        }
        cmd.arg("--").arg(name).arg(url);
        run_git_with_output(cmd, &remote_set_url_label(name, url, kind))
    }

    pub(super) fn set_upstream_branch_with_output_impl(
        &self,
        branch: &str,
        upstream: &Upstream,
    ) -> Result<CommandOutput> {
        validate_ref_like_arg(branch, "branch name")?;
        validate_ref_like_arg(&upstream.remote, "remote name")?;
        validate_ref_like_arg(&upstream.branch, "branch name")?;

        let repo = self.reopen_repo()?;
        let local_ref = format!("refs/heads/{branch}");
        if crate::refs::find(&repo, local_ref.as_str())
            .map_err(|e| {
                Error::new(ErrorKind::Backend(format!("gix try_find_reference: {e}")))
                    .with_source(e)
            })?
            .is_none()
        {
            return Err(Error::new(ErrorKind::Backend(format!(
                "local branch {branch} does not exist"
            ))));
        }

        let tracking_refs = tracking_refs_for_remote_branch(&repo, upstream)?;
        let [tracking_ref] = tracking_refs.as_slice() else {
            let detail = if tracking_refs.is_empty() {
                "is not mapped by that remote's fetch refspecs"
            } else {
                "maps to multiple local tracking refs"
            };
            return Err(Error::new(ErrorKind::Backend(format!(
                "remote branch {}/{} {detail}",
                upstream.remote, upstream.branch
            ))));
        };
        let tracking_ref_exists =
            match crate::refs::find(&repo, tracking_ref.as_str()).map_err(|e| {
                Error::new(ErrorKind::Backend(format!("gix try_find_reference: {e}")))
                    .with_source(e)
            })? {
                Some(mut reference) => reference.peel_to_id().map(|_| true).map_err(|e| {
                    Error::new(ErrorKind::Backend(format!(
                        "resolve remote branch {}/{}: {e}",
                        upstream.remote, upstream.branch
                    )))
                })?,
                None => false,
            };
        // The mapping, rather than a local tracking ref's existence, is the
        // authority here. Git permits branch.<name>.remote/merge to name a
        // branch that will be created by a later push. Existing-target picker
        // actions validate liveness against state before reaching this method;
        // the explicit "Create new" flow intentionally has no tracking ref yet.
        let label = format!(
            "set upstream {branch} -> {} / {}",
            upstream.remote, upstream.branch
        );
        let upstream_branch = if tracking_ref_exists {
            UpstreamBranch::Published
        } else {
            UpstreamBranch::Pending
        };
        write_branch_upstream_config(&repo, branch, upstream, upstream_branch)?;

        Ok(CommandOutput::empty_success(label))
    }

    pub(super) fn unset_upstream_branch_with_output_impl(
        &self,
        branch: &str,
    ) -> Result<CommandOutput> {
        validate_ref_like_arg(branch, "branch name")?;

        let label = format!("git branch --unset-upstream {branch}");
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("branch")
            .arg("--unset-upstream")
            .arg("--")
            .arg(branch);
        let output = run_git_with_output(cmd, &label)?;
        if let Ok(repo) = self.reopen_repo() {
            let _ = edit_local_config_strict(&repo, |config| {
                let Ok(mut section) =
                    config.section_mut("branch", Some(gix::bstr::BStr::new(branch)))
                else {
                    return Ok(false);
                };
                let pending = section.remove(PENDING_UPSTREAM_CONFIG_KEY).is_some();
                let deleted = section.remove(DELETED_UPSTREAM_CONFIG_KEY).is_some();
                Ok(pending || deleted)
            });
        }
        Ok(output)
    }

    pub(super) fn delete_remote_branch_with_output_impl(
        &self,
        remote: &str,
        branch: &str,
    ) -> Result<CommandOutput> {
        validate_ref_like_arg(remote, "remote name")?;
        validate_ref_like_arg(branch, "branch name")?;

        let label = format!("git push --delete {remote} {branch}");
        let mut cmd = self.git_workdir_cmd();
        // Remote branch rows come from `refs/heads/` only. A short name would
        // let Git match a same-named tag once the branch is gone, or delete
        // the tag `v1.0` when the branch is literally named `refs/tags/v1.0`.
        cmd.arg("push")
            .arg("--delete")
            .arg("--")
            .arg(remote)
            .arg(format!("refs/heads/{branch}"));
        let output = run_git_with_output(cmd, &label)?;
        Ok(self.forget_pushed_deletes(remote, &[branch.to_string()], output))
    }

    /// After a push deleted `branches` on `remote`, removes their tracking
    /// refs and unlinks the local branches that tracked them, noting both in
    /// the push's output.
    pub(super) fn forget_pushed_deletes(
        &self,
        remote: &str,
        branches: &[String],
        output: CommandOutput,
    ) -> CommandOutput {
        let deleted_from_fetch =
            self.prune_tracking_refs_after_successful_push_delete(remote, branches);
        let unlinked =
            self.unlink_configured_remote_upstreams(UpstreamCleanupScope::RemoteBranches {
                remote,
                branches: &deleted_from_fetch,
            });
        append_unlinked_upstreams(output, &unlinked)
    }

    /// Delete several branches on `remote` with one `git push --delete`.
    ///
    /// `git push --delete` accepts any number of refspecs, so the whole batch
    /// costs a single network round trip instead of one per branch.
    pub(super) fn delete_remote_branches_with_output_impl(
        &self,
        remote: &str,
        branches: &[String],
    ) -> Result<CommandOutput> {
        validate_ref_like_arg(remote, "remote name")?;
        for branch in branches {
            validate_ref_like_arg(branch, "branch name")?;
        }
        if branches.is_empty() {
            return Ok(CommandOutput::empty_success("git push --delete"));
        }

        let label = format!("git push --delete {remote} {}", branches.join(" "));
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("push").arg("--delete").arg("--").arg(remote);
        for branch in branches {
            // Fully qualified for the reason given in the single-branch delete.
            cmd.arg(format!("refs/heads/{branch}"));
        }

        match run_git_with_output(cmd, &label) {
            Ok(output) => Ok(self.forget_pushed_deletes(remote, branches, output)),
            // How much a failed batch deleted depends on why it failed: a
            // refspec naming a ref the remote does not have is rejected before
            // anything is pushed, while a per-ref hook rejection lets the other
            // deletes through. The output does not say which, so ask the remote
            // instead of guessing — guessing either way is wrong, and pruning
            // blindly would erase rows for branches that still exist.
            Err(batch_error) => {
                let missing = self.prune_missing_remote_tracking_refs(remote, branches);
                self.unlink_configured_remote_upstreams(UpstreamCleanupScope::RemoteBranches {
                    remote,
                    branches: &missing,
                });
                Err(batch_error)
            }
        }
    }

    /// Drop the local remote-tracking ref for each of `branches` that no longer
    /// exists on `remote`, and refresh refs that still exist there.
    ///
    /// The refresh matters when `remote.<name>.pushurl` differs: Git itself
    /// removes a remote-tracking ref after a successful push deletion, even
    /// though that ref represents the fetch endpoint where the branch may still
    /// be live. Best-effort throughout: a failure here must never turn a partial
    /// push success into an error.
    fn prune_missing_remote_tracking_refs(&self, remote: &str, branches: &[String]) -> Vec<String> {
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("ls-remote").arg("--heads").arg("--").arg(remote);
        for branch in branches {
            cmd.arg(format!("refs/heads/{branch}"));
        }
        let Ok(output) = run_git_with_output(cmd, "git ls-remote --heads") else {
            return Vec::new();
        };

        let on_remote: FxHashSet<&str> = output
            .stdout
            .lines()
            .filter_map(|line| line.split_once('\t').map(|(_, name)| name.trim()))
            .collect();
        let mut missing = Vec::new();
        let mut present = Vec::new();
        for branch in branches {
            if on_remote.contains(format!("refs/heads/{branch}").as_str()) {
                present.push(branch);
            } else {
                missing.push(branch.clone());
            }
        }
        let stale_refs: Vec<String> = missing
            .iter()
            .map(|branch| format!("refs/remotes/{remote}/{branch}"))
            .collect();
        self.best_effort_delete_references(stale_refs.iter().map(String::as_str));

        if !present.is_empty() {
            let mut cmd = self.git_workdir_cmd();
            cmd.arg("fetch")
                .arg("--no-prune")
                .arg("--no-prune-tags")
                .arg("--no-tags")
                .arg("--")
                .arg(remote);
            for branch in present {
                cmd.arg(format!(
                    "+refs/heads/{branch}:refs/remotes/{remote}/{branch}"
                ));
            }
            let _ = run_git_with_output(cmd, "git fetch live remote-tracking branches");
        }
        missing
    }
}

/// A remote-tracking ref one remote's fetch refspecs write.
struct TrackingRefOwner {
    tracking_ix: usize,
    remote: String,
    /// The remote's ref it mirrors, e.g. `refs/heads/main`.
    source: gix::bstr::BString,
}

/// Reverse-maps `tracking_refs` through every remote's fetch refspecs once,
/// in remote order. A ref belongs to several remotes when their namespaces
/// overlap, and to none when no refspec writes it.
fn tracking_ref_owners(
    repo: &gix::Repository,
    tracking_refs: &[(gix::refs::FullName, gix::ObjectId)],
    cancellation: &CancellationToken,
) -> Result<Vec<TrackingRefOwner>> {
    let mut owners = Vec::with_capacity(tracking_refs.len());
    for name in repo.remote_names() {
        cancellation.check_cancelled()?;
        let remote = repo.find_remote(&name).map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "gix find_remote {}: {e}",
                name.to_str_lossy()
            )))
        })?;
        let Some(remote_name) = remote.name() else {
            continue;
        };
        let remote_name = remote_name.as_bstr().to_str_lossy().into_owned();
        let matches = gix::refspec::MatchGroup::from_fetch_specs(
            remote
                .refspecs(gix::remote::Direction::Fetch)
                .iter()
                .map(|spec| spec.to_ref()),
        )
        .match_rhs(tracking_refs.iter().map(|(name, target)| {
            gix::refspec::match_group::Item {
                full_ref_name: name.as_bstr(),
                target: Some(target.as_ref()),
                object: None,
            }
        }));
        for mapping in matches.mappings {
            let Some(tracking_ix) = mapping.item_index else {
                continue;
            };
            let gix::refspec::match_group::SourceRef::FullName(source) = mapping.lhs else {
                continue;
            };
            owners.push(TrackingRefOwner {
                tracking_ix,
                remote: remote_name.clone(),
                source: source.as_ref().to_owned(),
            });
        }
    }
    Ok(owners)
}

/// Every ref under `refs/remotes/`, paired with a null target for
/// [`tracking_ref_owners`]: refspecs map by name, so the target is unused.
fn remote_tracking_ref_names(
    repo: &gix::Repository,
    refs: &crate::refs::RefsView<'_>,
    cancellation: &CancellationToken,
) -> Result<Vec<(gix::refs::FullName, gix::ObjectId)>> {
    let iter = refs.remote_branches().map_err(|e| {
        Error::new(ErrorKind::Backend(format!("gix remote_branches: {e}"))).with_source(e)
    })?;
    let mut tracking_refs = Vec::new();
    for reference in iter {
        cancellation.check_cancelled()?;
        let reference = reference.map_err(|e| {
            Error::new(ErrorKind::Backend(format!("gix ref iter: {e}"))).with_source(e)
        })?;
        tracking_refs.push((
            reference.name().to_owned(),
            gix::ObjectId::null(repo.object_hash()),
        ));
    }
    Ok(tracking_refs)
}

/// The remote-tracking refs `remote` writes through its fetch refspecs: the
/// refs the sidebar lists under that remote, wherever the refspecs put them.
/// Its `HEAD` alias names a branch already in the list and is left out.
pub(super) fn tracking_refs_of_remote(
    repo: &gix::Repository,
    refs: &crate::refs::RefsView<'_>,
    remote: &str,
    cancellation: &CancellationToken,
) -> Result<Vec<gix::refs::FullName>> {
    let tracking_refs = remote_tracking_ref_names(repo, refs, cancellation)?;
    let mut owned = vec![false; tracking_refs.len()];
    for owner in tracking_ref_owners(repo, &tracking_refs, cancellation)? {
        if owner.remote == remote && owner.source != "refs/heads/HEAD" {
            owned[owner.tracking_ix] = true;
        }
    }
    Ok(tracking_refs
        .into_iter()
        .zip(owned)
        .filter_map(|((name, _), owned)| owned.then_some(name))
        .collect())
}

/// The remote-tracking refs that belong only to `hidden_remotes`: refs a shown
/// remote also writes, or that no remote writes, stay in the walk.
pub(super) fn hidden_remote_tracking_refs(
    repo: &gix::Repository,
    refs: &crate::refs::RefsView<'_>,
    hidden_remotes: &[std::sync::Arc<str>],
    cancellation: &CancellationToken,
) -> Result<FxHashSet<gix::refs::FullName>> {
    if hidden_remotes.is_empty() {
        return Ok(FxHashSet::default());
    }
    let tracking_refs = remote_tracking_ref_names(repo, refs, cancellation)?;
    let mut hidden = vec![false; tracking_refs.len()];
    let mut shown = vec![false; tracking_refs.len()];
    for owner in tracking_ref_owners(repo, &tracking_refs, cancellation)? {
        if hidden_remotes.iter().any(|name| **name == *owner.remote) {
            hidden[owner.tracking_ix] = true;
        } else {
            shown[owner.tracking_ix] = true;
        }
    }
    Ok(tracking_refs
        .into_iter()
        .enumerate()
        .filter(|(ix, _)| hidden[*ix] && !shown[*ix])
        .map(|(_, (name, _))| name)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::normalize_remote_url;

    #[test]
    fn local_branch_name_keeps_the_allocation_when_already_trimmed() {
        use super::local_branch_name;
        for head in ["", "  ", "HEAD", " HEAD\n"] {
            assert_eq!(local_branch_name(head.into()), None);
        }
        assert_eq!(
            local_branch_name("  first\n".into()).as_deref(),
            Some("first")
        );
        let name = String::from("feature/changes");
        let buffer = name.as_ptr();
        let normalized = local_branch_name(name).unwrap();
        assert_eq!(normalized.as_ptr(), buffer);
    }

    #[test]
    fn commit_outcomes_resolve_each_checkout_including_detached_head_and_errors() {
        use crate::test_support::{git_success, init_test_repo, open_repo};
        use gitcomet_core::services::GitHooks;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_test_repo(root);
        git_success(root, &["symbolic-ref", "HEAD", "refs/heads/first"]);
        std::fs::write(root.join("file"), b"one").unwrap();
        git_success(root, &["add", "file"]);
        let repo = open_repo(root);
        let first = repo.commit_with_outcome_impl("initial").unwrap();
        assert_eq!(first.local_branch.as_deref(), Some("first"));
        assert!(first.pre_head.is_none());

        git_success(root, &["checkout", "--detach", "HEAD"]);
        let detached = repo.commit_amend_with_outcome_impl("detached").unwrap();
        assert_eq!(detached.local_branch, None);
        assert_eq!(detached.pre_head, first.post_head);
        git_success(root, &["checkout", "-b", "next"]);
        let next = repo
            .commit_with_identity_impl("attached", None, true, GitHooks::Run)
            .unwrap();
        assert_eq!(next.local_branch.as_deref(), Some("next"));
        assert_eq!(next.pre_head, detached.post_head);

        std::fs::write(root.join(".git/HEAD"), b"invalid head\n").unwrap();
        assert!(repo.current_branch_name().is_err());
        assert!(repo.commit_amend_with_outcome_impl("invalid").is_err());
    }

    #[test]
    fn normalize_remote_url_preserves_non_drive_letter_urls() {
        assert_eq!(
            normalize_remote_url("https://example.com/repo.git"),
            "https://example.com/repo.git"
        );
        assert_eq!(
            normalize_remote_url("file:///tmp/repo.git"),
            "file:///tmp/repo.git"
        );
        assert_eq!(
            normalize_remote_url("file://server/share/repo.git"),
            "file://server/share/repo.git"
        );
    }

    #[test]
    fn normalize_remote_url_fixes_windows_drive_letter_file_urls() {
        assert_eq!(
            normalize_remote_url("file://C:/Users/example/repo.git"),
            "file:///C:/Users/example/repo.git"
        );
        assert_eq!(
            normalize_remote_url(r"file://D:\Users\example\repo.git"),
            "file:///D:/Users/example/repo.git"
        );
    }
}

#[cfg(test)]
mod remote_label_tests {
    use super::{RemoteUrlKind, remote_add_label, remote_set_url_label};

    #[test]
    fn remote_labels_mask_credentials_in_urls() {
        assert_eq!(
            remote_add_label("origin", "https://user:s3cret@example.com/org/repo.git"),
            "git remote add origin https://user:***@example.com/org/repo.git"
        );
        assert_eq!(
            remote_set_url_label(
                "origin",
                "https://ghp_token@github.com/org/repo.git",
                RemoteUrlKind::Fetch
            ),
            "git remote set-url origin https://***@github.com/org/repo.git"
        );
        assert_eq!(
            remote_set_url_label("origin", "git@github.com:org/repo.git", RemoteUrlKind::Push),
            "git remote set-url --push origin git@github.com:org/repo.git"
        );
    }
}
