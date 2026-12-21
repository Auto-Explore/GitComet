use super::super::remotes::{tracking_ref_owners, tracking_refs_for_remote_branch};
use super::super::{GixRepo, oid_to_arc_str};
use super::blocked;
use crate::util::{run_git_capture_bytes_cancellable, validate_ref_like_arg};
use gitcomet_core::domain::{CommitId, Upstream};
use gitcomet_core::services::{CancellationToken, Result};
use gitcomet_core::text_utils::redact_url_userinfo;
use gix::bstr::ByteSlice as _;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};

pub(super) struct Sources {
    pub names: Vec<String>,
    pub stamp: u64,
    pub eligible: BTreeSet<String>,
}

impl Sources {
    pub fn alternatives(
        &self,
        repo: &gix::Repository,
        source: &Upstream,
    ) -> Result<Vec<(String, Option<CommitId>)>> {
        let mut alternatives = Vec::new();
        for remote in self.names.iter().filter(|name| **name != source.remote) {
            let tracking = tracking_ref(
                repo,
                &Upstream {
                    remote: remote.clone(),
                    branch: source.branch.clone(),
                },
            )?;
            let tip = match crate::refs::find_exact(repo, tracking.as_bytes())? {
                None => None,
                Some(reference) => match reference.target() {
                    gix::refs::TargetRef::Object(id) => Some(CommitId(oid_to_arc_str(id))),
                    gix::refs::TargetRef::Symbolic(_) => {
                        return Err(blocked("Another remote has a symbolic match."));
                    }
                },
            };
            alternatives.push((tracking, tip));
        }
        Ok(alternatives)
    }

    pub fn read(handle: &GixRepo, repo: &gix::Repository) -> Result<Self> {
        let eligible: BTreeSet<_> = handle.fetch_all_remote_names_impl()?.into_iter().collect();
        let mut hash = DefaultHasher::new();
        eligible.hash(&mut hash);
        let mut names = Vec::new();
        for name in repo.remote_names() {
            let name = name
                .as_bstr()
                .to_str()
                .map_err(crate::refs::failure)?
                .to_owned();
            name.hash(&mut hash);
            let remote = repo
                .find_remote(name.as_str())
                .map_err(crate::refs::failure)?;
            for url in remote.urls(gix::remote::Direction::Fetch) {
                url.to_bstring().hash(&mut hash);
            }
            for spec in remote.refspecs(gix::remote::Direction::Fetch) {
                spec.to_ref().to_bstring().hash(&mut hash);
            }
            names.push(name);
        }
        Ok(Self {
            names,
            eligible,
            stamp: hash.finish(),
        })
    }
}

#[derive(Default)]
pub(super) struct Fetched {
    pub issues: BTreeMap<String, String>,
    tips: BTreeMap<String, BTreeMap<String, CommitId>>,
}

impl Fetched {
    pub fn collect(
        handle: &GixRepo,
        sources: &Sources,
        cancellation: &CancellationToken,
    ) -> Result<Self> {
        let mut fetched = Self::default();
        for name in &sources.eligible {
            cancellation.check_cancelled()?;
            match fetch(handle, name, cancellation) {
                Ok(tips) => {
                    fetched.tips.insert(name.clone(), tips);
                }
                Err(error) => {
                    cancellation.check_cancelled()?;
                    let reason = redact_url_userinfo(&error.to_string());
                    fetched
                        .issues
                        .insert(name.clone(), format!("{name} · {reason}"));
                }
            }
        }
        Ok(fetched)
    }

    pub fn suggestion(
        &self,
        repo: &gix::Repository,
        sources: &Sources,
        branch: &str,
    ) -> Result<Upstream> {
        let mut matched = None;
        for remote in &sources.names {
            let Some(tips) = self.tips.get(remote) else {
                return Err(blocked(
                    "No upstream. Could not check every remote for a unique match.",
                ));
            };
            let upstream = Upstream {
                remote: remote.clone(),
                branch: branch.to_owned(),
            };
            let tracking = tracking_ref(repo, &upstream)?;
            if tips.contains_key(&tracking) && matched.replace(upstream).is_some() {
                return Err(blocked(
                    "Several remotes have this branch. Set an upstream first.",
                ));
            }
        }
        matched.ok_or_else(|| blocked("No upstream. No matching remote branch was found."))
    }

