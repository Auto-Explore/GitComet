use super::{GixRepo, oid_to_arc_str};
use crate::util::{
    git_workdir_cmd_for, run_git_capture, run_git_capture_cancellable, run_git_with_output,
    validate_ref_like_arg,
};
use gitcomet_core::domain::{CommitId, RemoteTag, Tag};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, CommandOutput, Result, TagKind, TagSigning};
use gix::bstr::ByteSlice as _;
use rustc_hash::FxHashSet;
use std::str;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Remotes asked for their tags at once. Each lookup is a network round trip
/// in its own `git ls-remote`, so a repository with many remotes (forks, CI
/// mirrors) must not start one per remote.
const REMOTE_TAG_LOOKUPS_AT_ONCE: usize = 4;

fn parse_ls_remote_tag_names(output: &str) -> FxHashSet<String> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter_map(|line| {
            let (_object, reference) = line.split_once('\t')?;
            reference.strip_prefix("refs/tags/").map(ToOwned::to_owned)
        })
        .collect()
}

fn parse_ls_remote_tags(output: &str, remote_name: &str) -> Vec<RemoteTag> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter_map(|line| {
            let (object, reference) = line.split_once('\t')?;
            let name = reference.strip_prefix("refs/tags/")?;
            Some(RemoteTag {
                remote: remote_name.to_string(),
                name: name.to_string(),
                target: CommitId(object.into()),
            })
        })
        .collect()
}

fn local_tags_to_prune(local_tags_output: &str, remote_tags: &FxHashSet<String>) -> Vec<String> {
    local_tags_output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !remote_tags.contains(*line))
        .map(ToOwned::to_owned)
        .collect()
}

fn lookup_remote_tags(
    remotes: &[String],
    cancellation: &CancellationToken,
    lookup: impl Fn(&str) -> Vec<RemoteTag> + Sync,
) -> Result<Vec<RemoteTag>> {
    let next = AtomicUsize::new(0);
    let tags = thread::scope(|scope| -> Result<_> {
        let mut workers = Vec::new();
        for _ in 0..remotes.len().min(REMOTE_TAG_LOOKUPS_AT_ONCE) {
            workers.push(thread::Builder::new().spawn_scoped(scope, || {
                let mut found = Vec::new();
                while let Some(remote) = remotes.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if cancellation.is_cancelled() {
                        break;
                    }
                    found.extend(lookup(remote));
                }
                found
            })?);
        }
        let mut tags = Vec::new();
        for worker in workers {
            tags.extend(worker.join().map_err(|_| {
                Error::new(ErrorKind::Backend(
                    "Remote tag lookup worker panicked".into(),
                ))
            })?);
        }
        Ok(tags)
    })?;
    cancellation.check_cancelled()?;
    Ok(tags)
}

/// One more object read per tag: an annotated tag's own object for its
/// tagger, or a lightweight tag's commit for its committer.
fn tag_created(
    repo: &gix::Repository,
    raw: Option<&gix::oid>,
    peeled: gix::ObjectId,
) -> Option<SystemTime> {
    let seconds = match raw.filter(|raw| *raw != peeled) {
        Some(tag) => {
            repo.find_object(tag)
                .ok()?
                .try_into_tag()
                .ok()?
                .tagger()
                .ok()??
                .time()
                .ok()?
                .seconds
        }
        None => repo.find_commit(peeled).ok()?.time().ok()?.seconds,
    };
    u64::try_from(seconds)
        .ok()
        .and_then(|secs| UNIX_EPOCH.checked_add(Duration::from_secs(secs)))
}

fn delete_local_tag(repo: &gix::Repository, name: &str) -> Result<()> {
    let ref_name = format!("refs/tags/{name}");
    if !crate::refs::delete_named(repo, &ref_name)? {
        return Err(Error::new(ErrorKind::Backend(format!(
            "tag {name} not found"
        ))));
    }
    Ok(())
}

