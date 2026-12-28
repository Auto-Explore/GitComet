//! Immutable path classification and the filesystem inputs used to build it.
use super::*;
use gitcomet_core::services::RepositoryWatchInfo;
use std::sync::RwLock;

pub(super) type PolicyCell = Arc<RwLock<Arc<PolicySnapshot>>>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PathClass {
    Cache,
    Control,
    ControlEntry,
    Index,
    Git {
        tags: bool,
    },
    /// git-annex support metadata, or a directory that holds it.
    AnnexSupport {
        directory: bool,
    },
    Excluded,
    Worktree,
    Outside,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct PolicySnapshot {
    pub workdir: PathBuf,
    pub git_roots: FxHashSet<PathBuf>,
    pub cache_roots: FxHashSet<PathBuf>,
    pub excluded_roots: FxHashSet<PathBuf>,
    pub control_files: FxHashSet<PathBuf>,
    pub control_entries: FxHashSet<PathBuf>,
    index_file: Option<PathBuf>,
    tag_roots: FxHashSet<PathBuf>,
    packed_refs: FxHashSet<PathBuf>,
    input_ancestors: FxHashSet<PathBuf>,
}

impl PolicySnapshot {
    pub fn new(workdir: &Path, inputs: &WatchInputs) -> Self {
        let mut policy = Self {
            workdir: workdir.to_path_buf(),
            index_file: inputs.index_file.clone(),
            ..Self::default()
        };
        policy
            .git_roots
            .extend(inputs.info.git_dirs.iter().map(|path| normalized(path)));
        policy
            .cache_roots
            .extend(inputs.cache_roots.iter().cloned());
        for root in &policy.git_roots {
            policy.cache_roots.insert(root.join("index.lock"));
            policy.tag_roots.insert(root.join("refs/tags"));
            policy.tag_roots.insert(root.join("reftable"));
            policy.packed_refs.insert(root.join("packed-refs"));
        }
        for path in &inputs.inputs {
            if inputs.stamps.is_directory(path)
                && (policy.git_roots.contains(path)
                    || path.file_name().is_some_and(|name| name == ".git"))
            {
                policy.control_entries.insert(path.clone());
            } else {
                policy.control_files.insert(path.clone());
            }
            policy
                .input_ancestors
                .extend(path.ancestors().skip(1).map(Path::to_path_buf));
        }
        policy
    }

    /// One allocation-free ancestors walk, with cache precedence even for
    /// explicitly configured inputs inside private Git/LFS storage.
    pub fn classify(&self, path: &Path) -> PathClass {
        // Filesystem service staging (save temp files, undo areas) is not a change;
        // the final rename onto the target still arrives under its own path.
        if gitcomet_core::path_utils::has_service_owned_component(path) {
            return PathClass::Cache;
        }
        let mut git = false;
        let mut tags = self.packed_refs.contains(path);
        let mut excluded = false;
        let mut worktree = false;
        for ancestor in path.ancestors() {
            if self.cache_roots.contains(ancestor) {
                return PathClass::Cache;
            }
            git |= self.git_roots.contains(ancestor);
            tags |= self.tag_roots.contains(ancestor);
            excluded |= self.excluded_roots.contains(ancestor);
            worktree |= ancestor == self.workdir;
        }
        // Watchman fsmonitor queries create cookies directly in Git directories,
        // and every fetch rewrites FETCH_HEAD there, even one that moves no ref.
        // Filter both in every discovered administrative root, without hiding
        // similarly named worktree files or branch/tag refs.
        if git
            && path
                .parent()
                .is_some_and(|parent| self.git_roots.contains(parent))
            && path.file_name().is_some_and(|name| {
                name == "FETCH_HEAD" || name.as_encoded_bytes().starts_with(b".watchman-cookie-")
            })
        {
            return PathClass::Cache;
        }
        if git
            && let Some(class) = self
                .git_roots
                .iter()
                .find_map(|root| gitcomet_core::annex::watch_path(path.strip_prefix(root).ok()?))
        {
            use gitcomet_core::annex::WatchPath;
            return match class {
                WatchPath::Private => PathClass::Cache,
                WatchPath::Directory => PathClass::AnnexSupport { directory: true },
                WatchPath::Support => PathClass::AnnexSupport { directory: false },
            };
        }
        if self.control_files.contains(path) {
            PathClass::Control
        } else if self.control_entries.contains(path) {
            PathClass::ControlEntry
        } else if self.index_file.as_deref() == Some(path) {
            PathClass::Index
        } else if git {
            PathClass::Git { tags }
        } else if excluded {
            PathClass::Excluded
        } else if worktree {
            PathClass::Worktree
        } else {
            PathClass::Outside
        }
    }

    pub fn input_below(&self, path: &Path) -> bool {
        self.input_ancestors.contains(path)
    }

    /// Whether Git holds the lock of this repository's index.
    pub fn index_locked(&self) -> bool {
        self.index_file.as_ref().is_some_and(|index| {
            let mut lock = index.clone().into_os_string();
            lock.push(".lock");
            Path::new(&lock).exists()
        })
    }

    pub fn is_git_directory_modify(&self, path: &Path, event: &notify::Event) -> bool {
        let notify::EventKind::Modify(kind) = event.kind else {
            return false;
        };
        if matches!(kind, notify::event::ModifyKind::Name(_)) {
            return false;
        }
        if self.git_roots.contains(path) {
            return true;
        }
        // Git/LFS can touch hooks during status. Windows also reports delayed
        // timestamp changes on logs and logs/refs as Modify(Any). Its recursive
        // watch reports the reflog files themselves separately.
        let windows_echo = cfg!(windows) && kind == notify::event::ModifyKind::Any;
        let git_dir = if path.ends_with("hooks") || (windows_echo && path.ends_with("logs")) {
            path.parent()
        } else if windows_echo && path.ends_with("logs/refs") {
            path.parent().and_then(Path::parent)
        } else {
            None
        };
        if !git_dir.is_some_and(|dir| self.git_roots.contains(dir)) {
            return false;
        }
        let Ok(metadata) = fs::symlink_metadata(path) else {
            return false;
        };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            // Junctions and other reparse entries can also report directories.
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return false;
            }
        }
        metadata.is_dir() && !metadata.file_type().is_symlink()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Triage {
    Drop,
    Rescan,
    Relevant,
}

pub(super) fn triage(policy: &PolicySnapshot, event: &notify::Event) -> Triage {
    if event.need_rescan() {
        return Triage::Rescan;
    }
    if should_ignore_event_kind(event) {
        return Triage::Drop;
    }
    if event.paths.is_empty() {
        return Triage::Rescan;
    }
    if event.paths.iter().any(|path| {
        // Recursive backends can echo cache/cookie writes as a timestamp
        // modification of the Git directory. Child events cover actual state;
        // structural events and input identity stamps cover root replacement.
        if policy.is_git_directory_modify(path, event) {
            return false;
        }
        match policy.classify(path) {
            PathClass::Cache => false,
            PathClass::Excluded | PathClass::Outside => {
                structural_event(event)
                    && (policy.input_below(path) || policy.excluded_roots.contains(path))
            }
            _ => true,
        }
    }) {
        Triage::Relevant
    } else {
        Triage::Drop
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Stamp {
    Missing,
    Failed(std::io::ErrorKind),
    Present {
        len: u64,
        modified: Option<std::time::SystemTime>,
        created: Option<std::time::SystemTime>,
        directory: bool,
        link: Option<PathBuf>,
        #[cfg(unix)]
        inode: u64,
        #[cfg(unix)]
        ctime: (i64, i64),
    },
}

fn stamp(path: &Path) -> Stamp {
    match fs::symlink_metadata(path) {
        Ok(metadata) => metadata_stamp(path, &metadata),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Stamp::Missing,
        Err(error) => Stamp::Failed(error.kind()),
    }
}

fn metadata_stamp(path: &Path, metadata: &fs::Metadata) -> Stamp {
    let directory = metadata.is_dir();
    // A .git directory changes mtime whenever a lock file changes.
    // Revalidate its identity, not its entries, to avoid self-reloads.
    Stamp::Present {
        len: if directory { 0 } else { metadata.len() },
        modified: (!directory).then(|| metadata.modified().ok()).flatten(),
        created: metadata.created().ok(),
        directory,
        link: metadata
            .file_type()
            .is_symlink()
            .then(|| fs::read_link(path).ok())
            .flatten(),
        #[cfg(unix)]
        inode: std::os::unix::fs::MetadataExt::ino(metadata),
        #[cfg(unix)]
        ctime: if directory {
            (0, 0)
        } else {
            (
                std::os::unix::fs::MetadataExt::ctime(metadata),
                std::os::unix::fs::MetadataExt::ctime_nsec(metadata),
            )
        },
    }
}

#[derive(Default)]
pub(super) struct Stamps(FxHashMap<PathBuf, Stamp>);
impl Stamps {
    fn is_directory(&self, path: &Path) -> bool {
        matches!(
            self.0.get(path),
            Some(Stamp::Present {
                directory: true,
                ..
            })
        )
    }
    pub fn capture(paths: impl IntoIterator<Item = PathBuf>) -> Self {
        Self(
            paths
                .into_iter()
                .map(|path| {
                    let value = stamp(&path);
                    (path, value)
                })
                .collect(),
        )
    }
    pub fn changed(&self) -> bool {
        self.0.iter().any(|(path, old)| stamp(path) != *old)
    }
    pub fn add(&mut self, path: PathBuf) {
        self.0.entry(path).or_insert_with_key(|path| stamp(path));
    }
    pub fn recapture(&mut self) {
        for (path, previous) in &mut self.0 {
            *previous = stamp(path);
        }
    }
}

#[derive(Default)]
pub(super) struct WatchInputs {
    pub info: RepositoryWatchInfo,
    pub backend_discovered: bool,
    pub inputs: Vec<PathBuf>,
    pub stamps: Stamps,
    pub indexes: Stamps,
    pub index_file: Option<PathBuf>,
    cache_roots: Vec<PathBuf>,
}
impl WatchInputs {
    pub fn load(workdir: &Path, backend: &dyn GitBackend) -> gitcomet_core::services::Result<Self> {
        // These inputs bracket discovery itself, including the unborn index.
        let root_git = resolve_git_dir(workdir);
        // Only this checkout's index gets an index-only notification. Keep
        // stamping every discovered index below for ignore-policy invalidation.
        let index_file = root_git
            .as_ref()
            .map(|root| normalized(&super::super::canonicalize_path(root.clone())).join("index"));
        let mut stamps = Stamps::capture([workdir.join(".git"), workdir.join(".gitignore")]);
        stamps.add(workdir.to_path_buf());
        let mut indexes = Stamps::default();
        if let Some(root) = &root_git {
            stamps.add(root.join("config"));
            indexes.add(root.join("index"));
        }
        let discovered = backend.repository_watch_info(workdir)?;
        let backend_discovered = discovered.is_some();
        let info = discovered.unwrap_or_else(|| {
            let mut info = RepositoryWatchInfo::default();
            info.worktrees.push(workdir.to_path_buf());
            if let Some(root) = root_git {
                info.cache_dirs.extend(
                    ["objects", "lfs"]
                        .into_iter()
                        .chain(gitcomet_core::annex::WATCH_PRIVATE_DIRS)
                        .map(|name| root.join(name)),
                );
                info.ignore_inputs
                    .extend([root.join("config"), root.join("info/exclude")]);
                info.git_dirs.push(root);
            }
            info
        });
        let mut inputs = Self {
            info,
            backend_discovered,
            stamps,
            indexes,
            index_file,
            ..Self::default()
        };
        let mut links = Vec::new();
        let mut incomplete = inputs.info.discovery_incomplete;
        inputs.cache_roots = expand_watch_paths(
            inputs.info.cache_dirs.clone(),
            &mut links,
            &mut incomplete,
            &mut inputs.stamps,
        );
        let mut controls = inputs.info.ignore_inputs.clone();
        controls.extend(links);
        controls.extend([workdir.join(".git"), workdir.join(".gitignore")]);
        controls.extend(
            inputs
                .info
                .worktrees
                .iter()
                .map(|root| root.join(".gitignore")),
        );
        inputs.add_inputs(controls);
        for root in &inputs.info.git_dirs {
            inputs.indexes.add(root.join("index"));
            inputs.stamps.add(root.clone());
        }
        inputs.info.discovery_incomplete |= incomplete;
        Ok(inputs)
    }

    pub fn add_inputs(&mut self, paths: Vec<PathBuf>) {
        let mut links = Vec::new();
        let expanded = expand_watch_paths(
            paths,
            &mut links,
            &mut self.info.discovery_incomplete,
            &mut self.stamps,
        );
        for path in expanded.into_iter().chain(links) {
            if fs::metadata(&path).is_ok_and(|metadata| !metadata.is_file() && !metadata.is_dir()) {
                continue;
            }
            if !self.inputs.contains(&path) {
                self.stamps.add(path.clone());
                self.inputs.push(path);
            }
        }
        self.inputs.sort();
    }
}

pub(super) fn structural_event(event: &notify::Event) -> bool {
    matches!(
        event.kind,
        notify::EventKind::Create(_)
            | notify::EventKind::Remove(_)
            | notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
    )
}

pub(super) fn normalized(path: &Path) -> PathBuf {
    // Lexical normalization also works for removal events and missing inputs.
    let path = gitcomet_core::path_utils::strip_windows_verbatim_prefix(path.to_path_buf());
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                result.pop();
            }
            component => result.push(component.as_os_str()),
        }
    }
    result
}

