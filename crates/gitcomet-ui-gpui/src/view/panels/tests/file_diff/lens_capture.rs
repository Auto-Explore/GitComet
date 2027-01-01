//! GPU captures of the Diff Lens (#872) under the split diff, for looking at
//! rather than asserting.

#[cfg(target_os = "linux")]
use super::capture_support::{capture, draw_frame, wait_for_pane};
use super::*;
use gitcomet_core::file_diff::FileDiffRowKind;

/// The reporter's example (a line where only its end changed), a pure
/// insertion, and a line long enough that its change starts out of view.
fn atlas_fixture() -> (String, String, String) {
    let long = format!(
        "Columns: {}",
        "id, name, owner, created_at, updated_at, ".repeat(8)
    );
    let old = format!(
        "# The Fink Atlas\n\
         Every database. Every table. Every column. Now on the map!\n\
         \n\
         The single entry point: managers, support and admins find the database, table or column here.\n\
         \n\
         {long}and the old ending.\n"
    );
    let new = format!(
        "# The Fink Atlas\n\
         Every database. Every table. Every column. Now on the map! Plus procedures, functions, types and logins.\n\
         \n\
         The single entry point: managers, support and admins find the database, table or column here.\n\
         Every schema links to its owners.\n\
         \n\
         {long}and the new ending.\n"
    );
    let patch = format!(
        "diff --git a/DB_ATLAS.md b/DB_ATLAS.md\n\
         --- a/DB_ATLAS.md\n\
         +++ b/DB_ATLAS.md\n\
         @@ -1,6 +1,7 @@\n \
         # The Fink Atlas\n\
         -Every database. Every table. Every column. Now on the map!\n\
         +Every database. Every table. Every column. Now on the map! Plus procedures, functions, types and logins.\n \
         \n \
         The single entry point: managers, support and admins find the database, table or column here.\n\
         +Every schema links to its owners.\n \
         \n\
         -{long}and the old ending.\n\
         +{long}and the new ending.\n"
    );
    (old, new, patch)
}

#[test]
#[cfg(target_os = "linux")]
#[ignore = "renders the Diff Lens using the native text backend and a GPU"]
fn diff_lens_visual_capture() {
    let directory =
        PathBuf::from(std::env::var_os("GITCOMET_DIFF_UI_CAPTURE_DIR").expect("capture directory"));
    std::fs::create_dir_all(&directory).unwrap();
    let workdir =
        std::env::temp_dir().join(format!("gitcomet_lens_capture_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();

    let text_system = gpui_platform::current_platform(true).text_system();
    let mut cx = gpui::HeadlessAppContext::with_platform(
        text_system,
        Arc::new(crate::assets::GitCometAssets::default()),
        || {
            Some(Box::new(
                gpui_wgpu::WgpuHeadlessRenderer::new().expect("headless GPU renderer"),
            ))
        },
    );
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let handle = cx
        .open_window(gpui::size(px(1600.0), px(440.0)), |window, app| {
            app.new(|cx| {
                super::super::super::GitCometView::new(store.clone(), events, None, window, cx)
            })
        })
        .unwrap();

    let (old, new, patch) = atlas_fixture();
    let repo_id = gitcomet_state::model::RepoId(945);
    let target = gitcomet_core::domain::DiffTarget::commit(
        gitcomet_core::domain::CommitId("deadbeef".into()),
        PathBuf::from("DB_ATLAS.md"),
    );
    let mut repo = opening_repo_state(repo_id, &workdir);
    repo.diff_state.diff_target = Some(target.clone());
    repo.diff_state.diff_state_rev = 1;
    repo.diff_state.diff_rev = 1;
    repo.diff_state.diff = gitcomet_state::model::Loadable::Ready(Arc::new(
        gitcomet_core::domain::Diff::from_unified(target.clone(), &patch),
    ));
    repo.diff_state.diff_file_rev = 1;
    repo.diff_state.diff_file = gitcomet_state::model::Loadable::Ready(Some(Arc::new(
        gitcomet_core::domain::FileDiffText::new(
            PathBuf::from("DB_ATLAS.md"),
            Some(old),
            Some(new),
        ),
    )));
    let state = app_state_with_repo(repo, repo_id);
    handle
        .update(&mut cx, |view, _, cx| {
            push_test_state(view, state, cx);
            view.diff_pane().update(cx, |pane, cx| {
                pane.diff_view = DiffViewMode::Split;
                // The diff of the Markdown source, not its rendered preview.
                pane.rendered_preview_modes.set(
                    crate::view::RenderedPreviewKind::Markdown,
                    crate::view::RenderedPreviewMode::Source,
                );
                pane.set_diff_lens(true, cx);
            });
        })
        .unwrap();
    wait_for_pane(&mut cx, handle, "the Markdown diff rows", |pane| {
        pane.file_diff_cache_target == Some(target.clone()) && pane.diff_visible_len() > 0
    });

    // The visible rows of each changed kind, in order.
    let rows_of = |cx: &mut gpui::HeadlessAppContext, kind: FileDiffRowKind| {
        handle
            .read_with(cx, |view, app| {
                let pane = view.diff_pane().read(app);
                (0..pane.diff_visible_len())
                    .filter(|&ix| {
                        pane.diff_mapped_ix_for_visible_ix(ix)
                            .is_some_and(|row| pane.file_diff_split_visual_kind(row) == kind)
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap()
    };
    let modified = rows_of(&mut cx, FileDiffRowKind::Modify);
    let added = rows_of(&mut cx, FileDiffRowKind::Add);
    // (name, row, reached by change navigation rather than a click, whitespace)
    let states = [
        ("empty", None, false, false),
        ("change", Some(modified[0]), false, false),
        ("change-navigated", Some(modified[0]), true, false),
        ("insertion", Some(added[0]), false, false),
        ("far-change", Some(modified[1]), false, false),
        ("change-whitespace", Some(modified[0]), false, true),
    ];
    for (name, theme) in [
        ("gitcomet-light", AppTheme::gitcomet_light()),
        ("gitcomet-dark", AppTheme::gitcomet_dark()),
    ] {
        for (state_name, anchor, navigated, whitespace) in states {
            handle
                .update(&mut cx, |view, _, cx| {
                    view.set_theme(theme, cx);
                    view.diff_pane().update(cx, |pane, cx| {
                        pane.diff_focused_change_block = None;
                        pane.diff_selection_anchor = None;
                        pane.diff_selection_range = None;
                        match anchor {
                            Some(row) if navigated => pane.focus_review_change(row),
                            Some(row) => {
                                pane.handle_patch_row_click(row, DiffClickKind::Line, false)
                            }
                            None => {}
                        }
                        pane.reveal_whitespace_chars = whitespace;
                        pane.clear_diff_text_style_caches();
                        cx.notify();
                    });
                })
                .unwrap();
            // Twice: a row's first frame can place the lens's scroll on the next.
            draw_frame(&mut cx, handle);
            capture(
                &mut cx,
                handle,
                &directory.join(format!("lens-{name}-{state_name}.png")),
            );
        }
    }
    let _ = std::fs::remove_dir_all(&workdir);
}
