//! Focused-mergetool mode: exit codes, conflict load strategy, and saving
//! the resolved output.

use super::*;
use crate::view::conflict_resolver::ConflictSegment;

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

pub(in crate::view::panes::diff) fn focused_mergetool_save_exit_code(
    total_conflicts: usize,
    resolved_conflicts: usize,
) -> i32 {
    if total_conflicts == 0 || total_conflicts == resolved_conflicts {
        FOCUSED_MERGETOOL_EXIT_SUCCESS
    } else {
        FOCUSED_MERGETOOL_EXIT_CANCELED
    }
}

pub(in crate::view::panes::diff) fn conflict_strategy_needs_full_side_payloads(
    strategy: Option<gitcomet_core::conflict_session::ConflictResolverStrategy>,
) -> bool {
    matches!(
        strategy,
        Some(
            gitcomet_core::conflict_session::ConflictResolverStrategy::BinarySidePick
                | gitcomet_core::conflict_session::ConflictResolverStrategy::TwoWayKeepDelete
                | gitcomet_core::conflict_session::ConflictResolverStrategy::DecisionOnly
        )
    )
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
    // Git inside the distribution for a WSL repository: Windows Git would
    // refuse its owner, or apply Windows line endings to a Linux checkout.
    let git = |args: &[&std::ffi::OsStr]| {
        gitcomet_core::wsl::git_command_in(workdir, args).map_err(std::io::Error::other)
    };
    let mut hash = git(&[
        "hash-object".as_ref(),
        "--no-filters".as_ref(),
        "--stdin".as_ref(),
    ])?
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
    let output = git(&[
        "--no-replace-objects".as_ref(),
        "cat-file".as_ref(),
        "--filters".as_ref(),
        &filter_path,
        oid.as_ref(),
    ])?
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view::panes::diff) struct FocusedMergetoolSavePayload {
    pub(in crate::view::panes::diff) output: String,
    pub(in crate::view::panes::diff) total_conflicts: usize,
    pub(in crate::view::panes::diff) resolved_conflicts: usize,
}

pub(in crate::view::panes::diff) fn build_focused_mergetool_save_payload(
    marker_segments: &[ConflictSegment],
    block_region_indices: &[usize],
    block_map: &conflict_resolver::ResolvedOutputBlockMap,
    materialized_output_text: Option<&str>,
    labels: gitcomet_core::conflict_output::ConflictMarkerLabels<'_>,
) -> FocusedMergetoolSavePayload {
    use gitcomet_core::conflict_output::{GenerateResolvedTextOptions, UnresolvedConflictMode};

    let render_preserve_markers = |segments: &[ConflictSegment]| {
        conflict_resolver::generate_resolved_text_with_options(
            segments,
            GenerateResolvedTextOptions {
                unresolved_mode: UnresolvedConflictMode::PreserveMarkers,
                labels: Some(labels),
            },
        )
    };

    if let Some(output_text) = materialized_output_text {
        if let Some(updates) = conflict_resolver::derive_region_resolution_updates_from_output(
            marker_segments,
            block_region_indices,
            block_map,
            output_text,
        ) {
            let mut save_segments = marker_segments.to_vec();
            let ordered_resolutions: Vec<_> = updates
                .into_iter()
                .map(|(_, resolution)| resolution)
                .collect();
            conflict_resolver::apply_ordered_region_resolutions(
                &mut save_segments,
                &ordered_resolutions,
            );
            let mut output = output_text.to_string();
            let blocks: Vec<_> = marker_segments
                .iter()
                .filter_map(|segment| match segment {
                    ConflictSegment::Block(block) => Some(block),
                    ConflictSegment::Text(_) => None,
                })
                .collect();
            for ((block, range), resolution) in blocks
                .into_iter()
                .zip(block_map.ranges())
                .zip(&ordered_resolutions)
                .rev()
            {
                if matches!(
                    resolution,
                    gitcomet_core::conflict_session::ConflictRegionResolution::Unresolved
                ) {
                    let marker_text =
                        render_preserve_markers(&[ConflictSegment::Block(block.clone())]);
                    output.replace_range(range.clone(), &marker_text);
                }
            }
            return FocusedMergetoolSavePayload {
                output,
                total_conflicts: conflict_resolver::conflict_count(&save_segments),
                resolved_conflicts: conflict_resolver::resolved_conflict_count(&save_segments),
            };
        }

        let total_conflicts = conflict_resolver::conflict_count(marker_segments);
        return FocusedMergetoolSavePayload {
            output: output_text.to_string(),
            total_conflicts,
            resolved_conflicts: if conflict_resolver::text_contains_conflict_markers(output_text) {
                0
            } else {
                total_conflicts
            },
        };
    }

    FocusedMergetoolSavePayload {
        output: render_preserve_markers(marker_segments),
        total_conflicts: conflict_resolver::conflict_count(marker_segments),
        resolved_conflicts: conflict_resolver::resolved_conflict_count(marker_segments),
    }
}
