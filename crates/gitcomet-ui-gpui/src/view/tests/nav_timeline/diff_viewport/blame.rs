use super::*;
use crate::test_support::git;
use crate::view::rows::AnnotArea;
use crate::view::test_support::click_with;
use gitcomet_core::domain::CommitId;
use gitcomet_state::model::DiffSelectionMode;
use gpui::Modifiers;

fn open_blame(
    cx: &mut TestAppContext,
    layout: DiffViewMode,
    into: Pixels,
) -> (
    tempfile::TempDir,
    Entity<GitCometView>,
    &mut VisualTestContext,
) {
    let (dir, store, view, cx) =
        open_repository_of(cx, Arc::new(gitcomet_git_gix::GixBackend), 480, [28, 54]);
    let root = dir.path();
    let contents = |renamed: bool, local: bool| {
        (0..480)
            .map(|row| match row {
                100..200 => format!("committed {row}\n"),
                200..250 if renamed => format!("moved {row}\n"),
                250..350 if local => format!("local {row}\n"),
                _ => format!("b {row}\n"),
            })
            .collect::<String>()
    };
    std::fs::write(root.join("b.rs"), contents(false, false)).unwrap();
    git(root, &["add", "b.rs"]);
    git(root, &["commit", "-qm", "change middle"]);
    git(root, &["mv", "b.rs", "renamed.rs"]);
    std::fs::write(root.join("renamed.rs"), contents(true, false)).unwrap();
    git(root, &["add", "renamed.rs"]);
    git(root, &["commit", "-qm", "rename"]);
    std::fs::write(root.join("renamed.rs"), contents(true, true)).unwrap();
    show_changes(cx, &view, &store, true);
    cx.update(|_, app| view.update(app, |root, cx| root.set_diff_view_mode(layout, cx)));
    scroll_to_second(cx, &view, into);
    let button = if into < px(0.) {
        "diff_stream_section_blame_1"
    } else {
        "diff_stream_pinned_blame_1"
    };
    click_with(cx, button, Modifiers::default());
    draw_until(cx, &view, &store, "blame on renamed.rs", |cx| {
        cx.update(|_, app| {
            let repo = view.read(app).active_repo().unwrap();
            repo.diff_sessions.values().any(|session| {
                session.target.file_path() == Some(std::path::Path::new("renamed.rs"))
                    && matches!(session.blame, Loadable::Ready(_))
            })
        })
    });
    (dir, view, cx)
}

fn click_annotation(
    cx: &mut VisualTestContext,
    view: &Entity<GitCometView>,
    area: AnnotArea,
    from_right: f32,
) {
    let grip = cx.debug_bounds("annotate_resize_handle").unwrap();
    let position = point(grip.center().x - px(from_right), grip.top() + px(6.));
    cx.simulate_mouse_move(position, None, Modifiers::default());
    redraw(cx);
    let hovered = cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        stream
            .file_renderer(&DiffTarget::working_tree(
                "renamed.rs".into(),
                DiffArea::Unstaged,
            ))
            .unwrap()
            .read(app)
            .blame_annot_hover
    });
    assert!(
        hovered.is_some_and(|(_, hit)| hit == area),
        "expected a Blame action at {position:?}"
    );
    cx.simulate_click(position, Modifiers::default());
    settle(view, cx);
}

fn revision(dir: &tempfile::TempDir, name: &str) -> CommitId {
    let id = String::from_utf8(git(dir.path(), &["rev-parse", name])).unwrap();
    CommitId(id.trim().into())
}

fn expect_preview(
    cx: &mut VisualTestContext,
    view: &Entity<GitCometView>,
    revision: CommitId,
    file: &str,
    line: (usize, &str),
) {
    let renderer = diff_renderer(cx, view);
    let store = cx.update(|_, app| view.read(app).store.clone());
    draw_until(cx, view, &store, "historical file preview", |cx| {
        cx.update(|_, app| {
            let pane = renderer.read(app);
            pane.is_file_preview_active() && pane.worktree_preview_line_count().is_some()
        })
    });
    let state = store.snapshot();
    assert_eq!(state.diff_selection_mode, DiffSelectionMode::Stream);
    assert_eq!(
        state.repos[0].diff_state.diff_target,
        Some(DiffTarget::commit(revision, file.into()))
    );
    assert!(cx.debug_bounds("diff_stream").is_none());
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert!(!pane.annotate_enabled);
        assert_eq!(
            pane.worktree_preview_line_text(line.0).as_deref(),
            Some(line.1)
        );
    });
}

#[gpui::test]
fn message_selects_the_authoring_commit(cx: &mut TestAppContext) {
    let (dir, view, cx) = open_blame(cx, DiffViewMode::Inline, px(3300.));
    click_annotation(cx, &view, AnnotArea::Message, 145.);
    let commit = revision(&dir, "HEAD^");
    cx.update(|_, app| {
        let repo = view.read(app).active_repo().unwrap();
        assert_eq!(repo.history_state.selected_commit.as_ref(), Some(&commit));
    });
}

