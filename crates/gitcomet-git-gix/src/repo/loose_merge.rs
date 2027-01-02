//! A merge of files that are in no repository, as another version control
//! system hands them to a merge tool, opened as a repository whose only
//! content is that one conflict.

use super::diff::ConflictSides;
use gitcomet_core::conflict_session::{
    ConflictResolverStrategy, ConflictSession, canonicalize_stage_parts,
};
use gitcomet_core::domain::*;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::filesystem::{open_regular_read_source, read_worktree_file_if_present};
use gitcomet_core::services::*;
use gitcomet_core::submodule_checkout::{
    DiscardTarget, SubmoduleCheckoutPolicy, SubmoduleCheckoutReport,
};
use gitcomet_core::text_format::{
    LineEndingStats, SideTextFormat, TextAttributes, TextEncoding, encode,
};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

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

/// Opens [`LooseMergeFiles`] and nothing else.
pub struct LooseMergeBackend(LooseMergeFiles);

impl LooseMergeBackend {
    pub fn new(files: LooseMergeFiles) -> Self {
        Self(files)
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

    fn open(&self, workdir: &Path) -> Result<Arc<dyn GitRepository>> {
        if workdir.canonicalize()? != self.0.directory.canonicalize()? {
            return Err(Error::new(ErrorKind::NotARepository));
        }
        Ok(Arc::new(LooseMerge {
            spec: RepoSpec {
                workdir: self.0.directory.clone(),
            },
            files: self.0.clone(),
        }))
    }
}

struct LooseMerge {
    spec: RepoSpec,
    files: LooseMergeFiles,
}

fn unsupported<T>() -> Result<T> {
    Err(Error::new(ErrorKind::Unsupported(
        "These files are not in a Git repository.",
    )))
}

fn read_side(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open_regular_read_source(path)
        .and_then(|mut file| file.read_to_end(&mut bytes))
        .map_err(|error| Error::from(error).with_context("read a side of the merge", Some(path)))?;
    Ok(bytes)
}

impl LooseMerge {
    /// Base, local and remote.
    fn read_sides(&self) -> Result<[Option<Vec<u8>>; 3]> {
        Ok([
            self.files.base.as_deref().map(read_side).transpose()?,
            Some(read_side(&self.files.local)?),
            Some(read_side(&self.files.remote)?),
        ])
    }

    /// The output's own content, `None` while there is none: a merge tool is
    /// started with an empty file or no file.
    fn written_output(&self) -> std::io::Result<Option<Vec<u8>>> {
        let bytes = read_worktree_file_if_present(&self.spec.workdir, &self.files.output)?;
        Ok(bytes.filter(|bytes| !bytes.is_empty()))
    }

    fn conflict_kind(&self) -> FileConflictKind {
        if self.files.base.is_some() {
            FileConflictKind::BothModified
        } else {
            FileConflictKind::BothAdded
        }
    }
}

/// What an output that has no text yet is saved in: the local side's format,
/// or UTF-8 when another side has text that format cannot hold.
fn unwritten_output_format(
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
        Ok(RepoStatus {
            staged: Arc::default(),
            unstaged: Arc::new(vec![FileStatus {
                path: self.files.output.clone(),
                kind: FileStatusKind::Conflicted,
                conflict: Some(self.conflict_kind()),
                submodule: None,
            }]),
        })
    }

    fn conflict_output_is_unwritten(&self, path: &Path) -> bool {
        path == self.files.output && matches!(self.written_output(), Ok(None))
    }

    fn conflict_session(
        &self,
        path: &Path,
        encoding: Option<TextEncoding>,
    ) -> Result<Option<ConflictSession>> {
        if path != self.files.output {
            return Ok(None);
        }
        let output = self.written_output();
        let unwritten = matches!(output, Ok(None));
        let (mut session, formats) = ConflictSides {
            path: path.to_path_buf(),
            conflict_kind: self.conflict_kind(),
            stages: self.read_sides()?,
            // An output that cannot be read is reported when it is loaded.
            current: output.ok().flatten().map(Some),
        }
        .into_session(&TextAttributes::default(), encoding);
        if unwritten {
            session.output_format = unwritten_output_format(&session, formats);
        }
        Ok(Some(session))
    }

    /// Asked for only when [`Self::conflict_session`] failed, to say why.
    fn conflict_file_stages(&self, path: &Path) -> Result<Option<ConflictFileStages>> {
        if path != self.files.output {
            return Ok(None);
        }
        let [base, ours, theirs] = self
            .read_sides()?
            .map(|bytes| canonicalize_stage_parts(bytes.map(Arc::from), None));
        Ok(Some(ConflictFileStages {
            path: path.to_path_buf(),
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
