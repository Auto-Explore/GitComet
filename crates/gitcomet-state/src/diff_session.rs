//! Independently owned diff sessions: the target, loads, encoding, and blame
//! of one hosted diff pane, apart from History's selected diff.
//!
//! A session belongs to one repository and is named by a [`DiffViewId`].
//! Work carries the repository's lifetime and the session's generation, so a
//! completion for a retargeted, closed, or reopened session is dropped, and
//! each session's cancellation token stops only its own loads.

use crate::model::{Loadable, RepoId, Shared};
use gitcomet_core::domain::{
    BlameSource, CommitFileChange, CommitId, Diff, DiffArea, DiffLineKind, DiffPreviewTextFile,
    DiffPreviewTextSide, DiffTarget, FileDiffImage, FileDiffText, FileMode,
};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::BlameLine;
use gitcomet_core::services::ComparisonOptions;
use gitcomet_core::services::{CancellationToken, Result};
use gitcomet_core::text_format::{TextAttributes, TextEncoding, TextOverride};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// Names one diff session within its repository. Allocate with
/// [`DiffViewId::next`]; ids are never reused in a process.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, PartialOrd, Ord)]
pub struct DiffViewId(pub u64);

impl DiffViewId {
    pub fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// One session's target and loaded content.
#[derive(Clone, Debug)]
pub struct DiffSession {
    pub target: DiffTarget,
    /// The encoding the session reads its file with; `None` follows the
    /// file's attributes and detection.
    pub encoding: Option<TextEncoding>,
    /// Bumped on every retarget, encoding change, or reload; work for an
    /// older generation is dropped.
    pub generation: u64,
    /// Bumped on every change to the session, for fingerprints.
    pub rev: u64,
    /// The last [`DiffSessionMsg::Open`] request its pane numbered, so the
    /// pane can tell a snapshot that answers it from one taken before.
    pub open_request: Option<u64>,
    /// The complete diff state, shared with the built-in pane.
    pub diff_state: crate::model::DiffState,
    pub(crate) patch_side: Option<DiffPreviewTextSide>,
    /// Opened by the diff stream's window, not by a hosted pane: only these
    /// share the stream's encoding override.
    pub(crate) in_stream: bool,
    /// Once requested, blame follows subsequent reloads and retargets.
    pub(crate) blame_requested: bool,
    /// An external change during a load requests one more load on completion.
    pub(crate) refresh_queued: bool,
    pub(crate) pending: DiffSessionLoads,
    pub(crate) awaiting_backend: bool,
    pub(crate) cancellation: CancellationToken,
}

impl std::ops::Deref for DiffSession {
    type Target = crate::model::DiffState;
    fn deref(&self) -> &Self::Target {
        &self.diff_state
    }
}

impl std::ops::DerefMut for DiffSession {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.diff_state
    }
}

impl DiffSession {
    pub(crate) fn new(target: DiffTarget) -> Self {
        Self {
            target: target.clone(),
            encoding: None,
            generation: 0,
            rev: 0,
            open_request: None,
            diff_state: crate::model::DiffState {
                diff_target: Some(target.clone()),
                ..Default::default()
            },
            patch_side: None,
            in_stream: false,
            blame_requested: false,
            refresh_queued: false,
            pending: DiffSessionLoads::default(),
            awaiting_backend: false,
            cancellation: CancellationToken::new(),
        }
    }

    /// Starts a new generation: cancels the old one's work and returns the
    /// new generation's token.
    pub(crate) fn next_generation(&mut self) -> CancellationToken {
        self.refresh_queued = false;
        self.cancellation.cancel();
        self.cancellation = CancellationToken::new();
        self.generation = self.generation.wrapping_add(1);
        self.rev = self.rev.wrapping_add(1);
        self.cancellation.clone()
    }

    /// The linked worktree the target reads; `None` is the repository's own.
    pub fn worktree(&self) -> Option<&std::path::Path> {
        self.target.worktree()
    }

