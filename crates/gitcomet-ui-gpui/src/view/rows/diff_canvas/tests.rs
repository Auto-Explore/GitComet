use super::*;

fn rgba(r: f32, g: f32, b: f32) -> gpui::Rgba {
    gpui::Rgba::new(r, g, b, 1.0)
}

/// `gpui` shapes a line by splitting the text at each run boundary, so a
/// run that ends inside a multi-byte character aborts the process in
/// `str::split_at`. This pins the diff canvas to the shared guard: without
/// it, a highlight pointing into a character reaches `shape_line` as a
/// run length that splits it.
#[test]
fn compute_runs_never_splits_a_multibyte_char() {
    let text = "— dash — end";
    let style = TextStyle::default();
    let bold = HighlightStyle {
        font_weight: Some(gpui::FontWeight::BOLD),
        ..HighlightStyle::default()
    };

    for highlights in [
        // Inside the leading em dash, from both sides.
        vec![(0..1, bold)],
        vec![(1..3, bold)],
        vec![(2..4, bold)],
        // Inside the second em dash, after valid text.
        vec![(0..2, bold), (7..9, bold)],
        // Past the end, overlapping, and out of order.
        vec![(5..99, bold)],
        vec![(0..6, bold), (2..4, bold)],
        vec![(6..9, bold), (0..3, bold)],
        vec![],
    ] {
        let runs = compute_runs(text, &style, &highlights);
        let total: usize = runs.iter().map(|run| run.len).sum();
        assert_eq!(
            total,
            text.len(),
            "runs must tile the text for {highlights:?}"
        );

        let mut rest = text;
        for run in &runs {
            assert!(
                rest.is_char_boundary(run.len),
                "run of {} bytes splits a character in {rest:?} for {highlights:?}",
                run.len
            );
            rest = &rest[run.len..];
        }
    }
}

pub(super) fn test_bounds(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
}

#[test]
fn row_bg_fill_bounds_overdraws_bottom_without_changing_origin_or_width() {
    let bounds = test_bounds(4.0, 8.0, 120.0, 20.0);
    let painted = row_bg_fill_bounds(bounds);

    assert_eq!(painted.origin, bounds.origin);
    assert_eq!(painted.size.width, bounds.size.width);
    assert_eq!(
        painted.size.height,
        bounds.size.height + px(DIFF_ROW_BACKGROUND_OVERDRAW_PX)
    );
}

fn row_colors(bg: gpui::Rgba) -> DiffRowColors {
    DiffRowColors {
        bg,
        fg: rgba(1.0, 1.0, 1.0),
        gutter: rgba(1.0, 1.0, 1.0),
        gutter_bg: None,
        bar: None,
    }
}

#[test]
fn diff_row_canvas_revision_key_tracks_rendered_payload() {
    let two = DiffLineNumbers {
        cells: LineNumberCells::Both,
        old: Some(1),
        new: Some(2),
    };
    let one = DiffLineNumbers {
        cells: LineNumberCells::One,
        ..two
    };
    let hidden = DiffLineNumbers {
        cells: LineNumberCells::Hidden,
        ..two
    };
    assert_eq!(two.labels(), [Some(1), Some(2)]);
    assert_eq!(one.labels(), [Some(2), None]);
    assert_eq!(hidden.labels(), [None, None]);
    assert_eq!(
        DiffLineNumbers { new: None, ..one }.labels(),
        [Some(1), None]
    );

    let colors = row_colors(rgba(0.0, 0.0, 0.0));
    let line = DiffRowSurface::Line(colors);
    let key = |numbers, surface, text_hash, highlights_hash| {
        diff_row_canvas_revision_key(numbers, surface, &[], text_hash, highlights_hash)
    };
    let base = key(two, line, 11, 17);
    assert_eq!(base, key(two, line, 11, 17));
    for marked in [
        DiffRowColors {
            bar: Some(rgba(0.0, 1.0, 0.0)),
            ..colors
        },
        DiffRowColors {
            gutter_bg: Some(rgba(0.0, 1.0, 0.0)),
            ..colors
        },
        row_colors(rgba(1.0, 0.0, 0.0)),
    ] {
        assert_ne!(base, key(two, DiffRowSurface::Line(marked), 11, 17));
    }
    // The same colour as an edge bar or as the cells' tint paints differently.
    assert_ne!(
        key(
            two,
            DiffRowSurface::Line(DiffRowColors {
                bar: Some(rgba(0.0, 1.0, 0.0)),
                ..colors
            }),
            11,
            17
        ),
        key(
            two,
            DiffRowSurface::Line(DiffRowColors {
                gutter_bg: Some(rgba(0.0, 1.0, 0.0)),
                ..colors
            }),
            11,
            17
        )
    );
    assert_ne!(base, key(two, DiffRowSurface::Filler, 11, 17));
    assert_ne!(base, key(one, line, 11, 17));
    assert_ne!(base, key(hidden, line, 11, 17));
    for numbers in [
        DiffLineNumbers {
            old: Some(3),
            ..two
        },
        DiffLineNumbers {
            new: Some(3),
            ..two
        },
    ] {
        assert_ne!(base, key(numbers, line, 11, 17));
    }
    assert_ne!(base, key(two, line, 12, 17));
    assert_ne!(base, key(two, line, 11, 18));

    let fill = |range, color| DiffWordFill { range, color };
    let filled = |fills: &[DiffWordFill]| diff_row_canvas_revision_key(two, line, fills, 11, 17);
    let red = rgba(1.0, 0.0, 0.0);
    assert_ne!(base, filled(&[fill(2..4, red)]));
    assert_ne!(filled(&[fill(2..4, red)]), filled(&[fill(2..5, red)]));
    assert_ne!(
        filled(&[fill(2..4, red)]),
        filled(&[fill(2..4, rgba(0.0, 0.0, 1.0))])
    );
}

