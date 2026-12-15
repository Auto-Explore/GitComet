use super::{
    DiffTarget, Msg, RepoId, assert_history, choose_row, cursor, dispatch, menu_rows, open_window,
    select_commit, select_view, step,
};
use gitcomet_core::domain::{DiffArea, FileSource};
use gitcomet_core::filesystem::{OperationId, PathChange};

#[gpui::test]
fn a_saved_file_row_follows_a_rename_and_expires_when_its_file_is_replaced(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_window(cx, 1);
    select_commit(&view, cx, 1, "base");
    let base = cursor(&view, cx);
    dispatch(
        &view,
        cx,
        Msg::OpenFileContent {
            repo_id: RepoId(1),
            source: FileSource::WorkingDirectory,
            path: "old.txt".into(),
        },
    );
    let file = cursor(&view, cx);
    let directory = cx.update(|_, app| view.read(app).active_repo().unwrap().spec.workdir.clone());
    select_view(&view, cx, Some(0));
    let plain = cursor(&view, cx);
    let original = menu_rows(&view, cx, false)
        .into_iter()
        .find(|row| row.entry == file)
        .unwrap();
    assert_eq!(original.label.as_ref(), "old.txt");
    let renamed = directory.join("renamed.txt");
    dispatch(
        &view,
        cx,
        Msg::FilesystemPathsChanged {
            operation: OperationId::allocate(),
            journal: None,
            changes: vec![PathChange {
                old: Some(directory.join("old.txt")),
                new: Some(renamed.clone()),
            }],
        },
    );
    choose_row(&view, cx, false, original);
    assert_eq!(cursor(&view, cx), file);
    cx.update(|_, app| {
        let diff = &view.read(app).active_repo().unwrap().diff_state;
        assert!(diff.content_preview);
        assert_eq!(
            diff.diff_target,
            Some(DiffTarget::working_tree(
                "renamed.txt".into(),
                DiffArea::Unstaged
            ))
        );
    });

    step(&view, cx, true);
    assert_eq!(cursor(&view, cx), plain);
    let stale = menu_rows(&view, cx, false)
        .into_iter()
        .find(|row| row.entry == file)
        .unwrap();
    assert_eq!(stale.label.as_ref(), "renamed.txt");
    dispatch(
        &view,
        cx,
        Msg::FilesystemPathsChanged {
            operation: OperationId::allocate(),
            journal: None,
            changes: vec![
                PathChange {
                    old: Some(renamed.clone()),
                    new: None,
                },
                PathChange {
                    old: None,
                    new: Some(renamed),
                },
            ],
        },
    );
    choose_row(&view, cx, false, stale);
    assert_eq!(cursor(&view, cx), plain);
    step(&view, cx, false);
    assert_eq!(assert_history(&view, cx, 1, Some("base")), base);
}
