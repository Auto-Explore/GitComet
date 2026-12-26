//! The files of the merge window: those that are done, the one on screen, and
//! those that come after it.

use super::{ContextMenuAction, ContextMenuItem, ContextMenuModel, DiffRenderer};
use crate::view::merge_files::MergeFileState;
use crate::view::panels::MergeMenuAction;
use gpui::SharedString;

const SAVING: &str = "Saving conflict…";
const GIT_OPENS_IT: &str = "Git opens this file when it is its turn.";

fn entry(
    name: String,
    about: String,
    icon: Option<&'static str>,
    choose: Result<usize, &'static str>,
) -> ContextMenuItem {
    let (index, disabled_reason) = match choose {
        Ok(index) => (index, None),
        Err(reason) => (usize::MAX, Some(SharedString::from(reason))),
    };
    ContextMenuItem::Entry {
        label: format!("{name} ({about})").into(),
        icon: icon.map(Into::into),
        shortcut: None,
        disabled_reason,
        action: Box::new(ContextMenuAction::Merge(MergeMenuAction::ShowFile {
            index,
        })),
    }
}

/// When a file that waits comes: the first one opens next.
fn turn(first: &mut bool) -> String {
    let about = if std::mem::take(first) {
        "opens next"
    } else {
        "waiting"
    };
    about.to_string()
}

fn conflicts_left(pane: &DiffRenderer, cx: &gpui::App) -> String {
    let open = pane.merge_view().and_then(|merge| {
        merge
            .read(cx)
            .document()
            .map(|document| document.open_conflict_count())
    });
    match open {
        None => "on screen".into(),
        Some(0) => "no conflicts left".into(),
        Some(1) => "1 conflict left".into(),
        Some(open) => format!("{open} conflicts left"),
    }
}

pub(super) fn model(pane: &DiffRenderer, cx: &gpui::App) -> ContextMenuModel {
    let Some(files) = pane.merge_files.as_ref() else {
        return ContextMenuModel::new(Vec::new());
    };
    let files = files.read(cx);
    let repo = pane.active_repo();
    let saving = pane.conflict_save_pending().then_some(SAVING);
    let asked_again = if files.are_loose() {
        "Open this file again from the program that sent it."
    } else {
        "Git asks for this file again in its next run."
    };
    let mut first = true;
    let asked = files.files().iter().enumerate().map(|(index, file)| {
        let (about, icon, choose) = match file.state() {
            MergeFileState::Open => (
                conflicts_left(pane, cx),
                Some("icons/arrow_right.svg"),
                Ok(index),
            ),
            MergeFileState::Waiting => (turn(&mut first), None, saving.map_or(Ok(index), Err)),
            MergeFileState::Saved => (
                "saved".to_string(),
                Some("icons/check.svg"),
                Err("This file is saved."),
            ),
            MergeFileState::Closed => (
                "closed without saving".to_string(),
                Some("icons/generic_close.svg"),
                Err(asked_again),
            ),
        };
        entry(files.label(file), about, icon, choose)
    });
    let mut items = vec![ContextMenuItem::Header("Files to merge".into())];
    items.extend(asked);
    items.extend(files.to_come(repo).map(|path| {
        let name = path.display().to_string();
        entry(name, turn(&mut first), None, Err(GIT_OPENS_IT))
    }));
    if files.to_come(repo).next().is_some() {
        items.push(ContextMenuItem::Separator);
        items.push(ContextMenuItem::Description(
            "Each file opens here when Git asks for it.".into(),
        ));
    }
    ContextMenuModel::new(items)
}
