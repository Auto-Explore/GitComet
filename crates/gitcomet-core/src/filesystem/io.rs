use super::Cancellation;
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

pub(super) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

/// Resolve parents but preserve the final directory entry (including a link).
pub fn absolute_identity(path: &Path) -> io::Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    let name = absolute
        .file_name()
        .ok_or_else(|| invalid("A filesystem root is not a file"))?;
    validate_name(name)?;
    Ok(canonical_path(absolute.parent().ok_or_else(|| invalid("Missing parent"))?)?.join(name))
}

pub(super) struct ResolvedSavePath {
    pub path: PathBuf,
    missing_parents_root: Option<PathBuf>,
}

pub(super) fn resolve_save_worktree(root: &Path, recreate: bool) -> io::Result<PathBuf> {
    match canonical_path(root) {
        Ok(root) => return Ok(root),
        Err(error) if recreate && error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let root = resolve_save_path(root, true)?.path;
    match fs::symlink_metadata(&root) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(root),
        Err(error) => Err(error),
        Ok(_) => Err(invalid("A save parent is not a regular directory")),
    }
}

pub(super) fn resolve_save_path(path: &Path, recreate: bool) -> io::Result<ResolvedSavePath> {
    match absolute_identity(path) {
        Ok(path) => {
            return Ok(ResolvedSavePath {
                path,
                missing_parents_root: None,
            });
        }
        Err(error) if recreate && error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let absolute = std::path::absolute(path)?;
    let mut ancestor = absolute.parent().ok_or_else(|| invalid("Missing parent"))?;
    loop {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) if metadata.is_dir() => break,
            Ok(_) => return Err(invalid("A save parent is not a regular directory")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                ancestor = ancestor.parent().ok_or(error)?;
            }
            Err(error) => return Err(error),
        }
    }
    let relative = crate::path_utils::validated_repo_relative_path(
        absolute
            .strip_prefix(ancestor)
            .map_err(|e| invalid(e.to_string()))?,
    )?;
    for component in relative.components() {
        validate_name(component.as_os_str())?;
    }
    let root = canonical_path(ancestor)?;
    let target = root.join(&relative);
    protect(&target, false, &Cancellation::default())?;
    Ok(ResolvedSavePath {
        path: target,
        missing_parents_root: Some(root),
    })
}

pub(super) fn save_identity(path: &Path, recreate: bool) -> io::Result<PathBuf> {
    let resolved = resolve_save_path(path, recreate)?;
    let Some(root) = resolved.missing_parents_root else {
        return Ok(resolved.path);
    };
    let relative = resolved
        .path
        .strip_prefix(&root)
        .map_err(|error| invalid(error.to_string()))?;
    let mut parent = PathBuf::new();
    for component in relative.parent().unwrap().components() {
        parent.push(component.as_os_str());
        let directory = crate::path_utils::symlink_free_write_target(&root, &parent)?;
        match fs::create_dir(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        if !fs::symlink_metadata(directory)?.is_dir() {
            return Err(invalid("A save parent is not a regular directory"));
        }
    }
    crate::path_utils::symlink_free_write_target(&root, relative)
}

/// Use the same Windows drive/UNC spelling as repository workdirs.
pub(super) fn canonical_path(path: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(path).map(crate::path_utils::strip_windows_verbatim_prefix)
}

pub fn validate_name(name: &OsStr) -> io::Result<()> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.as_encoded_bytes().contains(&0)
        || Path::new(name)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        || Path::new(name).components().count() != 1
    {
        return Err(invalid(
            "Enter one native file name, without a path separator",
        ));
    }
    #[cfg(windows)]
    {
        let text = name.to_string_lossy();
        let stem = text
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        if text.ends_with([' ', '.'])
            || text.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c))
            || ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && matches!(stem.as_bytes()[3], b'1'..=b'9'))
        {
            return Err(invalid("This name is reserved by Windows"));
        }
    }
    Ok(())
}

pub(super) fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

pub(super) fn check_cancel(cancellation: &Cancellation) -> io::Result<()> {
    if cancellation.is_cancelled() {
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Operation cancelled",
        ))
    } else {
        Ok(())
    }
}

