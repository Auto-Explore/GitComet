use super::helpers::coalesce_edit_deltas;
use super::{
    ClearDiffSelectionAction, RenderableConflictFile, VersionedCachedDiffStyledText,
    clear_diff_selection_action, conflict_file_is_binary, historical_browse_content,
    pane_content_width_for_layout, renderable_conflict_file,
    versioned_cached_diff_styled_text_is_current,
    versioned_query_cached_diff_styled_text_is_current,
};
use crate::view::{ConflictResolverUiState, GitCometViewMode};
use gitcomet_core::domain::{CommitId, DiffTarget, FileSource, RepoSpec};
use gitcomet_core::filesystem::MergeOutput;
use gitcomet_state::model::{ConflictFile, Loadable, RepoId, RepoState};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[test]
fn clear_diff_selection_action_is_clear_for_normal_mode() {
    assert_eq!(
        clear_diff_selection_action(GitCometViewMode::Normal),
        ClearDiffSelectionAction::ClearSelection
    );
}

#[test]
fn clear_diff_selection_action_exits_focused_mergetool_mode() {
    assert_eq!(
        clear_diff_selection_action(GitCometViewMode::FocusedMergetool),
        ClearDiffSelectionAction::ExitFocusedMergetool
    );
}

fn apply_focused_mergetool_output(
    workdir: &Path,
    path: &Path,
    output: MergeOutput,
) -> std::io::Result<()> {
    use gitcomet_core::filesystem::{DiskVersion, Filesystem, ItemOutcome, Operation, Request};
    let worktree = gitcomet_core::path_utils::canonicalize_or_original(workdir.to_owned());
    let path = worktree.join(path);
    let expected = match std::fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() => Some(DiskVersion::read(&path)?),
        Ok(_) => None,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let request = Request::new(Operation::ResolveConflict {
        worktree,
        path,
        output,
        expected,
    });
    let result = Filesystem::default().execute_checked(request, |_| Ok(()), |_| {});
    match &result.items[0].outcome {
        ItemOutcome::Completed => Ok(()),
        ItemOutcome::Failed(error) => Err(std::io::Error::other(error.clone())),
        other => panic!("unexpected merge outcome {other:?}"),
    }
}

#[test]
fn focused_mergetool_output_writes_exact_binary_bytes_and_creates_parent() {
    let dir = tempfile::tempdir().expect("temp dir");
    let bytes = b"\0ours\xffresult";

    apply_focused_mergetool_output(
        dir.path(),
        Path::new("nested/result.bin"),
        MergeOutput::Write(bytes.as_slice().into()),
    )
    .expect("write focused mergetool output");

    assert_eq!(
        std::fs::read(dir.path().join("nested/result.bin")).expect("read output"),
        bytes
    );
}

#[test]
fn focused_mergetool_delete_accepts_existing_and_missing_outputs() {
    let dir = tempfile::tempdir().expect("temp dir");
    let output = dir.path().join("result.txt");
    std::fs::write(&output, "merged").expect("seed output");

    apply_focused_mergetool_output(dir.path(), Path::new("result.txt"), MergeOutput::Delete)
        .expect("delete focused mergetool output");
    assert!(!output.exists());

    apply_focused_mergetool_output(dir.path(), Path::new("result.txt"), MergeOutput::Delete)
        .expect("missing output is already deleted");
}

#[cfg(unix)]
#[test]
fn focused_mergetool_output_refuses_to_leave_the_worktree() {
    let dir = tempfile::tempdir().expect("temp dir");
    let outside = tempfile::tempdir().expect("outside dir");
    let victim = outside.path().join("victim");
    std::fs::write(&victim, "original").expect("seed victim");
    std::os::unix::fs::symlink(&victim, dir.path().join("conflict.txt")).expect("symlink");
    std::os::unix::fs::symlink(outside.path(), dir.path().join("docs")).expect("dir symlink");
    std::fs::write(outside.path().join("note.txt"), "keep").expect("seed note");

    apply_focused_mergetool_output(
        dir.path(),
        Path::new("conflict.txt"),
        MergeOutput::Write(b"merged".as_slice().into()),
    )
    .expect_err("a symlinked conflict path must be refused");
    assert_eq!(
        std::fs::read_to_string(&victim).expect("victim"),
        "original"
    );

    apply_focused_mergetool_output(dir.path(), Path::new("docs/note.txt"), MergeOutput::Delete)
        .expect_err("a symlinked parent must be refused");
    assert!(outside.path().join("note.txt").exists());
}

