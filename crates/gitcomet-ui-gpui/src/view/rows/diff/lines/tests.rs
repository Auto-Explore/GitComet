use super::super::headers::{
    collapsed_hunk_header_colors, collapsed_hunk_header_row_height,
    collapsed_hunk_reveal_button_size,
};
use super::*;
use crate::view::with_alpha;
use gpui::px;

#[test]
fn moved_and_changed_fills_follow_text_order_for_padding() {
    let theme = AppTheme::gitcomet_dark();
    let fills = line_word_fills(
        theme,
        4,
        &"\tmove(edit)".into(),
        std::slice::from_ref(&(6..10)),
        &[1..5, 10..11],
        Some(crate::theme::DiffColorKind::Added),
    );
    assert_eq!(
        fills
            .iter()
            .map(|fill| fill.range.clone())
            .collect::<Vec<_>>(),
        [4..8, 9..13, 13..14],
    );
    assert_eq!(fills[0].color, theme.colors.diff.modified.word_background);
    assert_eq!(fills[1].color, theme.colors.diff.added.word_background);
}

/// Every bundled theme in each diff palette.
fn bundled_themes_in_each_palette() -> Vec<(String, AppTheme)> {
    crate::theme::bundled_theme_keys()
        .into_iter()
        .flat_map(|(key, _)| {
            crate::appearance::DiffPalette::ALL.map(|diff_palette| {
                let theme = AppTheme::from_key(&key)
                    .expect("bundled theme should load")
                    .with_appearance(crate::appearance::Appearance {
                        diff_palette,
                        ..crate::appearance::Appearance::default()
                    });
                (format!("{key} {}", diff_palette.key()), theme)
            })
        })
        .collect()
}

#[test]
fn changed_code_keeps_the_editor_foreground_and_colored_line_numbers() {
    for (name, theme) in bundled_themes_in_each_palette() {
        for (kind, gutter) in [
            (DiffLineKind::Add, theme.colors.diff.added.foreground),
            (DiffLineKind::Remove, theme.colors.diff.removed.foreground),
        ] {
            for highlight in [ChangeHighlight::Line, ChangeHighlight::Tokens] {
                let colors = highlight.colors(theme, kind, None, false, None);
                assert_eq!(colors.fg, theme.colors.editor.foreground, "{name} {kind:?}");
                assert_eq!(colors.gutter, gutter, "{name} {kind:?}");
            }
        }
    }
}

/// A tinted row is marked by tinted line-number cells in its colour set,
/// focused or not, and no edge bar; a context row, and a row Difftastic
/// leaves untinted, by neither.
#[test]
fn tinted_rows_carry_tinted_line_number_cells_and_no_edge_bar() {
    for (name, theme) in bundled_themes_in_each_palette() {
        let editor = theme.colors.editor.background;
        for (kind, set) in [
            (DiffLineKind::Add, theme.colors.diff.added),
            (DiffLineKind::Remove, theme.colors.diff.removed),
        ] {
            let cells = crate::theme::composite_over(editor, set.gutter_background);
            for column in [None, Some(SplitColumn::Left), Some(SplitColumn::Right)] {
                for selected in [false, true] {
                    let colors = ChangeHighlight::Line.colors(theme, kind, column, selected, None);
                    assert_eq!(colors.bar, None, "{name} {kind:?}");
                    assert_eq!(colors.gutter_bg, Some(cells), "{name} {kind:?}");
                    assert_eq!(cells.alpha, 1.0, "{name} {kind:?}: cells must be opaque");
                }
            }
            let tokens = ChangeHighlight::Tokens.colors(theme, kind, None, false, None);
            assert_eq!(
                (tokens.bar, tokens.gutter_bg),
                (None, None),
                "{name} {kind:?}"
            );
        }
        for kind in [
            DiffLineKind::Context,
            DiffLineKind::Header,
            DiffLineKind::Hunk,
        ] {
            let colors = ChangeHighlight::Line.colors(theme, kind, None, false, None);
            assert_eq!(
                (colors.bar, colors.gutter_bg),
                (None, None),
                "{name} {kind:?}"
            );
        }
    }
}

/// A tinted row's focused fill sits close to its tint by design, so the
/// focused row is found by its outline, which must stand off the row and its
/// line-number cells.
#[test]
fn a_focused_tinted_row_outline_stands_off_its_row_and_line_number_cells() {
    const NON_TEXT: f32 = 3.0;
    for (name, theme) in bundled_themes_in_each_palette() {
        for kind in [DiffLineKind::Add, DiffLineKind::Remove] {
            let colors = ChangeHighlight::Line.colors(theme, kind, None, true, None);
            let outline = diff_canvas::DiffRowSurface::Line(colors).focus_outline(theme);
            let cells = colors.gutter_bg.expect("a tinted row tints its cells");
            for (under, fill) in [("row", colors.bg), ("cells", cells)] {
                let ratio = crate::theme::contrast_ratio(outline, fill);
                assert!(
                    ratio >= NON_TEXT,
                    "{name} {kind:?}: outline {ratio:.2}:1 on its {under}"
                );
            }
        }
    }
}