    pub fn verified_tip(&self, upstream: &Upstream, tracking: &str) -> Result<&CommitId> {
        let Some(tips) = self.tips.get(&upstream.remote) else {
            return Err(if self.issues.contains_key(&upstream.remote) {
                blocked(format!(
                    "Fetch failed for {}. Open the repository and fetch again.",
                    upstream.remote
                ))
            } else {
                blocked(format!("{} is excluded from Fetch all.", upstream.remote))
            });
        };
        tips.get(tracking)
            .ok_or_else(|| blocked("Upstream was absent from the latest fetch."))
    }
}

pub(super) fn tracking_ref(repo: &gix::Repository, upstream: &Upstream) -> Result<String> {
    let mut refs = tracking_refs_for_remote_branch(repo, upstream)?;
    refs.retain(|name| name.starts_with("refs/remotes/"));
    let [name] = refs.as_slice() else {
        return Err(blocked(
            "The remote has no unique fetch mapping for this branch.",
        ));
    };
    Ok(name.clone())
}

pub(super) fn confirm_tip(
    repo: &gix::Repository,
    upstream: &Upstream,
    tracking: &str,
    commit: &CommitId,
    cancellation: &CancellationToken,
) -> Result<()> {
    let name = gix::refs::FullName::try_from(tracking).map_err(crate::refs::failure)?;
    let id = direct_tip(repo, tracking)?;
    if oid_to_arc_str(&id).as_ref() != commit.as_ref() {
        return Err(blocked("The upstream moved. Preview updates again."));
    }
    let owners = tracking_ref_owners(repo, &[(name, id)], cancellation)?;
    let source = format!("refs/heads/{}", upstream.branch);
    if owners.is_empty()
        || owners.iter().any(|owner| {
            owner.remote != upstream.remote || owner.source.as_slice() != source.as_bytes()
        })
    {
        return Err(blocked("Multiple upstreams share this tracking reference."));
    }
    Ok(())
}

pub(super) fn direct_tip(repo: &gix::Repository, name: &str) -> Result<gix::ObjectId> {
    let tip = crate::refs::find_exact(repo, name.as_bytes())?.and_then(|reference| match reference
        .target()
    {
        gix::refs::TargetRef::Object(id) => Some(id.to_owned()),
        gix::refs::TargetRef::Symbolic(_) => None,
    });
    tip.ok_or_else(|| blocked(format!("{name} is missing or symbolic.")))
}

fn fetch(
    handle: &GixRepo,
    remote: &str,
    cancellation: &CancellationToken,
) -> Result<BTreeMap<String, CommitId>> {
    validate_ref_like_arg(remote, "remote name")?;
    let mut specs = handle.remote_tracking_fetch_refspecs(remote)?;
    specs.retain(|spec| {
        spec.starts_with('^') || spec.trim_start_matches('+').starts_with("refs/heads/")
    });
    if !specs.iter().any(|spec| !spec.starts_with('^')) {
        return Err(blocked(
            "No branch mapping into refs/remotes. Check the fetch settings.",
        ));
    }
    let mut command = handle.git_workdir_cmd();
    command
        .args([
            "fetch",
            "--porcelain",
            "--verbose",
            "--no-prune",
            "--no-prune-tags",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            "--refmap=",
            "--",
            remote,
        ])
        .args(specs);
    let output = run_git_capture_bytes_cancellable(
        command,
        &format!("git fetch {remote} (workspace preview)"),
        cancellation,
    )?;
    let mut tips = BTreeMap::new();
    for line in std::str::from_utf8(&output)
        .map_err(crate::refs::failure)?
        .lines()
    {
        let Some((flag, rest)) = line.as_bytes().split_first() else {
            continue;
        };
        if !matches!(flag, b' ' | b'+' | b'*' | b'=') || rest.first() != Some(&b' ') {
            return Err(blocked("Fetch reported an unverified reference."));
        }
        let mut fields = line[2..].split(' ');
        let (Some(_), Some(id), Some(name), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return Err(blocked("Unexpected response from git fetch."));
        };
        let id = gix::ObjectId::from_hex(id.as_bytes()).map_err(crate::refs::failure)?;
        if !name.starts_with("refs/remotes/")
            || tips
                .insert(name.to_owned(), CommitId(oid_to_arc_str(&id)))
                .is_some()
        {
            return Err(blocked("Unexpected or duplicate tracking reference."));
        }
    }
    Ok(tips)
}