fn plain_line(text: &str) -> gitcomet_core::file_diff::FileDiffLineText {
    text.into()
}

#[test]
fn word_fills_merge_touching_ranges_and_keep_separated_ones() {
    let color = rgba(1.0, 0.0, 0.0);
    let mut fills = Vec::new();
    // `rows::DiffWrapMetrics` arrives as three touching ranges.
    diff_word_fills(
        4,
        &plain_line("metrics: rows::DiffWrapMetrics,"),
        &[0..7, 9..13, 13..15, 15..30],
        color,
        &mut fills,
    );
    assert_eq!(
        fills,
        [
            DiffWordFill { range: 0..7, color },
            DiffWordFill {
                range: 9..30,
                color
            },
        ]
    );
}

#[test]
fn word_fills_count_a_line_as_displayed_and_never_merge_across_colours() {
    let (red, amber) = (rgba(1.0, 0.0, 0.0), rgba(1.0, 0.7, 0.0));
    let line = plain_line("\tab\tcd");
    let mut fills = Vec::new();
    // Each tab is shown four columns wide: `ab` at 4..6, `cd` at 8..10.
    diff_word_fills(4, &line, std::slice::from_ref(&(1..3)), red, &mut fills);
    diff_word_fills(4, &line, &[3..6, 6..6], amber, &mut fills);
    assert_eq!(
        fills,
        [
            DiffWordFill {
                range: 4..6,
                color: red
            },
            DiffWordFill {
                range: 6..10,
                color: amber
            },
        ]
    );
}

#[test]
fn filler_hatch_joins_stacked_rows_at_every_scale() {
    for (row_height, ui_scale_percent, scale) in [
        (22.0, 100, 1.0),
        (27.5, 125, 1.0),
        (33.0, 150, 1.0),
        (22.0, 100, 1.25),
        (22.0, 100, 2.0),
        (19.0, 100, 1.5),
    ] {
        let hatch = |ix| FillerHatch::for_row(ix, px(row_height), ui_scale_percent, scale);
        let pitch = hatch(0).pitch;
        assert_eq!(pitch.fract(), 0.0, "a whole device-pixel pitch");
        assert!(pitch >= 6.0 * ui_scale_percent as f32 / 100.0 * scale);
        assert!(hatch(0).line < pitch);
        // Every row's stripes start on the same lattice: a whole number of
        // pitches above the row, measured from the first row's top.
        for ix in [0usize, 1, 2, 7, 1000, 1_000_003] {
            let top = ix as f64 * f64::from(row_height * scale);
            let origin = top - f64::from(hatch(ix).lead);
            let steps = origin / f64::from(pitch);
            assert!(
                (steps - steps.round()).abs() < 1e-6,
                "row {ix} at {row_height}px x{scale}: {steps} pitches"
            );
            assert!((0.0..pitch).contains(&hatch(ix).lead));
        }
    }
}

#[test]
fn a_wrapped_word_gets_one_fill_per_visual_line() {
    let color = rgba(1.0, 0.0, 0.0);
    let fills = [
        DiffWordFill { range: 2..5, color },
        DiffWordFill {
            range: 8..14,
            color,
        },
    ];
    let on = |visual: Range<usize>| {
        word_fills_in_visual_line(&fills, &visual)
            .into_iter()
            .map(|fill| fill.range)
            .collect::<Vec<_>>()
    };
    assert_eq!(on(0..10), [2..5, 8..10]);
    assert_eq!(on(10..20), vec![0..4]);
    assert_eq!(on(20..30), Vec::<Range<usize>>::new());
    // A fill ending exactly at the wrap leaves nothing on the next line.
    assert_eq!(on(5..8), Vec::<Range<usize>>::new());
}

