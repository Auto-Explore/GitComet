//! Merges of files that are in no repository, as another version control
//! system hands them to a merge tool. The folder of the merged files opens like
//! a repository whose only content is their conflicts.

use super::diff::conflict_output_format;
use super::text_decode::decode_conflict_stages;
use gitcomet_core::conflict_session::{
    ConflictPayload, ConflictResolverStrategy, ConflictSession, canonicalize_stage_parts,
};
use gitcomet_core::domain::*;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::filesystem::read_worktree_file_if_present;
use gitcomet_core::services::*;
use gitcomet_core::submodule_checkout::{
    DiscardTarget, SubmoduleCheckoutPolicy, SubmoduleCheckoutReport,
};
use gitcomet_core::text_format::{
    LineEndingStats, SideKind, SideTextFormat, TextAttributes, TextEncoding, encode,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// The files of one merge, by absolute path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LooseMergeFiles {
    pub base: Option<PathBuf>,
    pub local: PathBuf,
    pub remote: PathBuf,
    /// The folder `output` is written in.
    pub directory: PathBuf,
    /// The merged file, relative to `directory`. It may not exist yet.
    pub output: PathBuf,
}

/// Opens the folders of the merges it was given, and nothing else.
#[derive(Clone, Default)]
pub struct LooseMergeBackend(Arc<Mutex<Vec<LooseMergeFiles>>>);

impl LooseMergeBackend {
    /// Also takes merges for a folder that is open already. One into the same
    /// file as an earlier one takes its place.
    pub fn add(&self, files: LooseMergeFiles) {
        let mut merges = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        merges.retain(|own| (&own.directory, &own.output) != (&files.directory, &files.output));
        merges.push(files);
    }

    fn merges(&self) -> Vec<LooseMergeFiles> {
        let merges = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        merges.clone()
    }
}

/// The folder can be as large as a home folder, and nothing below it matters.
struct OnlyTheFolderItself;

impl WorktreeIgnoreMatcher for OnlyTheFolderItself {
    fn is_ignored(&mut self, relative_path: &Path, kind: WorktreePathKind) -> Result<bool> {
        Ok(kind == WorktreePathKind::Directory || relative_path.components().count() > 1)
    }
}

impl GitBackend for LooseMergeBackend {
    fn remembers_repositories(&self) -> bool {
        false
    }

    fn repository_location(&self, _workdir: &Path) -> Result<RepositoryLocation> {
        Ok(RepositoryLocation {
            common_dir: None,
            linked: false,
        })
    }

    fn worktree_ignore_matcher(
        &self,
        _workdir: &Path,
    ) -> Result<Option<Box<dyn WorktreeIgnoreMatcher>>> {
        Ok(Some(Box::new(OnlyTheFolderItself)))
    }

    fn open(&self, workdir: &Path) -> Result<Arc<dyn GitRepository>> {
        let workdir = workdir.canonicalize()?;
        let is_asked = |own: &LooseMergeFiles| {
            let directory = own.directory.canonicalize();
            directory.is_ok_and(|directory| directory == workdir)
        };
        let Some(files) = self.merges().into_iter().find(is_asked) else {
            return Err(Error::new(ErrorKind::NotARepository));
        };
        Ok(Arc::new(LooseMerge {
            spec: RepoSpec {
                workdir: files.directory,
            },
            backend: self.clone(),
        }))
    }
}

/// A folder that files are merged into.
struct LooseMerge {
    spec: RepoSpec,
    backend: LooseMergeBackend,
}

fn unsupported<T>() -> Result<T> {
    Err(Error::new(ErrorKind::Unsupported(
        "These files are not in a Git repository.",
    )))
}

fn read_side(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path)
        .map_err(|error| Error::from(error).with_context("read a side of the merge", Some(path)))
}

impl LooseMergeFiles {
    /// Base, local and remote.
    fn read_sides(&self) -> Result<[Option<Vec<u8>>; 3]> {
        Ok([
            self.base.as_deref().map(read_side).transpose()?,
            Some(read_side(&self.local)?),
            Some(read_side(&self.remote)?),
        ])
    }

    fn conflict_kind(&self) -> FileConflictKind {
        if self.base.is_some() {
            FileConflictKind::BothModified
        } else {
            FileConflictKind::BothAdded
        }
    }
}

impl LooseMerge {
    fn merges(&self) -> impl Iterator<Item = LooseMergeFiles> {
        let merges = self.backend.merges().into_iter();
        merges.filter(|files| files.directory == self.spec.workdir)
    }

