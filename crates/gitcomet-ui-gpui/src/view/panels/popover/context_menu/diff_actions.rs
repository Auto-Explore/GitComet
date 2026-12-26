use super::*;

pub(in super::super) fn model(host: &PopoverHost, cx: &gpui::App) -> ContextMenuModel {
    let pane = host.diff_menu_renderer().read(cx);
    let mut model = model_for_diff_actions(
        pane.diff_comparison(),
        pane.reveal_whitespace_chars,
        pane.diff_word_wrap,
        pane.diff_show_line_numbers,
        crate::session_ui::show_marker_map(cx),
        crate::appearance::current(cx).italic_comments,
    );
    let modes = mode_controls(pane);
    if !modes.is_empty() {
        model
            .items
            .splice(2..2, modes.into_iter().chain([ContextMenuItem::Separator]));
    }
    if pane.structural_diff_active() {
        for item in &mut model.items {
            if let ContextMenuItem::Entry {
                action,
                label,
                disabled_reason,
                ..
            } = item
            {
                let syntax_based = match action.as_ref() {
                    ContextMenuAction::SetDiffWhitespaceMode { .. } => {
                        "Whitespace comparison is syntax-based"
                    }
                    ContextMenuAction::SetDiffCaseMode { .. } => "Case comparison is syntax-based",
                    _ => continue,
                };
                *disabled_reason =
                    Some("Switch to the line-by-line diff engine to change this setting.".into());
                *label = syntax_based.into();
            }
        }
    }
    model.items.extend(diff_placement::submenu(pane));
    model.items.push(ContextMenuItem::Separator);
    model
        .items
        .push(ContextMenuItem::Header("Diff engine".into()));
    model.items.extend(engine_entries(pane));
    model
}

