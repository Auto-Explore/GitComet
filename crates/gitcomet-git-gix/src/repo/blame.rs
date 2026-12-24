use super::{
    GixRepo, bstr_to_arc_str,
    conflict_stages::{
        gix_index_stage_blob_bytes_optional, gix_index_stage_exists, gix_index_stage_mode_optional,
    },
    maintenance::was_killed,
    oid_to_arc_str,
};
use crate::util::{
    bytes_to_text_preserving_utf8, git_command_timeout, path_buf_from_git_bytes,
    push_literal_paths, run_git_capture_bytes, run_git_with_output, run_git_with_stdin_capture,
};
use gitcomet_core::domain::{DiffArea, is_uncommitted_commit_id};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{BlameLine, CommandOutput, ConflictSide, Result};
use rustc_hash::FxHashMap;
use std::collections::hash_map::Entry;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) mod cache;

struct BlameCommitMetadata {
    commit_id_text: Arc<str>,
    author: Arc<str>,
    author_time_unix: Option<i64>,
    summary: Arc<str>,
    body: Option<Arc<str>>,
    prior_exists: bool,
}

/// Whether `path` exists in the tree of `commit`'s first parent. Returns
/// `false` for root commits (no parent) or when the path is absent there,
/// which is exactly when navigating to the parent revision is a dead end.
fn file_exists_at_first_parent(
    repo: &gix::Repository,
    commit: &gix::Commit<'_>,
    path: &Path,
) -> bool {
    let Some(parent_id) = commit.parent_ids().next() else {
        return false;
    };
    tree_contains_path(repo, parent_id.detach(), path)
}

/// Whether `path` resolves to an entry in the tree of object `id`. Returns
/// `false` if the object can't be found, isn't tree-ish, or lacks the path.
fn tree_contains_path(repo: &gix::Repository, id: gix::ObjectId, path: &Path) -> bool {
    let Ok(object) = repo.find_object(id) else {
        return false;
    };
    let Ok(tree) = object.peel_to_tree() else {
        return false;
    };
    matches!(tree.lookup_entry_by_path(path), Ok(Some(entry)) if !entry.mode().is_tree())
}

/// Whether `path` exists in the tree of the current `HEAD`. Returns `false`
/// when there is no `HEAD` (unborn branch) or the path is absent there — exactly
/// when `git blame` would fail with "no such path ... in HEAD" because the file
/// has no committed history and all of its lines are local changes.
fn path_exists_at_head(repo: &gix::Repository, path: &Path) -> Result<bool> {
    let Some(id) = crate::refs::head_oid(repo)? else {
        return Ok(false);
    };
    Ok(tree_contains_path(repo, id, path))
}

/// Read the staged (index) content for `path` to blame. This is normally the
/// stage-0 blob, but a merge-conflicted file has no stage-0 entry — only the
/// base/ours/theirs stages (1/2/3). In that case fall back to "ours" (stage 2),
/// then "theirs" (stage 3), so toggling blame on the staged side of a conflicted
/// file still produces a blame instead of erroring with "no staged content".
fn staged_blob_for_blame(repo: &gix::Repository, path: &Path) -> Result<Vec<u8>> {
    for stage in [0u8, 2, 3] {
        if let Some(bytes) = gix_index_stage_blob_bytes_optional(repo, path, stage)? {
            return Ok(bytes);
        }
    }
    Err(Error::new(ErrorKind::Backend(format!(
        "no staged content for {}",
        path.display()
    ))))
}

/// Build an all-"Not Committed Yet" blame for `contents`, used for a file with no
/// committed history (newly added / untracked) where every line is local. The
/// all-zero object id matches what `git blame --porcelain` emits for
/// uncommitted lines, so the UI treats these rows the same way.
fn synthesize_uncommitted_blame(contents: &[u8], null_id: gix::ObjectId) -> Vec<BlameLine> {
    const NOT_COMMITTED: &str = "Not Committed Yet";

    let commit_id: Arc<str> = Arc::from(null_id.to_string());
    let author: Arc<str> = Arc::from(NOT_COMMITTED);
    blame_blob_lines(contents)
        .map(|line| BlameLine {
            commit_id: commit_id.clone(),
            author: author.clone(),
            author_time_unix: None,
            summary: author.clone(),
            body: None,
            line: blame_line_text(line),
            prior_exists: false,
            source_path: None,
            // The file has no committed base, so there is no parent to open.
            prior_commit: None,
        })
        .collect()
}

/// Detect rename tracking configuration (`diff.renames` / `diff.renameLimit`),
/// falling back to git's defaults (rename detection on at 50% similarity, copy
/// detection off) when unconfigured.
///
/// Returns `None` to disable rename tracking when `diff.renames` is explicitly
/// set to a false value. This relies on the gix_blame / gix_diff contract where
/// `Options.rewrites: None` means "no rewrite/rename tracking" while
/// `Some(Rewrites { .. })` enables it. Compilation will catch a signature
/// change (e.g. the type becoming non-optional) but a silent semantic change
/// (e.g. `None` reinterpreted as "use defaults") would go unnoticed at build
/// time.
fn configured_rewrites(repo: &gix::Repository) -> Option<gix::diff::Rewrites> {
    use gix::diff::rewrites::Copies;

    let default = gix::diff::Rewrites::default();
    let snapshot = repo.config_snapshot();
    // `diff.renames` is a boolean, except for the special `copies`/`copy` values
    // that also enable copy detection. Read it as a raw string so both forms are
    // handled the way git does.
    let copies = match snapshot.string("diff.renames") {
        None => None,
        Some(value) => match value.to_ascii_lowercase().as_slice() {
            b"copy" | b"copies" => Some(Copies::default()),
            b"false" | b"no" | b"off" | b"0" => return None,
            _ => None,
        },
    };
    // gix skips rename detection entirely once the number of add/delete
    // permutations exceeds `limit`, so a single large rename commit (e.g. a
    // repo-wide move touching thousands of files) would silently break the
    // rename chain. Default to unlimited (0) so following stays reliable;
    // honor an explicit `diff.renameLimit` when the user set one.
    let limit = snapshot
        .integer("diff.renameLimit")
        .and_then(|value| usize::try_from(value).ok())
        .unwrap_or(0);

    Some(gix::diff::Rewrites {
        copies,
        limit,
        ..default
    })
}