#[test]
fn focused_mergetool_output_reports_filesystem_failures() {
    let dir = tempfile::tempdir().expect("temp dir");

    std::fs::create_dir(dir.path().join("result")).expect("directory target");
    let err = apply_focused_mergetool_output(
        dir.path(),
        Path::new("result"),
        MergeOutput::Write(b"cannot replace a directory".as_slice().into()),
    )
    .expect_err("directory target must fail");

    assert_ne!(err.kind(), std::io::ErrorKind::NotFound);
}

fn repo_with_conflict_file(
    repo_id: RepoId,
    target_path: &Path,
    conflict_file: Loadable<Option<ConflictFile>>,
) -> RepoState {
    let mut repo = RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    );
    repo.conflict_state.conflict_file_path = Some(target_path.to_path_buf());
    repo.conflict_state.conflict_file = conflict_file;
    repo
}

fn repo_browsing_commit(sha: &str, content_preview: bool) -> RepoState {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    );
    repo.file_browser.source = FileSource::Commit(CommitId(sha.into()));
    repo.diff_state.content_preview = content_preview;
    repo
}

fn commit_content_target(sha: &str) -> DiffTarget {
    DiffTarget::commit(CommitId(sha.into()), PathBuf::from("src/main.rs"))
}

#[test]
fn historical_browse_content_matches_the_browsed_commit() {
    let repo = repo_browsing_commit("aaaa", true);
    assert!(historical_browse_content(
        &repo,
        repo.diff_state.content_preview,
        Some(&commit_content_target("aaaa"))
    ));
}

#[test]
fn historical_browse_content_ignores_another_commits_content() {
    let repo = repo_browsing_commit("aaaa", true);
    assert!(!historical_browse_content(
        &repo,
        repo.diff_state.content_preview,
        Some(&commit_content_target("bbbb"))
    ));
}

#[test]
fn historical_browse_content_ignores_plain_diffs_and_live_state() {
    // Content preview off: a patch diff of the browsed commit is not the
    // browsed file's content.
    let no_preview = repo_browsing_commit("aaaa", false);
    assert!(!historical_browse_content(
        &no_preview,
        no_preview.diff_state.content_preview,
        Some(&commit_content_target("aaaa"))
    ));

    let previewing = repo_browsing_commit("aaaa", true);
    assert!(!historical_browse_content(
        &previewing,
        previewing.diff_state.content_preview,
        None
    ));
    assert!(!historical_browse_content(
        &previewing,
        previewing.diff_state.content_preview,
        Some(&DiffTarget::working_tree(
            PathBuf::from("src/main.rs"),
            gitcomet_core::domain::DiffArea::Unstaged
        ))
    ));

    // No browse point at all.
    let mut live = repo_browsing_commit("aaaa", true);
    live.file_browser.source = FileSource::WorkingDirectory;
    assert!(!historical_browse_content(
        &live,
        live.diff_state.content_preview,
        Some(&commit_content_target("aaaa"))
    ));
}

fn text_conflict_file(path: &Path, current: &str) -> ConflictFile {
    ConflictFile {
        base: Some(Arc::<str>::from("base\n")),
        ours: Some(Arc::<str>::from("ours\n")),
        theirs: Some(Arc::<str>::from("theirs\n")),
        current: Some(Arc::<str>::from(current)),
        ..ConflictFile::empty(path.to_path_buf())
    }
}

fn binary_conflict_file(path: &Path) -> ConflictFile {
    ConflictFile {
        base_bytes: Some(Arc::from(&b"base"[..])),
        ours_bytes: Some(Arc::from(&b"ours"[..])),
        theirs_bytes: Some(Arc::from(&b"theirs"[..])),
        ..ConflictFile::empty(path.to_path_buf())
    }
}

#[test]
fn current_only_non_utf8_payload_is_detected_as_binary() {
    let path = PathBuf::from("asset.bin");
    let file = ConflictFile {
        current_bytes: Some(Arc::from(&b"\xff\xfe"[..])),
        ..ConflictFile::empty(path)
    };

    assert!(conflict_file_is_binary(&file));
}