    /// The file side this pane displays, even when History and the file list
    /// are closed. An unstaged untracked file has content but no Git patch.
    pub fn present_file_side(&self) -> Option<DiffPreviewTextSide> {
        let target = self.diff_target.as_ref()?;
        if self.content_preview || target.file_path().is_none() || target.old_file_path().is_some()
        {
            return None;
        }
        let Some(patch) = self.diff.ready() else {
            return self.one_sided_side;
        };
        if !patch.lines.is_empty() {
            let side = self.patch_side?;
            // The second section of a type change can fall beyond the patch limit.
            if patch
                .lines
                .last()
                .is_some_and(|line| line.text.starts_with(Diff::TRUNCATION_NOTICE_PREFIX))
            {
                return self.loaded_file_side().filter(|loaded| *loaded == side);
            }
            return Some(side);
        }
        if self.one_sided_side.is_some()
            || !matches!(
                target,
                DiffTarget::WorkingTree {
                    area: DiffArea::Unstaged,
                    ..
                }
            )
        {
            return self.one_sided_side;
        }
        self.loaded_file_side()
            .filter(|side| *side == DiffPreviewTextSide::New)
    }

    fn loaded_file_side(&self) -> Option<DiffPreviewTextSide> {
        let (old, new) = if let Some(file) = self.diff_file.ready().and_then(Option::as_ref) {
            (
                file.old.is_some() || file.old_source.is_some() || file.old_large.is_some(),
                file.new.is_some() || file.new_source.is_some() || file.new_large.is_some(),
            )
        } else {
            let image = self.diff_file_image.ready()?.as_ref()?;
            (
                image.old.is_some() || image.old_large.is_some(),
                image.new.is_some() || image.new_large.is_some(),
            )
        };
        match (old, new) {
            (true, false) => Some(DiffPreviewTextSide::Old),
            (false, true) => Some(DiffPreviewTextSide::New),
            _ => None,
        }
    }

    /// Whether the target follows the working tree, so external edits
    /// reload it.
    pub fn follows_worktree(&self) -> bool {
        self.diff_target.is_some()
            && matches!(
                self.target,
                DiffTarget::WorkingTree { .. }
                    | DiffTarget::CommitRange {
                        to_commit_id: None,
                        ..
                    }
            )
    }

    pub fn is_loading(&self) -> bool {
        self.pending.patch
            || self.pending.file_text
            || self.pending.image
            || self.pending.preview_text
            || self.pending.blame
            || self.pending.attributes
    }

    /// The blame the target's newer side reads, if it names one file.
    pub fn blame_source(&self) -> Option<(PathBuf, BlameSource)> {
        let path = self.target.file_path()?.to_path_buf();
        let source = match &self.target {
            DiffTarget::WorkingTree { area, .. } => BlameSource::WorkingTree(*area),
            DiffTarget::Commit { commit_id, .. } => {
                BlameSource::Revision(Some(commit_id.as_ref().to_string()))
            }
            DiffTarget::CommitRange {
                to_commit_id: Some(to),
                ..
            } => BlameSource::Revision(Some(to.as_ref().to_string())),
            DiffTarget::CommitRange {
                to_commit_id: None, ..
            } => BlameSource::WorkingTree(DiffArea::Unstaged),
        };
        Some((path, source))
    }
}

pub(crate) fn one_sided_patch(patch: &Diff) -> Option<DiffPreviewTextSide> {
    patch.target.file_path()?;
    if patch.target.old_file_path().is_some() {
        return None;
    }
    let mut lines = patch.lines.iter();
    let section = |line: &gitcomet_core::domain::DiffLine| {
        line.kind == DiffLineKind::Header && line.text.starts_with("diff --git ")
    };
    if !section(lines.next()?) {
        return None;
    }
    let (side, mode) = lines
        .by_ref()
        .take_while(|line| line.kind == DiffLineKind::Header && !section(line))
        .find_map(|line| {
            line.text
                .strip_prefix("new file mode ")
                .map(|mode| (DiffPreviewTextSide::New, mode))
                .or_else(|| {
                    line.text
                        .strip_prefix("deleted file mode ")
                        .map(|mode| (DiffPreviewTextSide::Old, mode))
                })
        })?;
    // A type change can produce separate deletion and addition sections.
    (FileMode::from_octal(mode.as_bytes())? != FileMode::Gitlink && !lines.any(section))
        .then_some(side)
}

