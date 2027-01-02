use crate::cli::{MergetoolConfig, exit_code};
use gitcomet_core::filesystem::{DiskVersion, Filesystem};
use gitcomet_core::text_format::{
    SideKind, TextAttributes, TextEncoding, TextFormat, decode_bytes,
};
use gitcomet_core::{
    conflict_labels::{BaseLabelScenario, format_base_label},
    conflict_session::try_autosolve_merge_plan,
    merge::{
        MergeError, MergeLabels, MergeOptions, build_merge_plan_bytes_with_optional_base,
        render_merge_plan,
    },
};
use std::{fs, path::Path};

/// Result of running the dedicated mergetool mode.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergetoolRunResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

/// Execute mergetool mode using the built-in 3-way merge algorithm.
///
/// Reads base, local, and remote files, performs a 3-way merge, and writes
/// the result to the merged output path. Returns SUCCESS (0) on clean merge,
/// CANCELED (1) if conflicts remain in the output.
///
/// When invoked by `git mergetool`, the contract is:
/// - Exit 0: merge succeeded, MERGED file contains resolved content
/// - Exit 1: merge has unresolved conflicts (MERGED contains markers)
/// - Exit ≥2: operational error (bad input, I/O failure, etc.)
pub fn run_mergetool(config: &MergetoolConfig) -> Result<MergetoolRunResult, String> {
    run_mergetool_with_filesystem(config, &mut Filesystem::default())
}

fn run_mergetool_with_filesystem(
    config: &MergetoolConfig,
    filesystem: &mut Filesystem,
) -> Result<MergetoolRunResult, String> {
    let path = &config.merged;
    let expected = merged_file_on_disk(path)?;
    let (bytes, result) = merge_output(config)?;
    filesystem
        .save_merge(path, &bytes, expected.as_ref())
        .map_err(|error| write_error(path, &error))?;
    Ok(result)
}

/// Merge `file` of `worktree` without a window, as `--gui --auto` asks for. A
/// merge that leaves conflicts is not written, since the window opens for it.
/// Any other is written as the window writes its files, so never outside of the
/// worktree.
#[cfg(any(test, feature = "ui-gpui-runtime"))]
pub(crate) fn merge_without_window(
    config: &MergetoolConfig,
    worktree: &Path,
    file: &Path,
) -> Result<MergetoolRunResult, String> {
    let path = worktree.join(file);
    let expected = merged_file_on_disk(&path)?;
    let (bytes, result) = merge_output(config)?;
    if result.exit_code == exit_code::SUCCESS {
        Filesystem::default()
            .save_merge_in(worktree, &path, &bytes, expected.as_ref())
            .map_err(|error| write_error(&path, &error))?;
    }
    Ok(result)
}

