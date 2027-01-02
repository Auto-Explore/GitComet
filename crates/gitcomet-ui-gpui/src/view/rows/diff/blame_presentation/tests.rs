use super::*;

fn uncommitted_blame_line() -> gitcomet_core::services::BlameLine {
    gitcomet_core::services::BlameLine {
        commit_id: std::sync::Arc::from("0000000000000000000000000000000000000000"),
        author: std::sync::Arc::from("Not Committed Yet"),
        author_time_unix: None,
        summary: std::sync::Arc::from("Not Committed Yet"),
        body: None,
        line: String::new(),
        prior_exists: false,
        source_path: None,
        prior_commit: None,
        previous_revision: None,
    }
}

fn committed_blame_line(sha: &str) -> gitcomet_core::services::BlameLine {
    gitcomet_core::services::BlameLine {
        commit_id: std::sync::Arc::from(sha),
        author: std::sync::Arc::from("Jane Doe"),
        author_time_unix: Some(1_700_000_000),
        summary: std::sync::Arc::from("a commit"),
        body: None,
        line: String::new(),
        prior_exists: true,
        source_path: None,
        prior_commit: None,
        previous_revision: None,
    }
}

fn blame_ctx(
    lines: Vec<gitcomet_core::services::BlameLine>,
    area: Option<gitcomet_core::domain::DiffArea>,
) -> BlameRenderCtx {
    BlameRenderCtx {
        side: DiffPreviewTextSide::New,
        run: None,
        stream_top: None,
        labels: std::rc::Rc::new(std::cell::RefCell::new(BlameLabelCache::default())),
        lines: std::sync::Arc::new(lines),
        range: None,
        now: std::time::SystemTime::now(),
        path: std::sync::Arc::from(std::path::Path::new("file.rs")),
        viewed_commit: None,
        area,
    }
}

#[test]
fn classify_local_change_matrix() {
    use gitcomet_core::domain::DiffArea;
    // Staged area: every local line is staged regardless of context-ness.
    assert_eq!(
        classify_local_change(DiffArea::Staged, true),
        LocalChange::Staged
    );
    assert_eq!(
        classify_local_change(DiffArea::Staged, false),
        LocalChange::Staged
    );
    // Unstaged area: an unchanged context line is a staged change; any actual
    // change (add / modify / remove) is an unstaged change.
    assert_eq!(
        classify_local_change(DiffArea::Unstaged, true),
        LocalChange::Staged
    );
    assert_eq!(
        classify_local_change(DiffArea::Unstaged, false),
        LocalChange::Unstaged
    );
}

#[test]
fn unstaged_diff_separates_staged_context_from_unstaged_add() {
    use gitcomet_core::domain::DiffArea;
    let theme = AppTheme::gitcomet_dark();
    let mut ctx = blame_ctx(
        vec![uncommitted_blame_line(), uncommitted_blame_line()],
        Some(DiffArea::Unstaged),
    );
    // Uncommitted context line -> staged: green diff-add bar.
    let staged = build_row_blame_paint(&mut ctx, true, Some(1), Some(1), theme).unwrap();
    assert_eq!(staged.border, theme.colors.diff.added.foreground);
    assert_eq!(staged.label.when.as_ref(), "Staged");
    // Added line -> unstaged: red diff-remove bar.
    let unstaged = build_row_blame_paint(&mut ctx, false, None, Some(2), theme).unwrap();
    assert_eq!(unstaged.border, theme.colors.diff.removed.foreground);
    assert_eq!(unstaged.label.when.as_ref(), "Unstaged");
}

#[test]
fn modified_line_with_both_sides_is_unstaged_not_staged() {
    use gitcomet_core::domain::DiffArea;
    let theme = AppTheme::gitcomet_dark();
    let mut ctx = blame_ctx(vec![uncommitted_blame_line()], Some(DiffArea::Unstaged));
    // A split `Modify` row has both old and new line numbers, but it is a
    // change, not unchanged context. Unstaged must override staged here.
    let paint = build_row_blame_paint(&mut ctx, false, Some(1), Some(1), theme).unwrap();
    assert_eq!(paint.border, theme.colors.diff.removed.foreground);
    assert_eq!(paint.label.when.as_ref(), "Unstaged");
}

#[test]
fn staged_area_labels_all_local_as_staged() {
    use gitcomet_core::domain::DiffArea;
    let theme = AppTheme::gitcomet_dark();
    let mut ctx = blame_ctx(vec![uncommitted_blame_line()], Some(DiffArea::Staged));
    // Even an added line is "Staged" when viewing the staged area.
    let paint = build_row_blame_paint(&mut ctx, false, None, Some(1), theme).unwrap();
    assert_eq!(paint.border, theme.colors.diff.added.foreground);
    assert_eq!(paint.label.when.as_ref(), "Staged");
}

#[test]
fn revision_blame_keeps_now_label() {
    let theme = AppTheme::gitcomet_dark();
    // No working-tree area (revision blame) -> legacy generic local change.
    let mut ctx = blame_ctx(vec![uncommitted_blame_line()], None);
    let paint = build_row_blame_paint(&mut ctx, true, Some(1), Some(1), theme).unwrap();
    assert_eq!(
        paint.border,
        crate::theme::blame_local_change_color(theme.is_dark)
    );
    assert_eq!(paint.label.when.as_ref(), "Now");
}