/// Outstanding parts of this generation, independent of retained content.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DiffSessionLoads {
    pub attributes: bool,
    pub patch: bool,
    pub file_text: bool,
    pub image: bool,
    pub preview_text: bool,
    pub blame: bool,
}

/// Where a hosted file list's changes come from.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ChangeSource {
    /// Changes in this repository's index or working directory.
    #[non_exhaustive]
    Worktree {
        area: DiffArea,
        include_untracked: bool,
    },
    /// Changes in one of this repository's linked worktrees.
    #[non_exhaustive]
    LinkedWorktree {
        path: PathBuf,
        area: DiffArea,
        include_untracked: bool,
    },
    /// What a commit changed, against its first parent.
    Commit(CommitId),
    /// `from` to `to` (the working tree when `None`).
    #[non_exhaustive]
    Comparison {
        from: CommitId,
        to: Option<CommitId>,
        options: ComparisonOptions,
    },
}

impl ChangeSource {
    pub fn worktree(area: DiffArea, include_untracked: bool) -> Self {
        Self::Worktree {
            area,
            include_untracked,
        }
    }

    pub fn comparison(from: CommitId, to: Option<CommitId>, options: ComparisonOptions) -> Self {
        Self::Comparison { from, to, options }
    }

    /// The linked worktree at `path`; it must be one of the repository's.
    /// Its files open read-only: staging and saving act on the main checkout.
    pub fn linked_worktree(path: PathBuf, area: DiffArea, include_untracked: bool) -> Self {
        Self::LinkedWorktree {
            path: gitcomet_core::domain::normalize_worktree_path(&path),
            area,
            include_untracked,
        }
    }

    /// The linked worktree the changes are in; `None` is the repository's own.
    pub fn linked_path(&self) -> Option<&std::path::Path> {
        match self {
            Self::LinkedWorktree { path, .. } => Some(path),
            Self::Worktree { .. } | Self::Commit(_) | Self::Comparison { .. } => None,
        }
    }

    /// The diff target for one listed change, carrying its rename source.
    pub fn target_for(&self, change: &CommitFileChange, base: Option<&CommitId>) -> DiffTarget {
        match self {
            Self::Worktree { area, .. } => DiffTarget::working_tree(change.path.clone(), *area),
            Self::LinkedWorktree { path, area, .. } => {
                DiffTarget::working_tree(change.path.clone(), *area).in_worktree(path.clone())
            }
            Self::Commit(id) => DiffTarget::commit_change(id.clone(), change),
            Self::Comparison { from, to, .. } => {
                DiffTarget::commit_range(base.unwrap_or(from).clone(), to.clone(), None)
                    .for_change(change)
            }
        }
    }

    /// Whether the working tree is one side, so external edits reload it.
    pub fn follows_worktree(&self) -> bool {
        matches!(
            self,
            Self::Comparison { to: None, .. } | Self::Worktree { .. } | Self::LinkedWorktree { .. }
        )
    }
}

/// A hosted file list's changes, loaded like a diff session.
#[derive(Clone, Debug)]
pub struct ChangeListSession {
    pub source: ChangeSource,
    pub generation: u64,
    pub rev: u64,
    pub files: Loadable<Shared<Vec<CommitFileChange>>>,
    /// The commit a comparison measured from (its merge base when asked).
    pub base: Option<CommitId>,
    pub(crate) refresh_queued: bool,
    pub(crate) loading: bool,
    pub(crate) awaiting_backend: bool,
    pub(crate) cancellation: CancellationToken,
}

impl ChangeListSession {
    pub(crate) fn new(source: ChangeSource) -> Self {
        Self {
            source,
            generation: 0,
            rev: 0,
            files: Loadable::NotLoaded,
            base: None,
            refresh_queued: false,
            loading: false,
            awaiting_backend: false,
            cancellation: CancellationToken::new(),
        }
    }

    pub(crate) fn next_generation(&mut self) -> CancellationToken {
        self.refresh_queued = false;
        self.cancellation.cancel();
        self.cancellation = CancellationToken::new();
        self.generation = self.generation.wrapping_add(1);
        self.rev = self.rev.wrapping_add(1);
        self.cancellation.clone()
    }

    pub fn is_loading(&self) -> bool {
        self.loading
    }
}