    fn merge_into(&self, output: &Path) -> Option<LooseMergeFiles> {
        self.merges().find(|files| files.output == output)
    }
}

/// What an output that has no text yet is saved in: the local side's format,
/// or UTF-8 when another side has text that format cannot hold.
fn new_output_format(
    session: &ConflictSession,
    formats: [Option<SideTextFormat>; 3],
) -> Option<SideTextFormat> {
    if session.strategy != ConflictResolverStrategy::FullTextResolver {
        return None;
    }
    // Text that is not what the side holds must not be saved as if it were.
    // Saving in another encoding lifts the lossy flag but not the malformed
    // one, so a malformed side decides.
    if let Some(unsafe_format) = formats
        .into_iter()
        .flatten()
        .filter(|format| !format.is_writable())
        .max_by_key(|format| format.malformed)
    {
        return Some(unsafe_format);
    }
    let local = formats[1]?;
    let fits = [&session.base, &session.ours, &session.theirs]
        .into_iter()
        .filter_map(|side| side.as_text())
        .all(|text| encode(text, local.format).is_ok());
    Some(if fits {
        local
    } else {
        SideTextFormat::utf8(LineEndingStats::from_bytes(
            session.ours.as_text().unwrap_or_default().as_bytes(),
        ))
    })
}

impl GitRepository for LooseMerge {
    fn spec(&self) -> &RepoSpec {
        &self.spec
    }

    fn status(&self, cancellation: &CancellationToken) -> Result<RepoStatus> {
        cancellation.check_cancelled()?;
        let conflicts = self.merges().map(|files| FileStatus {
            kind: FileStatusKind::Conflicted,
            conflict: Some(files.conflict_kind()),
            path: files.output,
            submodule: None,
        });
        Ok(RepoStatus {
            staged: Arc::default(),
            unstaged: Arc::new(conflicts.collect()),
        })
    }

    fn conflict_session(
        &self,
        path: &Path,
        encoding: Option<TextEncoding>,
    ) -> Result<Option<ConflictSession>> {
        let Some(files) = self.merge_into(path) else {
            return Ok(None);
        };
        let output = read_worktree_file_if_present(&self.spec.workdir, &files.output);
        // A merge tool is started with an empty file or none, or with a copy of
        // the local side. None of them is a merge that somebody made.
        let is_empty = matches!(&output, Ok(bytes) if bytes.as_ref().is_none_or(Vec::is_empty));
        let kind = files.conflict_kind();
        let attributes = TextAttributes::default();
        let sides = decode_conflict_stages(files.read_sides()?, &attributes, encoding);
        let formats = sides.each_ref().map(|(_, format)| *format);
        // An output that cannot be read is reported when it is loaded.
        let (mut current, current_format) = match output {
            Ok(bytes) => {
                let bytes = bytes.map(Arc::from);
                let (payload, format) =
                    ConflictPayload::decode(bytes, None, SideKind::Worktree, &attributes, encoding);
                (Some(payload), format)
            }
            Err(_) => (None, None),
        };
        let output_format = conflict_output_format(
            kind,
            sides.each_ref().map(|(payload, format)| (payload, *format)),
            &mut current,
            current_format,
            &attributes,
            encoding,
        );
        let [base, ours, theirs] = sides.map(|(payload, _)| payload);
        let mut session = ConflictSession::from_stage_inputs_with_current(
            files.output,
            kind,
            base,
            ours,
            theirs,
            current,
        );
        session.current_format = current_format;
        session.output_format = output_format;
        if !is_empty {
            return Ok(Some(session.without_line_merge()));
        }
        session.output_format = new_output_format(&session, formats);
        Ok(Some(session.left_unmerged()))
    }

    /// Asked for only when [`Self::conflict_session`] failed, to say why.
    fn conflict_file_stages(&self, path: &Path) -> Result<Option<ConflictFileStages>> {
        let Some(files) = self.merge_into(path) else {
            return Ok(None);
        };
        let [base, ours, theirs] = files
            .read_sides()?
            .map(|bytes| canonicalize_stage_parts(bytes.map(Arc::from), None));
        Ok(Some(ConflictFileStages {
            path: files.output,
            base_bytes: base.0,
            ours_bytes: ours.0,
            theirs_bytes: theirs.0,
            base: base.1,
            ours: ours.1,
            theirs: theirs.1,
        }))
    }

    /// The sides are files already, so no filter stands between them and the
    /// output.
    fn checked_out_conflict_side(&self, _path: &Path, bytes: &[u8]) -> Result<Vec<u8>> {
        Ok(bytes.to_vec())
    }

    // Opening a repository reads all of these. There is no history to show.