/// Resolve only the components of explicitly requested inputs. Retain missing
/// targets and every link in a chain; canonicalize alone loses both of those.
fn expand_watch_paths(
    inputs: Vec<PathBuf>,
    links: &mut Vec<PathBuf>,
    incomplete: &mut bool,
    stamps: &mut Stamps,
) -> Vec<PathBuf> {
    expand_watch_paths_with_metadata(inputs, links, incomplete, stamps, |path| {
        fs::symlink_metadata(path)
    })
}

fn expand_watch_paths_with_metadata(
    inputs: Vec<PathBuf>,
    links: &mut Vec<PathBuf>,
    incomplete: &mut bool,
    stamps: &mut Stamps,
    mut metadata: impl FnMut(&Path) -> std::io::Result<fs::Metadata>,
) -> Vec<PathBuf> {
    let mut paths = FxHashSet::default();
    let mut visited = FxHashSet::default();
    // Sibling inputs share most directory prefixes. Reuse only ordinary
    // ancestor directories within this expansion, then validate reused entries
    // before returning. Never reuse a missing input, error, symlink, or terminal
    // cache entry such as index.lock.
    let mut ancestors = FxHashMap::<PathBuf, (fs::Metadata, bool)>::default();
    for input in inputs {
        let mut current = input;
        for hop in 0..=64 {
            // Windows' NUL (also \\.\NUL) disables a Git input but has no
            // filesystem metadata. Check before expansion, including link hops.
            #[cfg(windows)]
            if current
                .as_os_str()
                .as_encoded_bytes()
                .rsplit(|byte| matches!(byte, b'/' | b'\\'))
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case(b"NUL"))
            {
                break;
            }
            // Preserve parent components until links have been resolved: two
            // lexically equal inputs can refer to different physical files.
            if !visited.insert(current.clone()) {
                break;
            }
            paths.insert(normalized(&current));
            // Native events use filesystem spelling, including Windows casing.
            // Missing inputs still need the spelling of their existing parent.
            for ancestor in current.ancestors() {
                if let Ok(resolved) = fs::canonicalize(ancestor) {
                    paths.insert(normalized(
                        &resolved.join(current.strip_prefix(ancestor).unwrap()),
                    ));
                    break;
                }
            }
            if hop == 64 {
                record_discovery_failure(
                    incomplete,
                    "resolve watch input",
                    &current,
                    "exceeded 64 symbolic links",
                );
                break;
            }
            let mut prefix = PathBuf::new();
            let mut components = current.components();
            let mut target = None;
            while let Some(component) = components.next() {
                prefix.push(component);
                let prefix_metadata = if !components.as_path().as_os_str().is_empty() {
                    if let Some((metadata, reused)) = ancestors.get_mut(&prefix) {
                        *reused = true;
                        Ok(metadata.clone())
                    } else {
                        let result = metadata(&prefix);
                        if let Ok(metadata) = &result
                            && cacheable_ancestor(metadata)
                        {
                            ancestors.insert(prefix.clone(), (metadata.clone(), false));
                        }
                        result
                    }
                } else {
                    metadata(&prefix)
                };
                match prefix_metadata {
                    Ok(metadata) if metadata.file_type().is_symlink() => {
                        links.push(normalized(&prefix));
                        match fs::read_link(&prefix) {
                            Ok(path) => {
                                let resolved = if path.is_absolute() {
                                    path
                                } else {
                                    prefix.parent().unwrap_or(Path::new("")).join(path)
                                };
                                target = Some(resolved.join(components.as_path()));
                            }
                            Err(error) => record_discovery_failure(
                                incomplete,
                                "read watch input symlink",
                                &prefix,
                                error,
                            ),
                        }
                        break;
                    }
                    Ok(_) => {}
                    Err(error) => {
                        if !matches!(
                            error.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                        ) {
                            record_discovery_failure(
                                incomplete,
                                "read watch input metadata",
                                &prefix,
                                error,
                            );
                        }
                        break;
                    }
                }
            }
            match target {
                Some(path) => current = path,
                None => break,
            }
        }
    }
    for (path, (first, reused)) in ancestors {
        if !reused {
            continue;
        }
        let first = metadata_stamp(&path, &first);
        let current = match metadata(&path) {
            Ok(metadata) => metadata_stamp(&path, &metadata),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Stamp::Missing,
            Err(error) => Stamp::Failed(error.kind()),
        };
        if current != first {
            // Preserve a changed first observation so setup retries rather than
            // accepting mixed identities. Stable per-call cache entries never
            // become extra steady-state polling work.
            // An earlier input stamp can already equal `current` after an ABA
            // replacement; explicitly retain this mismatching observation.
            stamps.0.insert(path, first);
        }
    }
    let mut paths: Vec<_> = paths.into_iter().collect();
    paths.sort();
    paths
}