/// What refresh scheduling needs from either session kind.
pub(crate) trait Refreshable {
    fn is_loading(&self) -> bool;
    /// One more load once the one in flight completes.
    fn queue_refresh(&mut self);
}

impl Refreshable for DiffSession {
    fn is_loading(&self) -> bool {
        DiffSession::is_loading(self)
    }

    fn queue_refresh(&mut self) {
        self.refresh_queued = true;
    }
}

impl Refreshable for ChangeListSession {
    fn is_loading(&self) -> bool {
        self.loading
    }

    fn queue_refresh(&mut self) {
        self.refresh_queued = true;
    }
}

/// Messages for diff sessions. `Loaded` comes from the store's own workers.
// Inline like `Msg`, so a load does not allocate; Windows paths tip it over.
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum DiffSessionMsg {
    /// Opens `view` on `target`, or retargets it if already open.
    Open {
        repo_id: RepoId,
        lifetime: u64,
        view: DiffViewId,
        target: DiffTarget,
        /// The pane's number for this open, kept as the session's
        /// `open_request`; `None` for an open its renderer asked for.
        request: Option<u64>,
    },
    SetEncoding {
        repo_id: RepoId,
        lifetime: u64,
        view: DiffViewId,
        encoding: Option<TextEncoding>,
    },
    SetTextOverride {
        repo_id: RepoId,
        lifetime: u64,
        view: DiffViewId,
        path: PathBuf,
        value: TextOverride,
    },
    /// Changes the content presentation without touching History's navigation.
    SetContentMode {
        repo_id: RepoId,
        lifetime: u64,
        view: DiffViewId,
        preview: bool,
        edit: bool,
    },
    Clear {
        repo_id: RepoId,
        lifetime: u64,
        view: DiffViewId,
    },
    OpenEditor {
        repo_id: RepoId,
        lifetime: u64,
        view: DiffViewId,
        path: PathBuf,
    },
    ExitEditor {
        repo_id: RepoId,
        lifetime: u64,
        view: DiffViewId,
    },
    /// Reloads the current target (a new generation).
    Reload {
        repo_id: RepoId,
        lifetime: u64,
        view: DiffViewId,
    },
    LoadBlame {
        repo_id: RepoId,
        lifetime: u64,
        view: DiffViewId,
    },
    /// Cancels the session's work and forgets it.
    Close {
        repo_id: RepoId,
        lifetime: u64,
        view: DiffViewId,
    },
    /// Opens (or re-sources) change list `view`.
    OpenChanges {
        repo_id: RepoId,
        lifetime: u64,
        view: DiffViewId,
        source: ChangeSource,
    },
    CloseChanges {
        repo_id: RepoId,
        lifetime: u64,
        view: DiffViewId,
    },
    ChangesLoaded {
        repo_id: RepoId,
        view: DiffViewId,
        lifetime: u64,
        generation: u64,
        /// The commit measured from, and the files.
        result: Result<(Option<CommitId>, Vec<CommitFileChange>)>,
    },
    Loaded {
        repo_id: RepoId,
        view: DiffViewId,
        lifetime: u64,
        generation: u64,
        content: DiffSessionContent,
    },
}

#[derive(Debug)]
pub enum DiffSessionContent {
    Attributes(Result<TextAttributes>),
    Patch(Result<Diff>),
    /// Boxed: the text carries its sources and large-file sides, and this
    /// enum travels through every session message.
    FileText(Result<Option<Box<FileDiffText>>>),
    Image(Result<Option<FileDiffImage>>),
    PreviewText(Result<Option<DiffPreviewTextFile>>),
    Blame(Result<Vec<BlameLine>>),
}

/// What one session load reads.
#[derive(Clone, Debug)]
pub enum DiffSessionWork {
    Content {
        target: DiffTarget,
        encoding: Option<TextEncoding>,
        patch: bool,
        file_text: bool,
        image: bool,
        /// The one side an added or deleted file has, read whole.
        preview_text_side: Option<DiffPreviewTextSide>,
    },
    Blame {
        path: PathBuf,
        source: BlameSource,
        /// The linked worktree the file is in; `None` is the repository's own.
        worktree: Option<PathBuf>,
    },
    Changes {
        source: ChangeSource,
    },
}