#[gpui::test]
fn browse_uses_the_pre_rename_path_and_back_returns_to_the_stream(cx: &mut TestAppContext) {
    let into = px(3300.);
    let (dir, view, cx) = open_blame(cx, DiffViewMode::Split, into);
    click_annotation(cx, &view, AnnotArea::BrowseIcon, 14.);
    expect_preview(
        cx,
        &view,
        revision(&dir, "HEAD^"),
        "b.rs",
        (150, "committed 150"),
    );
    step(&view, cx, false);
    wait_for_place(cx, &view, into);
    assert!(
        cx.debug_bounds("annotate_resize_handle").is_some(),
        "Back restores the Blame column"
    );
}

#[gpui::test]
fn browsing_a_second_visible_file_keeps_its_blame_on_back(cx: &mut TestAppContext) {
    let into = -px(180.);
    let (dir, view, cx) = open_blame(cx, DiffViewMode::Split, into);
    let list = cx.debug_bounds("diff_stream").unwrap();
    cx.simulate_click(
        point(list.left() + px(150.), list.top() + px(90.)),
        Modifiers::default(),
    );
    settle(&view, cx);
    cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        assert_eq!(stream.file_position(), Some((0, 2)));
    });
    click_annotation(cx, &view, AnnotArea::BrowseIcon, 14.);
    expect_preview(cx, &view, revision(&dir, "HEAD^^"), "b.rs", (150, "b 150"));
    step(&view, cx, false);
    wait_for_place(cx, &view, into);
    assert!(
        cx.debug_bounds("annotate_resize_handle").is_some(),
        "Back restores the second file's Blame column"
    );
}

#[gpui::test]
fn prior_opens_the_first_parent_of_the_authoring_commit(cx: &mut TestAppContext) {
    let (dir, view, cx) = open_blame(cx, DiffViewMode::Split, px(3300.));
    click_annotation(cx, &view, AnnotArea::PriorIcon, 36.);
    expect_preview(cx, &view, revision(&dir, "HEAD^^"), "b.rs", (150, "b 150"));
}

#[gpui::test]
fn prior_on_a_line_edited_during_a_rename_opens_the_old_filename(cx: &mut TestAppContext) {
    let (dir, view, cx) = open_blame(cx, DiffViewMode::Split, px(4950.));
    click_annotation(cx, &view, AnnotArea::PriorIcon, 36.);
    expect_preview(cx, &view, revision(&dir, "HEAD^"), "b.rs", (225, "b 225"));
}

#[gpui::test]
fn local_prior_opens_the_explicit_base(cx: &mut TestAppContext) {
    let (dir, view, cx) = open_blame(cx, DiffViewMode::Split, px(6600.));
    click_annotation(cx, &view, AnnotArea::PriorIcon, 14.);
    expect_preview(
        cx,
        &view,
        revision(&dir, "HEAD"),
        "renamed.rs",
        (300, "b 300"),
    );
}

#[gpui::test]
fn single_file_blame_can_browse_the_root_commit_but_has_no_prior_revision(cx: &mut TestAppContext) {
    let (dir, view, cx) = open(cx, false);
    select(cx, &view, "b.rs");
    wait_for_file(cx, &view, "b.rs");
    click_with(cx, "diff_annotate", Modifiers::default());
    let store = cx.update(|_, app| view.read(app).store.clone());
    draw_until(cx, &view, &store, "root commit blame", |cx| {
        cx.update(|_, app| {
            matches!(
                view.read(app).active_repo().unwrap().diff_state.blame,
                Loadable::Ready(_)
            )
        })
    });
    scroll(cx, &view, [px(0.); 2]);
    let pane = diff_renderer(cx, &view);
    let grip = cx.debug_bounds("annotate_resize_handle").unwrap();
    let icon = |offset| point(grip.center().x - px(offset), grip.top() + px(8.));
    cx.simulate_mouse_move(icon(36.), None, Modifiers::default());
    redraw(cx);
    assert!(cx.update(|_, app| pane.read(app).blame_annot_hover.is_none()));

    cx.simulate_click(icon(14.), Modifiers::default());
    draw_until(cx, &view, &store, "root revision", |cx| {
        cx.update(|_, app| pane.read(app).is_file_preview_active())
    });
    let state = store.snapshot();
    assert_eq!(state.diff_selection_mode, DiffSelectionMode::Single);
    assert_eq!(
        state.repos[0].diff_state.diff_target,
        Some(DiffTarget::commit(revision(&dir, "HEAD"), "b.rs".into()))
    );
    assert!(cx.update(|_, app| pane.read(app).annotate_enabled));
}
