//! Only blame the last edit with gix. Git handles the committed history
//! (including ignore lists and mailmaps), once per cache key. No uncommitted
//! result survives the call.
use super::{
    BlameLine, GixRepo, IgnoreLists, blame_blob_lines, blame_line_text, cache, configured_rewrites,
    oid_to_arc_str, run_blame_porcelain,
};
use gitcomet_core::path_utils::{symlink_free_write_target, validated_repo_relative_path};
use gitcomet_core::process::{GitVersion, current_git_runtime};
use gix::ObjectId;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

#[cfg(test)]
mod tests;

const MAX_BYTES: usize = 512 * 1024;
const MAX_LINES: usize = 8192;

fn text(bytes: &[u8]) -> bool {
    bytes.len() <= MAX_BYTES
        && !bytes.contains(&0)
        && blame_blob_lines(bytes).take(MAX_LINES + 1).count() <= MAX_LINES
}

fn read_worktree(root: &Path, path: &Path) -> Option<Vec<u8>> {
    let file = symlink_free_write_target(root, &validated_repo_relative_path(path).ok()?).ok()?;
    let metadata = file.symlink_metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES as u64 {
        return None;
    }
    let mut buffer = Vec::with_capacity(metadata.len() as usize);
    std::fs::File::open(file)
        .ok()?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut buffer)
        .ok()?;
    text(&buffer).then_some(buffer)
}

/// Leave external filters, custom encodings and unresolved paths entirely
/// to the original Git invocation. Do not start a filter twice on fallback.
fn prepare(
    repo: &gix::Repository,
    mut stack: gix::AttributeStack<'_>,
    index: &gix::index::State,
    path: &Path,
    bytes: &[u8],
) -> Option<Vec<u8>> {
    use gix::filter::plumbing::pipeline::CrlfRoundTripCheck;
    let attributes =
        super::super::text_attributes::resolve_text_attributes_on(repo, &mut stack, path);
    if attributes.has_filter
        || attributes.working_tree_encoding.is_some()
        || attributes.ident
        || attributes.diff_unset
    {
        return None;
    }
    // Git also normalizes the stdin of --contents against the current
    // attributes. A staged blob can predate an edit to .gitattributes.
    let mut pipeline = gix::filter::Pipeline::new(repo, stack.detach()).ok()?;
    pipeline.options_mut().drivers.clear();
    pipeline.options_mut().crlf_roundtrip_check = CrlfRoundTripCheck::Skip;
    let mut result = Vec::with_capacity(bytes.len());
    pipeline
        .convert_to_git(bytes, path, index)
        .ok()?
        .read_to_end(&mut result)
        .ok()?;
    Some(result)
}

/// Avoid loading the index for a complete rewrite. This is only an early
/// exit to Git, which will apply any conversions that change the answer.
fn shares_a_line(old: &[u8], new: &[u8]) -> bool {
    fn body(line: &[u8]) -> &[u8] {
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        line.strip_suffix(b"\r").unwrap_or(line)
    }
    if !old.is_empty() && new.starts_with(old) {
        return true;
    }
    let source: rustc_hash::FxHashSet<_> = blame_blob_lines(old).map(body).collect();
    blame_blob_lines(new).any(|line| source.contains(body(line)))
}