fn blame_commit_metadata<'a>(
    repo: &gix::Repository,
    cache: &'a mut FxHashMap<(gix::ObjectId, Option<PathBuf>), BlameCommitMetadata>,
    commit_id: gix::ObjectId,
    source_path: Option<&Path>,
    blamed_path: &Path,
) -> Result<&'a BlameCommitMetadata> {
    match cache.entry((commit_id, source_path.map(Path::to_path_buf))) {
        Entry::Occupied(entry) => Ok(entry.into_mut()),
        Entry::Vacant(entry) => {
            let commit = repo.find_commit(commit_id).map_err(|e| {
                Error::new(ErrorKind::Backend(format!(
                    "gix find_commit {commit_id}: {e}"
                )))
            })?;

            // For a renamed file we must check whether the *historical* path (the
            // file's name at this commit) existed in the first parent, not the
            // current name which may not exist in that older tree.
            let prior_exists =
                file_exists_at_first_parent(repo, &commit, source_path.unwrap_or(blamed_path));

            let (author, author_time_unix) = match commit.author() {
                Ok(signature) => (
                    bstr_to_arc_str(signature.name.as_ref()),
                    signature.time().ok().map(|time| time.seconds),
                ),
                Err(_) => (Arc::<str>::default(), None),
            };
            // Split subject from body the way git itself does, via gix's message
            // parser: the subject is the whole first paragraph (folded into one
            // line, so a multi-line subject keeps every line) and the body is
            // everything after the blank-line separator. Hand-rolling this with a
            // `\n\n` scan dropped middle subject lines and missed CRLF separators.
            let message = commit.message().ok();
            let summary = message
                .as_ref()
                .map(|m| {
                    let folded = m.summary();
                    let bytes: &[u8] = &folded;
                    bstr_to_arc_str(bytes)
                })
                .unwrap_or_default();
            let body = message.as_ref().and_then(|m| m.body).and_then(|b| {
                let bytes: &[u8] = b;
                let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
                let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
                (!bytes.is_empty()).then(|| bstr_to_arc_str(bytes))
            });

            Ok(entry.insert(BlameCommitMetadata {
                commit_id_text: oid_to_arc_str(&commit_id),
                author,
                author_time_unix,
                summary,
                body,
                prior_exists,
            }))
        }
    }
}

fn blame_line_text(bytes: &[u8]) -> String {
    let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes_to_text_preserving_utf8(bytes),
    }
}

struct BlameBlobLines<'a> {
    blob: &'a [u8],
    cursor: usize,
}

impl<'a> Iterator for BlameBlobLines<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<Self::Item> {
        if self.cursor >= self.blob.len() {
            return None;
        }

        let start = self.cursor;
        let remaining = &self.blob[start..];
        if let Some(offset) = remaining.iter().position(|byte| *byte == b'\n') {
            let end = start + offset + 1;
            self.cursor = end;
            Some(&self.blob[start..end])
        } else {
            self.cursor = self.blob.len();
            Some(&self.blob[start..])
        }
    }
}

fn blame_blob_lines(blob: &[u8]) -> BlameBlobLines<'_> {
    BlameBlobLines { blob, cursor: 0 }
}

fn is_hex_object_id(token: &str) -> bool {
    // SHA-1 ids are 40 hex chars, SHA-256 ids are 64. Accept both so blame
    // parsing works on repositories using either object format.
    matches!(token.len(), 40 | 64) && token.bytes().all(|b| b.is_ascii_hexdigit())
}

/// What `git blame --porcelain` says about a commit, and the origin it last
/// gave for that commit's lines.
#[derive(Default)]
struct PorcelainCommit {
    id: Arc<str>,
    author: Option<Arc<str>>,
    author_time_unix: Option<i64>,
    summary: Option<Arc<str>>,
    origin: PorcelainOrigin,
}

/// Where a group of lines came from: the file's name at the commit, and the
/// revision before it.
#[derive(Default)]
struct PorcelainOrigin {
    prior_exists: bool,
    prior_commit: Option<Arc<str>>,
    /// Set only when the name differs from the blamed path.
    source_path: Option<PathBuf>,
}