#[test]
fn renderable_conflict_file_reuses_cached_loaded_file_while_store_loading_same_target() {
    let repo_id = RepoId(7);
    let target_path = PathBuf::from("index.html");
    let cached_file = text_conflict_file(&target_path, "cached current\n");
    let repo = repo_with_conflict_file(repo_id, &target_path, Loadable::Loading);
    let conflict_resolver = ConflictResolverUiState {
        repo_id: Some(repo_id),
        path: Some(target_path.clone()),
        loaded_file: Some(cached_file),
        ..ConflictResolverUiState::default()
    };

    let renderable = renderable_conflict_file(&repo, &conflict_resolver, &target_path);

    assert!(matches!(
        renderable,
        RenderableConflictFile::File(file)
            if file.current.as_deref() == Some("cached current\n")
    ));
}

#[test]
fn renderable_conflict_file_does_not_reuse_cached_file_for_different_path() {
    let repo_id = RepoId(7);
    let target_path = PathBuf::from("index.html");
    let repo = repo_with_conflict_file(repo_id, &target_path, Loadable::Loading);
    let conflict_resolver = ConflictResolverUiState {
        repo_id: Some(repo_id),
        path: Some(PathBuf::from("other.html")),
        loaded_file: Some(text_conflict_file(
            Path::new("other.html"),
            "cached current\n",
        )),
        ..ConflictResolverUiState::default()
    };

    assert_eq!(
        renderable_conflict_file(&repo, &conflict_resolver, &target_path),
        RenderableConflictFile::Loading
    );
}

#[test]
fn renderable_conflict_file_prefers_store_ready_file_over_cached_file() {
    let repo_id = RepoId(7);
    let target_path = PathBuf::from("index.html");
    let store_file = text_conflict_file(&target_path, "store current\n");
    let repo = repo_with_conflict_file(repo_id, &target_path, Loadable::Ready(Some(store_file)));
    let conflict_resolver = ConflictResolverUiState {
        repo_id: Some(repo_id),
        path: Some(target_path.clone()),
        loaded_file: Some(text_conflict_file(&target_path, "cached current\n")),
        ..ConflictResolverUiState::default()
    };

    let renderable = renderable_conflict_file(&repo, &conflict_resolver, &target_path);

    assert!(matches!(
        renderable,
        RenderableConflictFile::File(file)
            if file.current.as_deref() == Some("store current\n")
    ));
}

#[test]
fn renderable_conflict_file_preserves_store_error_over_cached_file() {
    let repo_id = RepoId(7);
    let target_path = PathBuf::from("index.html");
    let repo = repo_with_conflict_file(
        repo_id,
        &target_path,
        Loadable::Error("load failed".to_string()),
    );
    let conflict_resolver = ConflictResolverUiState {
        repo_id: Some(repo_id),
        path: Some(target_path.clone()),
        loaded_file: Some(text_conflict_file(&target_path, "cached current\n")),
        ..ConflictResolverUiState::default()
    };

    assert_eq!(
        renderable_conflict_file(&repo, &conflict_resolver, &target_path),
        RenderableConflictFile::Error("load failed".into())
    );
}

#[test]
fn renderable_conflict_file_preserves_missing_store_result_over_cached_file() {
    let repo_id = RepoId(7);
    let target_path = PathBuf::from("index.html");
    let repo = repo_with_conflict_file(repo_id, &target_path, Loadable::Ready(None));
    let conflict_resolver = ConflictResolverUiState {
        repo_id: Some(repo_id),
        path: Some(target_path.clone()),
        loaded_file: Some(text_conflict_file(&target_path, "cached current\n")),
        ..ConflictResolverUiState::default()
    };

    assert_eq!(
        renderable_conflict_file(&repo, &conflict_resolver, &target_path),
        RenderableConflictFile::Missing
    );
}

#[test]
fn binary_conflict_detection_uses_cached_loaded_file_during_loading() {
    let repo_id = RepoId(7);
    let target_path = PathBuf::from("index.html");
    let repo = repo_with_conflict_file(repo_id, &target_path, Loadable::Loading);
    let conflict_resolver = ConflictResolverUiState {
        repo_id: Some(repo_id),
        path: Some(target_path.clone()),
        loaded_file: Some(binary_conflict_file(&target_path)),
        ..ConflictResolverUiState::default()
    };

    let renderable = renderable_conflict_file(&repo, &conflict_resolver, &target_path);

    assert!(matches!(
        renderable,
        RenderableConflictFile::File(file) if conflict_file_is_binary(&file)
    ));
}

