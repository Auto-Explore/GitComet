//! Branch-filter match highlighting for sidebar labels.

use super::*;

/// Render a sidebar label, bold-accent highlighting the first case-insensitive
/// occurrence of the branch filter `query` (already trimmed and lowercased).
/// With no query or no match the plain label is returned so the unfiltered
/// sidebar renders exactly as before.
///
/// `text_size`/`font_weight` must repeat what the surrounding row already sets:
/// TruncatedText resolves unset text styles inside a deferred measure closure
/// that doesn't see ancestor styling, so an unset size would fall back to the
/// 1rem window default and the label would grow as soon as it matched.
pub(super) fn search_label_highlights(
    search: &crate::view::sidebar_search::SidebarSearch,
    label: &str,
    color: gpui::Rgba,
) -> Vec<(Range<usize>, gpui::HighlightStyle)> {
    let mut ranges = Vec::new();
    search.matcher.find_ranges_into(label, &mut ranges, 16);
    ranges
        .into_iter()
        .map(|range| {
            (
                range,
                gpui::HighlightStyle {
                    color: Some(color.into_color()),
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                },
            )
        })
        .collect()
}

/// Where the search matches `label`, the visible end of `source`.
fn label_match_ranges(
    label: &str,
    source: Option<&str>,
    search: &crate::view::sidebar_search::SidebarSearch,
) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let source = source.unwrap_or(label);
    search.matcher.find_ranges_into(source, &mut ranges, 16);
    if source.ends_with(label) {
        let offset = source.len() - label.len();
        ranges = ranges
            .into_iter()
            .filter_map(|range| {
                (range.end > offset).then(|| range.start.saturating_sub(offset)..range.end - offset)
            })
            .collect();
    }
    ranges
}

fn match_highlight(color: gpui::Rgba) -> gpui::HighlightStyle {
    gpui::HighlightStyle {
        color: Some(color.into_color()),
        font_weight: Some(FontWeight::BOLD),
        ..Default::default()
    }
}

pub(super) fn filtered_label_element<V: 'static>(
    label: SharedString,
    source: Option<&str>,
    search: &crate::view::sidebar_search::SidebarSearch,
    text_color: gpui::Rgba,
    highlight_color: gpui::Rgba,
    text_size: gpui::AbsoluteLength,
    font_weight: FontWeight,
    cx: &gpui::Context<V>,
) -> AnyElement {
    let ranges = label_match_ranges(&label, source, search);
    if !ranges.is_empty() {
        let highlight = match_highlight(highlight_color);
        components::TruncatedText::new(label, text_size)
            .text_color(text_color)
            .font_weight(font_weight)
            .highlights(ranges.into_iter().map(|range| (range, highlight)))
            .render(cx)
            .into_any_element()
    } else {
        label.into_any_element()
    }
}

/// A ref name on one line, with the search's matches marked. Too long, it is
/// cut in the middle: sibling refs share their first letters and differ at
/// the end, so `feat/keyboard-na…ebar-sections` still tells them apart.
pub(super) fn ref_name_text(
    label: SharedString,
    source: Option<&str>,
    search: &crate::view::sidebar_search::SidebarSearch,
    text_color: gpui::Rgba,
    highlight_color: gpui::Rgba,
    text_size: impl Into<gpui::AbsoluteLength>,
) -> components::TruncatedText {
    let highlight = match_highlight(highlight_color);
    let ranges = label_match_ranges(&label, source, search);
    components::TruncatedText::new(label, text_size)
        .profile(REF_NAME_TRUNCATION)
        // Explicit: TruncatedText's deferred measure misses ancestor colours.
        .text_color(text_color)
        .highlights(ranges.into_iter().map(|range| (range, highlight)))
}

/// How a ref name too long for its row is cut: in the middle while three
/// letters stay at each end, and at the end in less room.
pub(super) const REF_NAME_TRUNCATION: components::TextTruncationProfile =
    components::TextTruncationProfile::MiddleOrEnd { min_ends: 3 };

#[cfg(test)]
mod tests {
    use super::REF_NAME_TRUNCATION;
    use gitcomet_ui_kit::text_truncation::shape_truncated_line_cached;
    use gpui::SharedString;

    /// A ref name too long for its row keeps both its start and its ending,
    /// and only its start once three letters of each no longer fit.
    #[gpui::test]
    fn a_cut_ref_name_keeps_its_ending(cx: &mut gpui::TestAppContext) {
        let name: SharedString = "feat/keyboard-navigation-for-collapsed-sidebar-sections".into();
        let (_view, cx) = cx.add_window_view(|_window, _cx| gpui::Empty);
        cx.update(|window, app| {
            let style = window.text_style();
            let font_size = style.font_size.to_pixels(window.rem_size());
            let mut cut = |room: &str| {
                let room = window
                    .text_system()
                    .shape_line(
                        room.to_owned().into(),
                        font_size,
                        &[style.to_run(room.len())],
                    )
                    .width;
                let line = shape_truncated_line_cached(
                    window,
                    app,
                    &style,
                    &name,
                    Some(room),
                    REF_NAME_TRUNCATION,
                    &[],
                    None,
                );
                assert!(line.truncated);
                line.display_text.to_string()
            };
            let drawn = cut("feat/keyboard-na…ebar-sections");
            assert!(
                drawn.starts_with("feat/keyboard-") && drawn.ends_with("-sections"),
                "{drawn}"
            );
            assert_eq!(drawn.matches('…').count(), 1, "{drawn}");
            assert_eq!(cut("fea…ons"), "fea…ons");
            assert_eq!(cut("fe…ns"), "feat…");
        });
    }
}
