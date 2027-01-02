use crate::text_format::TextFormat;
use memchr::memchr;
use rustc_hash::FxHasher;
use smallvec::SmallVec;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;
use std::{
    hash::{Hash, Hasher},
    ops::Deref,
};

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct RepoSpec {
    pub workdir: PathBuf,
}

pub const WORKING_TREE_REQUIRED_MESSAGE: &str = "Requires a working tree; this repository is bare.";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum RepositoryMode {
    WorkingTree,
    Bare,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum RepositoryRequirement {
    Repository,
    WorkingTree,
}

impl RepositoryRequirement {
    pub fn needs_working_tree(self) -> bool {
        self == Self::WorkingTree
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BareConversionLayout {
    ExistingCheckout,
    BareDirectory,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BareConversionHead {
    Branch {
        name: String,
        commit: Option<CommitId>,
    },
    Detached {
        commit: CommitId,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BareConversionPreview {
    pub root: PathBuf,
    pub layout: BareConversionLayout,
    pub head: BareConversionHead,
    pub affected_roots: Vec<PathBuf>,
    identity: u64,
}

impl BareConversionPreview {
    pub fn new(
        root: PathBuf,
        layout: BareConversionLayout,
        head: BareConversionHead,
        affected_roots: Vec<PathBuf>,
    ) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            root,
            layout,
            head,
            affected_roots,
            identity: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BareModeDisabled {
    pub root: PathBuf,
    pub affected_roots: Vec<PathBuf>,
    pub old_common_dir: PathBuf,
    pub new_common_dir: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct CommitId(pub Arc<str>);

pub type CommitParentIds = SmallVec<CommitId, 2>;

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

impl serde::Serialize for CommitId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> serde::Deserialize<'de> for CommitId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(|id| Self(id.into()))
    }
}

impl CommitId {
    /// A fixed seven-character prefix for compact labels.
    pub fn short(&self) -> &str {
        short_commit_id(&self.0)
    }

    /// Whether this id is git's "not committed yet" marker rather than a real
    /// commit. See [`is_uncommitted_commit_id`].
    pub fn is_uncommitted(&self) -> bool {
        is_uncommitted_commit_id(&self.0)
    }
}

/// A fixed seven-character prefix for labels that do not require a unique
/// abbreviation. Accepts a borrowed string to avoid allocating a `CommitId`.
pub fn short_commit_id(id: &str) -> &str {
    &id[..id
        .char_indices()
        .nth(7)
        .map_or(id.len(), |(index, _)| index)]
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
}

pub type LogScope = HistoryMode;

/// A "focus" history filter: the walk is seeded from one ref — or from one
/// remote's branches — instead of from HEAD or from every ref.
///
/// Focus is orthogonal to [`HistoryMode`]: the mode still decides *how* the walk
/// runs (first-parent, no merges, …), focus decides *where it starts*. A focused
/// walk therefore shows exactly the commits reachable from the chosen ref, which
/// is what makes one branch's line of development readable in a busy repository.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
pub enum HistoryFocus {
    /// `refs/heads/<name>`.
    LocalBranch { name: Arc<str> },
    /// `refs/remotes/<remote>/<branch>`.
    RemoteBranch { remote: Arc<str>, branch: Arc<str> },
    /// Every branch under `refs/remotes/<remote>/`.
    Remote { name: Arc<str> },
    /// `refs/tags/<name>`; an annotated tag seeds from the commit it peels to.
    Tag { name: Arc<str> },
}

impl HistoryFocus {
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

    pub fn tag(name: impl AsRef<str>) -> Self {
        Self::Tag {
            name: Arc::from(name.as_ref()),
        }
    }

    /// What the user sees: the branch or tag name, `remote/branch`, or the remote.
    pub fn label(&self) -> String {
        match self {
            Self::LocalBranch { name } => name.to_string(),
            Self::RemoteBranch { remote, branch } => format!("{remote}/{branch}"),
            Self::Remote { name } | Self::Tag { name } => name.to_string(),
        }
    }

    /// The full ref name a single-ref focus names, or `None` for a whole remote,
    /// which has no one ref.
    pub fn ref_name(&self) -> Option<String> {
        match self {
            Self::LocalBranch { name } => Some(format!("refs/heads/{name}")),
            Self::RemoteBranch { remote, branch } => {
                Some(format!("refs/remotes/{remote}/{branch}"))
            }
            Self::Tag { name } => Some(format!("refs/tags/{name}")),
            Self::Remote { .. } => None,
        }
    }
}

/// The set of refs the history is focused on, empty when it is not focused.
///
/// Focus is a set rather than a single ref because the gesture is a per-ref
/// toggle: focusing two branches seeds the walk from both and shows the union of
/// what they reach, which is how you compare two lines of development without
/// the rest of the repository in the way.
///
/// Kept sorted and deduplicated so two sets built in different orders are the
/// same value — walk caches and snapshots are keyed on it.
#[derive(Clone, Debug, Default, Eq, PartialEq, Hash)]
pub struct HistoryFocusSet(Arc<[HistoryFocus]>);

impl HistoryFocusSet {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn contains(&self, target: &HistoryFocus) -> bool {
        self.0.contains(target)
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &HistoryFocus> {
        self.0.iter()
    }

    pub fn as_slice(&self) -> &[HistoryFocus] {
        &self.0
    }

    /// The one target, when exactly one is focused.
    pub fn single(&self) -> Option<&HistoryFocus> {
        match self.0.as_ref() {
            [only] => Some(only),
            _ => None,
        }
    }

    /// Whether the walk this set seeds includes `target`: held outright, or — for
    /// a remote branch — held through its whole remote. This, not
    /// [`Self::contains`], is what "is this ref focused" means to the user.
    pub fn covers(&self, target: &HistoryFocus) -> bool {
        match target {
            HistoryFocus::LocalBranch { name } => self.covers_local_branch(name),
            HistoryFocus::RemoteBranch { remote, branch } => {
                self.covers_remote_branch(remote, branch)
            }
            HistoryFocus::Remote { .. } | HistoryFocus::Tag { .. } => self.contains(target),
        }
    }

    /// [`Self::covers`] for `refs/tags/<name>`, without building a target.
    pub fn covers_tag(&self, name: &str) -> bool {
        self.iter()
            .any(|held| matches!(held, HistoryFocus::Tag { name: held } if held.as_ref() == name))
    }

    /// [`Self::covers`] for `refs/heads/<name>`, without building a target.
    /// The sidebar asks this for every row it paints.
    pub fn covers_local_branch(&self, name: &str) -> bool {
        self.iter().any(|held| {
            matches!(held, HistoryFocus::LocalBranch { name: held } if held.as_ref() == name)
        })
    }

    /// [`Self::covers`] for `refs/remotes/<remote>/<branch>`, without building
    /// a target.
    pub fn covers_remote_branch(&self, remote: &str, branch: &str) -> bool {
        self.iter().any(|held| match held {
            HistoryFocus::RemoteBranch {
                remote: held_remote,
                branch: held_branch,
            } => held_remote.as_ref() == remote && held_branch.as_ref() == branch,
            HistoryFocus::Remote { name } => name.as_ref() == remote,
            HistoryFocus::LocalBranch { .. } | HistoryFocus::Tag { .. } => false,
        })
    }

    /// This set with every one of `targets` focused, or with every one of them
    /// unfocused. Per-ref toggles, group entries and the sidebar's eyes all go
    /// through this.
    ///
    /// Unfocusing a remote branch that is only focused because its whole remote
    /// is has no entry of its own to drop. The remote's entry is swapped for its
    /// other branches instead, as listed by `remote_branches`, so the rest of that
    /// remote stays in view.
    pub fn with_refs_focused(
        &self,
        targets: &[HistoryFocus],
        focused: bool,
        remote_branches: impl Fn(&str) -> Vec<String>,
    ) -> Self {
        if focused {
            return Self::from_iter(
                self.iter().cloned().chain(
                    targets
                        .iter()
                        .filter(|target| !self.covers(target))
                        .cloned(),
                ),
            );
        }
        let mut kept = Vec::with_capacity(self.len());
        for held in self.iter() {
            if targets.contains(held) {
                continue;
            }
            if let HistoryFocus::Remote { name } = held {
                let loses_a_branch = targets.iter().any(|target| {
                    matches!(target, HistoryFocus::RemoteBranch { remote, .. } if remote == name)
                });
                if loses_a_branch {
                    kept.extend(
                        remote_branches(name)
                            .into_iter()
                            .map(|branch| HistoryFocus::remote_branch(name, branch))
                            .filter(|branch| !targets.contains(branch)),
                    );
                    continue;
                }
            }
            kept.push(held.clone());
        }
        Self::from_iter(kept)
    }

    /// This set without the targets `keep` rejects. Used to drop refs that have
    /// been deleted while leaving the rest of the focus intact.
    pub fn retaining(&self, keep: impl FnMut(&HistoryFocus) -> bool) -> Self {
        let mut keep = keep;
        Self::from_iter(self.iter().filter(|target| keep(target)).cloned())
    }

    /// Whether a walk in `mode`, seeded by this set, is guaranteed to have HEAD
    /// as its first commit.
    ///
    /// The guarantee belongs to the mode and the seed together: a focused walk
    /// starts at the focused refs, so its first row says nothing about HEAD even
    /// under a mode that would otherwise promise it.
    pub fn head_is_first(&self, mode: HistoryMode) -> bool {
        self.is_empty() && mode.guarantees_head_visibility()
    }
}

impl FromIterator<HistoryFocus> for HistoryFocusSet {
    fn from_iter<T: IntoIterator<Item = HistoryFocus>>(iter: T) -> Self {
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
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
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

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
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
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct CommitSignature {
    pub status: SignatureStatus,
    pub format: SignatureFormat,
    /// Signer identity (`%GS`); `None` when git could not name one.
    pub signer: Option<Arc<str>>,
    /// Key id or fingerprint (`%GK`).
    pub key_id: Option<Arc<str>>,
}

/// A Git object id in hex: the blob holding a file's content, or the commit
/// a submodule's gitlink points at.
#[derive(Clone, Debug, Eq, PartialEq, Hash, PartialOrd, Ord)]
pub struct ObjectHash(pub Arc<str>);

impl ObjectHash {
    /// Git's all-zero id, which stands for "no object" (for example the
    /// working-tree side of a comparison), is `None`.
    pub fn from_hex(hex: &str) -> Option<Self> {
        (!hex.is_empty() && !hex.bytes().all(|byte| byte == b'0')).then(|| Self(hex.into()))
    }
}

impl AsRef<str> for ObjectHash {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// A tree entry's mode.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum FileMode {
    Regular,
    Executable,
    Symlink,
    /// A submodule pointer.
    Gitlink,
}

impl FileMode {
    /// Parses Git's octal mode (`100644`, `100755`, `120000`, `160000`); other
    /// modes, including "absent" (`000000`) and trees, are `None`.
    pub fn from_octal(mode: &[u8]) -> Option<Self> {
        match mode {
            b"100644" | b"100664" => Some(Self::Regular),
            b"100755" => Some(Self::Executable),
            b"120000" => Some(Self::Symlink),
            b"160000" => Some(Self::Gitlink),
            _ => None,
        }
    }
}

/// Whether `path` is something in `folder`, not the folder itself.
pub fn is_below(path: &Path, folder: &Path) -> bool {
    path != folder && path.starts_with(folder)
}

/// The most commits a folder's history lists. A folder near the root can hold
/// most of the repository's commits, and the tab builds every row in one frame:
/// 3 to 6 microseconds each.
pub const FOLDER_HISTORY_LIMIT: usize = 5_000;

/// What a history of one path lists the commits of.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum HistorySubject {
    /// A file, followed through its renames.
    File(PathBuf),
    /// Everything below a folder, from the commit it was browsed at, or from
    /// `HEAD`.
    Folder {
        path: PathBuf,
        from: Option<CommitId>,
    },
}

impl HistorySubject {
    /// The folder at `path`, from `HEAD`.
    pub fn folder(path: impl Into<PathBuf>) -> Self {
        Self::Folder {
            path: path.into(),
            from: None,
        }
    }

    pub fn path(&self) -> &Path {
        match self {
            Self::File(path) | Self::Folder { path, .. } => path,
        }
    }

    /// The commit its history starts at, unless that is `HEAD`.
    pub fn start(&self) -> Option<&CommitId> {
        match self {
            Self::File(_) => None,
            Self::Folder { from, .. } => from.as_ref(),
        }
    }

    /// The most commits its history lists, if there is a limit.
    pub fn commit_limit(&self) -> Option<usize> {
        match self {
            // Following a file reads its whole history anyway.
            Self::File(_) => None,
            Self::Folder { .. } => Some(FOLDER_HISTORY_LIMIT),
        }
    }
}

/// One file a commit or comparison changes. Build it with
/// [`CommitFileChange::new`]: it is non-exhaustive so fields can be added
/// without breaking callers.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CommitFileChange {
    /// The file's path on the newer side (for a deletion, its last path).
    pub path: PathBuf,
    pub kind: FileStatusKind,
    pub is_submodule: bool,
    /// Added and removed lines and the edit. Against the working tree the
    /// edit can be missing while git counted the lines: past the file cap, or
    /// when the file was left unread for the reasons [`LineStats`] lists.
    pub line_stats: LineStats,
    /// Set when the new side (or the old side of a deletion) is a Git LFS
    /// pointer or git-annex key.
    pub large_file: Option<crate::large_files::LargeFileState>,
    /// Where a renamed or copied file came from.
    pub old_path: Option<PathBuf>,
    /// The content on each side; `None` where the side is absent or is the
    /// working tree, or when the backend does not report ids.
    pub old_id: Option<ObjectHash>,
    pub new_id: Option<ObjectHash>,
    /// The mode on each side; `None` where the side is absent or unknown.
    pub old_mode: Option<FileMode>,
    pub new_mode: Option<FileMode>,
}

impl CommitFileChange {
    pub fn new(path: PathBuf, kind: FileStatusKind) -> Self {
        Self {
            path,
            kind,
            is_submodule: false,
            line_stats: LineStats::UNKNOWN,
            old_path: None,
            old_id: None,
            new_id: None,
            old_mode: None,
            new_mode: None,
            large_file: None,
        }
    }

    /// Whether the change is to something in `folder`. A submodule is the
    /// folder's own entry; a plain file of that name is what the folder replaced.
    pub fn is_inside(&self, folder: &Path) -> bool {
        is_below(&self.path, folder)
            || self
                .old_path
                .as_deref()
                .is_some_and(|old| is_below(old, folder))
            || (self.is_submodule && self.path == folder)
    }

    pub fn with_submodule(mut self, is_submodule: bool) -> Self {
        self.is_submodule = is_submodule;
        self
    }

    pub fn with_line_stats(mut self, line_stats: LineStats) -> Self {
        self.line_stats = line_stats;
        self
    }

    /// Records a rename or copy source. The same path is not a rename.
    pub fn with_old_path(mut self, old_path: Option<PathBuf>) -> Self {
        self.old_path = old_path.filter(|old| *old != self.path);
        self
    }

    pub fn with_ids(mut self, old_id: Option<ObjectHash>, new_id: Option<ObjectHash>) -> Self {
        self.old_id = old_id;
        self.new_id = new_id;
        self
    }

    pub fn with_modes(mut self, old_mode: Option<FileMode>, new_mode: Option<FileMode>) -> Self {
        self.old_mode = old_mode;
        self.new_mode = new_mode;
        self
    }

    pub fn with_large_file(
        mut self,
        large_file: Option<crate::large_files::LargeFileState>,
    ) -> Self {
        self.large_file = large_file;
        self
    }

    /// Only the mode changed (for example the executable bit).
    pub fn is_mode_change_only(&self) -> bool {
        self.old_id.is_some()
            && self.old_id == self.new_id
            && self.old_mode.is_some()
            && self.new_mode.is_some()
            && self.old_mode != self.new_mode
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Branch {
    pub name: String,
    pub target: CommitId,
    pub upstream: Option<Upstream>,
    pub divergence: Option<UpstreamDivergence>,
    pub publication: BranchPublication,
    /// The tip commit's committer date, Unix seconds; `None` when it could not
    /// be read. The backend reads it once per tip commit and caches it.
    pub committed_at: Option<i64>,
}

impl Branch {
    /// Also includes a pruned tracking ref, for fetching or changing its configuration.
    pub fn configured_upstream(&self) -> Option<&Upstream> {
        self.upstream.as_ref().or(match &self.publication {
            BranchPublication::UpstreamGone(upstream) => Some(upstream.as_ref()),
            _ => None,
        })
    }
}

/// What a branch without a live upstream holds that no remote does.
#[derive(Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum BranchPublication {
    /// Not measured: the branch tracks a live upstream, the repository has no
    /// remote branch, or the walk failed.
    #[default]
    NotMeasured,
    /// The tracking ref is missing. Keep its configured destination available
    /// for a targeted fetch without exposing a live [`Branch::upstream`].
    UpstreamGone(Arc<Upstream>),
    /// No upstream. `commits` are reachable from the branch and from no
    /// remote branch.
    Unpushed { commits: usize },
}

/// Decorative tip-commit details for a ref, keyed by short refname (`main`,
/// `origin/main`). Kept out of [`Branch`], which carries only its tip's date:
/// the author and subject, and every remote ref's details, are only needed
/// when a picker that displays them is opened.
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
    /// The tagger's time for an annotated tag, the commit's for a
    /// lightweight one; `None` when neither can be read.
    pub created: Option<std::time::SystemTime>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteTag {
    pub remote: String,
    pub name: String,
    pub target: CommitId,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct Upstream {
    pub remote: String,
    pub branch: String,
}

pub const DIVERGENCE_COUNT_CAP: usize = 100_000;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct UpstreamDivergence {
    pub ahead: usize,
    pub behind: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum HeadTracking {
    Detached,
    Untracked {
        branch: String,
    },
    Tracking {
        branch: String,
        upstream: Upstream,
        divergence: Option<UpstreamDivergence>,
    },
}

impl HeadTracking {
    pub fn divergence(&self) -> Option<UpstreamDivergence> {
        match self {
            Self::Tracking { divergence, .. } => *divergence,
            Self::Detached | Self::Untracked { .. } => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Remote {
    pub name: String,
    pub url: Option<String>,
    /// The branch `refs/remotes/<name>/HEAD` points at, when the remote has one.
    pub default_branch: Option<String>,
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
    /// Excluded by gitignore; only the working-tree listing's ignored pass sets it.
    pub ignored: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Worktree {
    pub path: PathBuf,
    pub bare: bool,
    pub head: Option<CommitId>,
    pub branch: Option<String>,
    pub detached: bool,
    /// The later of the index write and the newest HEAD reflog entry; `None`
    /// when neither can be read.
    pub last_activity: Option<SystemTime>,
    /// Git still lists the worktree but its `.git` link is gone from disk,
    /// with or without the rest of the directory, so `git worktree prune` or
    /// a remove would clear it.
    pub missing: bool,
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
    /// The branch checked out in the submodule; `None` when its HEAD is
    /// detached or it is not loaded.
    pub branch: Option<Arc<str>>,
    /// Where `.gitmodules` says it comes from, without credentials; `None`
    /// when unmapped or unreadable.
    pub url: Option<Arc<str>>,
    /// Listed inside another submodule rather than directly in this
    /// repository.
    pub nested: bool,
    /// How the checkout stands against the recorded commit. `None` for
    /// nested or unloaded rows, or when the facts could not be read.
    pub sync: Option<SubmoduleSync>,
}

/// What a loaded first-level submodule's checkout holds beyond its recorded
/// commit.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct SubmoduleSync {
    /// How far the checkout moved, zero when in sync; `None` when either
    /// commit is missing locally.
    pub drift: Option<SubmoduleDrift>,
    /// Uncommitted changes to tracked files inside. The listing leaves it
    /// false; the store sets it from the parent's status
    /// ([`FileStatus::submodule`]), which already looked inside.
    pub has_inner_changes: bool,
}

/// Commits the checked-out submodule commit has that the recorded one lacks
/// (`ahead`), and the reverse (`behind`).
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct SubmoduleDrift {
    pub ahead: u32,
    pub behind: u32,
}

/// A first-level submodule and a commit its parent records for it.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SubmodulePointer {
    pub path: PathBuf,
    pub commit: CommitId,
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
    /// What changed inside, for a changed submodule whose status Git read;
    /// `None` for files and for gitlinks Git did not look into.
    pub submodule: Option<SubmoduleChanges>,
}

/// What `git status` found in a submodule, its `S<c><m><u>` field.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct SubmoduleChanges {
    /// Another commit is checked out than the parent records.
    pub commit_changed: bool,
    /// Tracked files inside are modified, staged or conflicted.
    pub tracked_changes: bool,
    /// Untracked files inside.
    pub untracked: bool,
}

/// `None` means unknown: binary, a submodule, over the size cap, in a change
/// set over the file cap, unreadable or gone when read, or content left unread
/// (an LFS or annex payload).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LineStats {
    pub additions: Option<u32>,
    pub deletions: Option<u32>,
    /// The edit as text, for ordering files changed the same way together;
    /// `None` when the counts are unknown, nothing in the text changed, or
    /// the counts came from git without the text.
    pub edit: Option<crate::edit_signature::EditSignature>,
}

impl LineStats {
    pub const UNKNOWN: Self = Self {
        additions: None,
        deletions: None,
        edit: None,
    };
}

impl From<(Option<u32>, Option<u32>)> for LineStats {
    fn from((additions, deletions): (Option<u32>, Option<u32>)) -> Self {
        Self {
            additions,
            deletions,
            edit: None,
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
#[non_exhaustive]
pub struct SubmoduleInnerChange {
    pub path: PathBuf,
    pub kind: FileStatusKind,
    pub additions: Option<u32>,
    pub deletions: Option<u32>,
    /// Where a renamed file came from inside the submodule.
    pub old_path: Option<PathBuf>,
}

impl SubmoduleInnerChange {
    pub fn new(path: PathBuf, kind: FileStatusKind) -> Self {
        Self {
            path,
            kind,
            additions: None,
            deletions: None,
            old_path: None,
        }
    }

    pub fn with_line_counts(mut self, additions: Option<u32>, deletions: Option<u32>) -> Self {
        self.additions = additions;
        self.deletions = deletions;
        self
    }

    /// Records a rename source. The same path is not a rename.
    pub fn with_old_path(mut self, old_path: Option<PathBuf>) -> Self {
        self.old_path = old_path.filter(|old| *old != self.path);
        self
    }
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
pub const EMPTY_TREE_ID_SHA1: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
pub const EMPTY_TREE_ID_SHA256: &str =
    "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321";

/// The empty tree in the same object format as a complete hexadecimal ID.
/// Abbreviations and revision names do not identify an object format.
pub fn empty_tree_id_like(sibling: &CommitId) -> Option<CommitId> {
    if !sibling
        .as_ref()
        .bytes()
        .all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    let id = match sibling.as_ref().len() {
        40 => EMPTY_TREE_ID_SHA1,
        64 => EMPTY_TREE_ID_SHA256,
        _ => return None,
    };
    Some(CommitId(id.into()))
}

pub fn is_empty_tree_id(id: &str) -> bool {
    id.eq_ignore_ascii_case(EMPTY_TREE_ID_SHA1) || id.eq_ignore_ascii_case(EMPTY_TREE_ID_SHA256)
}

/// What a diff shows. Build targets with the constructors
/// ([`DiffTarget::working_tree`], [`DiffTarget::commit`],
/// [`DiffTarget::commit_range`]): the variants are non-exhaustive so fields
/// can be added without breaking callers, and patterns end in `..`.
///
/// Equality ignores a file's `old_path`: it is derived from the commit and the
/// path, so two targets naming the same file are the same target whether or
/// not one carries its rename source.
#[derive(Clone, Debug)]
pub enum DiffTarget {
    #[non_exhaustive]
    WorkingTree {
        path: PathBuf,
        area: DiffArea,
        /// A linked worktree the path is in; `None` is the repository's own.
        worktree: Option<PathBuf>,
    },
    /// One file's change in a commit, against its first parent.
    #[non_exhaustive]
    Commit {
        commit_id: CommitId,
        path: PathBuf,
        /// Where `path` was renamed or copied from in this commit, so the old
        /// side loads from there.
        old_path: Option<PathBuf>,
    },
    #[non_exhaustive]
    CommitRange {
        from_commit_id: CommitId,
        /// The newer side of the comparison. `Some(id)` compares two commits
        /// (`git diff from to`); `None` compares `from` against the live working
        /// tree (`git diff from`), so the tip tracks uncommitted changes.
        to_commit_id: Option<CommitId>,
        path: Option<PathBuf>,
        /// Where `path` was renamed or copied from across the range.
        old_path: Option<PathBuf>,
    },
}

impl PartialEq for DiffTarget {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::WorkingTree {
                    path,
                    area,
                    worktree,
                },
                Self::WorkingTree {
                    path: other_path,
                    area: other_area,
                    worktree: other_worktree,
                },
            ) => path == other_path && area == other_area && worktree == other_worktree,
            (
                Self::Commit {
                    commit_id, path, ..
                },
                Self::Commit {
                    commit_id: other_id,
                    path: other_path,
                    ..
                },
            ) => commit_id == other_id && path == other_path,
            (
                Self::CommitRange {
                    from_commit_id,
                    to_commit_id,
                    path,
                    ..
                },
                Self::CommitRange {
                    from_commit_id: other_from,
                    to_commit_id: other_to,
                    path: other_path,
                    ..
                },
            ) => from_commit_id == other_from && to_commit_id == other_to && path == other_path,
            _ => false,
        }
    }
}

impl Eq for DiffTarget {}

impl DiffTarget {
    /// A working-tree file in `area` (unstaged or staged).
    pub fn working_tree(path: PathBuf, area: DiffArea) -> Self {
        Self::WorkingTree {
            path,
            area,
            worktree: None,
        }
    }

    /// The same working-tree file in the linked worktree at `worktree`;
    /// other targets are unchanged.
    pub fn in_worktree(mut self, worktree: PathBuf) -> Self {
        if let Self::WorkingTree { worktree: slot, .. } = &mut self {
            *slot = Some(normalize_worktree_path(&worktree));
        }
        self
    }

    /// The linked worktree a working-tree target reads, if not the
    /// repository's own.
    pub fn worktree(&self) -> Option<&std::path::Path> {
        match self {
            Self::WorkingTree { worktree, .. } => worktree.as_deref(),
            Self::Commit { .. } | Self::CommitRange { .. } => None,
        }
    }

    /// What `commit_id` changed in one file.
    pub fn commit(commit_id: CommitId, path: PathBuf) -> Self {
        Self::Commit {
            commit_id,
            path,
            old_path: None,
        }
    }

    /// One file of a commit's change list, carrying its rename source.
    pub fn commit_change(commit_id: CommitId, change: &CommitFileChange) -> Self {
        Self::commit(commit_id, change.path.clone()).with_old_path(change.old_path.clone())
    }

    /// `from` to `to`, or to the working tree when `to` is `None`.
    pub fn commit_range(
        from_commit_id: CommitId,
        to_commit_id: Option<CommitId>,
        path: Option<PathBuf>,
    ) -> Self {
        Self::CommitRange {
            from_commit_id,
            to_commit_id,
            path,
            old_path: None,
        }
    }

    /// The file's rename or copy source, for commit and range targets; the
    /// same path is not a rename. Working-tree targets are unchanged.
    pub fn with_old_path(mut self, source: Option<PathBuf>) -> Self {
        match &mut self {
            Self::Commit { path, old_path, .. } => {
                *old_path = source.filter(|source| source != path);
            }
            Self::CommitRange { path, old_path, .. } => {
                *old_path = source.filter(|source| Some(source) != path.as_ref());
            }
            Self::WorkingTree { .. } => {}
        }
        self
    }

    /// The target for one file of a commit's or comparison's change list,
    /// carrying its rename source.
    pub fn for_change(self, change: &CommitFileChange) -> Self {
        match self {
            Self::Commit { commit_id, .. } => Self::commit(commit_id, change.path.clone()),
            Self::CommitRange {
                from_commit_id,
                to_commit_id,
                ..
            } => Self::commit_range(from_commit_id, to_commit_id, Some(change.path.clone())),
            working_tree @ Self::WorkingTree { .. } => return working_tree,
        }
        .with_old_path(change.old_path.clone())
    }

    /// Where the file shown was renamed or copied from, if it was.
    pub fn old_file_path(&self) -> Option<&std::path::Path> {
        match self {
            Self::Commit { old_path, .. } | Self::CommitRange { old_path, .. } => {
                old_path.as_deref()
            }
            Self::WorkingTree { .. } => None,
        }
    }

    /// The single file this target shows, if it shows one.
    pub fn file_path(&self) -> Option<&std::path::Path> {
        match self {
            Self::WorkingTree { path, .. } | Self::Commit { path, .. } => Some(path),
            Self::CommitRange { path, .. } => path.as_deref(),
        }
    }

    pub fn blame_target(&self, side: DiffPreviewTextSide) -> Option<(PathBuf, BlameSource)> {
        use DiffPreviewTextSide::{New, Old};
        let path = self.file_path()?;
        let path = match side {
            Old => self.old_file_path().unwrap_or(path),
            New => path,
        };
        let source = match (self, side) {
            (Self::WorkingTree { area, .. }, New) => BlameSource::WorkingTree(*area),
            (
                Self::WorkingTree {
                    area: DiffArea::Unstaged,
                    ..
                },
                Old,
            ) => BlameSource::WorkingTree(DiffArea::Staged),
            (
                Self::WorkingTree {
                    area: DiffArea::Staged,
                    ..
                },
                Old,
            ) => BlameSource::Revision(None),
            (Self::Commit { commit_id, .. }, Old) => {
                BlameSource::Revision(Some(format!("{}^1", commit_id.as_ref())))
            }
            (Self::Commit { commit_id, .. }, New)
            | (
                Self::CommitRange {
                    from_commit_id: commit_id,
                    ..
                },
                Old,
            )
            | (
                Self::CommitRange {
                    to_commit_id: Some(commit_id),
                    ..
                },
                New,
            ) => BlameSource::Revision(Some(commit_id.as_ref().to_string())),
            (
                Self::CommitRange {
                    to_commit_id: None, ..
                },
                New,
            ) => BlameSource::WorkingTree(DiffArea::Unstaged),
        };
        Some((path.to_path_buf(), source))
    }
}

/// A worktree path as targets, sessions and watches compare it: lexical
/// (no `.` components or trailing separator), so equal spellings match
/// without touching the file system.
pub fn normalize_worktree_path(path: &std::path::Path) -> PathBuf {
    path.components().collect()
}

/// The path with `.` dropped and each `..` folded into its parent, without
/// reading the disk; `..` at the root stays at the root.
pub fn fold_dot_components(path: &std::path::Path) -> PathBuf {
    use std::path::Component;
    let mut folded = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(folded.components().next_back(), Some(Component::Normal(_))) {
                    folded.pop();
                } else if !folded.has_root() {
                    folded.push(component);
                }
            }
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                folded.push(component);
            }
        }
    }
    folded
}

/// Where the change "Apply change" applies comes from.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum ApplyChangeSource {
    /// A commit's change against its first parent.
    Commit(CommitId),
    /// The difference between two commits.
    Range { from: CommitId, to: CommitId },
}

/// Files whose change "Apply change" takes from one source, named as they
/// are in the checkout.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct ApplyChangeTarget {
    pub source: ApplyChangeSource,
    pub paths: Vec<PathBuf>,
}

impl ApplyChangeTarget {
    pub fn commit(commit_id: CommitId, path: PathBuf) -> Self {
        Self {
            source: ApplyChangeSource::Commit(commit_id),
            paths: vec![path],
        }
    }

    pub fn range(from: CommitId, to: CommitId, paths: Vec<PathBuf>) -> Self {
        Self {
            source: ApplyChangeSource::Range { from, to },
            paths,
        }
    }

    /// The target for one file diff; `None` for a working-tree diff or a
    /// comparison to the working tree, which have no change to apply.
    pub fn from_diff_target(target: &DiffTarget) -> Option<Self> {
        match target {
            DiffTarget::Commit {
                commit_id, path, ..
            } => Some(Self::commit(commit_id.clone(), path.clone())),
            DiffTarget::CommitRange {
                from_commit_id,
                to_commit_id: Some(to_commit_id),
                path: Some(path),
                ..
            } => Some(Self::range(
                from_commit_id.clone(),
                to_commit_id.clone(),
                vec![path.clone()],
            )),
            _ => None,
        }
    }
}

/// The exact result of an apply whose commit step failed. Carried by the
/// retried command so reopening a repository neither loses it nor leaves
/// hidden state that can make a later, independent apply commit staged work.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ApplyFileChangeRetry {
    pub target: ApplyChangeTarget,
    pub head: Option<CommitId>,
    pub index: Vec<ApplyFileChangeIndexEntry>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ApplyFileChangeIndexEntry {
    pub path: PathBuf,
    /// Git tree mode and object id, or `None` for a deleted path.
    pub version: Option<(u16, CommitId)>,
}

#[derive(Debug)]
pub struct ExternalDiffFiles {
    pub old: PathBuf,
    pub new: PathBuf,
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
    pub large_file: Option<crate::large_files::LargeFileSide>,
    backing: SmallVec<SideLease, 1>,
}

impl DiffPreviewTextFile {
    pub fn new(path: PathBuf, side: DiffPreviewTextSide) -> Self {
        Self {
            path,
            side,
            large_file: None,
            backing: SmallVec::new(),
        }
    }

    /// See [`FileDiffText::displays_converted_payload`].
    pub fn displays_converted_payload(&self) -> bool {
        self.large_file.is_some() || self.backing.iter().any(|lease| lease.path().is_some())
    }
}

/// What a text conversion produced for one side, kept for as long as a diff
/// holds the side. Two sides are equal only when they share the lease.
#[derive(Clone, Debug)]
pub struct SideLease(Arc<ConvertedSide>);

#[derive(Debug)]
enum ConvertedSide {
    /// The converted text, deleted with the last lease.
    File(tempfile::TempPath),
    /// Conversion left the stored bytes as they were.
    Unchanged,
}

impl SideLease {
    pub fn file(file: tempfile::NamedTempFile) -> Self {
        Self(Arc::new(ConvertedSide::File(file.into_temp_path())))
    }

    pub fn unchanged() -> Self {
        Self(Arc::new(ConvertedSide::Unchanged))
    }

    /// The converted text, when conversion changed the side.
    pub fn path(&self) -> Option<&std::path::Path> {
        match &*self.0 {
            ConvertedSide::File(path) => Some(path),
            ConvertedSide::Unchanged => None,
        }
    }

    pub fn downgrade(&self) -> WeakSideLease {
        WeakSideLease(Arc::downgrade(&self.0))
    }
}

impl PartialEq for SideLease {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for SideLease {}

/// A [`SideLease`] that does not keep its side alive.
#[derive(Clone, Debug)]
pub struct WeakSideLease(std::sync::Weak<ConvertedSide>);

impl WeakSideLease {
    pub fn upgrade(&self) -> Option<SideLease> {
        self.0.upgrade().map(SideLease)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Diff {
    pub target: DiffTarget,
    pub lines: Vec<DiffLine>,
}

/// How the two sides of one file section of a patch decode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffSectionFormats {
    pub old: TextFormat,
    pub new: TextFormat,
}

impl DiffSectionFormats {
    pub const UTF_8: Self = Self {
        old: TextFormat::UTF_8,
        new: TextFormat::UTF_8,
    };

    pub fn is_plain_utf8(&self) -> bool {
        self.old.is_plain_utf8() && self.new.is_plain_utf8()
    }

    /// Guess from the section's own bytes, for callers that know nothing
    /// about the file. Valid UTF-8 stays UTF-8.
    pub fn sniff(section: &[u8]) -> Self {
        Self::resolve(
            section,
            &crate::text_format::TextAttributes::default(),
            None,
        )
    }

    /// Decode patch content per side without loading or transcoding the full
    /// files. Textconv output can use a different encoding from those files.
    pub fn resolve(
        section: &[u8],
        attributes: &crate::text_format::TextAttributes,
        encoding: Option<crate::text_format::TextEncoding>,
    ) -> Self {
        use crate::text_format::{ContentSniffer, SideKind};
        let mut old = ContentSniffer::new();
        let mut new = ContentSniffer::new();
        let mut headers = ContentSniffer::new();
        let mut classifier = UnifiedLineClassifier::default();
        for line in section.split_inclusive(|&byte| byte == b'\n') {
            match classifier.classify(line) {
                DiffLineKind::Remove => old.feed(&line[1..]),
                DiffLineKind::Add => new.feed(&line[1..]),
                DiffLineKind::Context if line.starts_with(b" ") => {
                    old.feed(&line[1..]);
                    new.feed(&line[1..]);
                }
                DiffLineKind::Hunk => {
                    if let Some(offset) = line
                        .get(2..)
                        .and_then(|rest| memchr::memmem::find(rest, b"@@"))
                    {
                        // A truncated function name cannot override complete
                        // file content. It only supplies evidence when the old
                        // content is ASCII and encoding has no effect on it.
                        headers.feed(&line[offset + 4..]);
                    }
                }
                _ => {}
            }
        }
        let resolve = |sniff: crate::text_format::ContentSniff| TextFormat {
            bom: false,
            ..sniff
                .resolve(SideKind::GitInternal, attributes, encoding)
                .format
        };
        let old = old.finish();
        let plain_ascii = old.ascii_only
            && old
                .resolve(SideKind::GitInternal, attributes, encoding)
                .source
                == crate::text_format::FormatSource::Utf8;
        Self {
            old: resolve(if plain_ascii { headers.finish() } else { old }),
            new: resolve(new.finish()),
        }
    }
}

#[derive(Debug)]
struct SharedLineTextStorage {
    text: String,
    /// Original bytes of lines decoded from another encoding; `None` when
    /// `text` holds them verbatim.
    raw: Option<Box<RawLineBytes>>,
}

#[derive(Debug)]
struct RawLineBytes {
    bytes: Vec<u8>,
    /// One entry per parsed line, sorted by `text_start`.
    lines: Vec<RawLineRange>,
}

#[derive(Clone, Copy, Debug)]
struct RawLineRange {
    text_start: u32,
    text_len: u32,
    raw_start: u32,
    /// Includes a trailing CR.
    raw_len: u32,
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
            storage: Arc::new(SharedLineTextStorage { text, raw: None }),
            start: 0,
            len: u32::try_from(len).unwrap_or(u32::MAX),
        }
    }

    /// The bytes this line had in `git diff` output, trailing CR included —
    /// what a patch must contain for `git apply` to match. Slices of a line
    /// give their decoded text.
    pub fn raw_bytes(&self) -> &[u8] {
        let start = self.start as usize;
        let end = start.saturating_add(self.len as usize);
        if let Some(raw) = self.storage.raw.as_deref() {
            if let Ok(ix) = raw
                .lines
                .binary_search_by_key(&self.start, |line| line.text_start)
            {
                let line = raw.lines[ix];
                if line.text_len == self.len {
                    let raw_start = line.raw_start as usize;
                    return &raw.bytes[raw_start..raw_start + line.raw_len as usize];
                }
            }
            return self.as_ref().as_bytes();
        }
        // Parsed UTF-8 keeps the stripped CR right after the line's range.
        let bytes = self.storage.text.as_bytes();
        let whole_line = start == 0 || bytes.get(start - 1) == Some(&b'\n');
        if whole_line
            && bytes.get(end) == Some(&b'\r')
            && bytes.get(end + 1).is_none_or(|next| *next == b'\n')
        {
            return &bytes[start..end + 1];
        }
        &bytes[start..end]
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
    /// Raw bytes count too: a line re-read as CRLF, or in another encoding,
    /// must not be mistaken for the old one.
    fn eq(&self, other: &Self) -> bool {
        self.as_ref() == other.as_ref() && self.raw_bytes() == other.raw_bytes()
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
    backing: SmallVec<SideLease, 1>,
    /// The original, content-addressed bytes before transcoding.
    pub raw_path: Option<PathBuf>,
    /// UTF-8 content, transcoded from the file's encoding when needed.
    pub path: PathBuf,
    pub identity: Arc<str>,
    /// How the original content was read; `None` when not resolved.
    pub format: Option<crate::text_format::SideTextFormat>,
}

impl FileDiffTextSource {
    pub fn new(path: PathBuf) -> Self {
        let identity = Self::filesystem_identity(&path, std::fs::metadata(&path).ok().as_ref());
        Self::with_identity(path, identity)
    }

    pub fn with_identity(path: PathBuf, identity: impl Into<Arc<str>>) -> Self {
        Self {
            raw_path: None,
            path,
            backing: SmallVec::new(),
            identity: identity.into(),
            format: None,
        }
    }

    pub fn into_preview(
        self,
        side: DiffPreviewTextSide,
        large_file: Option<crate::large_files::LargeFileSide>,
    ) -> DiffPreviewTextFile {
        DiffPreviewTextFile {
            path: self.path,
            backing: self.backing,
            side,
            large_file,
        }
    }

    /// Read the UTF-8 copy at `path`, keeping the original as the raw bytes
    /// and whatever the side holds.
    pub fn transcoded_at(mut self, path: PathBuf, identity: impl Into<Arc<str>>) -> Self {
        self.raw_path = Some(std::mem::replace(&mut self.path, path));
        self.identity = identity.into();
        self
    }

    pub fn with_raw_path(mut self, path: PathBuf) -> Self {
        self.raw_path = Some(path);
        self
    }

    /// Hold `lease`, reading its converted text when it has one.
    pub fn with_lease(mut self, lease: SideLease) -> Self {
        if let Some(path) = lease.path() {
            self.path = path.to_owned();
        }
        self.backing.push(lease);
        self
    }

    /// The side reads converted text, not the bytes Git stores.
    pub fn is_converted(&self) -> bool {
        self.backing.iter().any(|lease| lease.path().is_some())
    }

    pub fn with_format(mut self, format: crate::text_format::SideTextFormat) -> Self {
        self.format = Some(format);
        self
    }

    /// A cheap stamp for display caches. Take metadata from the open handle
    /// when indexing so a concurrent path replacement cannot label old bytes
    /// with the replacement's identity. Saves verify a separate DiskVersion.
    pub fn filesystem_identity(
        path: &std::path::Path,
        metadata: Option<&std::fs::Metadata>,
    ) -> Arc<str> {
        let mut hasher = FxHasher::default();
        path.hash(&mut hasher);
        if let Some(metadata) = metadata {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                metadata.dev().hash(&mut hasher);
                metadata.ino().hash(&mut hasher);
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                metadata.creation_time().hash(&mut hasher);
            }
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
    /// Set when a side's git form is a Git LFS pointer or git-annex key.
    pub old_large: Option<crate::large_files::LargeFileSide>,
    pub new_large: Option<crate::large_files::LargeFileSide>,
    content_signature: u64,
}

impl FileDiffText {
    pub fn present_side(&self) -> Option<DiffPreviewTextSide> {
        let old = self.old.is_some() || self.old_source.is_some() || self.old_large.is_some();
        let new = self.new.is_some() || self.new_source.is_some() || self.new_large.is_some();
        match (old, new) {
            (true, false) => Some(DiffPreviewTextSide::Old),
            (false, true) => Some(DiffPreviewTextSide::New),
            _ => None,
        }
    }

    /// A side shows a large-file payload or converted text, not the lines
    /// Git stores.
    pub fn displays_converted_payload(&self) -> bool {
        self.old_large.is_some()
            || self.new_large.is_some()
            || self
                .old_source
                .iter()
                .chain(&self.new_source)
                .any(FileDiffTextSource::is_converted)
    }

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
            old_large: None,
            new_large: None,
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
            old_large: None,
            new_large: None,
            content_signature,
        }
    }

    /// Attach large-file sides, folding them into the content signature.
    pub fn with_large_sides(
        mut self,
        old_large: Option<crate::large_files::LargeFileSide>,
        new_large: Option<crate::large_files::LargeFileSide>,
    ) -> Self {
        let mut hasher = FxHasher::default();
        self.content_signature.hash(&mut hasher);
        old_large.hash(&mut hasher);
        new_large.hash(&mut hasher);
        self.content_signature = hasher.finish();
        self.old_large = old_large;
        self.new_large = new_large;
        self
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
            .map(|source| (&source.path, &source.identity, &source.format))
            .hash(&mut hasher);
        new_source
            .map(|source| (&source.path, &source.identity, &source.format))
            .hash(&mut hasher);
        old.hash(&mut hasher);
        new.hash(&mut hasher);
        hasher.finish()
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FileDiffImage {
    pub path: PathBuf,
    pub old: Option<Vec<u8>>,
    pub new: Option<Vec<u8>>,
    pub old_large: Option<crate::large_files::LargeFileSide>,
    pub new_large: Option<crate::large_files::LargeFileSide>,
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiffLineKind {
    Header,
    Hunk,
    Add,
    Remove,
    Context,
}

/// Classifies `git diff` lines in order. A hunk header counts the hunk's
/// lines, and until they are used up every line is content: a removed
/// `-- comment` reads `--- comment` and an added `++ x` reads `+++ x`, which
/// out of context look like file headers.
#[derive(Default)]
struct UnifiedLineClassifier {
    /// Lines still to come in the current hunk from each parent (one for a
    /// plain diff, one per parent for a combined one).
    parents_remaining: SmallVec<u32, 2>,
    /// Lines still to come in the current hunk from the result.
    result_remaining: u32,
}

impl UnifiedLineClassifier {
    fn classify(&mut self, raw: &[u8]) -> DiffLineKind {
        if self.in_hunk() {
            if let Some(kind) = self.classify_hunk_line(raw) {
                return kind;
            }
            self.parents_remaining.clear();
            self.result_remaining = 0;
        }
        let kind = Self::classify_outside_hunk(raw);
        if kind == DiffLineKind::Hunk
            && let Some(header) = crate::diff::parse_unified_hunk_header(raw)
        {
            self.parents_remaining = header.parents.iter().map(|range| range.count).collect();
            self.result_remaining = header.result.count;
        }
        kind
    }

    fn in_hunk(&self) -> bool {
        self.result_remaining > 0 || self.parents_remaining.iter().any(|count| *count > 0)
    }

    /// A hunk line's kind by its first column, or `None` when the line cannot
    /// be hunk content and the hunk ended early. A combined diff has a column
    /// per parent: a line belongs to each parent whose column is not `+`, and
    /// to the result unless a column is `-`.
    fn classify_hunk_line(&mut self, raw: &[u8]) -> Option<DiffLineKind> {
        if raw.first() == Some(&b'\\') {
            return Some(DiffLineKind::Context);
        }
        // A tool that trims trailing whitespace leaves an empty context line.
        let blank = raw.first().is_none_or(|byte| matches!(byte, b'\r' | b'\n'));
        let columns: &[u8] = if blank {
            &[]
        } else {
            raw.get(..self.parents_remaining.len())?
        };
        if !columns
            .iter()
            .all(|column| matches!(column, b' ' | b'-' | b'+'))
        {
            return None;
        }
        for (ix, remaining) in self.parents_remaining.iter_mut().enumerate() {
            if columns.get(ix) != Some(&b'+') {
                *remaining = remaining.saturating_sub(1);
            }
        }
        if !columns.contains(&b'-') {
            self.result_remaining = self.result_remaining.saturating_sub(1);
        }
        Some(match columns.first() {
            Some(b'-') => DiffLineKind::Remove,
            Some(b'+') => DiffLineKind::Add,
            _ => DiffLineKind::Context,
        })
    }

    /// Outside a hunk, a line's prefix decides; inside one this would misread
    /// content (see the type's doc).
    fn classify_outside_hunk(raw: &[u8]) -> DiffLineKind {
        match raw.first().copied() {
            Some(b'@') if raw.starts_with(b"@@") => DiffLineKind::Hunk,
            Some(b'd')
                if raw.starts_with(b"diff ")
                    || raw.starts_with(b"deleted file mode ")
                    || raw.starts_with(b"dissimilarity index ") =>
            {
                DiffLineKind::Header
            }
            Some(b'i') if raw.starts_with(b"index ") => DiffLineKind::Header,
            Some(b'-') if raw.starts_with(b"--- ") => DiffLineKind::Header,
            Some(b'-') => DiffLineKind::Remove,
            Some(b'+') if raw.starts_with(b"+++ ") => DiffLineKind::Header,
            Some(b'+') => DiffLineKind::Add,
            Some(b'n') if raw.starts_with(b"new file mode ") || raw.starts_with(b"new mode ") => {
                DiffLineKind::Header
            }
            Some(b'o') if raw.starts_with(b"old mode ") => DiffLineKind::Header,
            Some(b'c') if raw.starts_with(b"copy from ") || raw.starts_with(b"copy to ") => {
                DiffLineKind::Header
            }
            Some(b's') if raw.starts_with(b"similarity index ") => DiffLineKind::Header,
            Some(b'r') if raw.starts_with(b"rename from ") || raw.starts_with(b"rename to ") => {
                DiffLineKind::Header
            }
            Some(b'B') if raw.starts_with(b"Binary files ") => DiffLineKind::Header,
            _ => DiffLineKind::Context,
        }
    }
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

    fn trim_unified_line_bytes(raw: &[u8]) -> &[u8] {
        raw.strip_suffix(b"\r").unwrap_or(raw)
    }

    pub fn from_unified_owned(target: DiffTarget, text: String) -> Self {
        let storage = Arc::new(SharedLineTextStorage { text, raw: None });
        let bytes = storage.text.as_bytes();
        let mut lines = Vec::with_capacity(Self::line_capacity_from_bytes(bytes));
        let mut classifier = UnifiedLineClassifier::default();

        let mut start = 0usize;
        while start < bytes.len() {
            let line_end = match memchr(b'\n', &bytes[start..]) {
                Some(offset) => start + offset,
                None => bytes.len(),
            };
            let raw_end = Self::trim_unified_line_bytes(&bytes[start..line_end]).len() + start;
            lines.push(DiffLine {
                kind: classifier.classify(&bytes[start..raw_end]),
                text: SharedLineText::from_storage(&storage, start..raw_end),
            });
            if line_end == bytes.len() {
                break;
            }
            start = line_end + 1;
        }

        Self { target, lines }
    }

    /// Parse `git diff` output bytes. `formats` is asked once per file
    /// section (from one `diff --git` line to the next) with that section's
    /// bytes. When every section is plain UTF-8 and the bytes are valid, this
    /// is [`Self::from_unified_owned`] without a copy; otherwise each line is
    /// decoded (removed lines as the old side, the rest as the new side) and
    /// the original bytes are kept for [`SharedLineText::raw_bytes`].
    pub fn from_unified_bytes(
        target: DiffTarget,
        bytes: Vec<u8>,
        mut formats: impl FnMut(&[u8]) -> DiffSectionFormats,
    ) -> Self {
        let sections = Self::unified_sections(&bytes);
        let section_formats: Vec<DiffSectionFormats> = sections
            .iter()
            .map(|section| formats(&bytes[section.clone()]))
            .collect();
        let bytes = if section_formats
            .iter()
            .all(DiffSectionFormats::is_plain_utf8)
        {
            match String::from_utf8(bytes) {
                Ok(text) => return Self::from_unified_owned(target, text),
                Err(err) => err.into_bytes(),
            }
        } else {
            bytes
        };

        let mut text = String::with_capacity(bytes.len() + bytes.len() / 4);
        let mut ranges = Vec::with_capacity(Self::line_capacity_from_bytes(&bytes));
        let mut kinds = Vec::with_capacity(ranges.capacity());
        let mut classifier = UnifiedLineClassifier::default();
        for (section, section_format) in sections.into_iter().zip(section_formats) {
            let mut start = section.start;
            while start < section.end {
                let line_end = memchr(b'\n', &bytes[start..section.end])
                    .map_or(section.end, |offset| start + offset);
                let line = Self::trim_unified_line_bytes(&bytes[start..line_end]);
                let kind = classifier.classify(line);
                let text_start = text.len();
                Self::decode_unified_line(line, kind, section_format, &mut text);
                ranges.push(RawLineRange {
                    text_start: u32::try_from(text_start).unwrap_or(u32::MAX),
                    text_len: u32::try_from(text.len() - text_start).unwrap_or(u32::MAX),
                    raw_start: u32::try_from(start).unwrap_or(u32::MAX),
                    raw_len: u32::try_from(line_end - start).unwrap_or(u32::MAX),
                });
                kinds.push(kind);
                // Separates lines so a range never runs into the next one.
                text.push('\n');
                start = line_end + 1;
            }
        }

        let storage = Arc::new(SharedLineTextStorage {
            text,
            raw: Some(Box::new(RawLineBytes {
                bytes,
                lines: ranges.clone(),
            })),
        });
        let lines = ranges
            .iter()
            .zip(kinds)
            .map(|(range, kind)| {
                let start = range.text_start as usize;
                DiffLine {
                    kind,
                    text: SharedLineText::from_storage(
                        &storage,
                        start..start + range.text_len as usize,
                    ),
                }
            })
            .collect();
        Self { target, lines }
    }

    /// Byte ranges of each file section; output before the first `diff `
    /// line is a section of its own.
    fn unified_sections(bytes: &[u8]) -> Vec<std::ops::Range<usize>> {
        let mut sections = Vec::new();
        let mut section_start = 0usize;
        let mut line_start = 0usize;
        while line_start < bytes.len() {
            let rest = &bytes[line_start..];
            if line_start > section_start
                && (rest.starts_with(b"diff --git ") || rest.starts_with(b"diff --cc "))
            {
                sections.push(section_start..line_start);
                section_start = line_start;
            }
            match memchr(b'\n', rest) {
                Some(offset) => line_start += offset + 1,
                None => break,
            }
        }
        if section_start < bytes.len() || sections.is_empty() {
            sections.push(section_start..bytes.len());
        }
        sections
    }

    fn decode_unified_line(
        line: &[u8],
        kind: DiffLineKind,
        formats: DiffSectionFormats,
        out: &mut String,
    ) {
        let decode_into = |bytes: &[u8], format: TextFormat, out: &mut String| {
            out.push_str(&crate::text_format::decode(bytes, format).text);
        };
        match kind {
            DiffLineKind::Add | DiffLineKind::Remove | DiffLineKind::Context
                if matches!(line.first(), Some(b'+' | b'-' | b' ')) =>
            {
                let format = if kind == DiffLineKind::Remove {
                    formats.old
                } else {
                    formats.new
                };
                out.push(char::from(line[0]));
                decode_into(&line[1..], format, out);
            }
            DiffLineKind::Hunk => {
                // Git takes function context from the old side.
                let context_start = line
                    .get(2..)
                    .and_then(|rest| memchr::memmem::find(rest, b"@@"))
                    .map_or(line.len(), |offset| offset + 4);
                let context_start = context_start.min(line.len());
                decode_into(&line[..context_start], TextFormat::UTF_8, out);
                decode_into(&line[context_start..], formats.old, out);
            }
            _ => decode_into(line, TextFormat::UTF_8, out),
        }
    }

    /// Read a unified diff, cutting it at the display limits rather than failing.
    fn read_unified_text_with_limits<R: std::io::Read>(
        reader: R,
        max_bytes: u64,
        max_lines: usize,
    ) -> std::io::Result<(String, Option<String>)> {
        let (bytes, notice) = Self::read_unified_bytes_with_limits(reader, max_bytes, max_lines)?;
        let text = String::from_utf8(bytes).map_err(|err| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unified diff is not valid UTF-8: {err}"),
            )
        })?;
        Ok((text, notice))
    }

    /// Raw `git diff` output cut at the display limits, and the notice to show
    /// when it was cut.
    pub fn read_unified_bytes<R: std::io::Read>(
        reader: R,
    ) -> std::io::Result<(Vec<u8>, Option<String>)> {
        Self::read_unified_bytes_with_limits(
            reader,
            Self::MAX_UNIFIED_BYTES,
            Self::MAX_UNIFIED_LINES,
        )
    }

    fn read_unified_bytes_with_limits<R: std::io::Read>(
        mut reader: R,
        max_bytes: u64,
        max_lines: usize,
    ) -> std::io::Result<(Vec<u8>, Option<String>)> {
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

        if Self::line_capacity_from_bytes(&bytes) > max_lines {
            bytes.truncate(Self::line_boundary_after_lines(&bytes, max_lines));
            notice = Some(Self::truncation_notice(&format!("{max_lines}-line")));
        }
        Ok((bytes, notice))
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
        let (bytes, notice) = Self::read_unified_bytes_with_limits(reader, max_bytes, max_lines)?;
        let mut diff = Self::from_unified_bytes(target, bytes, DiffSectionFormats::sniff);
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
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StashEntry {
    pub index: usize,
    pub id: CommitId,
    pub message: Arc<str>,
    pub created_at: Option<SystemTime>,
}

/// What a stash's message says. `On main: fix login` is a stash named by the
/// user on `main`; `WIP on main: 1a2b3c4 Add x` is git's default, naming the
/// commit it was made on. Any other message is all subject.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StashMessage<'a> {
    /// `None` on a detached HEAD, git's `(no branch)`, or an unknown shape.
    pub branch: Option<&'a str>,
    /// The user's message, or for git's default the base commit's subject.
    pub subject: &'a str,
    /// The short SHA of the commit a default message names.
    pub base: Option<&'a str>,
    /// Git's default message rather than one the user typed.
    pub wip: bool,
}

impl<'a> StashMessage<'a> {
    pub fn parse(message: &'a str) -> Self {
        let message = message.trim();
        let plain = Self {
            branch: None,
            subject: message,
            base: None,
            wip: false,
        };
        let (wip, rest) = match (message.strip_prefix("WIP on "), message.strip_prefix("On ")) {
            (Some(rest), _) => (true, rest),
            (None, Some(rest)) => (false, rest),
            (None, None) => return plain,
        };
        // A branch name cannot hold a colon, so the first ": " ends it; the
        // message was trimmed, so an empty one leaves just the colon.
        let Some((branch, tail)) = rest
            .split_once(": ")
            .or_else(|| rest.strip_suffix(':').map(|branch| (branch, "")))
        else {
            return plain;
        };
        // A branch name holds no whitespace: "On the road: x" is all subject.
        if branch != "(no branch)" && branch.contains(char::is_whitespace) {
            return plain;
        }
        let branch = Some(branch).filter(|branch| !branch.is_empty() && *branch != "(no branch)");
        let tail = tail.trim();
        let is_sha = |text: &str| text.len() >= 4 && text.bytes().all(|b| b.is_ascii_hexdigit());
        let (base, subject) = match tail.split_once(' ') {
            Some((sha, subject)) if wip && is_sha(sha) => (Some(sha), subject.trim()),
            None if wip && is_sha(tail) => (Some(tail), ""),
            _ => (None, tail),
        };
        Self {
            branch,
            subject,
            base,
            wip,
        }
    }

    /// One line naming the stash: the user's message, or `WIP: <subject>`
    /// for git's default; `Stash` when there is nothing to show.
    pub fn title(&self) -> String {
        match (self.wip, self.subject.is_empty()) {
            (true, false) => format!("WIP: {}", self.subject),
            (true, true) => "WIP".to_owned(),
            (false, false) => self.subject.to_owned(),
            (false, true) => "Stash".to_owned(),
        }
    }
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
mod tests;