/// Parse `git blame --porcelain` output into per-line blame entries.
///
/// Git describes a commit the first time it appears and names only its id
/// afterwards, so each `\t`-prefixed content line takes its attribution from
/// the record kept for the id in the header before it. `previous` and
/// `filename` come again for a commit whose lines come from several paths, and
/// replace the origin kept for it. `--line-porcelain` output, which repeats
/// everything before every line, parses the same way. The all-zero object id
/// marks a line that is not yet committed; those are surfaced as "Not Committed
/// Yet".
fn parse_blame_porcelain(output: &[u8], blamed_path: &Path) -> Vec<BlameLine> {
    let not_committed: Arc<str> = Arc::from("Not Committed Yet");
    let empty: Arc<str> = Arc::from("");

    let mut lines: Vec<BlameLine> = Vec::new();
    let mut commits: Vec<PorcelainCommit> = Vec::new();
    let mut commit_by_id: FxHashMap<&str, usize> = FxHashMap::default();
    let mut current: Option<usize> = None;
    // The first origin line after a header starts a new origin for its commit.
    let mut origin_started = false;

    for raw_line in output.split(|b| *b == b'\n') {
        if raw_line.first() == Some(&b'\t') {
            let text = blame_line_text(&raw_line[1..]);
            let Some(commit) = current.map(|ix| &commits[ix]) else {
                lines.push(BlameLine {
                    commit_id: empty.clone(),
                    author: empty.clone(),
                    author_time_unix: None,
                    summary: empty.clone(),
                    body: None,
                    line: text,
                    prior_exists: false,
                    source_path: None,
                    prior_commit: None,
                });
                continue;
            };
            // An uncommitted line has no history: its `previous` is the base
            // revision to open for "view file at parent commit", and a
            // `filename` that differs says nothing about a rename. A committed
            // line resolves its parent from `commit_id`; a differing `filename`
            // is the name to navigate with at that commit.
            lines.push(if is_uncommitted_commit_id(&commit.id) {
                BlameLine {
                    commit_id: commit.id.clone(),
                    author: not_committed.clone(),
                    author_time_unix: None,
                    summary: not_committed.clone(),
                    body: None,
                    line: text,
                    prior_exists: false,
                    source_path: None,
                    prior_commit: commit.origin.prior_commit.clone(),
                }
            } else {
                BlameLine {
                    commit_id: commit.id.clone(),
                    author: commit.author.clone().unwrap_or_else(|| empty.clone()),
                    author_time_unix: commit.author_time_unix,
                    summary: commit.summary.clone().unwrap_or_else(|| empty.clone()),
                    body: None,
                    line: text,
                    prior_exists: commit.origin.prior_exists,
                    source_path: commit.origin.source_path.clone(),
                    prior_commit: None,
                }
            });
            continue;
        }

        // The two lines naming a path are read as bytes, before the UTF-8
        // decode below would drop one naming a non-UTF-8 path.
        let origin_line = raw_line
            .strip_prefix(b"filename ")
            .map(|rest| (true, rest))
            .or_else(|| {
                raw_line
                    .strip_prefix(b"previous ")
                    .map(|rest| (false, rest))
            });
        if let Some((is_filename, rest)) = origin_line {
            let Some(commit) = current.map(|ix| &mut commits[ix]) else {
                continue;
            };
            if !origin_started {
                commit.origin = PorcelainOrigin::default();
                origin_started = true;
            }
            if is_filename {
                // `core.quotePath=false` leaves bytes outside ASCII as they are; a
                // name with a quote, a backslash or a control character is still
                // C-quoted, and read raw it never equals the blamed path.
                let name: Vec<u8> = match gix::quote::ansi_c::undo(rest.into()) {
                    Ok((name, _)) => name.into_owned().into(),
                    Err(_) => rest.to_vec(),
                };
                commit.origin.source_path = path_buf_from_git_bytes(&name, "git blame filename")
                    .ok()
                    .filter(|path| path.as_path() != blamed_path);
            } else {
                commit.origin.prior_exists = true;
                // `previous <sha> <path>`: keep the sha so an uncommitted line
                // can navigate to the revision it was edited from.
                commit.origin.prior_commit = rest
                    .split(|byte| *byte == b' ')
                    .next()
                    .and_then(|sha| std::str::from_utf8(sha).ok())
                    .filter(|sha| is_hex_object_id(sha))
                    .map(Arc::from);
            }
            continue;
        }

        let Ok(line_str) = std::str::from_utf8(raw_line) else {
            continue;
        };
        let (key, rest) = match line_str.split_once(' ') {
            Some((key, rest)) => (key, rest),
            None => (line_str, ""),
        };
        if is_hex_object_id(key) {
            let ix = *commit_by_id.entry(key).or_insert_with(|| {
                commits.push(PorcelainCommit {
                    id: Arc::from(key),
                    ..PorcelainCommit::default()
                });
                commits.len() - 1
            });
            current = Some(ix);
            origin_started = false;
            continue;
        }
        let Some(commit) = current.map(|ix| &mut commits[ix]) else {
            continue;
        };
        match key {
            "author" => commit.author = Some(Arc::from(rest)),
            "author-time" => commit.author_time_unix = rest.trim().parse::<i64>().ok(),
            "summary" => commit.summary = Some(Arc::from(rest)),
            _ => {}
        }
    }

    lines
}

impl GixRepo {
    pub(super) fn blame_file_impl(&self, path: &Path, rev: Option<&str>) -> Result<Vec<BlameLine>> {
        let (repo, generation) = {
            let store = self.store.read().expect("repo store");
            (store.repo.to_thread_local(), store.generation)
        };
        let spec = rev.unwrap_or("HEAD");
        let suspect = crate::refs::resolve_required(&repo, spec)
            .map_err(|e| {
                Error::new(ErrorKind::Backend(format!("gix rev-parse {spec}: {e}"))).with_source(e)
            })?
            .detach();
        let options = cache::WholeFileOptions {
            algorithm: repo.diff_algorithm().map_err(|error| {
                Error::new(ErrorKind::Backend(format!(
                    "gix blame {}: {error}",
                    path.display()
                )))
            })?,
            rewrites: configured_rewrites(&repo),
        };
        let ignore_lists = self.blame_ignore_lists(&repo);
        let key = || cache::Key::read(&repo, generation, suspect, path, options, &ignore_lists);
        let before = key();
        if let Some(key) = &before {
            let cached = self
                .committed_blame
                .lock()
                .expect("committed blame")
                .get(key);
            if let Some(lines) = cached {
                return Ok((*lines).clone());
            }
        }
        // Git's blame can follow copied lines, but not a copied file.
        let copies = options.rewrites.is_some_and(|r| r.copies.is_some());
        let by_git = (!copies).then(|| self.committed_blame_lines(&repo, path, suspect, options));
        let lines = match by_git {
            Some(Ok(lines)) => lines,
            Some(Err(error)) if was_killed(error.kind()) => return Err(error),
            // Git fails if this repository lacks the `blame.ignoreRevsFile`.
            _ => Self::committed_blame_lines_by_gix(&repo, path, suspect, options)?,
        };
        if let Some(before) = before
            && key().as_ref() == Some(&before)
        {
            let lines = Arc::new(lines);
            if let Some(entry) = cache::Entry::new(before, &lines) {
                let evicted = self
                    .committed_blame
                    .lock()
                    .expect("committed blame")
                    .insert(entry);
                drop(evicted);
            }
            return Ok(Arc::unwrap_or_clone(lines));
        }
        Ok(lines)
    }