/// Used before execution and again before reversing each step. Includes bytes,
/// link targets, native names and permission bits; timestamps alone are not a
/// sufficient test for an externally replaced or edited file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiskVersion {
    digest: [u8; 32],
    identity: (u64, u64),
}

impl DiskVersion {
    pub fn from_loaded_bytes(path: &Path, bytes: &[u8]) -> io::Result<Self> {
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_file() {
            return Err(invalid("Only regular files can be edited"));
        }
        let mut hasher = Sha256::new();
        hash_permissions(&metadata, &mut hasher);
        hasher.update(b"file");
        hash_bytes(&mut hasher, bytes);
        Ok(Self {
            digest: hasher.finalize().into(),
            identity: entry_identity(path)?,
        })
    }

    pub fn same_contents(&self, other: &Self) -> bool {
        self.digest == other.digest
    }
    pub fn read(path: &Path) -> io::Result<Self> {
        Self::read_cancellable(path, &Cancellation::default())
    }

    /// Capture an editor baseline without traversing directories or hashing
    /// oversized files. The limit also applies if the file grows during hashing.
    pub fn read_file(path: &Path, max_bytes: u64) -> io::Result<Self> {
        Self::read_version(path, &Cancellation::default(), Some(max_bytes))
    }

    /// Read an editor buffer and its save baseline from the same open file.
    pub fn read_open_file(file: File, max_bytes: u64) -> io::Result<(Self, fs::Metadata, Vec<u8>)> {
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(invalid("Only regular files can be edited"));
        }
        let too_large = || {
            io::Error::new(
                io::ErrorKind::FileTooLarge,
                "File exceeds the editor size limit",
            )
        };
        if metadata.len() > max_bytes {
            return Err(too_large());
        }
        let mut bytes = Vec::new();
        (&file)
            .take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > max_bytes {
            return Err(too_large());
        }
        if bytes.len() as u64 != metadata.len() {
            return Err(io::Error::other(
                "File changed while reading. Open it again.",
            ));
        }
        let mut hasher = Sha256::new();
        hash_permissions(&metadata, &mut hasher);
        hash_file_header(&mut hasher, &metadata);
        hasher.update(&bytes);
        #[cfg(unix)]
        let identity = {
            use std::os::unix::fs::MetadataExt;
            (metadata.dev(), metadata.ino())
        };
        #[cfg(windows)]
        let identity = gitcomet_filesystem_native::open_file_identity(&file)?;
        #[cfg(not(any(unix, windows)))]
        let identity = Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Filesystem identity is not available on this platform",
        ))?;
        Ok((
            Self {
                digest: hasher.finalize().into(),
                identity,
            },
            metadata,
            bytes,
        ))
    }

    pub(super) fn read_cancellable(path: &Path, cancellation: &Cancellation) -> io::Result<Self> {
        Self::read_version(path, cancellation, None)
    }

    fn read_version(
        path: &Path,
        cancellation: &Cancellation,
        max_bytes: Option<u64>,
    ) -> io::Result<Self> {
        let mut hasher = Sha256::new();
        hash_entry(path, &mut hasher, cancellation, max_bytes)?;
        Ok(Self {
            digest: hasher.finalize().into(),
            identity: entry_identity(path)?,
        })
    }

    /// Takes a token: a mismatch check walks the whole tree, so on a large
    /// directory this is one of the longest things an operation does.
    pub(super) fn matches(&self, path: &Path, cancellation: &Cancellation) -> io::Result<()> {
        if Self::read_cancellable(path, cancellation)? == *self {
            Ok(())
        } else {
            Err(invalid(format!(
                "The original changed on disk. Its contents were preserved.\n\n{}",
                path.display()
            )))
        }
    }
}

pub(super) fn entry_identity(path: &Path) -> io::Result<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = fs::symlink_metadata(path)?;
        Ok((metadata.dev(), metadata.ino()))
    }
    #[cfg(windows)]
    {
        gitcomet_filesystem_native::file_identity(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Filesystem identity is not available on this platform",
        ))
    }
}

/// A source may change between inspecting its directory entry and opening it.
/// Refuse a replacement link or special file instead of following or blocking
/// on it. Mutations separately validate the source identity before removal.
pub fn open_regular_file(path: &Path) -> io::Result<File> {
    open_regular(path, false)
}