impl GixRepo {
    pub(super) fn buffer_blame(
        &self,
        repo: &gix::Repository,
        file: &super::HeadFile<'_>,
        path: &Path,
        staged: Option<&[u8]>,
        ignore: &IgnoreLists,
    ) -> Option<Vec<BlameLine>> {
        // A lenient repository can silently select histogram for patience.
        // The blame implementation also always applies the indent heuristic.
        let config = repo.config_snapshot();
        if config.boolean("diff.indentHeuristic") == Some(false) {
            return None;
        }
        let algorithm = match config.string("diff.algorithm") {
            Some(value) => gix::config::tree::Diff::ALGORITHM
                .try_into_algorithm(value)
                .ok()?,
            None => repo.diff_algorithm().ok()?,
        };
        // Git 2.53 can leave a repeated line in a shifted hunk as local
        // where gix and newer Git recover its attribution. Until the selected
        // Git's version is known, let it make the decision itself.
        if algorithm == gix::diff::blob::Algorithm::Histogram
            && current_git_runtime().version()? < GitVersion::HISTOGRAM_HUNK_REFINEMENT
        {
            return None;
        }
        let git_path = gix::path::to_unix_separators_on_windows(gix::path::into_bstr(path).ok()?);
        let head = file.commit;
        if !file.entry.mode().is_blob() || repo.objects.store_ref().replacements().next().is_some()
        {
            return None;
        }
        let worktree;
        let bytes = match staged {
            Some(bytes) if text(bytes) => bytes,
            Some(_) => return None,
            None => {
                worktree = read_worktree(repo.workdir()?, path)?;
                worktree.as_slice()
            }
        };
        // A major deletion can make the requested history much cheaper
        // than blaming all of HEAD. Skip it before decoding the old blob.
        let blob = file.entry.object_id();
        if repo.find_header(blob).ok()?.size() > MAX_BYTES.min(bytes.len() * 2) as u64 {
            return None;
        }
        let old = repo.find_blob(blob).ok()?;
        if !text(&old.data)
            || !shares_a_line(&old.data, bytes)
            || repo.find_commit(head).ok()?.time().ok()?.seconds == i64::MAX
            || crate::refs::operation_state(repo).ok()?.is_some()
        {
            return None;
        }
        let index = repo.index().ok()?;
        let entry = index
            .entry_by_path_and_stage(git_path.as_ref(), gix::index::entry::Stage::Unconflicted)?;
        if !entry.mode.to_tree_entry_mode()?.is_blob() {
            return None;
        }
        let options = cache::WholeFileOptions {
            algorithm,
            rewrites: configured_rewrites(repo),
        };
        let key = || cache::Key::for_buffer(self, repo, head, path, options, ignore);
        let before = key()?;
        let stack = || self.attribute_index.stack(repo, &index).ok();
        let contents = prepare(repo, stack()?, &index, path, bytes)?;

        // This is the same pipeline as Repository::blame_file with the
        // attribute-only index shared by our diff readers. Stop at HEAD
        // before any parent is visited, regardless of timestamp skew.
        let blame = || {
            let mut graph = repo.revision_graph().ok()?;
            let mut resources = gix::diff::resource_cache(
                repo,
                gix::diff::blob::pipeline::Mode::ToGit,
                stack()?.detach(),
                Default::default(),
            )
            .ok()?;
            gix::blame::file(
                &repo.objects,
                gix::blame::Start::Contents {
                    first_suspect: head,
                    contents: contents.into(),
                },
                &mut graph,
                &mut resources,
                git_path.as_ref(),
                gix::blame::Options {
                    diff_algorithm: options.algorithm,
                    since: Some(gix::date::Time::new(i64::MAX, 0)),
                    ..Default::default()
                },
            )
            .ok()
        };
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(blame)).ok()??;
        let mapping = line_mapping(&outcome, head, &old.data)?;
        let cached = self
            .committed_blame
            .lock()
            .expect("committed blame")
            .get(&before);
        let base = match cached {
            Some(base) => base,
            None => {
                let mut cmd = self.blame_porcelain_cmd(ignore);
                cmd.arg(head.to_string()).arg("--").arg(path);
                let base = Arc::new(run_blame_porcelain(cmd, path).ok()?);
                if key().as_ref() != Some(&before) {
                    return None;
                }
                if let Some(entry) = cache::Entry::new(before, &base) {
                    let evicted = self
                        .committed_blame
                        .lock()
                        .expect("committed blame")
                        .insert(entry);
                    drop(evicted);
                }
                base
            }
        };
        overlay(&base, &mapping, &outcome.blob, head)
    }
}

/// Map each supplied line to the exact line at HEAD, or None for a local edit.
/// Fall back if an entry skips a range, invents a source or changes its text.
fn line_mapping(
    outcome: &gix::blame::Outcome,
    head: ObjectId,
    old: &[u8],
) -> Option<Vec<Option<usize>>> {
    let source: Vec<_> = blame_blob_lines(old).collect();
    let mut buffer = blame_blob_lines(&outcome.blob);
    let mut mapping = Vec::new();
    for entry in &outcome.entries {
        if entry.start_in_blamed_file as usize != mapping.len() {
            return None;
        }
        for i in 0..entry.len.get() as usize {
            let line = buffer.next()?;
            if entry.commit_id.is_null() {
                mapping.push(None);
            } else {
                let index = entry.start_in_source_file as usize + i;
                if entry.commit_id != head || *source.get(index)? != line {
                    return None;
                }
                mapping.push(Some(index));
            }
        }
    }
    // On a substantial rewrite Git can stop as soon as the few surviving
    // lines have an owner. Avoid paying for every line of the old history.
    let kept = mapping.iter().flatten().count();
    (buffer.next().is_none() && kept > 0 && kept * 2 >= source.len()).then_some(mapping)
}

fn overlay(
    base: &[BlameLine],
    mapping: &[Option<usize>],
    contents: &[u8],
    head: ObjectId,
) -> Option<Vec<BlameLine>> {
    let commit_id = oid_to_arc_str(&head.kind().null());
    let prior = oid_to_arc_str(&head);
    let author: Arc<str> = "Not Committed Yet".into();
    mapping
        .iter()
        .zip(blame_blob_lines(contents))
        .map(|(index, bytes)| {
            let line = blame_line_text(bytes);
            if let Some(index) = *index {
                let source = base.get(index)?;
                return (source.line == line).then(|| source.clone());
            }
            Some(BlameLine {
                commit_id: commit_id.clone(),
                author: author.clone(),
                author_time_unix: None,
                summary: author.clone(),
                body: None,
                line,
                prior_exists: false,
                source_path: None,
                prior_commit: Some(prior.clone()),
                previous_revision: None,
            })
        })
        .collect()
}