    /// The files that may list revisions for `git blame` to look behind. Git 2.98
    /// reads the first by itself.
    fn blame_ignore_lists(&self, repo: &gix::Repository) -> [PathBuf; 2] {
        let configured = repo
            .config_snapshot()
            .trusted_path("blame.ignoreRevsFile")
            .ok()
            .flatten()
            .unwrap_or_default();
        [Path::new(".git-blame-ignore-revs"), &configured].map(|list| self.spec.workdir.join(list))
    }

    /// Git says which commit each line comes from. What is shown of the commit is
    /// read from its object, as the porcelain output has no message body.
    fn committed_blame_lines(
        &self,
        repo: &gix::Repository,
        path: &Path,
        suspect: gix::ObjectId,
        options: cache::WholeFileOptions,
    ) -> Result<Vec<BlameLine>> {
        let mut cmd = self.blame_porcelain_cmd();
        if options.rewrites.is_none() {
            // Git's own blame follows renames whatever `diff.renames` says.
            cmd.arg("--no-follow");
        }
        cmd.arg(suspect.to_string()).arg("--").arg(path);
        let output = run_git_capture_bytes(cmd, "git blame --porcelain")?;
        let mut lines = parse_blame_porcelain(&output, path);
        let mut metadata_cache = FxHashMap::default();
        for group in lines.chunk_by_mut(|line, next| {
            line.commit_id == next.commit_id && line.source_path == next.source_path
        }) {
            let commit_id = gix::ObjectId::from_hex(group[0].commit_id.as_bytes())
                .map_err(|e| Error::new(ErrorKind::Backend(format!("git blame: {e}"))))?;
            let source_path = group[0].source_path.clone();
            let metadata = blame_commit_metadata(
                repo,
                &mut metadata_cache,
                commit_id,
                source_path.as_deref(),
                path,
            )?;
            for line in group {
                line.commit_id = metadata.commit_id_text.clone();
                line.author = metadata.author.clone();
                line.author_time_unix = metadata.author_time_unix;
                line.summary = metadata.summary.clone();
                line.body = metadata.body.clone();
                line.prior_exists = metadata.prior_exists;
            }
        }
        Ok(lines)
    }

    fn blame_porcelain_cmd(&self) -> std::process::Command {
        let mut cmd = self.git_workdir_cmd();
        // `core.quotePath=false` leaves bytes outside ASCII raw in the porcelain
        // paths; `parse_blame_porcelain` undoes the quoting Git still applies.
        cmd.args(["-c", "core.quotePath=false"])
            .args(["blame", "--no-textconv", "--porcelain"]);
        cmd
    }

    /// For what Git cannot answer. gix can lose a line where unrelated histories
    /// meet, fails in shallow clones and needs gigabytes for some large files.
    fn committed_blame_lines_by_gix(
        repo: &gix::Repository,
        path: &Path,
        suspect: gix::ObjectId,
        options: cache::WholeFileOptions,
    ) -> Result<Vec<BlameLine>> {
        const BLOB_LINE_MISMATCH: &str = "gix blame blob line count did not match blame entries";
        let git_path = gix::path::os_str_into_bstr(path.as_os_str())
            .map(gix::path::to_unix_separators_on_windows)
            .map_err(|_| Error::new(ErrorKind::Unsupported("path is not valid UTF-8")))?;
        let outcome = match repo.blame_file(git_path.as_ref(), suspect, options.gix()) {
            Ok(outcome) => outcome,
            Err(e) => {
                let msg = format!("gix blame {}: {e}", path.display());
                return Err(Error::new(ErrorKind::Backend(msg)));
            }
        };

        let mut metadata_cache = FxHashMap::default();
        let total_lines = outcome
            .entries
            .last()
            .map(|entry| entry.start_in_blamed_file as usize + entry.len.get() as usize)
            .unwrap_or_default();
        let mut lines = Vec::with_capacity(total_lines);
        let mut blob_lines = blame_blob_lines(&outcome.blob);
        let mut blob_line_ix = 0usize;
        for entry in &outcome.entries {
            let entry_start = entry.start_in_blamed_file as usize;
            let entry_len = entry.len.get() as usize;
            while blob_line_ix < entry_start {
                if blob_lines.next().is_none() {
                    return Err(Error::new(ErrorKind::Backend(
                        BLOB_LINE_MISMATCH.to_string(),
                    )));
                }
                blob_line_ix += 1;
            }
            // When rename tracking attributes a hunk to a commit where the file
            // had a different name, `source_file_name` is that historical path.
            let source_path = entry
                .source_file_name
                .as_ref()
                .map(|name| {
                    crate::util::path_buf_from_git_bytes(name.as_ref(), "gix blame source path")
                })
                .transpose()?
                .filter(|source| source.as_path() != path);
            let metadata = blame_commit_metadata(
                repo,
                &mut metadata_cache,
                entry.commit_id,
                source_path.as_deref(),
                path,
            )?;
            for _ in 0..entry_len {
                let Some(line) = blob_lines.next() else {
                    return Err(Error::new(ErrorKind::Backend(
                        BLOB_LINE_MISMATCH.to_string(),
                    )));
                };
                blob_line_ix += 1;
                lines.push(BlameLine {
                    commit_id: metadata.commit_id_text.clone(),
                    author: metadata.author.clone(),
                    author_time_unix: metadata.author_time_unix,
                    summary: metadata.summary.clone(),
                    body: metadata.body.clone(),
                    line: blame_line_text(line),
                    prior_exists: metadata.prior_exists,
                    source_path: source_path.clone(),
                    // Committed lines resolve their parent from `commit_id`.
                    prior_commit: None,
                });
            }
        }
        Ok(lines)
    }