pub fn open_regular_read_source(path: &Path) -> io::Result<File> {
    open_regular(path, true)
}

fn open_regular(path: &Path, follow_links: bool) -> io::Result<File> {
    #[cfg(unix)]
    let file = {
        use rustix::fs::{Mode, OFlags};
        let mut flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOCTTY;
        if !follow_links {
            flags |= OFlags::NOFOLLOW;
        }
        File::from(rustix::fs::open(path, flags, Mode::empty())?)
    };
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::OpenOptionsExt;
        let mut options = OpenOptions::new();
        if !follow_links {
            options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
        }
        options.read(true).open(path)?
    };
    #[cfg(not(any(unix, windows)))]
    let file = {
        if !follow_links && fs::symlink_metadata(path)?.is_symlink() {
            return Err(invalid("The source changed into a link"));
        }
        File::open(path)?
    };
    if !file.metadata()?.is_file() {
        return Err(invalid("The source changed into a link or special file"));
    }
    Ok(file)
}

pub fn read_worktree_file_if_present(root: &Path, path: &Path) -> io::Result<Option<Vec<u8>>> {
    let relative = crate::path_utils::validated_repo_relative_path(path)?;
    let target = crate::path_utils::symlink_free_write_target(root, &relative)?;
    let mut file = match open_regular_file(&target) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

fn hash_permissions(_metadata: &fs::Metadata, _hasher: &mut Sha256) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        _hasher.update(_metadata.permissions().mode().to_le_bytes());
    }
}

fn hash_entry(
    path: &Path,
    hasher: &mut Sha256,
    cancellation: &Cancellation,
    max_bytes: Option<u64>,
) -> io::Result<()> {
    check_cancel(cancellation)?;
    let m = fs::symlink_metadata(path)?;
    if let Some(limit) = max_bytes {
        if !m.is_file() {
            return Err(invalid("Only regular files can be edited"));
        }
        if m.len() > limit {
            return Err(invalid(format!("File exceeds the {limit} byte size limit")));
        }
    }
    hash_permissions(&m, hasher);
    if m.file_type().is_symlink() {
        hasher.update(b"link");
        hash_bytes(hasher, fs::read_link(path)?.as_os_str().as_encoded_bytes());
    } else if m.is_file() {
        hash_file_header(hasher, &m);
        let mut file = open_regular_file(path)?;
        let mut buffer = [0u8; 64 * 1024];
        let mut bytes_read = 0u64;
        loop {
            check_cancel(cancellation)?;
            let len = file.read(&mut buffer)?;
            if len == 0 {
                break;
            }
            bytes_read = bytes_read.saturating_add(len as u64);
            if max_bytes.is_some_and(|limit| bytes_read > limit) {
                return Err(invalid("File grew beyond the size limit while reading"));
            }
            #[cfg(test)]
            {
                CONTENT_BYTES_HASHED.with(|counted| counted.set(counted.get() + len as u64));
                CANCEL_DURING_HASH.with_borrow_mut(|pending| {
                    if pending.as_ref().is_some_and(|(target, _)| target == path) {
                        pending.take().unwrap().1.cancel();
                    }
                });
            }
            hasher.update(&buffer[..len]);
        }
    } else if m.is_dir() {
        hasher.update(b"directory");
        for entry in children(path)? {
            hash_bytes(
                hasher,
                entry.file_name().unwrap_or_default().as_encoded_bytes(),
            );
            hash_entry(&entry, hasher, cancellation, None)?;
        }
        hasher.update(b"end-directory");
    } else {
        return Err(invalid(
            "Only regular files, directories and symbolic links are supported",
        ));
    }
    Ok(())
}

fn hash_file_header(hasher: &mut Sha256, metadata: &fs::Metadata) {
    hasher.update(b"file");
    hasher.update(metadata.len().to_le_bytes());
}