/// A host's tint is the whole row's: the line-number cells do not keep
/// the theme's tint beside it. The focused row shows its own fill and cells.
#[test]
fn a_hosted_tint_takes_the_line_number_cells() {
    let theme = AppTheme::gitcomet_dark();
    let tint = gpui::rgba(0x224466ff);
    for kind in [DiffLineKind::Add, DiffLineKind::Remove] {
        let tinted = ChangeHighlight::Line.colors(theme, kind, None, false, Some(tint));
        assert_eq!((tinted.bg, tinted.gutter_bg), (tint, None), "{kind:?}");
        let focused = ChangeHighlight::Line.colors(theme, kind, None, true, Some(tint));
        assert_eq!(focused.bg, focused_diff_line_bg(theme, kind), "{kind:?}");
        assert!(focused.gutter_bg.is_some(), "{kind:?}");
    }
}

#[test]
fn whole_file_colors_only_mark_the_present_sides_border() {
    use DiffPreviewTextSide::{New, Old};
    use SplitColumn::{Left, Right};

    for (name, theme) in bundled_themes_in_each_palette() {
        let neutral = diff_line_colors(theme, DiffLineKind::Context);
        for (side, kind, present, missing, color) in [
            (
                New,
                DiffLineKind::Add,
                Right,
                Left,
                theme.colors.diff.added.foreground,
            ),
            (
                Old,
                DiffLineKind::Remove,
                Left,
                Right,
                theme.colors.diff.removed.foreground,
            ),
        ] {
            let style = ChangeHighlight::Gutter(side);
            for column in [None, Some(present)] {
                let colors = style.colors(theme, kind, column, false, None);
                assert_eq!((colors.bg, colors.fg, colors.gutter), neutral, "{name}");
                assert_eq!(colors.bar, Some(color), "{name}");
                assert_eq!(colors.gutter_bg, None, "{name}");
                let focused = style.colors(theme, kind, column, true, None);
                assert_eq!(
                    focused.bg,
                    focused_diff_line_bg(theme, DiffLineKind::Context)
                );
                assert_eq!(focused.bar, Some(color), "{name}");
            }
            let empty = style.colors(theme, kind, Some(missing), false, None);
            assert_eq!(empty.bg, neutral.0);
            assert!(empty.bar.is_none());
        }
    }
}

/// Collapsed hunk headers and split meta rows are painted with the editor
/// font, so their boxes have to follow it or the text clips.
#[test]
fn diff_rows_grow_with_the_editor_font() {
    let theme = |editor_font_size_px| {
        AppTheme::gitcomet_dark().with_appearance(crate::appearance::Appearance {
            editor_font_size_px,
            ..crate::appearance::Appearance::default()
        })
    };

    for percent in [100, 150] {
        let small = collapsed_hunk_header_row_height(theme(8), percent);
        let default = collapsed_hunk_header_row_height(theme(13), percent);
        let large = collapsed_hunk_header_row_height(theme(32), percent);

        assert!(small < default && default < large, "at {percent}%");
        assert!(
            large >= theme(32).editor_font_size(percent),
            "the row must clear the glyphs it paints at {percent}%"
        );
    }
}

/// The chevron tracks the editor row it sits in, not the UI density, and
/// stops growing before a large editor font turns it into a slab.
#[test]
fn collapsed_hunk_reveal_buttons_track_the_editor_row_and_cap_out() {
    let at = |editor_font_size_px: u32, density, percent| {
        collapsed_hunk_reveal_button_size(
            AppTheme::gitcomet_dark().with_appearance(crate::appearance::Appearance {
                editor_font_size_px,
                density,
                ..crate::appearance::Appearance::default()
            }),
            percent,
        )
    };
    use crate::appearance::UiDensity::{Comfortable, Compact};

    assert!(at(8, Compact, 100) < at(13, Compact, 100));
    assert!(at(13, Compact, 100) < at(100, Compact, 100));
    assert_eq!(at(32, Compact, 100), at(13, Compact, 100).max(px(24.0)));
    assert_eq!(
        at(13, Compact, 100),
        at(13, Comfortable, 100),
        "the diff body follows the editor font, not the density"
    );
    assert_eq!(at(13, Compact, 200), at(13, Compact, 100) * 2.0);

    for size in [8, 13, 32] {
        assert!(
            at(size, Compact, 100)
                <= AppTheme::gitcomet_dark()
                    .with_appearance(crate::appearance::Appearance {
                        editor_font_size_px: size,
                        ..crate::appearance::Appearance::default()
                    })
                    .editor_row_height(100),
            "the chevron must never outgrow its row at {size}px"
        );
    }
}