    /// Blame the working-tree content shown on the new side of a staged/unstaged
    /// diff via `git blame --porcelain`. Staged blobs and files renamed in the
    /// index use `--contents -` against their path in HEAD. Lines outside
    /// committed history come back as "Not Committed Yet" entries.
    pub(super) fn blame_worktree_file_impl(
        &self,
        path: &Path,
        area: DiffArea,
    ) -> Result<Vec<BlameLine>> {
        let repo = self.repo();
        let at_head = path_exists_at_head(&repo, path)?;

        let mut cmd = self.blame_porcelain_cmd();
        if area == DiffArea::Unstaged && at_head {
            cmd.arg("--").arg(path);
            return Ok(parse_blame_porcelain(
                &run_git_capture_bytes(cmd, "git blame --porcelain")?,
                path,
            ));
        }
        let contents = match area {
            DiffArea::Staged => staged_blob_for_blame(&repo, path)?,
            DiffArea::Unstaged => {
                let abs_path = self.spec.workdir.join(path);
                fs::read(&abs_path).map_err(|error| {
                    Error::from(error).with_context("read worktree blame content", Some(&abs_path))
                })?
            }
        };
        let source = if !at_head && gix_index_stage_exists(&repo, path, 0)? {
            self.staged_rename_source(path)
        } else {
            None
        };
        if !at_head && source.is_none() {
            return Ok(synthesize_uncommitted_blame(
                &contents,
                repo.object_hash().null(),
            ));
        }
        cmd.args(["--contents", "-", "--"])
            .arg(source.as_deref().unwrap_or(path));
        let output = run_git_with_stdin_capture(
            cmd,
            contents,
            "git blame --contents",
            git_command_timeout(),
            None,
        )?;
        let mut lines = parse_blame_porcelain(&output, path);
        if let Some(source) = source {
            for line in &mut lines {
                if line.prior_commit.is_some() {
                    line.source_path = Some(source.clone());
                }
            }
        }
        Ok(lines)
    }

    pub(super) fn checkout_conflict_side_impl(
        &self,
        path: &Path,
        side: ConflictSide,
    ) -> Result<CommandOutput> {
        let desired_stage = match side {
            ConflictSide::Ours => 2,
            ConflictSide::Theirs => 3,
        };

        let repo = self.repo();

        if !gix_index_stage_exists(&repo, path, desired_stage)? {
            let mut rm = self.git_workdir_cmd();
            rm.arg("rm");
            push_literal_paths(&mut rm, [path]);
            return run_git_with_output(rm, "git rm --");
        }

        let mut checkout = self.git_workdir_cmd();
        checkout.arg("checkout");
        match side {
            ConflictSide::Ours => {
                checkout.arg("--ours");
            }
            ConflictSide::Theirs => {
                checkout.arg("--theirs");
            }
        }
        push_literal_paths(&mut checkout, [path]);
        let checkout_out = run_git_with_output(checkout, "git checkout --ours/--theirs")?;

        let mut add = self.git_workdir_cmd();
        add.arg("add");
        push_literal_paths(&mut add, [path]);
        let add_out = run_git_with_output(add, "git add --")?;

        Ok(CommandOutput {
            command: checkout_out.command,
            stdout: [checkout_out.stdout, add_out.stdout]
                .into_iter()
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
            stderr: [checkout_out.stderr, add_out.stderr]
                .into_iter()
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
            exit_code: add_out.exit_code.or(checkout_out.exit_code),
        })
    }

    pub(super) fn accept_conflict_deletion_impl(&self, path: &Path) -> Result<CommandOutput> {
        let mut rm = self.git_workdir_cmd();
        rm.arg("rm");
        push_literal_paths(&mut rm, [path]);
        run_git_with_output(rm, "git rm --")
    }

