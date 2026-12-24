//! Focused-mergetool mode, and taking one side of a conflict as a file.

use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view::panes::diff) enum ClearDiffSelectionAction {
    ClearSelection,
    ExitFocusedMergetool,
}

pub(in crate::view::panes::diff) fn clear_diff_selection_action(
    view_mode: GitCometViewMode,
) -> ClearDiffSelectionAction {
    match view_mode {
        GitCometViewMode::Normal | GitCometViewMode::FocusedDiff => {
            ClearDiffSelectionAction::ClearSelection
        }
        GitCometViewMode::FocusedMergetool => ClearDiffSelectionAction::ExitFocusedMergetool,
    }
}

/// The selected blob of `path` as Git's checkout writes it: the stage's
/// blob through the path's filters, line endings and working-tree encoding,
/// none of which the blob in the index has.
pub(in crate::view::panes::diff) fn checked_out_conflict_side(
    workdir: &std::path::Path,
    path: &std::path::Path,
    bytes: &[u8],
) -> std::io::Result<Vec<u8>> {
    use std::io::Write;
    use std::process::Stdio;

    let relative = gitcomet_core::path_utils::validated_repo_relative_path(path)?;
    let mut hash = gitcomet_core::process::git_command()
        .current_dir(workdir)
        .args(["hash-object", "--no-filters", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let written = hash.stdin.take().expect("piped stdin").write_all(bytes);
    let oid = git_stdout(hash.wait_with_output()?)?;
    written?;
    let oid = std::str::from_utf8(&oid)
        .map_err(std::io::Error::other)?
        .trim();
    if !matches!(oid.len(), 40 | 64) || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(std::io::Error::other("Git returned an invalid object ID."));
    }
    let mut filter_path = std::ffi::OsString::from("--path=");
    for (ix, component) in relative.components().enumerate() {
        if ix > 0 {
            filter_path.push("/");
        }
        filter_path.push(component.as_os_str());
    }
    let output = gitcomet_core::process::git_command()
        .current_dir(workdir)
        .args(["--no-replace-objects", "cat-file", "--filters"])
        .arg(filter_path)
        .arg(oid)
        .output()?;
    git_stdout(output)
}

fn git_stdout(output: std::process::Output) -> std::io::Result<Vec<u8>> {
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(std::io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
}
