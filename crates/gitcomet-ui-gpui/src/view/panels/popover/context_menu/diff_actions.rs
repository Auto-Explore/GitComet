use super::*;

pub(super) fn model(host: &PopoverHost, cx: &gpui::App) -> ContextMenuModel {
    let pane = host.diff_renderer.read(cx);
    let mut model = model_for_diff_actions(
        DiffComparison {
            whitespace: host.diff_whitespace_mode,
            case: host.diff_case_mode,
            layout: host.diff_layout_mode,
        },
        DiffViewToggles {
            reveal_whitespace_chars: host.diff_reveal_whitespace_chars,
            word_wrap: host.diff_word_wrap,
            show_line_numbers: host.diff_show_line_numbers,
            italic_comments: crate::appearance::current(cx).italic_comments,
            lens: host.diff_lens,
        },
    );
    if pane.structural_diff_active() {
        for item in &mut model.items {
            if let ContextMenuItem::Entry {
                action,
                label,
                disabled,
                ..
            } = item
            {
                let syntax_based = match action.as_ref() {
                    ContextMenuAction::SetDiffViewOption(DiffViewOption::Whitespace(_)) => {
                        "Whitespace comparison is syntax-based"
                    }
                    ContextMenuAction::SetDiffViewOption(DiffViewOption::Case(_)) => {
                        "Case comparison is syntax-based"
                    }
                    ContextMenuAction::SetDiffViewOption(DiffViewOption::Layout(_)) => {
                        "Layout comparison is syntax-based"
                    }
                    _ => continue,
                };
                *disabled = true;
                *label = syntax_based.into();
            }
        }
    } else if !pane.is_file_diff_view_active() && !pane.is_collapsed_diff_projection_active() {
        // Git's hunks alone cannot tell where a block starts, inside a
        // string or not, so only a whole file's diff compares layout.
        for item in &mut model.items {
            if let ContextMenuItem::Entry {
                action,
                label,
                disabled,
                ..
            } = item
                && matches!(
                    action.as_ref(),
                    ContextMenuAction::SetDiffViewOption(DiffViewOption::Layout(_))
                )
            {
                *disabled = true;
                *label = "Layout comparison needs full text".into();
            }
        }
    }
    if pane.diff_view != DiffViewMode::Split {
        for item in &mut model.items {
            if let ContextMenuItem::Entry {
                action,
                label,
                disabled,
                ..
            } = item
                && matches!(
                    action.as_ref(),
                    ContextMenuAction::SetDiffViewOption(DiffViewOption::Lens(_))
                )
            {
                *disabled = true;
                *label = "Diff Lens shows in Split view".into();
            }
        }
    }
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
            disabled: false,
            action: Box::new(ContextMenuAction::SetDiffEngineOverride { engine }),
        });
    }
    model
}

/// The diff view's on/off settings the menu shows and flips.
#[derive(Clone, Copy)]
struct DiffViewToggles {
    reveal_whitespace_chars: bool,
    word_wrap: bool,
    show_line_numbers: bool,
    italic_comments: bool,
    lens: bool,
}

fn model_for_diff_actions(
    comparison: DiffComparison,
    toggles: DiffViewToggles,
) -> ContextMenuModel {
    let DiffViewToggles {
        reveal_whitespace_chars,
        word_wrap,
        show_line_numbers,
        italic_comments,
        lens,
    } = toggles;
    let show_whitespace = comparison.whitespace == DiffWhitespaceMode::Show;
    let next_mode = comparison.whitespace.toggled();
    let ignore_case = comparison.case == DiffCaseMode::Ignore;
    let ignore_layout = comparison.layout == DiffLayoutMode::Ignore;

    ContextMenuModel::new(vec![
        ContextMenuItem::Header("Diff actions".into()),
        ContextMenuItem::Separator,
        ContextMenuItem::Entry {
            label: "Show whitespace changes".into(),
            icon: show_whitespace.then_some("icons/check.svg".into()),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::SetDiffViewOption(
                DiffViewOption::Whitespace(next_mode),
            )),
        },
        ContextMenuItem::Entry {
            label: "Ignore case".into(),
            icon: ignore_case.then_some("icons/check.svg".into()),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::SetDiffViewOption(DiffViewOption::Case(
                comparison.case.toggled(),
            ))),
        },
        ContextMenuItem::Entry {
            label: "Ignore layout changes".into(),
            icon: ignore_layout.then_some("icons/check.svg".into()),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::SetDiffViewOption(
                DiffViewOption::Layout(comparison.layout.toggled()),
            )),
        },
        ContextMenuItem::Entry {
            label: "Reveal whitespace characters".into(),
            icon: reveal_whitespace_chars.then_some("icons/check.svg".into()),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::SetDiffViewOption(
                DiffViewOption::RevealWhitespace(!reveal_whitespace_chars),
            )),
        },
        ContextMenuItem::Entry {
            label: "Word wrap".into(),
            icon: word_wrap.then_some("icons/check.svg".into()),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::SetDiffViewOption(
                DiffViewOption::WordWrap(!word_wrap),
            )),
        },
        ContextMenuItem::Entry {
            label: "Show line numbers".into(),
            icon: show_line_numbers.then_some("icons/check.svg".into()),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::SetDiffViewOption(
                DiffViewOption::LineNumbers(!show_line_numbers),
            )),
        },
        ContextMenuItem::Entry {
            label: "Render comments as italic".into(),
            icon: italic_comments.then_some("icons/check.svg".into()),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::SetDiffViewOption(
                DiffViewOption::ItalicComments(!italic_comments),
            )),
        },
        ContextMenuItem::Entry {
            label: "Show Diff Lens".into(),
            icon: lens.then_some("icons/check.svg".into()),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::SetDiffViewOption(DiffViewOption::Lens(
                !lens,
            ))),
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The defaults a new window starts with.
    const LINE_NUMBERS_ONLY: DiffViewToggles = DiffViewToggles {
        reveal_whitespace_chars: false,
        word_wrap: false,
        show_line_numbers: true,
        italic_comments: false,
        lens: false,
    };

    #[test]
    fn model_toggles_whitespace_mode() {
        let model = model_for_diff_actions(DiffWhitespaceMode::Show.into(), LINE_NUMBERS_ONLY);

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

        let model = model_for_diff_actions(DiffWhitespaceMode::Ignore.into(), LINE_NUMBERS_ONLY);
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
            model_for_diff_actions(comparison, LINE_NUMBERS_ONLY)
                .items
                .iter()
                .find_map(|item| match item {
                    ContextMenuItem::Entry {
                        label,
                        icon,
                        action,
                        disabled: false,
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
                ..LINE_NUMBERS_ONLY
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
                    ..LINE_NUMBERS_ONLY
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
                    ..LINE_NUMBERS_ONLY
                },
            )
            .items
            .iter()
            .find_map(|item| match item {
                ContextMenuItem::Entry {
                    label,
                    icon,
                    action,
                    disabled: false,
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
