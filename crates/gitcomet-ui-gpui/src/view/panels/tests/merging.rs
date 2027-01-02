//! What the tests of this folder ask of the merge on screen, and do in it.

use super::*;
use crate::view::conflict_resolver::document::{MergeAction, MergeSide};
use crate::view::panes::diff::merge::{MergeView, Pane};

/// How far a merge has come. Conflicts are counted from the first one in the
/// file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view::panels::tests) struct MergeProgress {
    pub(in crate::view::panels::tests) result: String,
    pub(in crate::view::panels::tests) conflicts: usize,
    /// The conflicts that are left.
    pub(in crate::view::panels::tests) open: Vec<usize>,
    /// The conflict that keys act on. `None` while a change is selected that
    /// needs no decision.
    pub(in crate::view::panels::tests) selected: Option<usize>,
}

pub(in crate::view::panels::tests) fn merge_view(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
) -> gpui::Entity<MergeView> {
    cx.update(|_, app| {
        let pane = view.read(app).diff_renderer.read(app);
        pane.merge_view().expect("a merge on screen").clone()
    })
}

pub(in crate::view::panels::tests) fn merge_progress(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
) -> Option<MergeProgress> {
    cx.update(|_, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let merge = pane.merge_view()?.read(app);
        let document = merge.document()?;
        let is_open = |position: &usize| {
            let index = document.conflict(*position);
            index.is_some_and(|index| document.is_open_conflict(index))
        };
        let selected = merge
            .selected()
            .filter(|&index| document.change(index).is_some_and(|c| c.is_conflict()));
        Some(MergeProgress {
            result: merge.input(Pane::Result).read(app).text().to_string(),
            conflicts: document.conflict_count(),
            open: (0..document.conflict_count()).filter(is_open).collect(),
            selected: selected.map(|index| document.conflicts_before(index)),
        })
    })
}

/// Wait until a merge with so many conflicts is on screen.
pub(in crate::view::panels::tests) fn wait_for_merge(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    conflicts: usize,
) -> MergeProgress {
    shortcuts::wait_until(cx, "the merge on screen", |cx| {
        merge_progress(cx, view).is_some_and(|merge| merge.conflicts == conflicts)
    });
    merge_progress(cx, view).expect("a merge on screen")
}

pub(in crate::view::panels::tests) fn merge_result(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
) -> String {
    merge_progress(cx, view).expect("a merge on screen").result
}

pub(in crate::view::panels::tests) fn selected_conflict(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
) -> Option<usize> {
    merge_progress(cx, view)
        .expect("a merge on screen")
        .selected
}

/// The editor of the result.
pub(in crate::view::panels::tests) fn result_input(
    pane: &DiffRenderer,
    cx: &gpui::App,
) -> gpui::Entity<crate::kit::TextInput> {
    pane.merge_result_input(cx)
        .expect("a merge on screen")
        .clone()
}

pub(in crate::view::panels::tests) fn result_text(pane: &DiffRenderer, cx: &gpui::App) -> String {
    result_input(pane, cx).read(cx).text().to_string()
}

/// Type `text` at the end of the result.
pub(in crate::view::panels::tests) fn type_at_end(
    pane: &DiffRenderer,
    text: &str,
    cx: &mut gpui::App,
) {
    result_input(pane, cx).update(cx, |input, cx| {
        let end = input.text().len();
        input.replace_utf8_range(end..end, text, cx);
    });
}

/// Do something with one conflict, as its buttons and the keys do.
pub(in crate::view::panels::tests) fn pick_conflict(
    pane: &DiffRenderer,
    conflict: usize,
    action: MergeAction,
    cx: &mut gpui::App,
) {
    let merge = pane.merge_view().expect("a merge on screen").clone();
    merge.update(cx, |merge, cx| {
        let document = merge.document().expect("a loaded merge");
        let change = document.conflict(conflict).expect("a conflict there");
        merge.pick(change, action, cx);
    });
}

/// Decide every conflict for Local.
pub(in crate::view::panels::tests) fn take_local(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
) {
    let merge = merge_view(cx, view);
    cx.update(|_, app| merge.update(app, |merge, cx| merge.pick_all(MergeSide::Local, cx)));
    draw_and_drain_test_window(cx);
}

/// What the store has of the open conflict before it read the sides: only the
/// file on disk.
pub(in crate::view::panels::tests) fn without_sides(state: &AppState) -> Arc<AppState> {
    let mut state = state.clone();
    let conflict = &mut state.repos[0].conflict_state;
    let Loadable::Ready(Some(file)) = &mut conflict.conflict_file else {
        panic!("the file is loaded")
    };
    (file.base, file.ours, file.theirs) = (None, None, None);
    (file.base_bytes, file.ours_bytes, file.theirs_bytes) = (None, None, None);
    conflict.conflict_session = None;
    conflict.conflict_rev += 1;
    Arc::new(state)
}

/// The files of a merge window that is open for `path`. `exit_code` gets what
/// the process that asked for it exits with.
pub(in crate::view::panels::tests) fn merge_window(
    path: impl AsRef<std::path::Path>,
    exit_code: &Arc<std::sync::atomic::AtomicI32>,
    cx: &mut gpui::App,
) -> Entity<crate::view::merge_files::MergeFiles> {
    let path = path.as_ref().to_str().expect("a test path in UTF-8");
    crate::view::merge_files::test_support::window_for(path, exit_code, cx)
}

/// What the process that asked for the file on screen exits with when the
/// merge window closes now.
pub(in crate::view::panels::tests) fn closing_code(
    cx: &mut gpui::VisualTestContext,
    renderer: &Entity<DiffRenderer>,
) -> Option<i32> {
    cx.update(|_, app| {
        let files = renderer.read(app).merge_files.as_ref()?;
        files.read(app).closing_code()
    })
}
