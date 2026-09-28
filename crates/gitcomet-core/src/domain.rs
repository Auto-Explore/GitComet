use memchr::memchr;
use rustc_hash::FxHasher;
use smallvec::SmallVec;
use std::io::Read as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;
use std::{
    hash::{Hash, Hasher},
    ops::Deref,
};

#[cfg(test)]
use rustc_hash::FxHashMap;
#[cfg(test)]
use std::sync::Mutex;

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct RepoSpec {
    pub workdir: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct CommitId(pub Arc<str>);

pub type CommitParentIds = SmallVec<[CommitId; 2]>;

impl AsRef<str> for CommitId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for CommitId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl CommitId {
    /// Whether this id is git's "not committed yet" marker rather than a real
    /// commit. See [`is_uncommitted_commit_id`].
    pub fn is_uncommitted(&self) -> bool {
        is_uncommitted_commit_id(&self.0)
    }
}

/// Whether `id` is git's all-zero "not committed yet" object id, emitted by
/// `git blame`/`git diff` for working-tree lines that have no commit. Works for
/// any hash length (40-char SHA-1, 64-char SHA-256). An empty id is also treated
/// as uncommitted: it never names a real commit (it only arises from an
/// unparsed/unknown id), so callers that gate navigation or commit attribution
/// on a real commit must exclude it the same way.
pub fn is_uncommitted_commit_id(id: &str) -> bool {
    id.is_empty() || id.bytes().all(|b| b == b'0')
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Commit {
    pub id: CommitId,
    pub parent_ids: CommitParentIds,
    pub summary: Arc<str>,
    pub author: Arc<str>,
    pub time: SystemTime,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecentCommitMessage {
    pub id: CommitId,
    pub summary: Arc<str>,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum HistoryMode {
    #[default]
    FullReachable,
    FirstParent,
    NoMerges,
    MergesOnly,
    AllBranches,
}

impl HistoryMode {
    #[allow(non_upper_case_globals)]
    pub const CurrentBranch: Self = Self::FirstParent;

    pub fn is_all_branches(self) -> bool {
        matches!(self, Self::AllBranches)
    }

    pub fn is_current_branch_mode(self) -> bool {
        !self.is_all_branches()
    }

    pub fn guarantees_head_visibility(self) -> bool {
        matches!(self, Self::FullReachable | Self::FirstParent)
    }

    pub fn uses_first_parent_pagination(self) -> bool {
        matches!(self, Self::FirstParent)
    }
}

pub type LogScope = HistoryMode;

/// A "solo" history filter: the walk is seeded from one ref — or from one
/// remote's branches — instead of from HEAD or from every ref.
///
/// Solo is orthogonal to [`HistoryMode`]: the mode still decides *how* the walk
/// runs (first-parent, no merges, …), solo decides *where it starts*. A soloed
/// walk therefore shows exactly the commits reachable from the chosen ref, which
/// is what makes one branch's line of development readable in a busy repository.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
pub enum HistorySolo {
    /// `refs/heads/<name>`.
    LocalBranch { name: Arc<str> },
    /// `refs/remotes/<remote>/<branch>`.
    RemoteBranch { remote: Arc<str>, branch: Arc<str> },
    /// Every branch under `refs/remotes/<remote>/`.
    Remote { name: Arc<str> },
}

impl HistorySolo {
    pub fn local_branch(name: impl AsRef<str>) -> Self {
        Self::LocalBranch {
            name: Arc::from(name.as_ref()),
        }
    }

    pub fn remote_branch(remote: impl AsRef<str>, branch: impl AsRef<str>) -> Self {
        Self::RemoteBranch {
            remote: Arc::from(remote.as_ref()),
            branch: Arc::from(branch.as_ref()),
        }
    }

    pub fn remote(name: impl AsRef<str>) -> Self {
        Self::Remote {
            name: Arc::from(name.as_ref()),
        }
    }

    /// What the user sees: the branch name, `remote/branch`, or the remote.
    pub fn label(&self) -> String {
        match self {
            Self::LocalBranch { name } => name.to_string(),
            Self::RemoteBranch { remote, branch } => format!("{remote}/{branch}"),
            Self::Remote { name } => name.to_string(),
        }
    }

    /// The full ref name a single-ref solo names, or `None` for a whole remote,
    /// which has no one ref.
    pub fn ref_name(&self) -> Option<String> {
        match self {
            Self::LocalBranch { name } => Some(format!("refs/heads/{name}")),
            Self::RemoteBranch { remote, branch } => {
                Some(format!("refs/remotes/{remote}/{branch}"))
            }
            Self::Remote { .. } => None,
        }
    }
}

/// The set of refs the history is soloed on, empty when it is not soloed.
///
/// Solo is a set rather than a single ref because the gesture is a per-ref
/// toggle: soloing two branches seeds the walk from both and shows the union of
/// what they reach, which is how you compare two lines of development without
/// the rest of the repository in the way.
///
/// Kept sorted and deduplicated so two sets built in different orders are the
/// same value — walk caches and snapshots are keyed on it.
#[derive(Clone, Debug, Default, Eq, PartialEq, Hash)]
pub struct HistorySoloSet(Arc<[HistorySolo]>);

impl HistorySoloSet {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn contains(&self, target: &HistorySolo) -> bool {
        self.0.contains(target)
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &HistorySolo> {
        self.0.iter()
    }

    pub fn as_slice(&self) -> &[HistorySolo] {
        &self.0
    }

    /// The one target, when exactly one is soloed.
    pub fn single(&self) -> Option<&HistorySolo> {
        match self.0.as_ref() {
            [only] => Some(only),
            _ => None,
        }
    }

    /// This set with `target` added, or removed when it is already in it. The
    /// menu entry is a toggle, and this is that toggle.
    pub fn toggled(&self, target: &HistorySolo) -> Self {
        if self.contains(target) {
            Self::from_iter(self.iter().filter(|held| *held != target).cloned())
        } else {
            Self::from_iter(self.iter().cloned().chain(std::iter::once(target.clone())))
        }
    }

    /// This set without the targets `keep` rejects. Used to drop refs that have
    /// been deleted while leaving the rest of the solo intact.
    pub fn retaining(&self, keep: impl FnMut(&HistorySolo) -> bool) -> Self {
        let mut keep = keep;
        Self::from_iter(self.iter().filter(|target| keep(target)).cloned())
    }

    /// What the header shows: the ref's own label when one is soloed, a count
    /// when several are.
    pub fn label(&self) -> Option<String> {
        match self.0.as_ref() {
            [] => None,
            [only] => Some(only.label()),
            many => Some(format!("{} refs", many.len())),
        }
    }

    /// Whether a walk in `mode`, seeded by this set, is guaranteed to have HEAD
    /// as its first commit.
    ///
    /// The guarantee belongs to the mode and the seed together: a soloed walk
    /// starts at the soloed refs, so its first row says nothing about HEAD even
    /// under a mode that would otherwise promise it.
    pub fn head_is_first(&self, mode: HistoryMode) -> bool {
        self.is_empty() && mode.guarantees_head_visibility()
    }
}

impl FromIterator<HistorySolo> for HistorySoloSet {
    fn from_iter<T: IntoIterator<Item = HistorySolo>>(iter: T) -> Self {
        let mut targets: Vec<_> = iter.into_iter().collect();
        targets.sort();
        targets.dedup();
        Self(Arc::from(targets))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitDetails {
    pub id: CommitId,
    pub message: String,
    pub author_name: String,
    pub author_email: String,
    /// Author timestamp in unix seconds; 0 when unavailable.
    pub authored_at_unix: i64,
    pub committed_at: String,
    /// Committer timestamp in unix seconds; 0 when unavailable. Lets the UI
    /// format the date per user preference instead of showing the raw
    /// `committed_at` string.
    pub committed_at_unix: i64,
    pub parent_ids: Vec<CommitId>,
    pub files: Vec<CommitFileChange>,
}

/// Verification outcome for a commit signature, from `git log %G?`.
///
/// `E` (key missing) and `N` (unsigned) have no variant: both mean "no badge",
/// and are represented by the absence of a [`CommitSignature`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SignatureStatus {
    /// `G` — good signature from a certified key.
    Good,
    /// `U` — good signature, key not certified in the local web of trust.
    GoodUncertified,
    /// `X` — good signature that has expired.
    Expired,
    /// `Y` — good signature made by a key that has expired.
    ExpiredKey,
    /// `B` — signature does not match the commit.
    Bad,
    /// `R` — good signature made by a revoked key.
    Revoked,
}

impl SignatureStatus {
    /// `None` for the codes that carry no badge (`E`, `N`) and anything unknown.
    pub fn from_git_code(code: u8) -> Option<Self> {
        match code {
            b'G' => Some(Self::Good),
            b'U' => Some(Self::GoodUncertified),
            b'X' => Some(Self::Expired),
            b'Y' => Some(Self::ExpiredKey),
            b'B' => Some(Self::Bad),
            b'R' => Some(Self::Revoked),
            _ => None,
        }
    }

    /// Whether the signature checked out with a trusted signing identity.
    pub fn is_verified(self) -> bool {
        matches!(self, Self::Good)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SignatureFormat {
    OpenPgp,
    Ssh,
    X509,
}

impl SignatureFormat {
    /// Reads the format off the armor header of a `gpgsig` payload.
    pub fn from_armor(signature: &[u8]) -> Option<Self> {
        // Git matches raw prefixes, including PGP MESSAGE armor. Leading
        // whitespace is invalid and must not be sent to `git log` as signed.
        [
            (b"-----BEGIN PGP SIGNATURE-----".as_slice(), Self::OpenPgp),
            (b"-----BEGIN PGP MESSAGE-----".as_slice(), Self::OpenPgp),
            (b"-----BEGIN SSH SIGNATURE-----".as_slice(), Self::Ssh),
            (b"-----BEGIN SIGNED MESSAGE-----".as_slice(), Self::X509),
        ]
        .into_iter()
        .find_map(|(prefix, format)| signature.starts_with(prefix).then_some(format))
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OpenPgp => "GPG",
            Self::Ssh => "SSH",
            Self::X509 => "X.509",
        }
    }
}

/// A set of [`SignatureFormat`]s, such as the formats whose verifier is installed.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct SignatureFormats(u8);

impl SignatureFormats {
    pub const NONE: Self = Self(0);
    pub const ALL: Self = Self(0b111);

    const fn bit(format: SignatureFormat) -> u8 {
        match format {
            SignatureFormat::OpenPgp => 0b001,
            SignatureFormat::Ssh => 0b010,
            SignatureFormat::X509 => 0b100,
        }
    }

    #[must_use]
    pub const fn with(self, format: SignatureFormat) -> Self {
        Self(self.0 | Self::bit(format))
    }

    pub const fn contains(self, format: SignatureFormat) -> bool {
        self.0 & Self::bit(format) != 0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// A verified commit signature. Only built for commits that earn a badge, so
/// "absent from the signature map" and "no badge" are the same thing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitSignature {
    pub status: SignatureStatus,
    pub format: SignatureFormat,
    /// Signer identity (`%GS`); `None` when git could not name one.
    pub signer: Option<Arc<str>>,
    /// Key id or fingerprint (`%GK`).
    pub key_id: Option<Arc<str>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitFileChange {
    pub path: PathBuf,
    pub kind: FileStatusKind,
    pub is_submodule: bool,
    /// Added line count; `None` for binary files, submodules, or when the
    /// commit was too large to compute per-file stats.
    pub additions: Option<u32>,
    /// Removed line count; `None` under the same conditions as `additions`.
    pub deletions: Option<u32>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Branch {
    pub name: String,
    pub target: CommitId,
    pub upstream: Option<Upstream>,
    pub divergence: Option<UpstreamDivergence>,
}

/// Decorative tip-commit details for a ref, keyed by short refname (`main`,
/// `origin/main`). Deliberately kept out of [`Branch`]: branch listing has a
/// loose-ref fast path that never reads commit objects, and this data is only
/// needed when a picker that displays it is opened.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RefMetadata {
    pub author: String,
    /// Committer date as a Unix timestamp in seconds.
    pub committed_at: i64,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tag {
    pub name: String,
    pub target: CommitId,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteTag {
    pub remote: String,
    pub name: String,
    pub target: CommitId,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Upstream {
    pub remote: String,
    pub branch: String,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct UpstreamDivergence {
    pub ahead: usize,
    pub behind: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Remote {
    pub name: String,
    pub url: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileEntryKind {
    File,
    Directory,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash, Default)]
pub enum FileSource {
    #[default]
    WorkingDirectory,
    Commit(CommitId),
    Branch(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileEntry {
    pub name: String,
    pub path: Arc<PathBuf>,
    pub kind: FileEntryKind,
    pub depth: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Worktree {
    pub path: PathBuf,
    pub head: Option<CommitId>,
    pub branch: Option<String>,
    pub detached: bool,
}

/// Uncommitted-change counts for one linked worktree, gathered by opening a
/// throwaway handle at its path. Counts follow the same rules as the history
/// pane's working-tree row: staged and unstaged are summed, so a file that is
/// both staged and dirty counts twice.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorktreeDirtySummary {
    pub path: PathBuf,
    /// Commit this worktree has checked out. Carried here rather than looked up
    /// in the repo's worktree list, because that list is loaded lazily (only
    /// when the sidebar's Worktrees section is opened) and the history rows must
    /// not depend on the sidebar having been expanded.
    pub head: Option<CommitId>,
    pub branch: Option<String>,
    pub detached: bool,
    pub added: usize,
    pub modified: usize,
    pub deleted: usize,
    /// The changed files themselves, kept split the way git reports them.
    ///
    /// Only populated for the worktree whose row is selected. Every other
    /// worktree carries counts alone: the lists are read by one pane, for one
    /// worktree at a time, while an un-ignored `target/` or `node_modules/` in
    /// *any* linked worktree would otherwise park tens of thousands of
    /// `FileStatus` values in application state and re-compare them on every
    /// scan. Empty lists next to non-zero counts mean "not loaded yet", not
    /// "no files" -- the scan that carries them is requested when the row is
    /// selected.
    pub staged: Vec<FileStatus>,
    pub unstaged: Vec<FileStatus>,
    /// Filled only for the selected worktree, like the lists above. Empty means
    /// "not loaded", not "no counts".
    pub line_stats: UncommittedLineStats,
}

impl WorktreeDirtySummary {
    pub fn is_dirty(&self) -> bool {
        self.added > 0 || self.modified > 0 || self.deleted > 0
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum SubmoduleStatus {
    UpToDate,
    NotInitialized,
    HeadMismatch,
    MergeConflict,
    MissingMapping,
    Unknown(char),
}

impl SubmoduleStatus {
    #[cfg(test)]
    pub fn from_git_status_marker(marker: char) -> Self {
        match marker {
            ' ' => Self::UpToDate,
            '-' => Self::NotInitialized,
            '+' => Self::HeadMismatch,
            'U' => Self::MergeConflict,
            '!' => Self::MissingMapping,
            other => Self::Unknown(other),
        }
    }

    #[cfg(test)]
    pub fn git_status_marker(self) -> char {
        match self {
            Self::UpToDate => ' ',
            Self::NotInitialized => '-',
            Self::HeadMismatch => '+',
            Self::MergeConflict => 'U',
            Self::MissingMapping => '!',
            Self::Unknown(marker) => marker,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Submodule {
    pub path: PathBuf,
    pub recorded_head: CommitId,
    pub checked_out_head: Option<CommitId>,
    pub status: SubmoduleStatus,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteBranch {
    pub remote: String,
    pub name: String,
    pub target: CommitId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileConflictKind {
    BothDeleted,
    AddedByUs,
    DeletedByThem,
    AddedByThem,
    DeletedByUs,
    BothAdded,
    BothModified,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileStatus {
    pub path: PathBuf,
    pub kind: FileStatusKind,
    pub conflict: Option<FileConflictKind>,
}

/// `None` means unknown: binary, over the size cap, or not reported by git at
/// all — an untracked file is in neither index lane.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LineStats {
    pub additions: Option<u32>,
    pub deletions: Option<u32>,
}

impl LineStats {
    pub const UNKNOWN: Self = Self {
        additions: None,
        deletions: None,
    };
}

impl From<(Option<u32>, Option<u32>)> for LineStats {
    fn from((additions, deletions): (Option<u32>, Option<u32>)) -> Self {
        Self {
            additions,
            deletions,
        }
    }
}

/// Keyed the way `FileStatus` reports paths, so the join is a map lookup. An
/// absent key means git has no counts for that file.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct UncommittedLineStats {
    pub staged: rustc_hash::FxHashMap<PathBuf, LineStats>,
    pub unstaged: rustc_hash::FxHashMap<PathBuf, LineStats>,
}

impl UncommittedLineStats {
    pub fn for_area(&self, area: DiffArea) -> &rustc_hash::FxHashMap<PathBuf, LineStats> {
        match area {
            DiffArea::Staged => &self.staged,
            DiffArea::Unstaged => &self.unstaged,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SubmoduleInnerChange {
    pub path: PathBuf,
    pub kind: FileStatusKind,
    pub additions: Option<u32>,
    pub deletions: Option<u32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SubmoduleDiffSummaryMode {
    Worktree,
    CommitHistory,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SubmoduleDiffRangeKind {
    StagedPointer,
    UnstagedPointer,
    CommitHistory,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SubmoduleDiffRange {
    pub kind: SubmoduleDiffRangeKind,
    pub from: Option<CommitId>,
    pub to: Option<CommitId>,
    pub changes: Vec<SubmoduleInnerChange>,
    pub unavailable_reason: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SubmoduleDiffSummary {
    pub path: PathBuf,
    pub mode: SubmoduleDiffSummaryMode,
    pub status: Option<SubmoduleStatus>,
    pub checkout_available: bool,
    pub commit_id: Option<CommitId>,
    pub parent_commit_id: Option<CommitId>,
    pub checked_out_head: Option<CommitId>,
    pub ranges: Vec<SubmoduleDiffRange>,
    pub live_staged: Vec<SubmoduleInnerChange>,
    pub live_unstaged: Vec<SubmoduleInnerChange>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RepoStatus {
    /// Shared: the backend's staged-status cache and the app model both keep
    /// these lists, and every refresh copied them in and out.
    pub staged: Arc<Vec<FileStatus>>,
    pub unstaged: Arc<Vec<FileStatus>>,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileStatusKind {
    Untracked,
    Modified,
    Added,
    Deleted,
    Renamed,
    Conflicted,
}

/// Bucket a status list into `(added, modified, deleted)` the way the history
/// pane's uncommitted-changes rows report it.
///
/// Shared so the working-tree row and the per-worktree scan can never drift
/// apart. Callers that want a combined figure sum the staged and unstaged
/// results, which double-counts a file that is both staged and dirty in the
/// worktree — that is the long-standing behaviour of the working-tree row.
pub fn count_file_statuses(entries: &[FileStatus]) -> (usize, usize, usize) {
    let mut added = 0usize;
    let mut modified = 0usize;
    let mut deleted = 0usize;
    for entry in entries {
        match entry.kind {
            FileStatusKind::Untracked | FileStatusKind::Added => added += 1,
            FileStatusKind::Deleted => deleted += 1,
            FileStatusKind::Modified | FileStatusKind::Renamed | FileStatusKind::Conflicted => {
                modified += 1
            }
        }
    }
    (added, modified, deleted)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum DiffArea {
    Staged,
    Unstaged,
}

/// What a blame computation runs against: a committed revision (or HEAD when
/// `None`), or the working-tree content shown on the new side of a
/// staged/unstaged diff. Working-tree blame attributes uncommitted lines to a
/// synthetic "Not Committed Yet" entry.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum BlameSource {
    Revision(Option<String>),
    WorkingTree(DiffArea),
}

/// Git's canonical empty tree object. Usable anywhere a diff wants a base with
/// no content — comparing against it is how the changes a root commit
/// *introduces* are expressed, since a root commit has no parent to diff from.
pub const EMPTY_TREE_ID: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DiffTarget {
    WorkingTree {
        path: PathBuf,
        area: DiffArea,
    },
    Commit {
        commit_id: CommitId,
        path: Option<PathBuf>,
    },
    CommitRange {
        from_commit_id: CommitId,
        /// The newer side of the comparison. `Some(id)` compares two commits
        /// (`git diff from to`); `None` compares `from` against the live working
        /// tree (`git diff from`), so the tip tracks uncommitted changes.
        to_commit_id: Option<CommitId>,
        path: Option<PathBuf>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiffPreviewTextSide {
    Old,
    New,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiffPreviewTextFile {
    pub path: PathBuf,
    pub side: DiffPreviewTextSide,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Diff {
    pub target: DiffTarget,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug)]
struct SharedLineTextStorage {
    text: String,
}

#[derive(Clone, Debug)]
pub struct SharedLineText {
    storage: Arc<SharedLineTextStorage>,
    start: u32,
    len: u32,
}

impl SharedLineText {
    fn from_storage(storage: &Arc<SharedLineTextStorage>, range: std::ops::Range<usize>) -> Self {
        Self {
            storage: Arc::clone(storage),
            start: u32::try_from(range.start).unwrap_or(u32::MAX),
            len: u32::try_from(range.end.saturating_sub(range.start)).unwrap_or(u32::MAX),
        }
    }

    pub fn from_owned(text: impl Into<String>) -> Self {
        let text = text.into();
        let len = text.len();
        Self {
            storage: Arc::new(SharedLineTextStorage { text }),
            start: 0,
            len: u32::try_from(len).unwrap_or(u32::MAX),
        }
    }

    pub fn len(&self) -> usize {
        self.len as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn starts_with(&self, prefix: &str) -> bool {
        self.as_ref().starts_with(prefix)
    }

    pub fn to_arc(&self) -> Arc<str> {
        Arc::from(self.as_ref())
    }

    pub fn slice(&self, range: std::ops::Range<usize>) -> Option<Self> {
        if range.start > range.end || range.end > self.len() {
            return None;
        }

        let start = (self.start as usize).checked_add(range.start)?;
        Some(Self {
            storage: Arc::clone(&self.storage),
            start: u32::try_from(start).ok()?,
            len: u32::try_from(range.end.saturating_sub(range.start)).ok()?,
        })
    }

    pub(crate) fn shares_storage_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.storage, &other.storage)
    }
}

impl AsRef<str> for SharedLineText {
    fn as_ref(&self) -> &str {
        let start = self.start as usize;
        let end = start.saturating_add(self.len as usize);
        &self.storage.text[start..end]
    }
}

impl Deref for SharedLineText {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        self.as_ref()
    }
}

impl Eq for SharedLineText {}

impl PartialEq for SharedLineText {
    fn eq(&self, other: &Self) -> bool {
        self.as_ref() == other.as_ref()
    }
}

impl Hash for SharedLineText {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.as_ref().hash(state);
    }
}

impl From<&str> for SharedLineText {
    fn from(value: &str) -> Self {
        Self::from_owned(value.to_owned())
    }
}

impl From<String> for SharedLineText {
    fn from(value: String) -> Self {
        Self::from_owned(value)
    }
}

impl From<SharedLineText> for Arc<str> {
    fn from(value: SharedLineText) -> Self {
        value.to_arc()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileDiffTextSource {
    pub path: PathBuf,
    pub identity: Arc<str>,
}

impl FileDiffTextSource {
    pub fn new(path: PathBuf) -> Self {
        let identity = Self::filesystem_identity(&path);
        Self { path, identity }
    }

    pub fn with_identity(path: PathBuf, identity: impl Into<Arc<str>>) -> Self {
        Self {
            path,
            identity: identity.into(),
        }
    }

    fn filesystem_identity(path: &std::path::Path) -> Arc<str> {
        let mut hasher = FxHasher::default();
        path.hash(&mut hasher);
        if let Ok(metadata) = std::fs::metadata(path) {
            metadata.len().hash(&mut hasher);
            metadata.is_file().hash(&mut hasher);
            if let Ok(modified) = metadata.modified()
                && let Ok(duration) = modified.duration_since(SystemTime::UNIX_EPOCH)
            {
                duration.as_secs().hash(&mut hasher);
                duration.subsec_nanos().hash(&mut hasher);
            }
        }
        Arc::from(format!("{:016x}", hasher.finish()))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileDiffText {
    pub path: PathBuf,
    pub old_source: Option<FileDiffTextSource>,
    pub new_source: Option<FileDiffTextSource>,
    pub old: Option<Arc<str>>,
    pub new: Option<Arc<str>>,
    content_signature: u64,
}

impl FileDiffText {
    pub fn new(path: PathBuf, old: Option<String>, new: Option<String>) -> Self {
        Self::new_shared(path, old.map(Arc::<str>::from), new.map(Arc::<str>::from))
    }

    pub fn new_shared(path: PathBuf, old: Option<Arc<str>>, new: Option<Arc<str>>) -> Self {
        let content_signature =
            Self::content_signature_for_parts(&path, None, None, old.as_deref(), new.as_deref());
        Self {
            path,
            old_source: None,
            new_source: None,
            old,
            new,
            content_signature,
        }
    }

    pub fn new_sources(
        path: PathBuf,
        old_source: Option<FileDiffTextSource>,
        new_source: Option<FileDiffTextSource>,
    ) -> Self {
        let content_signature = Self::content_signature_for_parts(
            &path,
            old_source.as_ref(),
            new_source.as_ref(),
            None,
            None,
        );
        Self {
            path,
            old_source,
            new_source,
            old: None,
            new: None,
            content_signature,
        }
    }

    pub fn content_signature(&self) -> u64 {
        self.content_signature
    }

    fn content_signature_for_parts(
        path: &std::path::Path,
        old_source: Option<&FileDiffTextSource>,
        new_source: Option<&FileDiffTextSource>,
        old: Option<&str>,
        new: Option<&str>,
    ) -> u64 {
        let mut hasher = FxHasher::default();
        path.hash(&mut hasher);
        old_source
            .map(|source| (&source.path, &source.identity))
            .hash(&mut hasher);
        new_source
            .map(|source| (&source.path, &source.identity))
            .hash(&mut hasher);
        old.hash(&mut hasher);
        new.hash(&mut hasher);
        hasher.finish()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileDiffImage {
    pub path: PathBuf,
    pub old: Option<Vec<u8>>,
    pub new: Option<Vec<u8>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub text: SharedLineText,
}

pub trait DiffRowProvider {
    type RowRef: Clone;
    type SliceIter<'a>: Iterator<Item = Self::RowRef> + 'a
    where
        Self: 'a;

    fn len_hint(&self) -> usize;
    fn row(&self, ix: usize) -> Option<Self::RowRef>;
    fn slice(&self, start: usize, end: usize) -> Self::SliceIter<'_>;
}

#[cfg(test)]
#[derive(Debug)]
pub(crate) struct PagedDiffLineProvider {
    lines: Arc<[DiffLine]>,
    page_size: usize,
    pages: Mutex<FxHashMap<usize, Arc<[DiffLine]>>>,
}

#[cfg(test)]
impl PagedDiffLineProvider {
    pub(crate) fn new(lines: Arc<[DiffLine]>, page_size: usize) -> Self {
        Self {
            lines,
            page_size: page_size.max(1),
            pages: Mutex::new(FxHashMap::default()),
        }
    }

    pub fn cached_page_count(&self) -> usize {
        self.pages.lock().map(|pages| pages.len()).unwrap_or(0)
    }

    fn page_bounds(&self, page_ix: usize) -> Option<(usize, usize)> {
        let start = page_ix.saturating_mul(self.page_size);
        (start < self.lines.len()).then(|| {
            let end = start.saturating_add(self.page_size).min(self.lines.len());
            (start, end)
        })
    }

    fn load_page(&self, page_ix: usize) -> Option<Arc<[DiffLine]>> {
        if let Ok(pages) = self.pages.lock()
            && let Some(page) = pages.get(&page_ix)
        {
            return Some(Arc::clone(page));
        }

        let (start, end) = self.page_bounds(page_ix)?;
        let page = Arc::<[DiffLine]>::from(&self.lines[start..end]);
        if let Ok(mut pages) = self.pages.lock() {
            return Some(Arc::clone(
                pages.entry(page_ix).or_insert_with(|| Arc::clone(&page)),
            ));
        }
        Some(page)
    }
}

#[cfg(test)]
impl DiffRowProvider for PagedDiffLineProvider {
    type RowRef = DiffLine;
    type SliceIter<'a>
        = std::vec::IntoIter<DiffLine>
    where
        Self: 'a;

    fn len_hint(&self) -> usize {
        self.lines.len()
    }

    fn row(&self, ix: usize) -> Option<Self::RowRef> {
        if ix >= self.lines.len() {
            return None;
        }
        let page_ix = ix / self.page_size;
        let row_ix = ix % self.page_size;
        let page = self.load_page(page_ix)?;
        page.get(row_ix).cloned()
    }

    fn slice(&self, start: usize, end: usize) -> Self::SliceIter<'_> {
        if start >= end || start >= self.lines.len() {
            return Vec::new().into_iter();
        }
        let end = end.min(self.lines.len());
        let mut rows = Vec::with_capacity(end - start);
        let mut ix = start;
        while ix < end {
            let page_ix = ix / self.page_size;
            let page_row_ix = ix % self.page_size;
            let Some(page) = self.load_page(page_ix) else {
                break;
            };
            if let Some(line) = page.get(page_row_ix) {
                rows.push(line.clone());
                ix += 1;
            } else {
                break;
            }
        }
        rows.into_iter()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiffLineKind {
    Header,
    Hunk,
    Add,
    Remove,
    Context,
}

impl Diff {
    pub const MAX_UNIFIED_BYTES: u64 = 64 * 1024 * 1024;
    pub const MAX_UNIFIED_LINES: usize = 1_000_000;
    /// Start of the row appended when a diff was cut at a display limit.
    pub const TRUNCATION_NOTICE_PREFIX: &'static str = "... diff truncated";

    fn line_capacity_from_bytes(bytes: &[u8]) -> usize {
        if bytes.is_empty() {
            return 0;
        }

        memchr::memchr_iter(b'\n', bytes).count() + usize::from(!bytes.ends_with(b"\n"))
    }

    fn classify_unified_line_bytes(raw: &[u8]) -> DiffLineKind {
        match raw.first().copied() {
            Some(b'@') if raw.starts_with(b"@@") => DiffLineKind::Hunk,
            Some(b'd') if raw.starts_with(b"diff ") || raw.starts_with(b"deleted file mode ") => {
                DiffLineKind::Header
            }
            Some(b'i') if raw.starts_with(b"index ") => DiffLineKind::Header,
            Some(b'-') if raw.starts_with(b"--- ") => DiffLineKind::Header,
            Some(b'-') => DiffLineKind::Remove,
            Some(b'+') if raw.starts_with(b"+++ ") => DiffLineKind::Header,
            Some(b'+') => DiffLineKind::Add,
            Some(b'n') if raw.starts_with(b"new file mode ") => DiffLineKind::Header,
            Some(b's') if raw.starts_with(b"similarity index ") => DiffLineKind::Header,
            Some(b'r') if raw.starts_with(b"rename from ") || raw.starts_with(b"rename to ") => {
                DiffLineKind::Header
            }
            Some(b'B') if raw.starts_with(b"Binary files ") => DiffLineKind::Header,
            _ => DiffLineKind::Context,
        }
    }

    fn parsed_unified_line(raw: &str) -> DiffLine {
        DiffLine {
            kind: Self::classify_unified_line_bytes(raw.as_bytes()),
            text: SharedLineText::from(raw),
        }
    }

    fn trim_unified_line_bytes(raw: &[u8]) -> &[u8] {
        raw.strip_suffix(b"\r").unwrap_or(raw)
    }

    pub fn from_unified_owned(target: DiffTarget, text: String) -> Self {
        let storage = Arc::new(SharedLineTextStorage { text });
        let bytes = storage.text.as_bytes();
        let mut lines = Vec::with_capacity(Self::line_capacity_from_bytes(bytes));

        let mut start = 0usize;
        while start < bytes.len() {
            let line_end = match memchr(b'\n', &bytes[start..]) {
                Some(offset) => start + offset,
                None => bytes.len(),
            };
            let raw_end = Self::trim_unified_line_bytes(&bytes[start..line_end]).len() + start;
            lines.push(DiffLine {
                kind: Self::classify_unified_line_bytes(&bytes[start..raw_end]),
                text: SharedLineText::from_storage(&storage, start..raw_end),
            });
            if line_end == bytes.len() {
                break;
            }
            start = line_end + 1;
        }

        Self { target, lines }
    }

    pub fn from_unified_iter<'a>(
        target: DiffTarget,
        lines: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        let mut out = Vec::new();
        for raw in lines {
            out.push(Self::parsed_unified_line(raw));
        }
        Self { target, lines: out }
    }

    /// Read a unified diff, cutting it at the display limits rather than failing.
    fn read_unified_text_with_limits<R: std::io::Read>(
        mut reader: R,
        max_bytes: u64,
        max_lines: usize,
    ) -> std::io::Result<(String, Option<String>)> {
        let mut bytes = Vec::new();
        (&mut reader)
            .take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)?;

        let mut notice = None;
        if bytes.len() as u64 > max_bytes {
            // Drain to the end so Git exits normally rather than by SIGPIPE,
            // whose non-zero status would outrank the diff we just read. A
            // failure here must not cost us that diff either.
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
            bytes.truncate(Self::line_boundary_at_or_before(&bytes, max_bytes as usize));
            notice = Some(Self::truncation_notice(&format!("{max_bytes}-byte")));
        }

        let mut text = String::from_utf8(bytes).map_err(|err| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unified diff is not valid UTF-8: {err}"),
            )
        })?;

        if Self::line_capacity_from_bytes(text.as_bytes()) > max_lines {
            text.truncate(Self::line_boundary_after_lines(text.as_bytes(), max_lines));
            notice = Some(Self::truncation_notice(&format!("{max_lines}-line")));
        }
        Ok((text, notice))
    }

    fn truncation_notice(limit: &str) -> String {
        format!(
            "{} at the {limit} display limit",
            Self::TRUNCATION_NOTICE_PREFIX
        )
    }

    /// Largest cut at or before `limit` on a line boundary, else a UTF-8 one.
    fn line_boundary_at_or_before(bytes: &[u8], limit: usize) -> usize {
        let head = &bytes[..limit.min(bytes.len())];
        if let Some(index) = memchr::memrchr(b'\n', head) {
            return index + 1;
        }
        let mut cut = head.len();
        while cut > 0 && bytes.get(cut).is_some_and(|byte| byte & 0xC0 == 0x80) {
            cut -= 1;
        }
        cut
    }

    /// The byte just past the `count`-th line.
    fn line_boundary_after_lines(bytes: &[u8], count: usize) -> usize {
        let mut start = 0usize;
        for _ in 0..count {
            match memchr(b'\n', &bytes[start..]) {
                Some(offset) => start += offset + 1,
                None => return bytes.len(),
            }
        }
        start
    }

    /// Whether a prospective unified diff fits the display limits.
    pub fn fits_unified_limits(byte_count: u64, line_count: usize) -> bool {
        byte_count <= Self::MAX_UNIFIED_BYTES && line_count <= Self::MAX_UNIFIED_LINES
    }

    pub fn read_unified_text<R: std::io::Read>(
        reader: R,
    ) -> std::io::Result<(String, Option<String>)> {
        Self::read_unified_text_with_limits(
            reader,
            Self::MAX_UNIFIED_BYTES,
            Self::MAX_UNIFIED_LINES,
        )
    }

    fn from_unified_reader_with_limits<R: std::io::Read>(
        target: DiffTarget,
        reader: R,
        max_bytes: u64,
        max_lines: usize,
    ) -> std::io::Result<Self> {
        let (text, notice) = Self::read_unified_text_with_limits(reader, max_bytes, max_lines)?;
        let mut diff = Self::from_unified_owned(target, text);
        if let Some(notice) = notice {
            diff.lines.push(DiffLine {
                kind: DiffLineKind::Header,
                text: SharedLineText::from(notice.as_str()),
            });
        }
        Ok(diff)
    }

    pub fn from_unified_reader<R: std::io::Read>(
        target: DiffTarget,
        reader: R,
    ) -> std::io::Result<Self> {
        Self::from_unified_reader_with_limits(
            target,
            reader,
            Self::MAX_UNIFIED_BYTES,
            Self::MAX_UNIFIED_LINES,
        )
    }

    pub fn from_unified(target: DiffTarget, text: &str) -> Self {
        Self::from_unified_owned(target, text.to_owned())
    }

    #[cfg(test)]
    pub(crate) fn paged_lines(&self, page_size: usize) -> PagedDiffLineProvider {
        PagedDiffLineProvider::new(Arc::from(self.lines.clone()), page_size)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StashEntry {
    pub index: usize,
    pub id: CommitId,
    pub message: Arc<str>,
    pub created_at: Option<SystemTime>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReflogEntry {
    pub index: usize,
    pub new_id: CommitId,
    pub message: Arc<str>,
    pub time: Option<SystemTime>,
    pub selector: Arc<str>,
    /// The committer name recorded on this reflog line (git stores one
    /// committer identity per entry, distinct from the commit's own author).
    /// Empty when the backend could not resolve one.
    pub author: Arc<str>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LogPage {
    pub commits: Vec<Commit>,
    pub next_cursor: Option<LogCursor>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LogCursor {
    pub last_seen: CommitId,
    /// Optional backend-provided resume hint for the next page. Consumers should
    /// treat this as an opaque optimization and fall back to `last_seen`
    /// semantics when it is absent.
    pub resume_from: Option<CommitId>,
    /// Optional backend-provided opaque token for resuming more complex walks.
    /// Consumers must treat this as an implementation detail and fall back to
    /// `last_seen` semantics when it is absent or stale.
    pub resume_token: Option<Arc<str>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustc_hash::FxHashSet;
    use std::io::Cursor;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime};

    #[test]
    fn uncommitted_commit_id_detects_zero_and_empty_for_any_hash_length() {
        // git's all-zero sentinel, SHA-1 (40) and SHA-256 (64) widths.
        assert!(is_uncommitted_commit_id(&"0".repeat(40)));
        assert!(is_uncommitted_commit_id(&"0".repeat(64)));
        // An empty/unparsed id is treated as uncommitted (names no real commit).
        assert!(is_uncommitted_commit_id(""));
        // Real commit ids of either width are committed.
        assert!(!is_uncommitted_commit_id("deadbeef"));
        assert!(!is_uncommitted_commit_id(&format!("{}1", "0".repeat(63))));
        // CommitId delegates to the same rule.
        assert!(CommitId("0".repeat(40).into()).is_uncommitted());
        assert!(CommitId("".into()).is_uncommitted());
        assert!(!CommitId("abc123".into()).is_uncommitted());
    }

    #[test]
    fn submodule_status_maps_known_git_markers() {
        assert_eq!(
            SubmoduleStatus::from_git_status_marker(' '),
            SubmoduleStatus::UpToDate
        );
        assert_eq!(
            SubmoduleStatus::from_git_status_marker('-'),
            SubmoduleStatus::NotInitialized
        );
        assert_eq!(
            SubmoduleStatus::from_git_status_marker('+'),
            SubmoduleStatus::HeadMismatch
        );
        assert_eq!(
            SubmoduleStatus::from_git_status_marker('U'),
            SubmoduleStatus::MergeConflict
        );
        assert_eq!(
            SubmoduleStatus::from_git_status_marker('!'),
            SubmoduleStatus::MissingMapping
        );
    }

    #[test]
    fn submodule_status_round_trips_unknown_git_marker() {
        let status = SubmoduleStatus::from_git_status_marker('M');
        assert_eq!(status, SubmoduleStatus::Unknown('M'));
        assert_eq!(status.git_status_marker(), 'M');
    }

    #[test]
    fn unified_reader_matches_string_parser() {
        let target = DiffTarget::WorkingTree {
            path: PathBuf::from("src/main.rs"),
            area: DiffArea::Unstaged,
        };
        let unified = "\
diff --git a/src/main.rs b/src/main.rs\n\
index 1111111..2222222 100644\n\
--- a/src/main.rs\n\
+++ b/src/main.rs\n\
@@ -1,2 +1,3 @@\n\
 fn main() {\n\
-    println!(\"old\");\n\
+    println!(\"new\");\n\
+    println!(\"extra\");\n\
 }\n";

        let from_text = Diff::from_unified(target.clone(), unified);
        let from_reader = Diff::from_unified_reader(target, Cursor::new(unified.as_bytes()))
            .expect("reader parse should succeed");

        assert_eq!(from_reader, from_text);
        assert_eq!(from_reader.lines[0].kind, DiffLineKind::Header);
        assert_eq!(from_reader.lines[4].kind, DiffLineKind::Hunk);
        assert_eq!(from_reader.lines[6].kind, DiffLineKind::Remove);
        assert_eq!(from_reader.lines[7].kind, DiffLineKind::Add);
    }

    #[test]
    fn unified_reader_trims_crlf_line_endings() {
        let target = DiffTarget::WorkingTree {
            path: PathBuf::from("README.md"),
            area: DiffArea::Unstaged,
        };
        let unified = "\
@@ -1 +1 @@\r\n\
-old\r\n\
+new\r\n";

        let diff = Diff::from_unified_reader(target, Cursor::new(unified.as_bytes()))
            .expect("reader parse should succeed");
        assert_eq!(diff.lines.len(), 3);
        assert_eq!(diff.lines[0].kind, DiffLineKind::Hunk);
        assert_eq!(diff.lines[1].text.as_ref(), "-old");
        assert_eq!(diff.lines[2].text.as_ref(), "+new");
    }

    #[test]
    fn unified_reader_handles_small_buffer_chunks_without_extra_newline_bytes() {
        let target = DiffTarget::WorkingTree {
            path: PathBuf::from("src/lib.rs"),
            area: DiffArea::Unstaged,
        };
        let unified = "\
diff --git a/src/lib.rs b/src/lib.rs\r\n\
@@ -1,2 +1,2 @@\r\n\
-alpha beta gamma delta epsilon\r\n\
+omega beta gamma delta epsilon\r\n";

        let reader = std::io::BufReader::with_capacity(7, Cursor::new(unified.as_bytes()));
        let diff = Diff::from_unified_reader(target, reader).expect("reader parse should succeed");

        assert_eq!(diff.lines.len(), 4);
        assert_eq!(
            diff.lines[0].text.as_ref(),
            "diff --git a/src/lib.rs b/src/lib.rs"
        );
        assert_eq!(diff.lines[1].kind, DiffLineKind::Hunk);
        assert_eq!(
            diff.lines[2].text.as_ref(),
            "-alpha beta gamma delta epsilon"
        );
        assert_eq!(
            diff.lines[3].text.as_ref(),
            "+omega beta gamma delta epsilon"
        );
    }

    #[test]
    fn unified_reader_lines_share_backing_storage() {
        let target = DiffTarget::WorkingTree {
            path: PathBuf::from("README.md"),
            area: DiffArea::Unstaged,
        };
        let unified = "\
@@ -1 +1 @@\n\
-old\n\
+new\n";

        let diff = Diff::from_unified_reader(target, Cursor::new(unified.as_bytes()))
            .expect("reader parse should succeed");

        assert_eq!(diff.lines.len(), 3);
        assert!(diff.lines[0].text.shares_storage_with(&diff.lines[1].text));
        assert!(diff.lines[1].text.shares_storage_with(&diff.lines[2].text));
    }

    #[test]
    fn unified_reader_keeps_the_limit_result_when_the_drain_fails() {
        // A killed `git diff` leaves the pipe erroring; keep what we read.
        struct FailsWhenDrained(Cursor<&'static [u8]>);
        impl std::io::Read for FailsWhenDrained {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                match self.0.read(buf)? {
                    0 => Err(std::io::Error::new(
                        std::io::ErrorKind::BrokenPipe,
                        "child went away",
                    )),
                    read => Ok(read),
                }
            }
        }

        let (text, notice) = Diff::read_unified_text_with_limits(
            FailsWhenDrained(Cursor::new(b"aa\nbb\ncc\n")),
            5,
            100,
        )
        .expect("a failing drain must not discard the diff");
        assert_eq!(text, "aa\n");
        assert!(notice.expect("notice").contains("5-byte"));
    }

    #[test]
    fn unified_reader_drains_the_whole_reader_after_truncating() {
        // The reader is a child Git pipe. Closing it early kills Git with
        // SIGPIPE, and the non-zero exit outranks the diff we just parsed.
        let mut reader = Cursor::new(vec![b'x'; 100]);
        let (text, notice) = Diff::read_unified_text_with_limits(&mut reader, 4, 100).unwrap();

        assert_eq!(text.len(), 4);
        assert!(notice.is_some());
        assert_eq!(
            reader.position(),
            100,
            "Git must reach the end of its output and exit normally"
        );
    }

    #[test]
    fn unified_reader_truncates_instead_of_failing() {
        let (text, notice) =
            Diff::read_unified_text_with_limits(Cursor::new(b"aa\nbb\ncc\n"), 100, 2).unwrap();
        assert_eq!(text, "aa\nbb\n");
        assert!(notice.expect("notice").contains("2-line"));

        // A single line longer than the limit is cut on a UTF-8 boundary.
        let (text, notice) =
            Diff::read_unified_text_with_limits(Cursor::new("aaaä".as_bytes()), 4, 100).unwrap();
        assert_eq!(text, "aaa");
        assert!(notice.expect("notice").contains("4-byte"));
    }

    #[test]
    fn truncated_diffs_end_with_a_notice_row() {
        let target = DiffTarget::WorkingTree {
            path: PathBuf::from("a.txt"),
            area: DiffArea::Unstaged,
        };
        let diff =
            Diff::from_unified_reader_with_limits(target, Cursor::new(b"aa\nbb\ncc\n"), 100, 2)
                .unwrap();
        let last = diff.lines.last().expect("notice row");
        assert_eq!(last.kind, DiffLineKind::Header);
        assert!(
            last.text
                .as_ref()
                .starts_with(Diff::TRUNCATION_NOTICE_PREFIX),
            "{:?}",
            last.text.as_ref()
        );
        assert_eq!(diff.lines.len(), 3);
    }

    #[test]
    fn unified_reader_leaves_diffs_within_the_limits_untouched() {
        for (text, max_bytes, max_lines) in [("1234", 4, 1), ("a\nb\n", 4, 2)] {
            let (read, notice) =
                Diff::read_unified_text_with_limits(Cursor::new(text), max_bytes, max_lines)
                    .unwrap();
            assert_eq!(read, text);
            assert_eq!(notice, None);
        }
    }

    #[test]
    fn paged_provider_loads_pages_on_demand() {
        let target = DiffTarget::WorkingTree {
            path: PathBuf::from("src/lib.rs"),
            area: DiffArea::Unstaged,
        };
        let unified = "\
diff --git a/src/lib.rs b/src/lib.rs\n\
@@ -1,4 +1,4 @@\n\
 old1\n\
-old2\n\
+new2\n\
 old3\n";
        let diff = Diff::from_unified(target, unified);
        let provider = diff.paged_lines(2);

        assert_eq!(provider.cached_page_count(), 0);
        assert_eq!(provider.len_hint(), diff.lines.len());

        let line = provider.row(3).expect("line 3 should exist");
        assert_eq!(line.text.as_ref(), "-old2");
        assert_eq!(provider.cached_page_count(), 1);

        let line = provider.row(0).expect("line 0 should exist");
        assert_eq!(line.text.as_ref(), "diff --git a/src/lib.rs b/src/lib.rs");
        assert_eq!(provider.cached_page_count(), 2);

        let slice = provider
            .slice(2, 5)
            .map(|line| line.text.to_string())
            .collect::<Vec<_>>();
        assert_eq!(slice, vec!["old1", "-old2", "+new2"]);
        assert_eq!(provider.cached_page_count(), 3);
    }

    // --- Tests moved from tests/domain_smoke.rs ---

    #[test]
    fn commit_id_is_hashable() {
        let mut set = FxHashSet::default();
        set.insert(CommitId("a".into()));
        set.insert(CommitId("b".into()));
        assert!(set.contains(&CommitId("a".into())));
    }

    #[test]
    fn log_cursor_roundtrips() {
        let cursor = LogCursor {
            last_seen: CommitId("deadbeef".into()),
            resume_from: Some(CommitId("feedface".into())),
            resume_token: Some(Arc::from("cursor-token")),
        };
        assert_eq!(cursor.last_seen.as_ref(), "deadbeef");
        assert_eq!(
            cursor.resume_from.as_ref().map(AsRef::as_ref),
            Some("feedface")
        );
        assert_eq!(cursor.resume_token.as_deref(), Some("cursor-token"));
    }

    #[test]
    fn commit_struct_is_constructible() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
        let commit = Commit {
            id: CommitId("1".into()),
            parent_ids: smallvec::smallvec![CommitId("0".into())],
            summary: "test".into(),
            author: "me".into(),
            time: now,
        };
        assert_eq!(&*commit.summary, "test");
    }

    // --- Tests moved from tests/diff_from_unified.rs ---

    #[test]
    fn diff_from_unified_classifies_lines() {
        let target = DiffTarget::WorkingTree {
            path: PathBuf::from("a.txt"),
            area: DiffArea::Unstaged,
        };

        let text = "\
diff --git a/a.txt b/a.txt
index 0000000..1111111 100644
--- a/a.txt
+++ b/a.txt
@@ -0,0 +1,2 @@
+hello
 world
-bye
";

        let diff = Diff::from_unified(target, text);
        assert!(diff.lines.iter().any(|l| l.kind == DiffLineKind::Header));
        assert!(diff.lines.iter().any(|l| l.kind == DiffLineKind::Hunk));
        assert!(diff.lines.iter().any(|l| l.kind == DiffLineKind::Add));
        assert!(diff.lines.iter().any(|l| l.kind == DiffLineKind::Remove));
        assert!(diff.lines.iter().any(|l| l.kind == DiffLineKind::Context));
    }

    #[test]
    fn diff_from_unified_treats_three_dash_content_as_removed_line() {
        let target = DiffTarget::WorkingTree {
            path: PathBuf::from("a.txt"),
            area: DiffArea::Unstaged,
        };

        let diff = Diff::from_unified(
            target,
            "\
@@ -1 +1 @@
----keep this as removed content
+++ header
",
        );

        assert_eq!(diff.lines[1].kind, DiffLineKind::Remove);
        assert_eq!(diff.lines[2].kind, DiffLineKind::Header);
    }

    #[test]
    fn stash_and_reflog_entries_share_arc_text_on_clone() {
        let stash = StashEntry {
            index: 0,
            id: CommitId("stash".into()),
            message: "stash message".into(),
            created_at: None,
        };
        let stash_clone = stash.clone();
        assert!(Arc::ptr_eq(&stash.message, &stash_clone.message));

        let reflog = ReflogEntry {
            index: 0,
            new_id: CommitId("head".into()),
            message: "reflog message".into(),
            time: None,
            selector: "HEAD@{0}".into(),
            author: "Jane Doe".into(),
        };
        let reflog_clone = reflog.clone();
        assert!(Arc::ptr_eq(&reflog.message, &reflog_clone.message));
        assert!(Arc::ptr_eq(&reflog.selector, &reflog_clone.selector));
    }
}

#[cfg(test)]
mod file_status_count_tests {
    use super::*;

    fn status(kind: FileStatusKind) -> FileStatus {
        FileStatus {
            path: PathBuf::from("a.txt"),
            kind,
            conflict: None,
        }
    }

    #[test]
    fn counts_bucket_untracked_and_added_together() {
        let entries = [
            status(FileStatusKind::Untracked),
            status(FileStatusKind::Added),
        ];
        assert_eq!(count_file_statuses(&entries), (2, 0, 0));
    }

    #[test]
    fn counts_bucket_renamed_and_conflicted_as_modified() {
        let entries = [
            status(FileStatusKind::Modified),
            status(FileStatusKind::Renamed),
            status(FileStatusKind::Conflicted),
        ];
        assert_eq!(count_file_statuses(&entries), (0, 3, 0));
    }

    #[test]
    fn counts_are_zero_for_an_empty_status_list() {
        assert_eq!(count_file_statuses(&[]), (0, 0, 0));
    }

    #[test]
    fn a_summary_is_dirty_only_when_some_bucket_is_non_zero() {
        let clean = WorktreeDirtySummary {
            path: PathBuf::from("/tmp/wt"),
            head: None,
            branch: None,
            detached: false,
            added: 0,
            modified: 0,
            deleted: 0,
            staged: Vec::new(),
            unstaged: Vec::new(),
            line_stats: UncommittedLineStats::default(),
        };
        assert!(!clean.is_dirty());
        assert!(
            WorktreeDirtySummary {
                deleted: 1,
                ..clean
            }
            .is_dirty()
        );
    }
}

#[cfg(test)]
mod history_solo_tests {
    use super::*;

    #[test]
    fn history_solo_names_the_ref_it_seeds_from() {
        assert_eq!(
            HistorySolo::local_branch("feature").ref_name().as_deref(),
            Some("refs/heads/feature")
        );
        assert_eq!(
            HistorySolo::remote_branch("origin", "feature/awesome")
                .ref_name()
                .as_deref(),
            Some("refs/remotes/origin/feature/awesome")
        );
        // A whole remote is many refs, so it names none of them.
        assert_eq!(HistorySolo::remote("origin").ref_name(), None);

        assert_eq!(HistorySolo::local_branch("feature").label(), "feature");
        assert_eq!(
            HistorySolo::remote_branch("origin", "feature").label(),
            "origin/feature"
        );
        assert_eq!(HistorySolo::remote("origin").label(), "origin");
    }

    /// The modes that promise HEAD is the first commit only promise it for a
    /// walk seeded from HEAD; a solo seeds it somewhere else.
    #[test]
    fn a_solo_withdraws_the_head_is_first_guarantee() {
        let empty = HistorySoloSet::default();
        let soloed = HistorySoloSet::from_iter([HistorySolo::local_branch("feature")]);
        for mode in [
            HistoryMode::FullReachable,
            HistoryMode::FirstParent,
            HistoryMode::NoMerges,
            HistoryMode::MergesOnly,
            HistoryMode::AllBranches,
        ] {
            assert_eq!(
                empty.head_is_first(mode),
                mode.guarantees_head_visibility(),
                "an unsoloed walk keeps whatever the mode promises"
            );
            assert!(
                !soloed.head_is_first(mode),
                "a soloed walk promises nothing about HEAD under {mode:?}"
            );
        }
    }

    /// The menu entry is a per-ref toggle, so the set has to add and remove one
    /// target at a time without disturbing the others.
    #[test]
    fn toggling_adds_and_removes_one_target_at_a_time() {
        let main = HistorySolo::local_branch("main");
        let feature = HistorySolo::local_branch("feature");
        let origin = HistorySolo::remote("origin");

        let set = HistorySoloSet::default().toggled(&main).toggled(&feature);
        assert_eq!(set.len(), 2);
        assert!(set.contains(&main) && set.contains(&feature));
        assert!(!set.contains(&origin));

        let set = set.toggled(&main);
        assert_eq!(set.len(), 1, "toggling a held target removes just that one");
        assert!(set.contains(&feature));

        assert!(set.toggled(&feature).is_empty());
    }

    /// Two sets built in different orders are the same value; walk caches and
    /// snapshots are keyed on it, so a reorder must not look like a change.
    #[test]
    fn set_identity_ignores_insertion_order_and_duplicates() {
        let a = HistorySolo::local_branch("a");
        let b = HistorySolo::local_branch("b");
        assert_eq!(
            HistorySoloSet::from_iter([a.clone(), b.clone()]),
            HistorySoloSet::from_iter([b.clone(), a.clone(), a.clone()])
        );
    }

    /// The header names the ref when one is soloed and counts them when several
    /// are, because a list of names does not fit the chip.
    #[test]
    fn set_label_names_one_ref_and_counts_many() {
        assert_eq!(HistorySoloSet::default().label(), None);
        assert_eq!(
            HistorySoloSet::from_iter([HistorySolo::remote_branch("origin", "main")]).label(),
            Some("origin/main".to_string())
        );
        assert_eq!(
            HistorySoloSet::from_iter([
                HistorySolo::local_branch("a"),
                HistorySolo::local_branch("b"),
            ])
            .label(),
            Some("2 refs".to_string())
        );
    }
}