    fn log_head_page(
        &self,
        _limit: usize,
        _cursor: Option<&LogCursor>,
        cancellation: &CancellationToken,
    ) -> Result<Arc<LogPage>> {
        cancellation.check_cancelled()?;
        Ok(Arc::new(LogPage {
            commits: Vec::new(),
            next_cursor: None,
        }))
    }

    fn log_all_branches_page(
        &self,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: &CancellationToken,
    ) -> Result<Arc<LogPage>> {
        self.log_head_page(limit, cursor, cancellation)
    }

    fn reflog_head(&self, _limit: usize) -> Result<Vec<ReflogEntry>> {
        Ok(Vec::new())
    }

    fn recent_commit_messages(&self, _limit: usize) -> Result<Vec<RecentCommitMessage>> {
        Ok(Vec::new())
    }

    fn current_branch(&self, _cancellation: &CancellationToken) -> Result<String> {
        Ok("HEAD".into())
    }

    fn head_commit_id(&self) -> Result<Option<CommitId>> {
        Ok(None)
    }

    fn head_tracking(&self, _cancellation: &CancellationToken) -> Result<HeadTracking> {
        Ok(HeadTracking::Detached)
    }

    fn list_branches(&self, _cancellation: &CancellationToken) -> Result<Vec<Branch>> {
        Ok(Vec::new())
    }

    fn list_remotes(&self, _cancellation: &CancellationToken) -> Result<Vec<Remote>> {
        Ok(Vec::new())
    }

    fn list_remote_branches(&self, _cancellation: &CancellationToken) -> Result<Vec<RemoteBranch>> {
        Ok(Vec::new())
    }

    fn list_tags(&self, _cancellation: &CancellationToken) -> Result<Vec<Tag>> {
        Ok(Vec::new())
    }

    fn list_remote_tags(&self, _cancellation: &CancellationToken) -> Result<Vec<RemoteTag>> {
        Ok(Vec::new())
    }

    fn list_ref_metadata(
        &self,
        _cancellation: &CancellationToken,
    ) -> Result<Arc<rustc_hash::FxHashMap<String, RefMetadata>>> {
        Ok(Arc::default())
    }

    fn list_worktrees(&self, _cancellation: &CancellationToken) -> Result<Vec<Worktree>> {
        Ok(Vec::new())
    }

    fn list_submodules(&self, _cancellation: &CancellationToken) -> Result<Vec<Submodule>> {
        Ok(Vec::new())
    }

    fn list_worktree_files(&self) -> Result<Vec<FileEntry>> {
        Ok(Vec::new())
    }

    fn stash_list(&self, _cancellation: &CancellationToken) -> Result<Vec<StashEntry>> {
        Ok(Vec::new())
    }

    fn commit_details(&self, _id: &CommitId) -> Result<CommitDetails> {
        unsupported()
    }

    fn diff_unified(&self, _target: &DiffTarget) -> Result<String> {
        unsupported()
    }

    fn create_branch(&self, _name: &str, _target: &CommitId) -> Result<()> {
        unsupported()
    }

    fn delete_branch(&self, _name: &str) -> Result<()> {
        unsupported()
    }

    fn checkout_branch(&self, _name: &str) -> Result<()> {
        unsupported()
    }

    fn checkout_commit(&self, _id: &CommitId) -> Result<()> {
        unsupported()
    }

    fn stash_create(&self, _message: &str, _include_untracked: bool) -> Result<()> {
        unsupported()
    }

    fn stash_apply(&self, _commit: &CommitId) -> Result<()> {
        unsupported()
    }

    fn stash_drop(&self, _index: usize) -> Result<()> {
        unsupported()
    }

    fn stage(&self, _paths: &[&Path]) -> Result<()> {
        unsupported()
    }

    fn unstage(&self, _paths: &[&Path]) -> Result<()> {
        unsupported()
    }

    fn commit_with_outcome(&self, _message: &str) -> Result<CommitOperationOutcome> {
        unsupported()
    }

    fn fetch_all(&self, _prune: bool) -> Result<CommandOutput> {
        unsupported()
    }

    fn pull(&self, _mode: PullMode, _scope: PullFetchScope) -> Result<CommandOutput> {
        unsupported()
    }

    fn push_with_output(&self) -> Result<CommandOutput> {
        unsupported()
    }

    fn discard_worktree_changes_with_submodules(
        &self,
        _paths: &[&Path],
        _policy: SubmoduleCheckoutPolicy,
        _target: DiscardTarget,
    ) -> Result<SubmoduleCheckoutReport> {
        unsupported()
    }
}