/// What can say how two texts differ, with a tick at the one in use.
fn engine_entries(pane: &DiffRenderer) -> impl Iterator<Item = ContextMenuItem> {
    let engines = DiffEngine::ALL.map(Some);
    [None].into_iter().chain(engines).map(|engine| {
        let label = engine
            .map(|engine| engine.label().to_owned())
            .unwrap_or_else(|| format!("Use default ({})", pane.diff_engine_default.label()));
        ContextMenuItem::Entry {
            label: label.into(),
            icon: (pane.diff_engine_override() == engine).then_some("icons/check.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::SetDiffEngineOverride { engine }),
        }
    })
}

/// The same choice for a merge, where it is only about the marks.
pub(super) fn engine_submenu(pane: &DiffRenderer) -> ContextMenuItem {
    let about = "Marks the changed words. Files are merged line by line.";
    let about = ContextMenuItem::Description(about.into());
    let items = [about].into_iter().chain(engine_entries(pane)).collect();
    ContextMenuItem::submenu(
        "Diff engine",
        "icons/list_tree.svg",
        ContextMenuModel::new(items),
    )
}

fn mode_controls(pane: &DiffRenderer) -> Vec<ContextMenuItem> {
    let mut rows = Vec::new();
    if pane.diff_header_shows_content() {
        rows.push(ContextMenuItem::Segmented {
            label: "Context".into(),
            segments: [
                ("diff_menu_full", DiffContentMode::Full),
                ("diff_menu_collapsed", DiffContentMode::Collapsed),
            ]
            .into_iter()
            .map(|(id, mode)| ContextMenuSegment {
                id: id.into(),
                label: mode.label().into(),
                tooltip: None,
                selected: pane.diff_content_mode == mode,
                action: ContextMenuAction::SetDiffContentMode { mode },
            })
            .collect(),
        });
    }
    if pane.diff_header_shows_layout() {
        rows.push(ContextMenuItem::Segmented {
            label: "Layout".into(),
            segments: [
                ("diff_menu_inline", DiffViewMode::Inline),
                ("diff_menu_split", DiffViewMode::Split),
            ]
            .into_iter()
            .map(|(id, mode)| ContextMenuSegment {
                id: id.into(),
                label: mode.settings_label().into(),
                tooltip: None,
                selected: pane.diff_view == mode,
                action: ContextMenuAction::SetDiffViewMode { mode },
            })
            .collect(),
        });
    }
    rows
}

pub(super) fn marker_map_entry(enabled: bool) -> ContextMenuItem {
    ContextMenuItem::Entry {
        label: "Show marker map".into(),
        icon: enabled.then_some("icons/check.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::SetShowMarkerMap { enabled: !enabled }),
    }
}

/// How the diff view and the merge tool show a text: which changes count,
/// whether its whitespace is to be seen, and what happens to long lines.
pub(super) fn text_entries(
    comparison: DiffComparison,
    reveal_whitespace_chars: bool,
    word_wrap: bool,
) -> [ContextMenuItem; 4] {
    let entry = |label: &'static str, is_on: bool, action| ContextMenuItem::Entry {
        label: label.into(),
        icon: is_on.then_some("icons/check.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(action),
    };
    [
        entry(
            "Show whitespace changes",
            comparison.whitespace == DiffWhitespaceMode::Show,
            ContextMenuAction::SetDiffWhitespaceMode {
                mode: comparison.whitespace.toggled(),
            },
        ),
        entry(
            "Ignore case",
            comparison.case == DiffCaseMode::Ignore,
            ContextMenuAction::SetDiffCaseMode {
                mode: comparison.case.toggled(),
            },
        ),
        entry(
            "Reveal whitespace characters",
            reveal_whitespace_chars,
            ContextMenuAction::SetDiffRevealWhitespaceChars {
                enabled: !reveal_whitespace_chars,
            },
        ),
        entry(
            "Word wrap",
            word_wrap,
            ContextMenuAction::SetDiffWordWrap {
                enabled: !word_wrap,
            },
        ),
    ]
}

fn model_for_diff_actions(
    comparison: DiffComparison,
    reveal_whitespace_chars: bool,
    word_wrap: bool,
    show_line_numbers: bool,
    show_marker_map: bool,
    italic_comments: bool,
) -> ContextMenuModel {
    let [whitespace_changes, ignored_case, whitespace_chars, wrapping] =
        text_entries(comparison, reveal_whitespace_chars, word_wrap);
    ContextMenuModel::new(vec![
        ContextMenuItem::Header("Diff actions".into()),
        ContextMenuItem::Separator,
        whitespace_changes,
        ignored_case,
        whitespace_chars,
        wrapping,
        ContextMenuItem::Entry {
            label: "Show line numbers".into(),
            icon: show_line_numbers.then_some("icons/check.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::SetDiffShowLineNumbers {
                enabled: !show_line_numbers,
            }),
        },
        marker_map_entry(show_marker_map),
        ContextMenuItem::Entry {
            label: "Render comments as italic".into(),
            icon: italic_comments.then_some("icons/check.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::SetItalicComments {
                enabled: !italic_comments,
            }),
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_toggles_whitespace_mode() {
        let model = model_for_diff_actions(
            DiffWhitespaceMode::Show.into(),
            false,
            false,
            true,
            true,
            false,
        );

        assert!(model.items.iter().any(|item| {
            matches!(
                item,
                ContextMenuItem::Entry {
                    label,
                    icon,
                    action,
                    ..
                } if label.as_ref() == "Show whitespace changes"
                    && icon
                        .as_ref()
                        .is_some_and(|icon| icon.as_ref() == "icons/check.svg")
                    && matches!(
                        action.as_ref(),
                        ContextMenuAction::SetDiffWhitespaceMode {
                            mode: DiffWhitespaceMode::Ignore
                        }
                    )
            )
        }));

        let model = model_for_diff_actions(
            DiffWhitespaceMode::Ignore.into(),
            false,
            false,
            true,
            true,
            false,
        );
        assert!(model.items.iter().any(|item| {
            matches!(
                item,
                ContextMenuItem::Entry {
                    label,
                    icon,
                    action,
                    ..
                } if label.as_ref() == "Show whitespace changes"
                    && icon.is_none()
                    && matches!(
                        action.as_ref(),
                        ContextMenuAction::SetDiffWhitespaceMode {
                            mode: DiffWhitespaceMode::Show
                        }
                    )
            )
        }));
    }

    #[test]
    fn model_toggles_case_mode() {
        fn case_entry(case: DiffCaseMode) -> (bool, DiffCaseMode) {
            let comparison = DiffComparison {
                case,
                ..DiffComparison::default()
            };
            model_for_diff_actions(comparison, false, false, true, true, false)
                .items
                .iter()
                .find_map(|item| match item {
                    ContextMenuItem::Entry {
                        label,
                        icon,
                        action,
                        disabled_reason: None,
                        ..
                    } if label.as_ref() == "Ignore case" => match action.as_ref() {
                        ContextMenuAction::SetDiffCaseMode { mode } => {
                            Some((icon.is_some(), *mode))
                        }
                        _ => None,
                    },
                    _ => None,
                })
                .expect("an enabled Ignore case entry")
        }

        // Off by default: unchecked, and choosing it turns it on.
        assert_eq!(
            case_entry(DiffCaseMode::default()),
            (false, DiffCaseMode::Ignore)
        );
        assert_eq!(
            case_entry(DiffCaseMode::Ignore),
            (true, DiffCaseMode::Sensitive)
        );
    }

    #[test]
    fn model_toggles_reveal_whitespace_chars_and_word_wrap() {
        let model = model_for_diff_actions(
            DiffWhitespaceMode::Show.into(),
            true,
            false,
            true,
            true,
            true,
        );

        assert!(model.items.iter().any(|item| {
            matches!(
                item,
                ContextMenuItem::Entry {
                    label,
                    icon,
                    action,
                    ..
                } if label.as_ref() == "Reveal whitespace characters"
                    && icon
                        .as_ref()
                        .is_some_and(|icon| icon.as_ref() == "icons/check.svg")
                    && matches!(
                        action.as_ref(),
                        ContextMenuAction::SetDiffRevealWhitespaceChars { enabled: false }
                    )
            )
        }));
        assert!(model.items.iter().any(|item| {
            matches!(
                item,
                ContextMenuItem::Entry {
                    label,
                    icon,
                    action,
                    ..
                } if label.as_ref() == "Word wrap"
                    && icon.is_none()
                    && matches!(
                        action.as_ref(),
                        ContextMenuAction::SetDiffWordWrap { enabled: true }
                    )
            )
        }));
        assert!(model.items.iter().any(|item| {
            matches!(
                item,
                ContextMenuItem::Entry {
                    label,
                    icon,
                    action,
                    ..
                } if label.as_ref() == "Show line numbers"
                    && icon
                        .as_ref()
                        .is_some_and(|icon| icon.as_ref() == "icons/check.svg")
                    && matches!(
                        action.as_ref(),
                        ContextMenuAction::SetDiffShowLineNumbers { enabled: false }
                    )
            )
        }));
    }

    #[test]
    fn model_toggles_italic_comments() {
        for italic_comments in [false, true] {
            let model = model_for_diff_actions(
                DiffWhitespaceMode::Show.into(),
                false,
                false,
                true,
                true,
                italic_comments,
            );
            assert!(
                model.items.iter().any(|item| {
                    matches!(
                        item,
                        ContextMenuItem::Entry {
                            label,
                            icon,
                            action,
                            ..
                        } if label.as_ref() == "Render comments as italic"
                            && icon.is_some() == italic_comments
                            && matches!(
                                action.as_ref(),
                                ContextMenuAction::SetItalicComments { enabled }
                                    if *enabled != italic_comments
                            )
                    )
                }),
                "italic_comments {italic_comments}"
            );
        }
    }
}