#[test]
fn run_breaks_at_staged_unstaged_boundary() {
    use gitcomet_core::domain::DiffArea;
    let theme = AppTheme::gitcomet_dark();
    let mut ctx = blame_ctx(
        vec![
            uncommitted_blame_line(),
            uncommitted_blame_line(),
            uncommitted_blame_line(),
        ],
        Some(DiffArea::Unstaged),
    );
    // Line 1: staged context -> run start, label shown.
    let p1 = build_row_blame_paint(&mut ctx, true, Some(1), Some(1), theme).unwrap();
    assert_eq!(p1.label.when.as_ref(), "Staged");
    // Line 2: staged context, contiguous -> not a run start (label not repeated).
    let p2 = build_row_blame_paint(&mut ctx, true, Some(2), Some(2), theme).unwrap();
    assert!(Rc::ptr_eq(&p1.label, &p2.label));
    // Line 3: unstaged add. The new-side line is still contiguous, but the
    // staged->unstaged group change must start a new run with its label.
    let p3 = build_row_blame_paint(&mut ctx, false, None, Some(3), theme).unwrap();
    assert!(!Rc::ptr_eq(&p2.label, &p3.label));
    assert_eq!(p3.label.when.as_ref(), "Unstaged");
}

#[test]
fn wrapped_continuation_rows_do_not_repeat_annotation_text() {
    let theme = AppTheme::gitcomet_dark();
    let sha = "1111111111111111111111111111111111111111";
    let mut ctx = blame_ctx(
        vec![committed_blame_line(sha)],
        Some(gitcomet_core::domain::DiffArea::Unstaged),
    );

    // First visual row of the wrapped line (wrap_ix == 0): run start, label shown.
    let first = build_row_blame_paint(&mut ctx, false, None, Some(1), theme).unwrap();
    assert_eq!(first.label.summary.as_ref(), "a commit");
    let border = first.border;

    // Continuation rows (wrap_ix > 0) of the SAME line: border kept, text hidden.
    for wrap_ix in 1..=2 {
        let cont = build_row_blame_paint(&mut ctx, false, None, Some(1), theme).unwrap();
        assert!(
            Rc::ptr_eq(&first.label, &cont.label),
            "wrap_ix == {wrap_ix} continuation row must not repeat the annotation text"
        );
        assert_eq!(cont.border, border, "the recency bar stays continuous");
    }
}

#[test]
fn untracked_content_view_collapses_consecutive_same_commit_lines() {
    let theme = AppTheme::gitcomet_dark();
    let sha = "1111111111111111111111111111111111111111";
    let mut ctx = blame_ctx(
        vec![committed_blame_line(sha), committed_blame_line(sha)],
        Some(gitcomet_core::domain::DiffArea::Unstaged),
    );
    // Line 1 (no previous rendered line) starts the run -> shows the summary.
    let first = build_row_blame_paint(&mut ctx, false, None, Some(1), theme).unwrap();
    assert_eq!(first.label.summary.as_ref(), "a commit");
    // Line 2 is contiguous and same commit -> not a run start, no repeated text.
    let second = build_row_blame_paint(&mut ctx, false, None, Some(2), theme).unwrap();
    assert!(Rc::ptr_eq(&first.label, &second.label));
}

#[test]
fn removal_rows_get_a_local_bar_only_in_working_tree_blame() {
    use gitcomet_core::domain::DiffArea;
    let theme = AppTheme::gitcomet_dark();
    // Pure removal (old side only) in the unstaged area -> unstaged bar + label,
    // even though there is no `BlameLine` for a deleted line.
    let mut ctx = blame_ctx(Vec::new(), Some(DiffArea::Unstaged));
    let removal = build_row_blame_paint(&mut ctx, false, Some(5), None, theme).unwrap();
    assert_eq!(removal.border, theme.colors.diff.removed.foreground);
    assert_eq!(removal.label.when.as_ref(), "Unstaged");
    // Revision blame has no staged/unstaged concept, so removals get no bar.
    let mut ctx_rev = blame_ctx(Vec::new(), None);
    assert!(build_row_blame_paint(&mut ctx_rev, false, Some(5), None, theme).is_none());
}

#[test]
fn prior_navigation_uses_the_parent_name_while_browse_keeps_the_committed_name() {
    use crate::view::pane_store::BlameNavigation;
    use gitcomet_core::{domain::CommitId, services::BlameRevision};
    use std::{path::Path, sync::Arc};
    let mut line = committed_blame_line("1111111111111111111111111111111111111111");
    line.source_path = Some("middle.rs".into());
    let previous = Arc::new(BlameRevision {
        commit_id: CommitId("2222222222222222222222222222222222222222".into()),
        path: Path::new("old.rs").into(),
    });
    line.previous_revision = Some(previous.clone());
    let mut ctx = blame_ctx(vec![line], None);
    let paint =
        build_row_blame_paint(&mut ctx, true, Some(1), Some(1), AppTheme::gitcomet_dark()).unwrap();
    assert_eq!(paint.source_path.as_deref(), Some(Path::new("middle.rs")));
    let BlameNavigation::File(commit, path) = paint.prior_navigation() else {
        panic!("expected direct navigation to the parent");
    };
    assert_eq!(commit, previous.commit_id);
    assert_eq!(path, previous.path);
}
