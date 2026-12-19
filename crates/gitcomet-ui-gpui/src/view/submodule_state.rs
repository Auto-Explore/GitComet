//! How a submodule stands, in the words its sidebar row, tooltip and menus
//! share.

use gitcomet_core::domain::{SubmoduleDrift, SubmoduleStatus, SubmoduleSync};
use gpui::SharedString;

/// How loudly a state is shown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum SubmoduleStateTone {
    /// Nothing is wrong, it is just not there yet.
    Plain,
    Warning,
    Danger,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::view) struct SubmoduleState {
    /// Lowercase, as a row's state note: "2 ahead", "changes", "conflict".
    pub(in crate::view) word: SharedString,
    /// The same as a menu's status line: "2 ahead", "Changes", "Conflict".
    pub(in crate::view) menu_line: SharedString,
    pub(in crate::view) tone: SubmoduleStateTone,
}

/// The state worth naming, `None` for a checkout at the recorded commit with
/// nothing changed inside. A checkout that moved and has changes names both,
/// drift first: "1 behind, changes".
pub(in crate::view) fn submodule_state(
    status: SubmoduleStatus,
    sync: Option<SubmoduleSync>,
) -> Option<SubmoduleState> {
    use SubmoduleStateTone::{Danger, Plain, Warning};
    let fixed = |word, menu_line, tone| {
        Some(SubmoduleState {
            word: SharedString::new_static(word),
            menu_line: SharedString::new_static(menu_line),
            tone,
        })
    };
    let has_inner_changes = sync.is_some_and(|sync| sync.has_inner_changes);
    match status {
        SubmoduleStatus::NotInitialized => fixed("not loaded", "Not loaded", Plain),
        SubmoduleStatus::MergeConflict => fixed("conflict", "Conflict", Danger),
        SubmoduleStatus::MissingMapping => fixed("missing mapping", "Missing mapping", Danger),
        SubmoduleStatus::Unknown(_) => fixed("unknown", "Unknown", Warning),
        SubmoduleStatus::UpToDate | SubmoduleStatus::HeadMismatch => {
            if let Some(drift) = sync.and_then(|sync| sync.drift).and_then(drift_word) {
                let word: SharedString = if has_inner_changes {
                    format!("{drift}, changes").into()
                } else {
                    drift
                };
                return Some(SubmoduleState {
                    menu_line: word.clone(),
                    word,
                    tone: Warning,
                });
            }
            if has_inner_changes {
                return fixed("changes", "Changes", Warning);
            }
            // A moved checkout whose commits are not here to count.
            (status == SubmoduleStatus::HeadMismatch)
                .then(|| fixed("head mismatch", "Head mismatch", Warning))
                .flatten()
        }
    }
}

fn drift_word(drift: SubmoduleDrift) -> Option<SharedString> {
    let SubmoduleDrift { ahead, behind } = drift;
    match (ahead, behind) {
        (0, 0) => None,
        (ahead, 0) => Some(format!("{ahead} ahead").into()),
        (0, behind) => Some(format!("{behind} behind").into()),
        (ahead, behind) => Some(format!("{ahead} ahead, {behind} behind").into()),
    }
}

/// The lines that spell the state out in a tooltip, each with its icon.
pub(in crate::view) fn submodule_sync_lines(
    sync: Option<SubmoduleSync>,
) -> Vec<(&'static str, String)> {
    let Some(sync) = sync else {
        return Vec::new();
    };
    let commits = |count: u32| if count == 1 { "commit" } else { "commits" };
    let mut lines = Vec::new();
    if let Some(SubmoduleDrift { ahead, behind }) = sync.drift {
        if ahead > 0 {
            lines.push((
                "icons/arrow_up.svg",
                format!("{ahead} {} ahead of the recorded commit", commits(ahead)),
            ));
        }
        if behind > 0 {
            lines.push((
                "icons/arrow_down.svg",
                format!("{behind} {} behind the recorded commit", commits(behind)),
            ));
        }
    }
    if sync.has_inner_changes {
        lines.push(("icons/pencil.svg", "Uncommitted changes inside".to_owned()));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sync(ahead: u32, behind: u32, has_inner_changes: bool) -> Option<SubmoduleSync> {
        Some(SubmoduleSync {
            drift: Some(SubmoduleDrift { ahead, behind }),
            has_inner_changes,
        })
    }

    fn word(status: SubmoduleStatus, sync: Option<SubmoduleSync>) -> Option<String> {
        submodule_state(status, sync).map(|state| state.word.to_string())
    }

    #[test]
    fn the_state_counts_how_far_the_checkout_moved_or_says_changes() {
        let moved = SubmoduleStatus::HeadMismatch;
        let same = SubmoduleStatus::UpToDate;
        assert_eq!(word(moved, sync(2, 0, false)).as_deref(), Some("2 ahead"));
        assert_eq!(word(moved, sync(0, 1, false)).as_deref(), Some("1 behind"));
        assert_eq!(
            word(moved, sync(2, 1, false)).as_deref(),
            Some("2 ahead, 1 behind")
        );
        assert_eq!(
            word(moved, sync(0, 1, true)).as_deref(),
            Some("1 behind, changes")
        );
        assert_eq!(
            word(moved, sync(2, 1, true)).as_deref(),
            Some("2 ahead, 1 behind, changes")
        );
        assert_eq!(word(same, sync(0, 0, true)).as_deref(), Some("changes"));
        assert_eq!(word(same, sync(0, 0, false)), None);
        assert_eq!(word(same, None), None);
        assert_eq!(word(moved, None).as_deref(), Some("head mismatch"));
        assert_eq!(
            word(moved, Some(SubmoduleSync::default())).as_deref(),
            Some("head mismatch"),
            "commits missing here to count"
        );
        assert_eq!(
            word(SubmoduleStatus::NotInitialized, None).as_deref(),
            Some("not loaded")
        );
        assert_eq!(
            word(SubmoduleStatus::MergeConflict, sync(1, 0, true)).as_deref(),
            Some("conflict")
        );
    }

    #[test]
    fn the_tooltip_spells_out_the_counts_and_changes() {
        let texts = |sync| {
            submodule_sync_lines(sync)
                .into_iter()
                .map(|(_, text)| text)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            texts(sync(1, 3, true)),
            [
                "1 commit ahead of the recorded commit",
                "3 commits behind the recorded commit",
                "Uncommitted changes inside",
            ]
        );
        assert!(submodule_sync_lines(sync(0, 0, false)).is_empty());
        assert!(submodule_sync_lines(None).is_empty());
    }

    #[test]
    fn menu_lines_start_with_a_capital() {
        let line = |status, sync| submodule_state(status, sync).unwrap().menu_line;
        assert_eq!(line(SubmoduleStatus::UpToDate, sync(0, 0, true)), "Changes");
        assert_eq!(
            line(SubmoduleStatus::HeadMismatch, sync(2, 0, false)),
            "2 ahead"
        );
        assert_eq!(line(SubmoduleStatus::HeadMismatch, None), "Head mismatch");
        assert_eq!(
            line(SubmoduleStatus::HeadMismatch, sync(1, 0, true)),
            "1 ahead, changes"
        );
    }
}