#[test]
fn versioned_diff_style_cache_entry_only_matches_current_epoch() {
    let styled = crate::view::diff_text_model::CachedDiffStyledText {
        text: "styled".into(),
        highlights: Arc::from(Vec::new()),
        highlights_hash: 11,
        text_hash: 22,
    };
    let entry = VersionedCachedDiffStyledText {
        syntax_epoch: 7,
        query_generation: 0,
        styled: styled.clone(),
    };

    let current = versioned_cached_diff_styled_text_is_current(Some(&entry), 7)
        .expect("matching epoch should return cached styled text");
    assert_eq!(current.text, styled.text);
    assert_eq!(current.highlights_hash, styled.highlights_hash);
    assert_eq!(current.text_hash, styled.text_hash);

    assert!(
        versioned_cached_diff_styled_text_is_current(Some(&entry), 8).is_none(),
        "stale cache entries should be ignored when syntax epoch advances"
    );
    assert!(
        versioned_cached_diff_styled_text_is_current(None, 7).is_none(),
        "missing cache entries should stay missing"
    );
}

#[test]
fn versioned_query_diff_style_cache_entry_only_matches_current_generation() {
    let styled = crate::view::diff_text_model::CachedDiffStyledText {
        text: "styled".into(),
        highlights: Arc::from(Vec::new()),
        highlights_hash: 11,
        text_hash: 22,
    };
    let entry = VersionedCachedDiffStyledText {
        syntax_epoch: 7,
        query_generation: 3,
        styled: styled.clone(),
    };

    let current = versioned_query_cached_diff_styled_text_is_current(Some(&entry), 7, 3)
        .expect("matching syntax epoch and query generation should return cached styled text");
    assert_eq!(current.text, styled.text);

    assert!(
        versioned_query_cached_diff_styled_text_is_current(Some(&entry), 8, 3).is_none(),
        "stale syntax epochs should invalidate query cache entries"
    );
    assert!(
        versioned_query_cached_diff_styled_text_is_current(Some(&entry), 7, 4).is_none(),
        "stale query generations should invalidate query cache entries"
    );
}

#[test]
fn pane_content_width_for_layout_ignores_overlaid_resize_handles() {
    let total_w = gpui::px(1000.0);
    let expanded =
        pane_content_width_for_layout(total_w, gpui::px(280.0), gpui::px(420.0), false, false);
    let both_collapsed =
        pane_content_width_for_layout(total_w, gpui::px(34.0), gpui::px(34.0), true, true);

    assert_eq!(expanded, gpui::px(300.0));
    assert_eq!(both_collapsed, gpui::px(932.0));
}

#[test]
fn pane_content_width_for_layout_clamps_at_zero_for_tight_space() {
    let total_w = gpui::px(200.0);
    let width =
        pane_content_width_for_layout(total_w, gpui::px(140.0), gpui::px(80.0), false, false);

    assert_eq!(width, gpui::px(0.0));
}

#[test]
fn coalescing_edit_deltas_covers_every_edit_in_the_batch() {
    // One delta passes through unchanged.
    assert_eq!(coalesce_edit_deltas(&[(3..3, 3..4)]), Some((3..3, 3..4)));
    assert_eq!(coalesce_edit_deltas(&[(3..4, 3..3)]), Some((3..4, 3..3)));
    assert_eq!(coalesce_edit_deltas(&[]), None);

    // A run of single-character inserts at one caret collapses exactly: the
    // replaced span stays empty while the inserted span grows. This is the
    // dominant typing case, so getting it wrong would widen every reparse.
    assert_eq!(
        coalesce_edit_deltas(&[(3..3, 3..4), (4..4, 4..5), (5..5, 5..6)]),
        Some((3..3, 3..6))
    );

    // Two edits far apart widen to their union rather than being dropped.
    // Reparsing more than strictly necessary is sound; missing an edit is not.
    let (replaced, inserted) = coalesce_edit_deltas(&[(2..4, 2..2), (10..10, 10..13)])
        .expect("a non-empty batch always coalesces");
    assert!(
        replaced.start <= 2 && inserted.start <= 2,
        "the union must start at or before the earliest edit: {replaced:?} {inserted:?}"
    );
    assert!(
        inserted.end >= 13,
        "the union must reach past the latest edit: {inserted:?}"
    );
    assert_eq!(
        inserted.len() as isize - replaced.len() as isize,
        1,
        "the coalesced span must carry the batch's net length change (-2 then +3)"
    );
}