#[test]
fn focused_diff_row_backgrounds_are_semantic_and_not_text_selection() {
    for (key, _) in crate::theme::bundled_theme_keys() {
        let theme = AppTheme::from_key(&key).expect("bundled theme should load");
        let text_selection_bg = with_alpha(
            theme.colors.accent.foreground,
            if theme.is_dark { 0.28 } else { 0.18 },
        );
        let add_focus = focused_diff_line_bg(theme, DiffLineKind::Add);
        let remove_focus = focused_diff_line_bg(theme, DiffLineKind::Remove);
        let neutral_focus = focused_diff_line_bg(theme, DiffLineKind::Context);
        let (add_bg, _, _) = diff_line_colors(theme, DiffLineKind::Add);
        let (remove_bg, _, _) = diff_line_colors(theme, DiffLineKind::Remove);
        let (context_bg, _, _) = diff_line_colors(theme, DiffLineKind::Context);

        // The focused row is the diff palette's own token flattened onto
        // the editor surface, not a tint mixed from the status palette.
        // Canvas-backed rows reuse the result, so it must already be opaque.
        assert_eq!(
            add_focus,
            crate::theme::composite_over(
                theme.colors.editor.background,
                theme.colors.diff.added.focused_background,
            )
        );
        assert_eq!(
            remove_focus,
            crate::theme::composite_over(
                theme.colors.editor.background,
                theme.colors.diff.removed.focused_background,
            )
        );
        assert_eq!(
            add_bg,
            crate::theme::composite_over(
                theme.colors.editor.background,
                theme.colors.diff.added.background,
            )
        );
        assert_eq!(
            remove_bg,
            crate::theme::composite_over(
                theme.colors.editor.background,
                theme.colors.diff.removed.background,
            )
        );
        for background in [
            add_bg,
            remove_bg,
            context_bg,
            add_focus,
            remove_focus,
            neutral_focus,
        ] {
            assert_eq!(
                background.alpha, 1.0,
                "diff row backgrounds passed to the canvas must be opaque"
            );
        }

        assert_ne!(add_focus, text_selection_bg);
        assert_ne!(remove_focus, text_selection_bg);
        assert_ne!(neutral_focus, text_selection_bg);
        assert_ne!(neutral_focus, theme.colors.diff.modified.focused_background);
        assert_ne!(add_focus, add_bg);
        assert_ne!(remove_focus, remove_bg);
        assert_ne!(neutral_focus, context_bg);
        assert_ne!(add_focus, remove_focus);
        assert_ne!(add_focus, neutral_focus);
        assert_ne!(remove_focus, neutral_focus);

        let (collapsed_focus, _) = collapsed_hunk_header_colors(theme, true);
        let collapsed_focus = collapsed_focus.expect("a focused separator paints the wash");
        let expected_collapsed_focus = with_alpha(
            theme.colors.accent.foreground,
            if theme.is_dark { 0.22 } else { 0.16 },
        );
        assert_eq!(collapsed_focus, expected_collapsed_focus);
        assert_ne!(collapsed_focus, add_focus);
        assert_ne!(collapsed_focus, remove_focus);
        assert_ne!(collapsed_focus, neutral_focus);
        assert_ne!(collapsed_focus, text_selection_bg);
    }
}

#[test]
fn collapsed_hunk_headers_use_uniform_diff_row_height() {
    for ui_scale_percent in [75, 100, 125, 150, 200] {
        assert_eq!(
            collapsed_hunk_header_row_height(AppTheme::gitcomet_dark(), ui_scale_percent),
            AppTheme::gitcomet_dark().editor_row_height(ui_scale_percent)
        );
    }
}

#[test]
fn collapsed_hunk_headers_paint_no_fill_unless_focused() {
    for (key, _) in crate::theme::bundled_theme_keys() {
        let theme = AppTheme::from_key(&key).expect("bundled theme should load");
        assert_eq!(
            collapsed_hunk_header_colors(theme, false),
            (None, theme.colors.foreground.placeholder),
            "{key}"
        );
        let (focused_bg, focused_fg) = collapsed_hunk_header_colors(theme, true);
        assert!(focused_bg.is_some(), "{key}");
        assert_eq!(focused_fg, theme.colors.foreground.secondary, "{key}");
    }
}