/// The merged file as it is before the merge, if there is one.
fn merged_file_on_disk(path: &Path) -> Result<Option<DiskVersion>, String> {
    crate::cli::validate_existing_merged_output_path(path)?;
    match DiskVersion::read_file(path, u64::MAX) {
        Ok(version) => Ok(Some(version)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(write_error(path, &error)),
    }
}

fn write_error(path: &Path, error: &std::io::Error) -> String {
    format!(
        "Failed to write merged output to {}: {error}",
        path.display()
    )
}

fn merge_output(config: &MergetoolConfig) -> Result<(Vec<u8>, MergetoolRunResult), String> {
    let local_bytes = fs::read(&config.local)
        .map_err(|e| format!("Failed to read local file {}: {e}", config.local.display()))?;
    let remote_bytes = fs::read(&config.remote).map_err(|e| {
        format!(
            "Failed to read remote file {}: {e}",
            config.remote.display()
        )
    })?;

    let base_bytes = config
        .base
        .as_ref()
        .map(|base_path| {
            fs::read(base_path)
                .map_err(|e| format!("Failed to read base file {}: {e}", base_path.display()))
        })
        .transpose()?;

    // Text in another encoding merges as UTF-8 and is written back as it was.
    // Keep the original bytes for fallback if any decoded side is binary.
    let decoded = decode_merge_inputs(base_bytes.as_deref(), &local_bytes, &remote_bytes);
    let (merge_base, merge_local, merge_remote, output_format) = match &decoded {
        Some((base, local, remote, format)) => (
            base.as_deref().map(str::as_bytes),
            local.as_bytes(),
            remote.as_bytes(),
            Some(*format),
        ),
        None => (
            base_bytes.as_deref(),
            local_bytes.as_slice(),
            remote_bytes.as_slice(),
            None,
        ),
    };
    // Build merge options from config labels and algorithm preferences.
    let options = MergeOptions {
        style: config.conflict_style,
        diff_algorithm: config.diff_algorithm,
        marker_size: config.marker_size,
        labels: derive_effective_labels(config),
        ..MergeOptions::default()
    };

    // Run the 3-way merge algorithm with byte-level binary detection.
    let plan = match build_merge_plan_bytes_with_optional_base(
        merge_base,
        merge_local,
        merge_remote,
        &options,
    ) {
        Ok(result) => result,
        Err(MergeError::BinaryContent) => {
            return Ok(binary_merge(
                config,
                base_bytes.as_deref(),
                local_bytes,
                remote_bytes,
            ));
        }
    };
    let name = path_label(&config.merged);
    let (text, exit, message) = if config.auto
        && !plan.unresolved_block_indices().is_empty()
        && let Some(clean) = try_autosolve_merge_plan(&plan, &options)
    {
        (clean, exit_code::SUCCESS, format!("Auto-resolved {name}\n"))
    } else {
        let result = render_merge_plan(&plan, &options);
        if result.is_clean() {
            (
                result.output,
                exit_code::SUCCESS,
                format!("Auto-merged {name}\n"),
            )
        } else {
            let count = result.conflict_count;
            (
                result.output,
                exit_code::CANCELED,
                format!(
                    "Auto-merging {name}\nCONFLICT (content): Merge conflict in {name}\n\
                 Automatic merge failed; {count} conflict(s) remain.\n",
                ),
            )
        }
    };
    let bytes = if let Some(format) = output_format {
        match gitcomet_core::text_format::encode(&text, format) {
            Ok(bytes) => bytes.into_owned(),
            Err(error) => {
                return Ok((
                    local_bytes,
                    report(
                        exit_code::CANCELED,
                        format!(
                            "CONFLICT (encoding): {name} — keeping local version.\nFailed to write merged output: {error}\n"
                        ),
                    ),
                ));
            }
        }
    } else {
        text.into_bytes()
    };
    Ok((bytes, report(exit, message)))
}

fn report(exit_code: i32, stderr: String) -> MergetoolRunResult {
    MergetoolRunResult {
        stdout: String::new(),
        stderr,
        exit_code,
    }
}

/// The inputs decoded to UTF-8, and the format to write the result in, when
/// they are text that is not all UTF-8. The local side (the file as it was)
/// decides the encoding; `None` leaves the bytes to the byte-level merge, which
/// treats anything undecodable as binary.
fn decode_merge_inputs(
    base: Option<&[u8]>,
    local: &[u8],
    remote: &[u8],
) -> Option<(Option<String>, String, String, TextFormat)> {
    let sides = || base.into_iter().chain([local, remote]);
    if sides().all(|bytes| std::str::from_utf8(bytes).is_ok()) {
        return None;
    }
    let attributes = TextAttributes::default();
    let decoded_local = decode_bytes(local, SideKind::Worktree, &attributes, None);
    if !decoded_local.format.is_writable() {
        return None;
    }
    let output_format = decoded_local.format.format;
    let decode_side = |bytes: &[u8]| -> Option<String> {
        // Each input can announce its own encoding. Only BOM-less sides
        // inherit LOCAL's encoding; the shared decoder also rejects UTF-32.
        let encoding =
            TextEncoding::for_bom(bytes).map_or(output_format.encoding, |(encoding, _)| encoding);
        let decoded = decode_bytes(bytes, SideKind::Worktree, &attributes, Some(encoding));
        decoded
            .format
            .is_writable()
            .then(|| decoded.text.into_owned())
    };
    Some((
        match base {
            Some(base) => Some(decode_side(base)?),
            None => None,
        },
        decoded_local.text.into_owned(),
        decode_side(remote)?,
        output_format,
    ))
}

/// The merge panes' labels: given ones, else the file names, with Git's
/// "empty tree" for a missing base.
pub(crate) struct MergetoolLabels {
    pub(crate) local: String,
    pub(crate) base: String,
    pub(crate) remote: String,
}

pub(crate) fn mergetool_labels(config: &MergetoolConfig) -> MergetoolLabels {
    let local = config
        .label_local
        .clone()
        .unwrap_or_else(|| path_label(&config.local));
    let remote = config
        .label_remote
        .clone()
        .unwrap_or_else(|| path_label(&config.remote));
    let base = match (&config.label_base, &config.base) {
        (Some(label), _) => label.clone(),
        (None, Some(base_path)) => path_label(base_path),
        (None, None) => format_base_label(&BaseLabelScenario::NoBase),
    };
    MergetoolLabels {
        local,
        base,
        remote,
    }
}

fn derive_effective_labels(config: &MergetoolConfig) -> MergeLabels {
    let labels = mergetool_labels(config);
    MergeLabels {
        ours: Some(labels.local),
        base: Some(labels.base),
        theirs: Some(labels.remote),
    }
}

/// The file name of `path` for labels and messages, or its debug form.
pub(crate) fn path_label(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str().map(ToOwned::to_owned))
        .unwrap_or_else(|| format!("{path:?}"))
}

/// Handle binary files with conservative 3-way heuristics:
/// - clean when both sides are identical
/// - clean when exactly one side changed from BASE (if BASE exists)
/// - conflict fallback when both sides changed differently
fn binary_merge(
    config: &MergetoolConfig,
    base: Option<&[u8]>,
    local: Vec<u8>,
    remote: Vec<u8>,
) -> (Vec<u8>, MergetoolRunResult) {
    let name = path_label(&config.merged);
    let (bytes, reason) = if local == remote {
        (local, "binary identical on both sides")
    } else if base == Some(&local) {
        (remote, "binary remote changed from base")
    } else if base == Some(&remote) {
        (local, "binary local changed from base")
    } else {
        return (
            local,
            report(
                exit_code::CANCELED,
                format!(
                    "warning: Cannot merge binary files: {name}\n\
             CONFLICT (binary): {name} — keeping local version.\n"
                ),
            ),
        );
    };
    (
        bytes,
        report(
            exit_code::SUCCESS,
            format!("Auto-merged {name} ({reason})\n"),
        ),
    )
}

#[cfg(test)]
mod tests;