fn cacheable_ancestor(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    metadata.is_dir() && !metadata.file_type().is_symlink()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn null_device_inputs_are_not_stamped_or_reported_incomplete() {
        let temp = tempfile::tempdir().unwrap();
        for path in [
            PathBuf::from("NUL"),
            PathBuf::from("nul"),
            PathBuf::from(r"\\.\NUL"),
            temp.path().join("NUL"),
        ] {
            let mut inputs = WatchInputs::default();
            inputs.add_inputs(vec![path.clone()]);
            assert!(
                !inputs.info.discovery_incomplete,
                "null device marked incomplete: {path:?}"
            );
            assert!(
                inputs.inputs.is_empty(),
                "null device became a policy input: {path:?}"
            );
            assert!(!inputs.stamps.changed());
        }
    }

    #[test]
    fn input_links_are_resolved_before_lexical_deduplication() {
        let temp = tempfile::tempdir().unwrap();
        let root = normalized(&temp.path().canonicalize().unwrap());
        let destination = root.join("destination");
        fs::create_dir_all(destination.join("child")).unwrap();
        let link = root.join("link");
        if !gitcomet_core::test_support::symlink::directory(destination.join("child"), &link) {
            return;
        }
        let direct = root.join("ignore");
        let mut links = Vec::new();
        let mut incomplete = false;
        let paths = expand_watch_paths(
            vec![direct.clone(), link.join("../ignore")],
            &mut links,
            &mut incomplete,
            &mut Stamps::default(),
        );
        // link/../ignore resolves against the link's destination. It is a
        // different input from root/ignore despite the same lexical spelling.
        assert!(paths.contains(&destination.join("ignore")));
        assert!(paths.contains(&direct));
        assert!(links.contains(&link));
        assert!(!incomplete);
    }

    #[test]
    fn sibling_inputs_share_ancestor_reads_including_validation_without_polling_them() {
        let temp = tempfile::tempdir().unwrap();
        let root = normalized(&temp.path().canonicalize().unwrap());
        let requested: Vec<_> = (0..8)
            .map(|index| root.join(format!("ignore-{index}")))
            .collect();
        let mut reads = FxHashMap::<PathBuf, usize>::default();
        let mut stamps = Stamps::default();
        let mut incomplete = false;
        let paths = expand_watch_paths_with_metadata(
            requested.clone(),
            &mut Vec::new(),
            &mut incomplete,
            &mut stamps,
            |path| {
                *reads.entry(path.to_path_buf()).or_default() += 1;
                fs::symlink_metadata(path)
            },
        );
        assert!(requested.iter().all(|path| paths.contains(path)));
        assert_eq!(reads[&root], 2, "one read plus final identity validation");
        assert!(
            reads.values().sum::<usize>()
                < requested.iter().map(|path| path.components().count()).sum(),
            "validation must preserve a net reduction in metadata calls: {reads:?}"
        );
        assert!(!incomplete);
        assert!(
            stamps.0.is_empty(),
            "stable cached ancestors must not add steady-state stamp reads"
        );

        let mut inputs = WatchInputs::default();
        inputs.add_inputs(requested.clone());
        fs::write(root.join("unrelated.txt"), "ordinary directory churn").unwrap();
        assert!(
            !inputs.stamps.changed(),
            "creating an unrelated sibling must not invalidate ignore policy"
        );
        fs::write(&requested[0], "*.log\n").unwrap();
        assert!(
            inputs.stamps.changed(),
            "actual input changes still invalidate"
        );
    }

    #[test]
    fn missing_ancestor_created_during_expansion_is_read_again() {
        let temp = tempfile::tempdir().unwrap();
        let root = normalized(&temp.path().canonicalize().unwrap());
        let ancestor = root.join("created-during-expansion");
        let mut ancestor_reads = 0;
        let mut stamps = Stamps::default();
        let mut incomplete = false;
        let paths = expand_watch_paths_with_metadata(
            vec![ancestor.join("first"), ancestor.join("second")],
            &mut Vec::new(),
            &mut incomplete,
            &mut stamps,
            |path| {
                let result = fs::symlink_metadata(path);
                if path == ancestor {
                    ancestor_reads += 1;
                    if ancestor_reads == 1 {
                        assert_eq!(
                            result.as_ref().unwrap_err().kind(),
                            std::io::ErrorKind::NotFound
                        );
                        fs::create_dir(&ancestor).unwrap();
                    } else {
                        assert!(result.as_ref().unwrap().is_dir());
                    }
                }
                result
            },
        );
        assert_eq!(ancestor_reads, 2, "missing ancestors are never cached");
        assert!(paths.contains(&ancestor.join("first")));
        assert!(paths.contains(&ancestor.join("second")));
        assert!(!incomplete);
        assert!(!stamps.changed());
    }

    #[test]
    fn failed_ancestor_metadata_is_not_reused() {
        let temp = tempfile::tempdir().unwrap();
        let root = normalized(&temp.path().canonicalize().unwrap());
        let mut failures = 0;
        let mut incomplete = false;
        expand_watch_paths_with_metadata(
            vec![root.join("first"), root.join("second")],
            &mut Vec::new(),
            &mut incomplete,
            &mut Stamps::default(),
            |path| {
                if path == root {
                    failures += 1;
                    Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
                } else {
                    fs::symlink_metadata(path)
                }
            },
        );
        assert_eq!(failures, 2);
        assert!(
            incomplete,
            "errors must retain degraded discovery semantics"
        );
    }

    #[test]
    fn ancestor_replaced_by_symlink_invalidates_cached_pass_and_next_pass_resolves_it() {
        let temp = tempfile::tempdir().unwrap();
        let root = normalized(&temp.path().canonicalize().unwrap());
        // Swap the parent so the link itself never moves: moving it would
        // refresh its ctime and break the equal-stamp setup below.
        let parent = root.join("parent");
        let staging = root.join("staging");
        let ancestor = parent.join("ancestor");
        let destination = root.join("destination");
        fs::create_dir_all(&ancestor).unwrap();
        fs::create_dir(&staging).unwrap();
        fs::create_dir(&destination).unwrap();
        let incoming = staging.join("ancestor");
        let fixture_kind =
            if gitcomet_core::test_support::symlink::directory(&destination, &incoming) {
                "directory-symlink"
            } else {
                #[cfg(windows)]
                {
                    // Fixed relative names avoid shell interpolation and a
                    // junction exercises the reparse race without privileges.
                    let result = std::process::Command::new("cmd")
                        .current_dir(&root)
                        .args([
                            "/d",
                            "/c",
                            "mklink",
                            "/J",
                            r"staging\ancestor",
                            "destination",
                        ])
                        .output()
                        .unwrap();
                    assert!(
                        result.status.success(),
                        "junction fixture failed: {result:?}"
                    );
                    "directory-junction"
                }
                #[cfg(not(windows))]
                {
                    unreachable!("only Windows may lack the symlink fixture privilege")
                }
            };
        let requested = vec![ancestor.join("first"), ancestor.join("second")];
        let mut replaced = false;
        let mut stamps = Stamps::default();
        // A previously stamped input can equal the eventual current identity
        // even though this pass observes an intervening ordinary directory.
        // Local invalidation must override that old stamp rather than let it
        // conceal the mismatch.
        let replacement_stamp = stamp(&incoming);
        stamps.0.insert(ancestor.clone(), replacement_stamp.clone());
        let mut incomplete = false;
        expand_watch_paths_with_metadata(
            requested.clone(),
            &mut Vec::new(),
            &mut incomplete,
            &mut stamps,
            |path| {
                let result = fs::symlink_metadata(path);
                if path == requested[0] && !replaced {
                    fs::rename(&parent, root.join("retired-parent")).unwrap();
                    fs::rename(&staging, &parent).unwrap();
                    replaced = true;
                }
                result
            },
        );
        assert!(replaced);
        assert!(!incomplete);
        assert_eq!(stamp(&ancestor), replacement_stamp);
        // The swapped parent is invalidated as well, so check the ancestor's own entry.
        assert!(
            stamps.is_directory(&ancestor),
            "setup must reject an expansion that reused a replaced ancestor"
        );
        assert!(stamps.changed());

        let mut fresh_stamps = Stamps::default();
        let mut links = Vec::new();
        let paths = expand_watch_paths(requested, &mut links, &mut incomplete, &mut fresh_stamps);
        assert!(links.contains(&ancestor));
        assert!(paths.contains(&destination.join("first")));
        assert!(paths.contains(&destination.join("second")));
        assert!(
            !fresh_stamps.changed(),
            "an independent invocation must accept the stable replacement"
        );
        assert!(fresh_stamps.0.is_empty(), "stable passes must not loop");
        println!("WATCH_PREFIX_REPLACEMENT_RACE exercised=true kind={fixture_kind}");
    }
}
