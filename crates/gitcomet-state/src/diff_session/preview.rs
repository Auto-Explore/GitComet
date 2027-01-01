//! Image selection shared by the main diff, hosted sessions and read-only snapshots.

use gitcomet_core::domain::{DiffTarget, FileDiffImage};
use gitcomet_core::services::{CancellationToken, GitRepository, Result};
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct DiffTargetPreviewFlags {
    pub wants_image: bool,
    pub is_svg: bool,
}

impl DiffTargetPreviewFlags {
    /// Whether the target has text to read: not an image, unless an SVG.
    pub(crate) fn reads_text(self) -> bool {
        !self.wants_image || self.is_svg
    }
}

fn path_preview_flags(path: &Path) -> DiffTargetPreviewFlags {
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
        return DiffTargetPreviewFlags::default();
    };

    match ext.as_bytes() {
        [a, b, c] => match (
            a.to_ascii_lowercase(),
            b.to_ascii_lowercase(),
            c.to_ascii_lowercase(),
        ) {
            (b's', b'v', b'g') => DiffTargetPreviewFlags {
                wants_image: true,
                is_svg: true,
            },
            (b'p', b'n', b'g')
            | (b'j', b'p', b'g')
            | (b'g', b'i', b'f')
            | (b'b', b'm', b'p')
            | (b'i', b'c', b'o')
            | (b't', b'i', b'f') => DiffTargetPreviewFlags {
                wants_image: true,
                is_svg: false,
            },
            _ => DiffTargetPreviewFlags::default(),
        },
        [a, b, c, d] => match (
            a.to_ascii_lowercase(),
            b.to_ascii_lowercase(),
            c.to_ascii_lowercase(),
            d.to_ascii_lowercase(),
        ) {
            (b'j', b'p', b'e', b'g') | (b'w', b'e', b'b', b'p') => DiffTargetPreviewFlags {
                wants_image: true,
                is_svg: false,
            },
            (b't', b'i', b'f', b'f') => DiffTargetPreviewFlags {
                wants_image: true,
                is_svg: false,
            },
            _ => DiffTargetPreviewFlags::default(),
        },
        _ => DiffTargetPreviewFlags::default(),
    }
}

/// Whether `target` is a file whose name does not say if it is an image: one
/// without an extension. Its bytes are loaded to look.
pub(crate) fn probes_image_content(target: &DiffTarget) -> bool {
    target
        .file_path()
        .is_some_and(|path| path.extension().is_none())
}

pub(crate) fn probed_image(
    result: &gitcomet_core::services::Result<Option<FileDiffImage>>,
) -> bool {
    matches!(result, Ok(Some(image)) if [image.old.as_deref(), image.new.as_deref()]
        .into_iter()
        .flatten()
        .any(has_image_signature))
}

/// Whether `bytes` start with the signature of an image the image view
/// decodes. Only signatures no text file starts with count, which leaves out
/// BMP's and ICO's two bytes.
fn has_image_signature(bytes: &[u8]) -> bool {
    const SIGNATURES: [&[u8]; 6] = [
        b"\x89PNG\r\n\x1a\n",
        b"\xff\xd8\xff",
        b"GIF87a",
        b"GIF89a",
        b"II*\0",
        b"MM\0*",
    ];
    SIGNATURES
        .iter()
        .any(|signature| bytes.starts_with(signature))
        || (bytes.get(..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))
}

pub(crate) fn diff_target_preview_flags(target: &DiffTarget) -> DiffTargetPreviewFlags {
    match target {
        DiffTarget::WorkingTree { path, .. } => path_preview_flags(path),
        DiffTarget::Commit { path, .. }
        | DiffTarget::CommitRange {
            path: Some(path), ..
        } => path_preview_flags(path),
        _ => DiffTargetPreviewFlags::default(),
    }
}

/// Read the image sides of a snapshot using the same rules as the diff stream.
/// A failed content probe leaves the text reader in charge.
pub fn load_snapshot_image(
    repo: &dyn GitRepository,
    target: &DiffTarget,
    cancellation: &CancellationToken,
) -> Result<Option<FileDiffImage>> {
    if diff_target_preview_flags(target).wants_image {
        return repo.diff_file_image(target, cancellation);
    }
    if probes_image_content(target) {
        let result = repo.diff_file_image(target, cancellation);
        if probed_image(&result) {
            return result;
        }
        cancellation.check_cancelled()?;
    }
    Ok(None)
}
