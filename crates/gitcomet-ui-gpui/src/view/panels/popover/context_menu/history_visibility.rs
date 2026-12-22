use super::{ContextMenuAction, ContextMenuItem, RepoId, RepoState, SharedString};
use crate::view::hidden_from_history::{
    HIDE_FROM_HISTORY, SHOW_IN_HISTORY, hidden_from_history_note,
};
use gitcomet_core::hidden_branches::{HiddenBranch, HiddenBranchKind};
use gitcomet_state::model::HiddenFromHistory;

pub(super) fn remote_entry(
    repo_id: RepoId,
    repo: Option<&RepoState>,
    remote: &str,
) -> ContextMenuItem {
    let hidden = repo.is_some_and(|repo| repo.hidden_from_history().remotes.contains(remote));
    let target = HiddenFromHistory {
        remotes: [remote.to_owned()].into(),
        ..Default::default()
    };
    entry(repo_id, target, hidden, HIDE_FROM_HISTORY.into(), None)
}

/// The entry for a branch or a folder. `filtered`: the sidebar shows only the
/// folder's matching branches, while the entry hides all of them.
pub(super) fn branch_entry(
    repo_id: RepoId,
    repo: Option<&RepoState>,
    target: HiddenBranch,
    filtered: bool,
) -> ContextMenuItem {
    let hide_label = if filtered {
        format!("Hide all of {} from history graph", target.label()).into()
    } else {
        HIDE_FROM_HISTORY.into()
    };
    let (remote, path) = (target.remote.as_deref(), target.path.as_str());
    let (hidden, disabled_reason) = repo.map_or((false, None), |repo| {
        let from_history = repo.hidden_from_history();
        let hidden = from_history
            .branches
            .find(remote, path, target.kind)
            .is_some();
        let checked_out =
            target.kind == HiddenBranchKind::Branch && repo.is_checked_out(remote, path);
        let reason = if checked_out {
            (!hidden).then(|| "The checked-out branch is always shown.".into())
        } else {
            from_history
                .above(remote, path)
                .map(|above| hidden_from_history_note(&above.label()).into())
        };
        (hidden, reason)
    });
    entry(repo_id, target.into(), hidden, hide_label, disabled_reason)
}

fn entry(
    repo_id: RepoId,
    entries: HiddenFromHistory,
    hidden: bool,
    hide_label: SharedString,
    disabled_reason: Option<SharedString>,
) -> ContextMenuItem {
    ContextMenuItem::Entry {
        label: if hidden {
            SHOW_IN_HISTORY.into()
        } else {
            hide_label
        },
        icon: Some(
            if hidden {
                "icons/eye.svg"
            } else {
                "icons/eye_off.svg"
            }
            .into(),
        ),
        shortcut: None,
        disabled_reason,
        action: Box::new(ContextMenuAction::SetHistoryVisibility {
            repo_id,
            entries,
            hidden: !hidden,
        }),
    }
}

/// How much is hidden, and the one entry that shows all of it.
pub(super) fn section(repo_id: RepoId, hidden: &HiddenFromHistory) -> Vec<ContextMenuItem> {
    if hidden.is_empty() {
        return Vec::new();
    }
    vec![
        ContextMenuItem::Separator,
        ContextMenuItem::Header(format!("Hidden from graph: {}", hidden.len()).into()),
        ContextMenuItem::Entry {
            label: "Show all".into(),
            icon: Some("icons/eye.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::SetHistoryVisibility {
                repo_id,
                entries: hidden.clone(),
                hidden: false,
            }),
        },
    ]
}