impl GixRepo {
    pub(super) fn list_tags_cancellable_impl(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Vec<Tag>> {
        cancellation.check_cancelled()?;
        let repo = self.repo();

        let refs = crate::refs::view_cancellable(&repo, cancellation)?;
        let iter = refs.tags()?.peeled();

        // Taken out so the reads run unlocked; a listing racing this one
        // reads its tags' objects again, which is harmless.
        let known = std::mem::take(
            &mut *self
                .tag_time_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        let mut times =
            rustc_hash::FxHashMap::with_capacity_and_hasher(iter.size_hint().0, Default::default());
        let mut tags = Vec::with_capacity(iter.size_hint().0);
        for reference in iter {
            cancellation.check_cancelled()?;
            let reference = reference.map_err(|e| {
                Error::new(ErrorKind::Backend(format!("gix ref iter: {e}"))).with_source(e)
            })?;
            let name = reference.name().shorten().to_str_lossy().into_owned();
            let peeled = reference.id().detach();
            let raw = reference.target().try_id().map(ToOwned::to_owned);
            // The object the time is read from, one read per tag when new.
            let dated = raw.unwrap_or(peeled);
            let created = known
                .get(&dated)
                .copied()
                .or_else(|| tag_created(&repo, raw.as_deref(), peeled));
            if let Some(created) = created {
                times.insert(dated, created);
            }
            let target = CommitId(oid_to_arc_str(&peeled));
            tags.push(Tag {
                name,
                target,
                created,
            });
        }
        *self
            .tag_time_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = times;

        cancellation.check_cancelled()?;
        tags.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        Ok(tags)
    }

    pub(super) fn list_remote_tags_cancellable_impl(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Vec<RemoteTag>> {
        cancellation.check_cancelled()?;
        let remotes: Vec<String> = self
            .list_remotes_impl()?
            .into_iter()
            .map(|remote| remote.name)
            .filter(|name| validate_ref_like_arg(name, "remote name").is_ok())
            .collect();
        let workdir = &self.spec.workdir;
        let lookup = |remote_name: &str| {
            // Nobody asked for this lookup, so it never prompts for
            // credentials: it uses stored ones or fails.
            let output = crate::util::background::with_background_git(cancellation, || {
                let mut cmd = git_workdir_cmd_for(workdir);
                cmd.arg("ls-remote")
                    .arg("--tags")
                    .arg("--refs")
                    .arg("--")
                    .arg(remote_name);
                run_git_capture_cancellable(
                    cmd,
                    &format!("git ls-remote --tags --refs {remote_name}"),
                    cancellation,
                )
            });
            match output {
                Ok(output) => parse_ls_remote_tags(&output, remote_name),
                // Remote tag presence is best-effort metadata for UI menus. If
                // one remote is unavailable, keep partial results from others;
                // a cancelled lookup is reported once every worker stops.
                Err(_) => Vec::new(),
            }
        };
        let mut remote_tags = lookup_remote_tags(&remotes, cancellation, lookup)?;
        remote_tags.sort_unstable_by(|a, b| {
            a.remote
                .cmp(&b.remote)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.target.as_ref().cmp(b.target.as_ref()))
        });
        cancellation.check_cancelled()?;
        Ok(remote_tags)
    }

    pub(super) fn create_tag_with_output_impl(
        &self,
        name: &str,
        target: &str,
        kind: &TagKind,
    ) -> Result<CommandOutput> {
        validate_ref_like_arg(name, "tag name")?;
        validate_ref_like_arg(target, "tag target")?;

        let mut cmd = self.git_workdir_cmd();
        cmd.arg("-c").arg("alias.tag=");
        let label = match kind {
            TagKind::Lightweight => {
                cmd.arg("-c").arg("tag.gpgsign=false").arg("tag");
                "git tag -c tag.gpgsign=false".to_owned()
            }
            TagKind::Annotated { message, signing } => {
                cmd.arg("tag").arg("-m").arg(message);
                let mut label = "git tag -m <message>".to_owned();
                let flag = match signing {
                    TagSigning::FromConfig => None,
                    TagSigning::Sign { key: None } => Some("--sign".to_owned()),
                    TagSigning::Sign { key: Some(key) } => Some(format!("--local-user={key}")),
                    TagSigning::Unsigned => Some("--no-sign".to_owned()),
                };
                if let Some(flag) = flag {
                    label.push(' ');
                    label.push_str(&flag);
                    cmd.arg(flag);
                }
                label
            }
        };
        cmd.arg("--").arg(name).arg(target);
        run_git_with_output(cmd, &format!("{label} -- {name} {target}"))
    }

    pub(super) fn delete_tag_with_output_impl(&self, name: &str) -> Result<CommandOutput> {
        validate_ref_like_arg(name, "tag name")?;

        let repo = self.repo();
        delete_local_tag(&repo, name)?;
        Ok(CommandOutput::empty_success(format!("git tag -d {name}")))
    }

    pub(super) fn push_tag_with_output_impl(
        &self,
        remote: &str,
        name: &str,
    ) -> Result<CommandOutput> {
        validate_ref_like_arg(remote, "remote name")?;
        validate_ref_like_arg(name, "tag name")?;

        let mut cmd = self.git_workdir_cmd();
        cmd.arg("push")
            .arg("--")
            .arg(remote)
            .arg(format!("refs/tags/{name}"));
        run_git_with_output(cmd, &format!("git push {remote} refs/tags/{name}"))
    }

    pub(super) fn delete_remote_tag_with_output_impl(
        &self,
        remote: &str,
        name: &str,
    ) -> Result<CommandOutput> {
        validate_ref_like_arg(remote, "remote name")?;
        validate_ref_like_arg(name, "tag name")?;

        let mut cmd = self.git_workdir_cmd();
        cmd.arg("push")
            .arg("--delete")
            .arg("--")
            .arg(remote)
            .arg(format!("refs/tags/{name}"));
        run_git_with_output(cmd, &format!("git push {remote} --delete refs/tags/{name}"))
    }

    pub(super) fn prune_local_tags_with_output_impl(&self) -> Result<CommandOutput> {
        let remotes = self.list_remotes_impl()?;
        if remotes.is_empty() {
            return Ok(CommandOutput {
                command: "git prune local tags".to_string(),
                stdout: "No remotes configured; skipping tag prune.\n".to_string(),
                stderr: String::new(),
                exit_code: Some(0),
            });
        }

        let mut remote_tags: FxHashSet<String> = FxHashSet::default();
        for remote in remotes {
            validate_ref_like_arg(&remote.name, "remote name")?;

            let mut cmd = self.git_workdir_cmd();
            cmd.arg("ls-remote")
                .arg("--tags")
                .arg("--refs")
                .arg("--")
                .arg(&remote.name);
            let output =
                run_git_capture(cmd, &format!("git ls-remote --tags --refs {}", remote.name))?;
            remote_tags.extend(parse_ls_remote_tag_names(&output));
        }

        let mut list_cmd = self.git_workdir_cmd();
        list_cmd.arg("tag").arg("--list");
        let local_tags = run_git_capture(list_cmd, "git tag --list")?;

        let deleted = local_tags_to_prune(&local_tags, &remote_tags);

        let mut stdout = String::new();
        let mut stderr = String::new();
        if !deleted.is_empty() {
            let mut delete_cmd = self.git_workdir_cmd();
            delete_cmd
                .arg("-c")
                .arg("alias.tag=")
                .arg("tag")
                .arg("-d")
                .arg("--");
            for local_tag in &deleted {
                delete_cmd.arg(local_tag);
            }

            let output =
                run_git_with_output(delete_cmd, &format!("git tag -d {}", deleted.join(" ")))?;
            if !output.stdout.is_empty() {
                stdout.push_str(&output.stdout);
            }
            if !output.stderr.is_empty() {
                stderr.push_str(&output.stderr);
            }
        }
        if deleted.is_empty() {
            stdout.push_str("No local tags to prune.\n");
        } else {
            if !stdout.ends_with('\n') && !stdout.is_empty() {
                stdout.push('\n');
            }
            stdout.push_str("Pruned local tags:\n");
            for name in deleted {
                stdout.push_str("- ");
                stdout.push_str(&name);
                stdout.push('\n');
            }
        }

        Ok(CommandOutput {
            command: "git prune local tags".to_string(),
            stdout,
            stderr,
            exit_code: Some(0),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{GixRepo, local_tags_to_prune, parse_ls_remote_tag_names, parse_ls_remote_tags};
    use crate::test_support::init_test_repo;
    use gitcomet_core::error::ErrorKind;
    use gitcomet_core::services::CancellationToken;
    use rustc_hash::FxHashSet;
    use std::path::Path;

    fn open_repo(workdir: &Path) -> GixRepo {
        init_test_repo(workdir);
        crate::test_support::open_repo(workdir)
    }

    fn git_dated(workdir: &Path, unix_secs: u64, args: &[&str]) {
        let output = crate::test_support::git_command()
            .arg("-C")
            .arg(workdir)
            .env("GIT_COMMITTER_DATE", format!("{unix_secs} +0000"))
            .args(args)
            .output()
            .expect("spawn git");
        assert!(output.status.success(), "{output:?}");
    }

    #[test]
    fn tags_carry_the_tagger_time_or_else_the_commit_time() {
        let dir = tempfile::tempdir().unwrap();
        let repo = open_repo(dir.path());
        git_dated(
            dir.path(),
            1_000_000_000,
            &["commit", "--allow-empty", "-m", "base"],
        );
        // A lightweight tag has no time of its own: it takes its commit's.
        git_dated(dir.path(), 2_000_000_000, &["tag", "light"]);
        // An annotated tag made later than its commit keeps its own time.
        git_dated(
            dir.path(),
            1_500_000_000,
            &["tag", "-a", "-m", "release", "annotated"],
        );
        let tags = repo
            .list_tags_cancellable_impl(&CancellationToken::new())
            .unwrap();
        let created = |name: &str| {
            tags.iter()
                .find(|tag| tag.name == name)
                .unwrap_or_else(|| panic!("no tag {name} in {tags:?}"))
                .created
        };
        let at = |secs| Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs));
        assert_eq!(created("light"), at(1_000_000_000));
        assert_eq!(created("annotated"), at(1_500_000_000));
    }

    /// Tag times are read once per tag: a listing keeps them by the object
    /// they came from, and forgets a deleted tag's.
    #[test]
    fn a_listing_keeps_only_its_tags_times() {
        let dir = tempfile::tempdir().unwrap();
        let repo = open_repo(dir.path());
        git_dated(
            dir.path(),
            1_000_000_000,
            &["commit", "--allow-empty", "-m", "base"],
        );
        git_dated(dir.path(), 1_000_000_000, &["tag", "light"]);
        git_dated(
            dir.path(),
            1_500_000_000,
            &["tag", "-a", "-m", "release", "annotated"],
        );
        let list = || {
            repo.list_tags_cancellable_impl(&CancellationToken::new())
                .unwrap()
        };
        let kept = || repo.tag_time_cache.lock().unwrap().len();
        let first = list();
        // One entry per dated object: the commit and the tag object.
        assert_eq!(kept(), 2);
        assert_eq!(list(), first, "a kept time reads the same");
        git_dated(dir.path(), 1_500_000_000, &["tag", "-d", "annotated"]);
        assert_eq!(list().len(), 1);
        assert_eq!(kept(), 1);
    }

    #[test]
    fn parse_ls_remote_tag_names_skips_invalid_lines() {
        let output = "\
1111111111111111111111111111111111111111\trefs/tags/v1.0.0\n\
bad-line\n\
2222222222222222222222222222222222222222\trefs/heads/main\n\
3333333333333333333333333333333333333333\trefs/tags/v2.0.0\n";
        let names = parse_ls_remote_tag_names(output);
        assert_eq!(names.len(), 2);
        assert!(names.contains("v1.0.0"));
        assert!(names.contains("v2.0.0"));
    }

    #[test]
    fn parse_ls_remote_tags_assigns_remote_name() {
        let output = "\
aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\trefs/tags/release\n\
bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\trefs/tags/hotfix\n";
        let tags = parse_ls_remote_tags(output, "origin");
        assert_eq!(tags.len(), 2);
        assert_eq!(tags[0].remote, "origin");
        assert_eq!(tags[0].name, "release");
        assert_eq!(
            tags[0].target.as_ref(),
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        );
        assert_eq!(tags[1].name, "hotfix");
    }

    #[test]
    fn local_tags_to_prune_only_returns_tags_missing_from_remotes() {
        let local_output = "v1.0.0\nv1.1.0\nv2.0.0\n";
        let remote_tags: FxHashSet<String> = ["v1.0.0".to_string(), "v2.0.0".to_string()]
            .into_iter()
            .collect();
        let prune = local_tags_to_prune(local_output, &remote_tags);
        assert_eq!(prune, vec!["v1.1.0".to_string()]);
    }

    /// Only a walk that peels asks packed-refs whether an entry is a tag:
    /// branch lists and the refs fingerprint walk every ref unpeeled.
    #[test]
    fn an_unpeeled_ref_walk_looks_nothing_up_in_packed_refs() {
        use crate::refs::files::PACKED_TAG_LOOKUPS;
        use crate::test_support::{git_success, write_file};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_test_repo(root);
        write_file(root, "file.txt", "one\n");
        git_success(root, &["add", "."]);
        git_success(root, &["commit", "-qm", "one"]);
        for tag in ["a", "b", "c"] {
            git_success(root, &["tag", tag]);
        }
        git_success(root, &["pack-refs", "--all"]);
        let repo = gix::open(root).unwrap();
        let walk = |peel: bool| {
            PACKED_TAG_LOOKUPS.set(0);
            let view = crate::refs::view(&repo).unwrap();
            let tags = view.tags().unwrap();
            let tags = if peel { tags.peeled() } else { tags };
            let listed = tags.map(Result::unwrap).count();
            (listed, PACKED_TAG_LOOKUPS.get())
        };
        assert_eq!(walk(false), (3, 0));
        assert_eq!(walk(true), (3, 3));
    }

    /// A packed-refs file that records peeled tags says of every entry
    /// whether it is an annotated tag. Listing then reads no object: shown
    /// here by tags whose objects cannot be read at all.
    #[test]
    fn packed_tags_are_listed_without_reading_their_objects() {
        use crate::test_support::{git_stdout, git_success, write_file};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_test_repo(root);
        write_file(root, "file.txt", "one\n");
        git_success(root, &["add", "."]);
        git_success(root, &["commit", "-qm", "one"]);
        let kept = git_stdout(root, &["rev-parse", "HEAD"]);
        let tree = git_stdout(root, &["rev-parse", "HEAD^{tree}"]);
        // A commit nothing but its tag refers to, so that it can be removed.
        let lost = git_stdout(root, &["commit-tree", "-m", "lost", tree.trim()]);
        let (kept, lost) = (kept.trim(), lost.trim());
        git_success(root, &["tag", "light", kept]);
        git_success(root, &["tag", "-am", "annotated", "annotated", kept]);
        git_success(root, &["tag", "lost", lost]);
        git_success(root, &["pack-refs", "--all"]);
        let object = root.join(".git/objects").join(&lost[..2]).join(&lost[2..]);
        std::fs::remove_file(&object).unwrap();

        let list = || {
            open_repo(root)
                .list_tags_cancellable_impl(&CancellationToken::new())
                .map(|tags| {
                    tags.into_iter()
                        .map(|tag| (tag.name, tag.target.as_ref().to_owned()))
                        .collect::<Vec<_>>()
                })
        };
        let expected = [("annotated", kept), ("light", kept), ("lost", lost)]
            .map(|(name, target)| (name.to_owned(), target.to_owned()));
        assert_eq!(list().unwrap(), expected);

        // A loose ref in a packed entry's place: with the same value it
        // names what the entry names, an annotated tag here, and with another
        // the entry says nothing of it. Both are peeled as before.
        let tag_object = git_stdout(root, &["rev-parse", "refs/tags/annotated"]);
        std::fs::create_dir_all(root.join(".git/refs/tags")).unwrap();
        for name in ["annotated", "light"] {
            let loose = root.join(".git/refs/tags").join(name);
            std::fs::write(&loose, &tag_object).unwrap();
            assert_eq!(list().unwrap(), expected, "loose {name}");
            std::fs::remove_file(&loose).unwrap();
        }

        // A loose ref says nothing of its object, which is read to peel it.
        std::fs::write(root.join(".git/refs/tags/loose"), format!("{lost}\n")).unwrap();
        assert!(list().is_err());
        std::fs::remove_file(root.join(".git/refs/tags/loose")).unwrap();

        // Nor does a packed-refs file that does not record peeled tags.
        let packed = root.join(".git/packed-refs");
        let recorded = std::fs::read_to_string(&packed).unwrap();
        let (header, entries) = recorded.split_once('\n').unwrap();
        assert!(header.contains(" fully-peeled"), "{header}");
        std::fs::write(&packed, format!("# pack-refs with: sorted \n{entries}")).unwrap();
        assert!(list().is_err());
        // One that records them for tags alone says as much of a tag.
        std::fs::write(
            &packed,
            format!("# pack-refs with: peeled sorted \n{entries}"),
        )
        .unwrap();
        assert_eq!(list().unwrap(), expected);
    }

    #[test]
    fn cancelled_tag_listing_stops_early() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let repo = open_repo(tmp.path());
        let cancellation = CancellationToken::new();
        cancellation.cancel();

        let error = repo
            .list_tags_cancellable_impl(&cancellation)
            .expect_err("cancelled tag listing should fail");
        assert!(matches!(error.kind(), ErrorKind::Cancelled));
    }

    #[test]
    fn remote_tag_lookups_hold_at_four_and_leave_queued_remotes_on_cancellation() {
        use std::sync::{Mutex, mpsc};
        use std::time::Duration;

        let remotes = (0..9).map(|i| format!("fork-{i}")).collect::<Vec<_>>();
        let token = CancellationToken::new();
        let (started, arrivals) = mpsc::channel();
        let gate = Mutex::new(());
        std::thread::scope(|scope| {
            // Hold each lookup inside the callback until we cancel. Each
            // arrival therefore represents a distinct live lookup.
            let hold = gate.lock().unwrap();
            let listing = scope.spawn(|| {
                super::lookup_remote_tags(&remotes, &token, |remote| {
                    started.send(remote.to_owned()).unwrap();
                    drop(gate.lock().unwrap());
                    Vec::new()
                })
            });
            let active: FxHashSet<_> = (0..4)
                .map(|_| arrivals.recv_timeout(Duration::from_secs(5)).unwrap())
                .collect();
            let extra = arrivals.recv_timeout(Duration::from_millis(100));
            token.cancel();
            drop(hold);
            let error = listing.join().unwrap().unwrap_err();
            assert!(matches!(error.kind(), ErrorKind::Cancelled));
            assert_eq!(active.len(), 4);
            assert_eq!(extra, Err(mpsc::RecvTimeoutError::Timeout));
            assert!(arrivals.try_recv().is_err(), "started a queued remote");
        });
    }

    #[test]
    fn cancelled_remote_tag_listing_stops_early() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let repo = open_repo(tmp.path());
        let cancellation = CancellationToken::new();
        cancellation.cancel();

        let error = repo
            .list_remote_tags_cancellable_impl(&cancellation)
            .expect_err("cancelled remote tag listing should fail");
        assert!(matches!(error.kind(), ErrorKind::Cancelled));
    }
}