impl DiffSessionWork {
    /// The linked worktree the work reads; `None` is the repository's own.
    pub fn linked_path(&self) -> Option<&std::path::Path> {
        match self {
            Self::Content { target, .. } => target.worktree(),
            Self::Blame { worktree, .. } => worktree.as_deref(),
            Self::Changes { source } => source.linked_path(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct DiffSessionEffect {
    pub repo_id: RepoId,
    pub view: DiffViewId,
    pub lifetime: u64,
    pub generation: u64,
    pub work: DiffSessionWork,
    pub cancellation: CancellationToken,
}

impl DiffSessionEffect {
    /// The replies for work that could not run.
    pub fn failed(self, error: Error) -> Vec<DiffSessionMsg> {
        let Self {
            repo_id,
            view,
            lifetime,
            generation,
            work,
            ..
        } = self;
        let reply = |content| DiffSessionMsg::Loaded {
            repo_id,
            view,
            lifetime,
            generation,
            content,
        };
        match work {
            DiffSessionWork::Content {
                target,
                patch,
                file_text,
                image,
                preview_text_side,
                ..
            } => {
                let text = error.to_string();
                let error =
                    || Error::new(ErrorKind::Backend(text.clone())).with_source(error.clone());
                let mut replies = Vec::new();
                if target.file_path().is_some() {
                    replies.push(reply(DiffSessionContent::Attributes(Err(error()))));
                }
                if patch {
                    replies.push(reply(DiffSessionContent::Patch(Err(error()))));
                }
                if file_text {
                    replies.push(reply(DiffSessionContent::FileText(Err(error()))));
                }
                if image {
                    replies.push(reply(DiffSessionContent::Image(Err(error()))));
                }
                if preview_text_side.is_some() {
                    replies.push(reply(DiffSessionContent::PreviewText(Err(error()))));
                }
                replies
            }
            DiffSessionWork::Blame { .. } => vec![reply(DiffSessionContent::Blame(Err(error)))],
            DiffSessionWork::Changes { .. } => vec![DiffSessionMsg::ChangesLoaded {
                repo_id,
                view,
                lifetime,
                generation,
                result: Err(error),
            }],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::error::Error as _;
    use std::path::Path;

    #[test]
    fn failed_content_replies_retain_the_shared_original_cause() {
        let original = Error::from(std::io::Error::from_raw_os_error(5))
            .with_context("read diff source", Some(Path::new("diff-source")));
        let message = original.to_string();
        let replies = DiffSessionEffect {
            repo_id: RepoId(7),
            view: DiffViewId(11),
            lifetime: 13,
            generation: 17,
            work: DiffSessionWork::Content {
                target: DiffTarget::working_tree("file".into(), DiffArea::Unstaged),
                encoding: None,
                patch: true,
                file_text: true,
                image: true,
                preview_text_side: None,
            },
            cancellation: CancellationToken::new(),
        }
        .failed(original.clone());
        assert_eq!(replies.len(), 4);
        for (index, reply) in replies.into_iter().enumerate() {
            let DiffSessionMsg::Loaded {
                repo_id,
                view,
                lifetime,
                generation,
                content,
            } = reply
            else {
                panic!("expected content failure");
            };
            assert_eq!(
                (repo_id, view, lifetime, generation),
                (RepoId(7), DiffViewId(11), 13, 17)
            );
            let error = match (index, content) {
                (0, DiffSessionContent::Attributes(Err(error)))
                | (1, DiffSessionContent::Patch(Err(error)))
                | (2, DiffSessionContent::FileText(Err(error)))
                | (3, DiffSessionContent::Image(Err(error))) => error,
                other => panic!("unexpected reply: {other:?}"),
            };
            assert!(matches!(error.kind(), ErrorKind::Backend(text) if text == &message));
            let source = error.source().unwrap().downcast_ref::<Error>().unwrap();
            assert_eq!(
                source.context().unwrap().path(),
                Some(Path::new("diff-source"))
            );
            assert!(std::ptr::eq(
                source.source().unwrap(),
                original.source().unwrap()
            ));
            assert_eq!(
                source
                    .source()
                    .unwrap()
                    .downcast_ref::<std::io::Error>()
                    .unwrap()
                    .raw_os_error(),
                Some(5)
            );
        }
    }
}