/// A streamed line has no tabs, so its fills are its ranges as they are,
/// and a source-backed one is not read to find that out.
#[test]
fn a_streamed_lines_word_fills_need_no_read_of_the_line() {
    let (red, amber) = (rgba(1.0, 0.0, 0.0), rgba(1.0, 0.7, 0.0));
    let len = STREAMED_DIFF_TEXT_MIN_BYTES + 64;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.txt");
    std::fs::write(&path, "x".repeat(len)).unwrap();
    let line =
        gitcomet_core::file_diff::FileDiffLineText::file_slice(Arc::new(path), 0..len, true, false);
    assert!(is_streamable_diff_text(&line));
    gitcomet_core::file_diff::take_file_slice_bytes_read_for_tests();

    let mut fills = Vec::new();
    diff_word_fills(4, &line, &[8..16, len - 32..len - 8], red, &mut fills);
    diff_word_fills(
        4,
        &line,
        std::slice::from_ref(&(len - 8..len)),
        amber,
        &mut fills,
    );
    assert_eq!(
        fills,
        [
            DiffWordFill {
                range: 8..16,
                color: red
            },
            DiffWordFill {
                range: len - 32..len - 8,
                color: red
            },
            DiffWordFill {
                range: len - 8..len,
                color: amber
            },
        ]
    );
    assert_eq!(
        gitcomet_core::file_diff::take_file_slice_bytes_read_for_tests(),
        0,
        "the line must not be read"
    );
}

/// A fill leaves two design pixels of space on each side of its word and
/// two above and below it in a 24 px row, all growing with the UI scale.
#[test]
fn a_word_fill_leaves_space_around_its_word() {
    let text = test_bounds(100.0, 40.0, 400.0, 24.0);
    let pads = |words: &[Range<Pixels>], scale| word_fill_pads(words, scale);
    let word = px(10.0)..px(50.0);
    let alone = pads(std::slice::from_ref(&word), 100)[0];
    assert_eq!(alone, (px(2.0), px(2.0)));
    assert_eq!(
        word_fill_bounds(text, word.clone(), alone),
        Some(test_bounds(108.0, 42.0, 44.0, 20.0))
    );
    let scaled = test_bounds(100.0, 40.0, 400.0, 36.0);
    assert_eq!(
        word_fill_bounds(
            scaled,
            word.clone(),
            pads(std::slice::from_ref(&word), 150)[0]
        ),
        Some(test_bounds(107.0, 43.0, 46.0, 30.0))
    );
    assert_eq!(word_fill_bounds(text, px(10.0)..px(10.0), alone), None);
    // A word at the very start of the text still gets its space, so the
    // text's layer reaches that far.
    let first = word_fill_bounds(text, px(0.0)..px(8.0), alone).expect("a fill");
    let layer = text_layer_bounds(text, 100);
    assert_eq!(first.left(), layer.left());
    assert_eq!(layer, test_bounds(98.0, 40.0, 404.0, 24.0));
}

/// Two changed words around one unchanged space keep a strip of row tint
/// between their fills, so the space does not read as changed.
#[test]
fn neighbouring_word_fills_never_close_the_gap_between_them() {
    let fills = |words: &[Range<Pixels>]| {
        let text = test_bounds(0.0, 0.0, 400.0, 24.0);
        words
            .iter()
            .zip(word_fill_pads(words, 100))
            .map(|(word, pads)| word_fill_bounds(text, word.clone(), pads).expect("a fill"))
            .collect::<Vec<_>>()
    };
    // A 3.6 px space: narrower than the two pads that face it.
    let close = fills(&[px(10.0)..px(50.0), px(53.6)..px(90.0)]);
    assert_eq!(close[0].left(), px(8.0));
    assert_eq!(close[1].right(), px(92.0));
    assert!((close[1].left() - close[0].right() - px(1.0)).abs() < px(0.01));
    // Room for both pads: each keeps its own.
    let apart = fills(&[px(10.0)..px(50.0), px(60.0)..px(90.0)]);
    assert_eq!((apart[0].right(), apart[1].left()), (px(52.0), px(58.0)));
    // Words closer than the gap itself are never pushed apart.
    let touching = fills(&[px(10.0)..px(50.0), px(50.5)..px(90.0)]);
    assert_eq!(
        (touching[0].right(), touching[1].left()),
        (px(50.0), px(50.5))
    );
}