fn hash_bytes(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

pub(super) fn children(path: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = fs::read_dir(path)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.sort();
    Ok(paths)
}

// Thread-local: execute hashes on its caller's thread, so parallel tests cannot
// affect these counters or cancellation points.
#[cfg(test)]
thread_local! {
    pub(super) static CONTENT_BYTES_HASHED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    // Cancel after one content chunk without relying on timing or huge files.
    pub(super) static CANCEL_DURING_HASH: std::cell::RefCell<Option<(PathBuf, Cancellation)>> = const { std::cell::RefCell::new(None) };
}

pub(super) fn protect(path: &Path, recursive: bool, cancellation: &Cancellation) -> io::Result<()> {
    check_cancel(cancellation)?;
    if path
        .components()
        .any(|c| crate::path_utils::is_git_metadata_component(c.as_os_str()))
        || path.parent().is_none()
    {
        return Err(invalid("Git metadata and filesystem roots are protected"));
    }
    protect_contents(path, recursive, cancellation)
}

/// Validate an entry under service-owned recovery storage, which may itself
/// live inside Git metadata. Names and repositories within the entry remain
/// protected just as they are at the original source.
pub(super) fn protect_contents(
    path: &Path,
    recursive: bool,
    cancellation: &Cancellation,
) -> io::Result<()> {
    check_cancel(cancellation)?;
    if path
        .file_name()
        .is_none_or(crate::path_utils::is_git_metadata_component)
    {
        return Err(invalid("Git metadata and filesystem roots are protected"));
    }
    let metadata = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if metadata.is_dir() {
        // Includes linked worktrees and submodules, whose .git is a file.
        if exists(&path.join(".git"))?
            || (exists(&path.join("HEAD"))?
                && exists(&path.join("objects"))?
                && exists(&path.join("refs"))?)
        {
            return Err(invalid(
                "Repository roots, submodules and nested repositories are protected",
            ));
        }
        if recursive {
            for child in children(path)? {
                protect_contents(&child, true, cancellation)?;
            }
        }
    }
    Ok(())
}

pub(super) fn copy_tree(
    source: &Path,
    destination: &Path,
    cancellation: &Cancellation,
) -> io::Result<()> {
    check_cancel(cancellation)?;
    let metadata = fs::symlink_metadata(source)?;
    if metadata.file_type().is_symlink() {
        let target = fs::read_link(source)?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, destination)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::{FileTypeExt, symlink_dir, symlink_file};
            if metadata.file_type().is_symlink_dir() {
                symlink_dir(target, destination)?;
            } else {
                symlink_file(target, destination)?;
            }
        }
        #[cfg(not(any(unix, windows)))]
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Symbolic links are not supported on this platform",
        ));
    } else if metadata.is_dir() {
        fs::create_dir(destination)?;
        for child in children(source)? {
            copy_tree(
                &child,
                &destination.join(child.file_name().unwrap()),
                cancellation,
            )?;
        }
        fs::set_permissions(destination, metadata.permissions())?;
        fs::set_times(destination, source_times(&metadata)?)?;
    } else if metadata.is_file() {
        let mut input = open_regular_file(source)?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)?;
        let mut buffer = [0; 64 * 1024];
        loop {
            check_cancel(cancellation)?;
            let len = input.read(&mut buffer)?;
            if len == 0 {
                break;
            }
            output.write_all(&buffer[..len])?;
        }
        output.set_permissions(metadata.permissions())?;
        output.set_times(source_times(&metadata)?)?;
        output.sync_all()?;
    } else {
        return Err(invalid("Special filesystem items cannot be transferred"));
    }
    Ok(())
}

/// The access and modification times a copy keeps from its source.
fn source_times(metadata: &fs::Metadata) -> io::Result<fs::FileTimes> {
    Ok(fs::FileTimes::new()
        .set_accessed(metadata.accessed()?)
        .set_modified(metadata.modified()?))
}

/// Never replace a directory entry created by another process after validation.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn rename_exclusive(source: &Path, destination: &Path) -> io::Result<()> {
    rename_exclusive_with(source, destination, |source, destination| {
        rustix::fs::renameat_with(
            rustix::fs::CWD,
            source,
            rustix::fs::CWD,
            destination,
            rustix::fs::RenameFlags::NOREPLACE,
        )
    })
}