    pub(super) fn checkout_conflict_base_impl(&self, path: &Path) -> Result<CommandOutput> {
        let repo = self.repo();
        match gix_index_stage_mode_optional(&repo, path, 1)? {
            None => {
                return Err(Error::new(ErrorKind::Backend(format!(
                    "base conflict stage is not available for {}",
                    path.display()
                ))));
            }
            // checkout-index skips a gitlink and the `git add` below would
            // then record whatever the submodule has checked out.
            Some(mode) if mode == gix::index::entry::Mode::COMMIT => {
                return Err(Error::new(ErrorKind::Backend(format!(
                    "{} is a submodule conflict; take a side instead of the base",
                    path.display()
                ))));
            }
            Some(_) => {}
        }
        // Write the stage the way a checkout does: replacing a symlink in the
        // worktree rather than writing through it, as a symlink when the base
        // is one, and through the smudge filters and eol rules.
        let mut checkout = self.git_workdir_cmd();
        checkout
            .args(["checkout-index", "-f", "--stage=1", "--"])
            .arg(path);
        let checkout_out = run_git_with_output(checkout, "git checkout-index --stage=1")?;

        let mut add = self.git_workdir_cmd();
        add.arg("add");
        push_literal_paths(&mut add, [path]);
        let add_out = run_git_with_output(add, "git add --")?;

        Ok(CommandOutput::combine(
            format!(
                "git checkout-index --stage=1 {} + git add --",
                path.display()
            ),
            &[checkout_out, add_out],
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{git_success, open_gix};

    #[test]
    fn blame_line_text_trims_crlf_and_lf() {
        assert_eq!(blame_line_text(b"hello\n"), "hello");
        assert_eq!(blame_line_text(b"hello\r\n"), "hello");
        assert_eq!(blame_line_text(b"hello"), "hello");
    }

    #[test]
    fn blame_blob_lines_preserves_terminators_and_final_line() {
        let blob = b"first\nsecond\r\nthird";
        let lines = blame_blob_lines(blob).collect::<Vec<_>>();
        assert_eq!(
            lines,
            vec![&b"first\n"[..], &b"second\r\n"[..], &b"third"[..]]
        );
    }

    #[test]
    fn blame_blob_lines_is_empty_for_empty_blob() {
        assert_eq!(blame_blob_lines(b"").count(), 0);
    }

    #[test]
    fn parse_blame_porcelain_handles_committed_and_uncommitted_lines() {
        // `git blame --line-porcelain` repeats the full commit header before
        // each content line. The all-zero object id marks an uncommitted line.
        let output = concat!(
            "1111111111111111111111111111111111111111 1 1 1\n",
            "author Ada Lovelace\n",
            "author-mail <ada@example.com>\n",
            "author-time 1700000000\n",
            "author-tz +0000\n",
            "summary initial commit\n",
            "previous 0000000000000000000000000000000000000001 src/lib.rs\n",
            "filename src/lib.rs\n",
            "\tcommitted line\n",
            "0000000000000000000000000000000000000000 2 2 1\n",
            "author Not Committed Yet\n",
            "author-mail <not.committed.yet>\n",
            "author-time 1700000100\n",
            "author-tz +0000\n",
            "summary Version of src/lib.rs from src/lib.rs\n",
            "previous 1111111111111111111111111111111111111111 src/lib.rs\n",
            "filename src/lib.rs\n",
            "\tuncommitted line\n",
        );

        let lines = parse_blame_porcelain(output.as_bytes(), std::path::Path::new("src/lib.rs"));
        assert_eq!(lines.len(), 2);

        let committed = &lines[0];
        assert_eq!(
            committed.commit_id.as_ref(),
            "1111111111111111111111111111111111111111"
        );
        assert_eq!(committed.author.as_ref(), "Ada Lovelace");
        assert_eq!(committed.author_time_unix, Some(1700000000));
        assert_eq!(committed.summary.as_ref(), "initial commit");
        assert_eq!(committed.line, "committed line");
        assert!(committed.prior_exists);
        // `filename` equals the blamed path, so there is no distinct historical path.
        assert_eq!(committed.source_path, None);
        // Committed lines navigate to their parent via `commit_id`, not `prior_commit`.
        assert_eq!(committed.prior_commit, None);

        let uncommitted = &lines[1];
        assert_eq!(
            uncommitted.commit_id.as_ref(),
            "0000000000000000000000000000000000000000"
        );
        assert_eq!(uncommitted.author.as_ref(), "Not Committed Yet");
        assert_eq!(uncommitted.summary.as_ref(), "Not Committed Yet");
        assert_eq!(uncommitted.author_time_unix, None);
        assert_eq!(uncommitted.line, "uncommitted line");
        assert!(!uncommitted.prior_exists);
        assert_eq!(uncommitted.source_path, None);
        // The porcelain `previous` sha is the base revision to open for
        // "view file at parent commit" on the uncommitted line.
        assert_eq!(
            uncommitted.prior_commit.as_deref(),
            Some("1111111111111111111111111111111111111111")
        );
    }

    /// Git C-quotes a `filename` holding a quote, a backslash or a control
    /// character. Read raw, it differed from the blamed path, and every
    /// committed line looked as if it came from a file renamed since.
    #[test]
    fn parse_blame_porcelain_unquotes_the_filename() {
        let line = |filename: &str| {
            format!(
                "1111111111111111111111111111111111111111 1 1 1\n\
                 author Ada Lovelace\n\
                 summary initial commit\n\
                 filename {filename}\n\
                 \tcommitted line\n"
            )
        };
        for (blamed, filename, source) in [
            ("tab\ta \"b\".txt", r#""tab\ta \"b\".txt""#, None),
            ("new.txt", r#""old\\name.txt""#, Some("old\\name.txt")),
            ("new.txt", "old name.txt", Some("old name.txt")),
            // Not a quoted name: kept as Git wrote it.
            ("new.txt", r#""unterminated"#, Some("\"unterminated")),
        ] {
            let lines = parse_blame_porcelain(line(filename).as_bytes(), Path::new(blamed));
            assert_eq!(
                lines[0].source_path.as_deref(),
                source.map(Path::new),
                "{filename}"
            );
        }
    }

    /// With `core.quotePath=false` the `previous` path is raw; one that is not
    /// UTF-8 still gives the line its prior revision.
    #[test]
    fn parse_blame_porcelain_reads_previous_whatever_its_path() {
        let mut output = Vec::new();
        for sha in [
            "1111111111111111111111111111111111111111",
            "0000000000000000000000000000000000000000",
        ] {
            output.extend_from_slice(format!("{sha} 1 1 1\nsummary edit\n").as_bytes());
            output.extend_from_slice(
                b"previous 2222222222222222222222222222222222222222 docs/\xff-old.md\n",
            );
            output.extend_from_slice(b"filename docs/new.md\n\tline\n");
        }
        let lines = parse_blame_porcelain(&output, Path::new("docs/new.md"));
        assert!(
            lines[0].prior_exists,
            "the committed line has a prior revision"
        );
        assert_eq!(
            lines[1].prior_commit.as_deref(),
            Some("2222222222222222222222222222222222222222"),
            "the uncommitted line's base"
        );
    }

    #[test]
    fn is_hex_object_id_accepts_sha1_and_sha256_widths() {
        assert!(is_hex_object_id(&"a".repeat(40))); // SHA-1
        assert!(is_hex_object_id(&"a".repeat(64))); // SHA-256
        // Other lengths and non-hex tokens are not object ids.
        assert!(!is_hex_object_id(&"a".repeat(39)));
        assert!(!is_hex_object_id(&"a".repeat(41)));
        assert!(!is_hex_object_id(&"a".repeat(63)));
        assert!(!is_hex_object_id("author"));
        assert!(!is_hex_object_id(&"g".repeat(40)));
    }

    #[test]
    fn parse_blame_porcelain_recognizes_sha256_commit_ids() {
        // On a SHA-256 repository the per-line commit-id header is 64 hex chars;
        // it must be recognized so the committed line keeps its attribution
        // instead of falling through with an empty commit id.
        let sha256 = "a".repeat(64);
        let output = format!(
            concat!(
                "{sha} 1 1 1\n",
                "author Ada Lovelace\n",
                "author-time 1700000000\n",
                "summary initial commit\n",
                "filename src/lib.rs\n",
                "\tcommitted line\n",
            ),
            sha = sha256
        );

        let lines = parse_blame_porcelain(output.as_bytes(), std::path::Path::new("src/lib.rs"));
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].commit_id.as_ref(), sha256);
        assert_eq!(lines[0].author.as_ref(), "Ada Lovelace");
        assert_eq!(lines[0].summary.as_ref(), "initial commit");
        assert_eq!(lines[0].author_time_unix, Some(1700000000));
    }

    #[test]
    fn synthesize_uncommitted_blame_marks_every_line_local() {
        // A newly added file with no committed history: every line is surfaced as
        // an uncommitted ("Not Committed Yet") entry with the all-zero object id
        // and no parent revision to navigate to.
        let lines =
            synthesize_uncommitted_blame(b"first\nsecond\nthird", gix::hash::Kind::Sha1.null());
        assert_eq!(lines.len(), 3);
        assert_eq!(
            lines.iter().map(|l| l.line.as_str()).collect::<Vec<_>>(),
            vec!["first", "second", "third"]
        );
        for line in &lines {
            assert_eq!(
                line.commit_id.as_ref(),
                "0000000000000000000000000000000000000000"
            );
            assert_eq!(line.author.as_ref(), "Not Committed Yet");
            assert_eq!(line.summary.as_ref(), "Not Committed Yet");
            assert_eq!(line.author_time_unix, None);
            assert!(!line.prior_exists);
            assert_eq!(line.prior_commit, None);
            assert_eq!(line.source_path, None);
        }
    }

    #[test]
    fn synthesize_uncommitted_blame_is_empty_for_empty_file() {
        assert!(synthesize_uncommitted_blame(b"", gix::hash::Kind::Sha1.null()).is_empty());
    }

    #[test]
    fn parse_blame_porcelain_surfaces_historical_path_on_rename() {
        // A committed line whose `filename` differs from the blamed path predates a
        // rename and must surface that historical name; a same-name line must not;
        // an uncommitted line never carries a historical path even if `filename`
        // differs.
        let output = concat!(
            "1111111111111111111111111111111111111111 1 1 1\n",
            "author Ada Lovelace\n",
            "author-time 1700000000\n",
            "summary rename era\n",
            "filename old/dir/lib.rs\n",
            "\trenamed line\n",
            "2222222222222222222222222222222222222222 2 2 1\n",
            "author Ada Lovelace\n",
            "author-time 1700000100\n",
            "summary current era\n",
            "filename new/dir/lib.rs\n",
            "\tcurrent line\n",
            "0000000000000000000000000000000000000000 3 3 1\n",
            "author Not Committed Yet\n",
            "author-time 1700000200\n",
            "summary working copy\n",
            "filename old/dir/lib.rs\n",
            "\tuncommitted line\n",
        );

        let lines =
            parse_blame_porcelain(output.as_bytes(), std::path::Path::new("new/dir/lib.rs"));
        assert_eq!(lines.len(), 3);
        assert_eq!(
            lines[0].source_path.as_deref(),
            Some(std::path::Path::new("old/dir/lib.rs"))
        );
        assert_eq!(lines[1].source_path, None);
        assert_eq!(lines[2].source_path, None);
    }

    #[cfg(unix)]
    #[test]
    fn parse_blame_porcelain_preserves_non_utf8_historical_path() {
        use std::os::unix::ffi::OsStrExt as _;

        // A non-UTF-8 historical filename must survive into `source_path` (the raw
        // bytes are captured before the porcelain header's UTF-8 decode).
        let mut output: Vec<u8> = Vec::new();
        output.extend_from_slice(b"1111111111111111111111111111111111111111 1 1 1\n");
        output.extend_from_slice(b"author Ada Lovelace\n");
        output.extend_from_slice(b"author-time 1700000000\n");
        output.extend_from_slice(b"summary non utf8\n");
        output.extend_from_slice(b"filename docs/\xff-old.md\n");
        output.extend_from_slice(b"\tline\n");

        let lines = parse_blame_porcelain(&output, std::path::Path::new("docs/new.md"));
        assert_eq!(lines.len(), 1);
        assert_eq!(
            lines[0]
                .source_path
                .as_deref()
                .map(|p| p.as_os_str().as_bytes()),
            Some(&b"docs/\xff-old.md"[..])
        );
    }

    /// `--porcelain` describes a commit once. Later lines of that commit carry
    /// only its id and still need its author, summary and origin.
    #[test]
    fn parse_blame_porcelain_reuses_what_a_commit_said_once() {
        let first = "1111111111111111111111111111111111111111";
        let second = "2222222222222222222222222222222222222222";
        let output = format!(
            "{first} 1 1 2\n\
             author Ada Lovelace\n\
             author-time 1700000000\n\
             summary first\n\
             filename old/lib.rs\n\
             \tone\n\
             {first} 2 2\n\
             \ttwo\n\
             {second} 3 3 1\n\
             author Grace Hopper\n\
             author-time 1700000100\n\
             summary second\n\
             previous {first} old/lib.rs\n\
             filename src/lib.rs\n\
             \tthree\n\
             {first} 4 4 1\n\
             \tfour\n"
        );

        let lines = parse_blame_porcelain(output.as_bytes(), Path::new("src/lib.rs"));

        let summary = |line: &BlameLine| {
            (
                line.line.clone(),
                line.commit_id.to_string(),
                line.author.to_string(),
                line.summary.to_string(),
                line.author_time_unix,
                line.prior_exists,
                line.source_path.clone(),
            )
        };
        let from_first = |text: &str| {
            (
                text.to_string(),
                first.to_string(),
                "Ada Lovelace".to_string(),
                "first".to_string(),
                Some(1700000000),
                false,
                Some(PathBuf::from("old/lib.rs")),
            )
        };
        assert_eq!(
            lines.iter().map(summary).collect::<Vec<_>>(),
            vec![
                from_first("one"),
                from_first("two"),
                (
                    "three".to_string(),
                    second.to_string(),
                    "Grace Hopper".to_string(),
                    "second".to_string(),
                    Some(1700000100),
                    true,
                    None,
                ),
                from_first("four"),
            ]
        );
        // One commit, one allocation of each shared field.
        assert!(Arc::ptr_eq(&lines[0].author, &lines[3].author));
        assert!(Arc::ptr_eq(&lines[0].commit_id, &lines[1].commit_id));
    }

    /// A commit whose lines come from two paths gets `previous` and `filename`
    /// again with each group, and each group keeps its own.
    #[test]
    fn parse_blame_porcelain_keeps_the_origin_of_each_group() {
        let commit = "1111111111111111111111111111111111111111";
        let base = "3333333333333333333333333333333333333333";
        let output = format!(
            "{commit} 1 1 1\n\
             author Ada Lovelace\n\
             summary moved\n\
             filename old.rs\n\
             \ta\n\
             {commit} 2 2 1\n\
             previous {base} new.rs\n\
             filename new.rs\n\
             \tb\n\
             {commit} 3 3 1\n\
             filename old.rs\n\
             \tc\n"
        );

        let lines = parse_blame_porcelain(output.as_bytes(), Path::new("new.rs"));

        assert_eq!(
            lines
                .iter()
                .map(|line| (line.prior_exists, line.source_path.as_deref()))
                .collect::<Vec<_>>(),
            vec![
                (false, Some(Path::new("old.rs"))),
                (true, None),
                (false, Some(Path::new("old.rs"))),
            ]
        );
    }

    /// The compact format must decode to exactly what the per-line format gave,
    /// for committed, renamed, staged and uncommitted lines.
    #[test]
    fn both_porcelain_formats_decode_to_the_same_rows() {
        use crate::test_support::{git_output, init_test_repo, write_file};

        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        init_test_repo(repo);
        let body = |tag: &str| {
            (0..60)
                .map(|line| format!("{tag} line {line}\n"))
                .collect::<String>()
        };
        write_file(repo, "src/old name.txt", &body("base"));
        git_success(repo, &["add", "-A"]);
        git_success(repo, &["commit", "-m", "base"]);
        std::fs::create_dir_all(repo.join("lib")).unwrap();
        git_success(repo, &["mv", "src/old name.txt", "lib/new.txt"]);
        git_success(repo, &["commit", "-m", "rename"]);
        for (round, author) in ["Ada <ada@example.com>", "Grace <grace@example.com>"]
            .into_iter()
            .enumerate()
        {
            let text = std::fs::read_to_string(repo.join("lib/new.txt")).unwrap();
            let edited = text
                .lines()
                .enumerate()
                .map(|(line, text)| {
                    if line % 7 == round {
                        format!("round {round} edit {line}\n")
                    } else {
                        format!("{text}\n")
                    }
                })
                .collect::<String>();
            write_file(repo, "lib/new.txt", &edited);
            git_success(
                repo,
                &["commit", "-am", "edit", "--author", author, "--no-verify"],
            );
        }
        let committed = std::fs::read_to_string(repo.join("lib/new.txt")).unwrap();
        write_file(
            repo,
            "lib/new.txt",
            &committed.replacen("base line 5\n", "dirty\nbase line 5\n", 1),
        );

        let blame = |format: &str, extra: &[&str]| {
            let mut args = vec!["-c", "core.quotePath=false", "blame", format];
            args.extend_from_slice(extra);
            args.extend_from_slice(&["--", "lib/new.txt"]);
            let output = git_output(repo, &args);
            assert!(output.status.success(), "{output:?}");
            (
                output.stdout.len(),
                parse_blame_porcelain(&output.stdout, Path::new("lib/new.txt")),
            )
        };
        for extra in [&[][..], &["HEAD~1"][..]] {
            let (verbose_bytes, verbose) = blame("--line-porcelain", extra);
            let (compact_bytes, compact) = blame("--porcelain", extra);
            assert_eq!(compact, verbose);
            assert!(compact.len() >= 60);
            assert!(
                compact_bytes * 2 < verbose_bytes,
                "{compact_bytes} of {verbose_bytes} bytes"
            );
        }
        let (_, worktree) = blame("--porcelain", &[]);
        assert!(worktree.iter().any(|line| line.line == "dirty"
            && line.author.as_ref() == "Not Committed Yet"
            && line.prior_commit.is_some()));
        assert!(
            worktree
                .iter()
                .any(|line| line.source_path.as_deref() == Some(Path::new("src/old name.txt")))
        );
    }

    #[test]
    fn configured_rewrites_disables_renames_when_configured() {
        let dir = tempfile::tempdir().unwrap();
        let repo_path = dir.path();

        git_success(repo_path, &["init", "-b", "main"]);

        // Default (no diff.renames): rename tracking enabled.
        let repo = open_gix(repo_path);
        assert!(
            configured_rewrites(&repo).is_some(),
            "default (no diff.renames) must enable rewrites"
        );

        // Explicit disable via diff.renames=false.
        git_success(repo_path, &["config", "diff.renames", "false"]);

        let repo = open_gix(repo_path);
        assert!(
            configured_rewrites(&repo).is_none(),
            "diff.renames=false must disable rewrites entirely"
        );
    }
}
