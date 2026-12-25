use super::*;
use crate::view::panels::MergeMenuAction;
use crate::view::preferences::MergeToolPreferences;
use crate::view::preferences::patch::MergeSetting;

/// Cog-wheel settings menu for the merge tool. Holds the view options that are
/// its own, and those it shares with the diff view.
pub(super) fn model(host: &PopoverHost, cx: &gpui::App) -> ContextMenuModel {
    let pane = host.diff_renderer.read(cx);
    let mut model = model_for_mergetool_settings(
        pane.merge_tool,
        pane.diff_comparison(),
        pane.reveal_whitespace_chars,
        pane.diff_word_wrap,
        pane.store
            .policy
            .allow_annotate
            .then_some(pane.annotate_enabled),
        crate::session_ui::show_marker_map(cx),
        crate::appearance::current(cx).italic_comments,
    );
    model.items.push(merge_layout::submenu(pane));
    model.items.push(diff_actions::engine_submenu(pane));
    model.items.extend(merge_compare::submenu(pane, cx));
    model.items.extend(diff_placement::submenu(pane));
    model.items.push(ContextMenuItem::Separator);
    model.items.extend(ways_back(
        pane.can_restart_merge(cx),
        pane.can_reload_resolution(),
    ));
    model
}

/// The ways back to an earlier state of the merge. The bottom bar has them
/// too when it is wide enough.
fn ways_back(can_restart: bool, can_reload: bool) -> [ContextMenuItem; 2] {
    let entry =
        |label: &'static str, reason: Option<&'static str>, action| ContextMenuItem::Entry {
            label: label.into(),
            icon: None,
            shortcut: None,
            disabled_reason: reason.map(Into::into),
            action: Box::new(ContextMenuAction::Merge(action)),
        };
    [
        entry(
            "Reset conflict markers",
            (!can_restart).then_some("There are no conflict markers to restore."),
            MergeMenuAction::Restart,
        ),
        entry(
            "Reload from disk…",
            (!can_reload).then_some("Nothing is unsaved."),
            MergeMenuAction::Reload,
        ),
    ]
}

/// `blame` is whether that is on, and `None` for files that have none.
fn model_for_mergetool_settings(
    preferences: MergeToolPreferences,
    comparison: DiffComparison,
    reveal_whitespace_chars: bool,
    word_wrap: bool,
    blame: Option<bool>,
    show_marker_map: bool,
    italic_comments: bool,
) -> ContextMenuModel {
    let set = |setting| ContextMenuAction::Merge(MergeMenuAction::Set(setting));
    let toggle = |label: &'static str, is_on: bool, action| ContextMenuItem::Entry {
        label: label.into(),
        icon: is_on.then_some("icons/check.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(action),
    };
    let context = |id: &'static str, mode: DiffContentMode| {
        let collapse = mode == DiffContentMode::Collapsed;
        ContextMenuSegment {
            id: id.into(),
            label: mode.label().into(),
            tooltip: None,
            selected: preferences.collapse_unchanged == collapse,
            action: set(MergeSetting::CollapseUnchanged(collapse)),
        }
    };
    let [whitespace_changes, ignored_case, whitespace_chars, wrapping] =
        diff_actions::text_entries(comparison, reveal_whitespace_chars, word_wrap);
    let blame = ContextMenuItem::Entry {
        label: "Blame".into(),
        icon: (blame == Some(true)).then_some("icons/check.svg".into()),
        shortcut: Some(components::alt_shortcut("B").into()),
        disabled_reason: blame
            .is_none()
            .then_some("This file is not in a Git repository.".into()),
        action: Box::new(ContextMenuAction::Merge(MergeMenuAction::ToggleBlame)),
    };
    ContextMenuModel::new(vec![
        ContextMenuItem::Header("Merge tool settings".into()),
        ContextMenuItem::Separator,
        ContextMenuItem::Segmented {
            label: "Context".into(),
            segments: vec![
                context("merge_menu_full", DiffContentMode::Full),
                context("merge_menu_collapsed", DiffContentMode::Collapsed),
            ],
        },
        ContextMenuItem::Separator,
        toggle(
            "Auto-advance to next unresolved after pick",
            preferences.auto_advance,
            set(MergeSetting::AutoAdvance(!preferences.auto_advance)),
        ),
        whitespace_changes,
        ignored_case,
        whitespace_chars,
        wrapping,
        blame,
        toggle(
            "Show line numbers",
            preferences.show_line_numbers,
            set(MergeSetting::ShowLineNumbers(
                !preferences.show_line_numbers,
            )),
        ),
        diff_actions::marker_map_entry(show_marker_map),
        toggle(
            "Render comments as italic",
            italic_comments,
            ContextMenuAction::SetItalicComments {
                enabled: !italic_comments,
            },
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The action of an entry, and whether it is checked.
    fn entry<'a>(model: &'a ContextMenuModel, name: &str) -> (bool, &'a ContextMenuAction) {
        let entry = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry {
                label,
                icon,
                action,
                ..
            } if label.as_ref() == name => Some((icon.is_some(), action.as_ref())),
            _ => None,
        });
        entry.unwrap_or_else(|| panic!("no `{name}` in {:?}", model.entry_labels()))
    }

    #[test]
    fn options_that_are_on_are_checked_and_switch_off() {
        let set = |setting| ContextMenuAction::Merge(MergeMenuAction::Set(setting));
        for on in [true, false] {
            let preferences = MergeToolPreferences {
                auto_advance: on,
                show_line_numbers: on,
                ..Default::default()
            };
            let comparison = DiffComparison::default();
            let model =
                model_for_mergetool_settings(preferences, comparison, on, on, Some(on), on, on);
            let (is_checked, action) = entry(&model, "Auto-advance to next unresolved after pick");
            assert_eq!(is_checked, on);
            assert!(
                *action == set(MergeSetting::AutoAdvance(!on)),
                "choosing the entry switches it"
            );
            let (is_checked, action) = entry(&model, "Show line numbers");
            assert_eq!(is_checked, on);
            assert!(*action == set(MergeSetting::ShowLineNumbers(!on)));
            let (is_checked, action) = entry(&model, "Render comments as italic");
            assert_eq!(is_checked, on);
            assert!(*action == ContextMenuAction::SetItalicComments { enabled: !on });
        }
    }

    #[test]
    fn the_settings_do_not_resolve_anything() {
        // Whitespace-only conflicts are the user's call, one block at a time;
        // the cog is for view options.
        let model = model_for_mergetool_settings(
            MergeToolPreferences::default(),
            DiffComparison::default(),
            false,
            false,
            None,
            true,
            false,
        );
        let labels = model.entry_labels();
        assert!(
            !labels.iter().any(|label| label.contains("for all")),
            "{labels:?}"
        );
    }
}