/// Where the no-replace flag is rejected (NFS, 9p, some FUSE and macOS
/// mounts), a file moves by link and unlink and anything else by a rename
/// after checking the destination is free. Windows of one syscall remain: an
/// entry renamed over the source between link and unlink, or one created at
/// the destination before a fallback rename.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn rename_exclusive_with(
    source: &Path,
    destination: &Path,
    rename_no_replace: impl FnOnce(&Path, &Path) -> rustix::io::Result<()>,
) -> io::Result<()> {
    use rustix::io::Errno;
    let unsupported = |errno: Option<i32>| {
        [Errno::INVAL, Errno::NOTSUP, Errno::NOSYS, Errno::PERM]
            .into_iter()
            .any(|unsupported| Some(unsupported.raw_os_error()) == errno)
    };
    match rename_no_replace(source, destination) {
        Err(Errno::INVAL | Errno::NOTSUP | Errno::NOSYS) => {}
        result => return result.map_err(Into::into),
    }
    if !fs::symlink_metadata(source)?.is_dir() {
        match fs::hard_link(source, destination) {
            Ok(()) => {
                return match fs::remove_file(source) {
                    Err(error) if error.kind() != io::ErrorKind::NotFound => {
                        let _ = fs::remove_file(destination);
                        Err(error)
                    }
                    // A source already gone leaves the destination as the
                    // only name: keep it.
                    _ => Ok(()),
                };
            }
            Err(error) if unsupported(error.raw_os_error()) => {}
            Err(error) => return Err(error),
        }
    }
    if exists(destination)? {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Destination exists",
        ));
    }
    fs::rename(source, destination)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(super) fn rename_exclusive(source: &Path, destination: &Path) -> io::Result<()> {
    if exists(destination)? {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Destination exists",
        ));
    }
    // Windows MoveFileExW requires REPLACE_EXISTING to replace a file; std's
    // rename enables that flag. Refuse unsupported platforms until a native
    // no-replace implementation is installed instead of risking a lost file.
    let _ = source;
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Exclusive rename is unavailable on this platform",
    ))
}

pub(super) fn remove_tree(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

pub(super) fn copy_name(path: &Path) -> io::Result<PathBuf> {
    let directory = fs::symlink_metadata(path).is_ok_and(|m| m.is_dir());
    let stem = if directory {
        path.file_name()
    } else {
        path.file_stem()
    }
    .ok_or_else(|| invalid("Missing file name"))?;
    for n in 1..=100_000 {
        let mut name = stem.to_os_string();
        name.push(if n == 1 {
            " copy".to_string()
        } else {
            format!(" copy {n}")
        });
        if !directory && let Some(extension) = path.extension() {
            name.push(".");
            name.push(extension);
        }
        let candidate = path.with_file_name(name);
        if !exists(&candidate)? {
            return Ok(candidate);
        }
    }
    Err(invalid("No available copy name"))
}

pub(super) fn encoded_path(path: &Path) -> String {
    let mut encoded = String::new();
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let bytes = path.as_os_str().as_encoded_bytes().to_vec();
    for b in bytes {
        use std::fmt::Write;
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            encoded.push(b as char);
        } else {
            let _ = write!(encoded, "%{b:02X}");
        }
    }
    encoded
}

#[cfg(windows)]
pub(super) fn rename_exclusive(source: &Path, destination: &Path) -> io::Result<()> {
    gitcomet_filesystem_native::rename_exclusive(source, destination)
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn regular_source_opener_rejects_fifo_and_link_before_reading() {
    use rustix::fs::{CWD, Mode, mkfifoat};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source");
    mkfifoat(CWD, &path, Mode::RUSR | Mode::WUSR).unwrap();
    assert!(open_regular_file(&path).is_err());
    assert!(open_regular_read_source(&path).is_err());
    let link = dir.path().join("link");
    let file = dir.path().join("file");
    fs::write(&file, b"test").unwrap();
    std::os::unix::fs::symlink(&file, &link).unwrap();
    assert!(open_regular_file(&link).is_err());
    assert_eq!(
        std::io::read_to_string(open_regular_read_source(&link).unwrap()).unwrap(),
        "test"
    );
    let linked_fifo = dir.path().join("linked-fifo");
    std::os::unix::fs::symlink(&path, &linked_fifo).unwrap();
    assert!(open_regular_read_source(&linked_fifo).is_err());
    assert_eq!(
        std::io::read_to_string(open_regular_file(&file).unwrap()).unwrap(),
        "test"
    );
}
