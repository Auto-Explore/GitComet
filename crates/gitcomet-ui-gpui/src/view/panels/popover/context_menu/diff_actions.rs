use super::*;

pub(in super::super) fn model(host: &PopoverHost, cx: &gpui::App) -> ContextMenuModel {
    let pane = host.diff_menu_renderer().read(cx);
    let mut model = model_for_diff_actions(
        pane.diff_comparison,
        DiffViewToggles {
            reveal_whitespace_chars: pane.reveal_whitespace_chars,
            word_wrap: pane.diff_word_wrap,
            show_line_numbers: pane.diff_show_line_numbers,
            show_marker_map: crate::session_ui::show_marker_map(cx),
            italic_comments: crate::appearance::current(cx).italic_comments,
            lens: pane.diff_lens.enabled,
        },
    );
    let modes = mode_controls(pane);
    if !modes.is_empty() {
        model
            .items
            .splice(2..2, modes.into_iter().chain([ContextMenuItem::Separator]));
    }
    // The stream's header owns the settings, but its files own the rows.
    let viewed = pane
        .stream_body()
        .and_then(|stream| stream.read(cx).viewed_text_renderer());
    let body = viewed.as_ref().map_or(pane, |renderer| renderer.read(cx));
    for item in &mut model.items {
        if let ContextMenuItem::Entry {
            action,
            label,
            disabled_reason,
            ..
        } = item
            && let ContextMenuAction::SetDiffViewOption(option) = action.as_ref()
            && let Some((description, reason)) = unavailable_option(body, *option)
        {
            *label = description.into();
            *disabled_reason = Some(reason.into());
        }
    }
    model.items.extend(diff_placement::submenu(pane));
    model.items.push(ContextMenuItem::Separator);
    model
        .items
        .push(ContextMenuItem::Header("Diff engine".into()));
    for engine in [
        None,
        Some(DiffEngine::LineByLine),
        Some(DiffEngine::Difftastic),
    ] {
        let label = engine
            .map(|engine| engine.label().to_owned())
            .unwrap_or_else(|| format!("Use default ({})", pane.diff_engine_default.label()));
        model.items.push(ContextMenuItem::Entry {
            label: label.into(),
            icon: (pane.diff_engine_override() == engine).then_some("icons/check.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::SetDiffEngineOverride { engine }),
        });
    }
    model
}

fn unavailable_option(
    pane: &DiffRenderer,
    option: DiffViewOption,
) -> Option<(&'static str, &'static str)> {
    if pane.structural_diff_active() {
        let description = match option {
            DiffViewOption::Whitespace(_) => Some("Whitespace comparison is syntax-based"),
            DiffViewOption::Case(_) => Some("Case comparison is syntax-based"),
            DiffViewOption::Layout(_) => Some("Layout comparison is syntax-based"),
            _ => None,
        };
        if let Some(description) = description {
            return Some((
                description,
                "Switch to the line-by-line diff engine to change this setting.",
            ));
        }
    }
    match option {
        // Git's hunks alone cannot tell whether a block starts inside a string.
        DiffViewOption::Layout(_) if !pane.lists_file_diff_rows() => Some((
            "Layout comparison needs full text",
            "Open a file with both sides available to compare layout changes.",
        )),
        DiffViewOption::Lens(_) if pane.diff_view != DiffViewMode::Split => Some((
            "Diff Lens shows in Split view",
            "Switch to Split view to see the active row's old and new lines.",
        )),
        _ => None,
    }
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

fn toggle(label: &'static str, enabled: bool, option: DiffViewOption) -> ContextMenuItem {
    ContextMenuItem::Entry {
        label: label.into(),
        icon: enabled.then_some("icons/check.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::SetDiffViewOption(option)),
    }
}

pub(super) fn marker_map_entry(enabled: bool) -> ContextMenuItem {
    toggle(
        "Show marker map",
        enabled,
        DiffViewOption::MarkerMap(!enabled),
    )
}

/// The diff view's on/off settings the menu shows and flips.
#[derive(Clone, Copy)]
struct DiffViewToggles {
    reveal_whitespace_chars: bool,
    word_wrap: bool,
    show_line_numbers: bool,
    show_marker_map: bool,
    italic_comments: bool,
    lens: bool,
}

fn model_for_diff_actions(
    comparison: DiffComparison,
    toggles: DiffViewToggles,
) -> ContextMenuModel {
    ContextMenuModel::new(vec![
        ContextMenuItem::Header("Diff actions".into()),
        ContextMenuItem::Separator,
        toggle(
            "Show whitespace changes",
            comparison.whitespace == DiffWhitespaceMode::Show,
            DiffViewOption::Whitespace(comparison.whitespace.toggled()),
        ),
        toggle(
            "Ignore case",
            comparison.case == DiffCaseMode::Ignore,
            DiffViewOption::Case(comparison.case.toggled()),
        ),
        toggle(
            "Ignore layout changes",
            comparison.layout == DiffLayoutMode::Ignore,
            DiffViewOption::Layout(comparison.layout.toggled()),
        ),
        toggle(
            "Reveal whitespace characters",
            toggles.reveal_whitespace_chars,
            DiffViewOption::RevealWhitespace(!toggles.reveal_whitespace_chars),
        ),
        toggle(
            "Word wrap",
            toggles.word_wrap,
            DiffViewOption::WordWrap(!toggles.word_wrap),
        ),
        toggle(
            "Show line numbers",
            toggles.show_line_numbers,
            DiffViewOption::LineNumbers(!toggles.show_line_numbers),
        ),
        marker_map_entry(toggles.show_marker_map),
        toggle(
            "Render comments as italic",
            toggles.italic_comments,
            DiffViewOption::ItalicComments(!toggles.italic_comments),
        ),
        toggle(
            "Show Diff Lens",
            toggles.lens,
            DiffViewOption::Lens(!toggles.lens),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The defaults a new window starts with.
    const DEFAULT_TOGGLES: DiffViewToggles = DiffViewToggles {
        reveal_whitespace_chars: false,
        word_wrap: false,
        show_line_numbers: true,
        show_marker_map: true,
        italic_comments: false,
        lens: false,
    };

    #[test]
    fn model_toggles_whitespace_mode() {
        let model = model_for_diff_actions(DiffWhitespaceMode::Show.into(), DEFAULT_TOGGLES);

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
                        ContextMenuAction::SetDiffViewOption(DiffViewOption::Whitespace(
                            DiffWhitespaceMode::Ignore
                        ))
                    )
            )
        }));

        let model = model_for_diff_actions(DiffWhitespaceMode::Ignore.into(), DEFAULT_TOGGLES);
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
                        ContextMenuAction::SetDiffViewOption(DiffViewOption::Whitespace(
                            DiffWhitespaceMode::Show
                        ))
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
            model_for_diff_actions(comparison, DEFAULT_TOGGLES)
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
                        ContextMenuAction::SetDiffViewOption(DiffViewOption::Case(mode)) => {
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
            DiffViewToggles {
                reveal_whitespace_chars: true,
                ..DEFAULT_TOGGLES
            },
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
                        ContextMenuAction::SetDiffViewOption(DiffViewOption::RevealWhitespace(
                            false
                        ))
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
                        ContextMenuAction::SetDiffViewOption(DiffViewOption::WordWrap(true))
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
                        ContextMenuAction::SetDiffViewOption(DiffViewOption::LineNumbers(false))
                    )
            )
        }));
    }

    #[test]
    fn model_toggles_italic_comments() {
        for italic_comments in [false, true] {
            let model = model_for_diff_actions(
                DiffWhitespaceMode::Show.into(),
                DiffViewToggles {
                    italic_comments,
                    ..DEFAULT_TOGGLES
                },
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
                                ContextMenuAction::SetDiffViewOption(DiffViewOption::ItalicComments(
                                    enabled
                                ))
                                    if *enabled != italic_comments
                            )
                    )
                }),
                "italic_comments {italic_comments}"
            );
        }
    }

    /// The Diff Lens is off until chosen (#872); the entry toggles it.
    #[test]
    fn model_toggles_the_diff_lens() {
        fn lens_entry(lens: bool) -> (bool, bool) {
            model_for_diff_actions(
                DiffComparison::default(),
                DiffViewToggles {
                    lens,
                    ..DEFAULT_TOGGLES
                },
            )
            .items
            .iter()
            .find_map(|item| match item {
                ContextMenuItem::Entry {
                    label,
                    icon,
                    action,
                    disabled_reason: None,
                    ..
                } if label.as_ref() == "Show Diff Lens" => match action.as_ref() {
                    ContextMenuAction::SetDiffViewOption(DiffViewOption::Lens(enabled)) => {
                        Some((icon.is_some(), *enabled))
                    }
                    _ => None,
                },
                _ => None,
            })
            .expect("an enabled Show Diff Lens entry")
        }

        assert_eq!(lens_entry(false), (false, true));
        assert_eq!(lens_entry(true), (true, false));
    }
}
