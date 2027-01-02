//! Exact native trash destinations. Failure never falls back to deletion.
use super::io::encoded_path;
#[cfg(any(target_os = "linux", all(test, unix)))]
use super::io::{canonical_path, invalid};
#[cfg(any(target_os = "linux", all(test, unix)))]
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub(super) struct Receipt {
    pub item: PathBuf,
    pub info: PathBuf,
}

/// The Trash of the distribution holding `source`, an item on a WSL share;
/// `None` for any other path. The Recycle Bin takes nothing from a network
/// path, and Linux file managers restore from the distribution's own Trash.
#[cfg(windows)]
pub(super) fn prepare_in_distribution(source: &Path) -> io::Result<Option<Receipt>> {
    let Some(location) = crate::wsl::wsl_location(source) else {
        return Ok(None);
    };
    // New directories are private, as the freedesktop Trash specification
    // asks. The date is the distribution's, like its own tools write.
    const SCRIPT: &str = r#"umask 077
d="${XDG_DATA_HOME:-$HOME/.local/share}/Trash"
mkdir -p "$d/files" "$d/info" && printf '%s\n' "$d" && date +%Y-%m-%dT%H:%M:%S"#;
    let output = crate::wsl::wsl_command(&location.distro, "/bin/sh")
        .args(["-c", SCRIPT])
        .output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines = text.lines();
    let root = lines
        .next()
        .filter(|_| output.status.success())
        .and_then(|root| crate::wsl::from_wsl_output(root, &location.distro))
        .map(PathBuf::from);
    let (Some(root), Some(date)) = (root, lines.next()) else {
        return Err(io::Error::other(format!(
            "No Trash directory is available in {}",
            location.distro
        )));
    };
    let mut unique = tempfile::Builder::new()
        .prefix("gitcomet-")
        .suffix(".trashinfo")
        .tempfile_in(root.join("info"))?;
    let item = root.join("files").join(unique.path().file_stem().unwrap());
    let info = unique.path().to_path_buf();
    writeln!(
        unique,
        "[Trash Info]\nPath={}\nDeletionDate={date}",
        encoded_path(Path::new(&location.linux_path)),
    )?;
    unique.as_file().sync_all()?;
    unique.keep().map_err(|e| e.error)?;
    Ok(Some(Receipt { item, info }))
}

#[cfg(target_os = "linux")]
pub(super) fn prepare(source: &Path) -> io::Result<Receipt> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
        .filter(|p| p.is_absolute())
        .ok_or_else(|| invalid("No native Trash directory is available"))?;
    prepare_in(source, &data.join("Trash"))
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
pub(super) fn prepare(_source: &Path) -> io::Result<Receipt> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Native Trash with restore receipts is not available on this platform",
    ))
}

#[cfg(any(target_os = "linux", all(test, unix)))]
pub(super) fn prepare_in(source: &Path, root: &Path) -> io::Result<Receipt> {
    for directory in [root.to_path_buf(), root.join("files"), root.join("info")] {
        crate::fs_utils::ensure_private_dir(&directory)?;
        let metadata = fs::symlink_metadata(&directory)?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(invalid("Trash directories must not be symbolic links"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if metadata.uid() != rustix::process::getuid().as_raw() || metadata.mode() & 0o077 != 0
            {
                return Err(invalid(
                    "Trash directories must belong to you and be private",
                ));
            }
        }
    }
    let files = canonical_path(&root.join("files"))?;
    let info = canonical_path(&root.join("info"))?;
    let mut unique = tempfile::Builder::new()
        .prefix("gitcomet-")
        .suffix(".trashinfo")
        .tempfile_in(info)?;
    // tempfile reserves the info name atomically; the corresponding item name
    // is committed with a no-replace rename by the service.
    let item = files.join(unique.path().file_stem().unwrap());
    let info = unique.path().to_path_buf();
    writeln!(
        unique,
        "[Trash Info]\nPath={}\nDeletionDate={}",
        encoded_path(source),
        jiff::ZonedDateTime::now().strftime("%Y-%m-%dT%H:%M:%S")
    )?;
    unique.as_file().sync_all()?;
    unique.keep().map_err(|e| e.error)?;
    Ok(Receipt { item, info })
}
