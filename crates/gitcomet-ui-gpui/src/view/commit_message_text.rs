//! Shared styling for rendered commit messages.

use super::*;
use crate::text_selection::{MessageLinkKind, MessageLinkRange, commit_message_link_ranges};
use gitcomet_core::issue_links::IssueLinker;
use palette::IntoColor;

pub(in crate::view) const COMMIT_DETAILS_MESSAGE_MAX_HEIGHT_PX: f32 = 240.0;
pub(in crate::view) const COMMIT_MESSAGE_INPUT_MAX_HEIGHT_PX: f32 = 200.0;

pub(in crate::view) type TextHighlight = (std::ops::Range<usize>, gpui::HighlightStyle);
pub(in crate::view) type TextHighlights = Vec<TextHighlight>;

/// Accent + underline for a link inside a commit message.
pub(in crate::view) fn commit_link_style(theme: AppTheme) -> gpui::HighlightStyle {
    gpui::HighlightStyle {
        color: Some(theme.colors.accent.foreground.into_color()),
        underline: Some(gpui::UnderlineStyle {
            thickness: px(1.0),
            color: Some(theme.colors.accent.foreground.into_color()),
            wavy: false,
        }),
        ..gpui::HighlightStyle::default()
    }
}

/// Emphasis for the commit message's summary line (everything before the first
/// newline), skipping stretches already claimed by link highlights so the
/// resulting highlight set stays sorted and non-overlapping.
pub(in crate::view) fn commit_message_summary_highlights(
    message: &str,
    theme: AppTheme,
    link_highlights: &[TextHighlight],
) -> TextHighlights {
    let summary_end = message.find('\n').unwrap_or(message.len());
    if summary_end == 0 {
        return Vec::new();
    }
    let style = gpui::HighlightStyle {
        color: Some(theme.colors.foreground.emphasis.into_color()),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..gpui::HighlightStyle::default()
    };

    let mut out = Vec::new();
    let mut cursor = 0usize;
    for (range, _) in link_highlights
        .iter()
        .filter(|(range, _)| range.start < summary_end)
    {
        if range.start > cursor {
            out.push((cursor..range.start.min(summary_end), style));
        }
        cursor = cursor.max(range.end);
    }
    if cursor < summary_end {
        out.push((cursor..summary_end, style));
    }
    out
}

/// Highlights for a commit message rendered without interaction: the summary
/// line emphasised and any SHA, URL or issue reference accented.
///
/// The result is sanitized, so it is safe to hand straight to `StyledText` --
/// a highlight range that fell off a UTF-8 boundary would otherwise abort the
/// process inside `str::split_at`.
pub(in crate::view) fn commit_message_highlights(
    message: &str,
    theme: AppTheme,
    max_id_len: usize,
    issues: &IssueLinker,
) -> TextHighlights {
    let links = commit_message_link_ranges(message, max_id_len, issues.find(message));
    let mut highlights = style_message(message, theme, &links);
    crate::text_runs::sanitize_highlights(message, &mut highlights);
    highlights
}

fn style_message(message: &str, theme: AppTheme, found: &[MessageLinkRange]) -> TextHighlights {
    let style = commit_link_style(theme);
    let links: TextHighlights = found
        .iter()
        .map(|link| (link.range.clone(), style))
        .collect();

    // Summary emphasis is computed against the links so the two never overlap.
    let mut highlights = commit_message_summary_highlights(message, theme, &links);
    highlights.extend(links);
    highlights.sort_by_key(|(range, _)| range.start);
    highlights
}

pub fn interactive_commit_message(
    message: &str,
    theme: AppTheme,
    max_id_len: usize,
    issues: &IssueLinker,
) -> (TextHighlights, Arc<[components::MessageLink]>) {
    let found = commit_message_link_ranges(message, max_id_len, issues.find(message));
    let highlights = style_message(message, theme, &found);
    let links = found
        .into_iter()
        .map(|link| {
            let text = &message[link.range.clone()];
            let target = match link.kind {
                MessageLinkKind::CommitSha => components::LinkTarget::Commit {
                    commit_id: CommitId(text.to_ascii_lowercase().into()),
                },
                MessageLinkKind::Url => components::LinkTarget::Url(text.to_owned().into()),
                MessageLinkKind::Reference(address) => components::LinkTarget::Url(address.into()),
            };
            components::MessageLink {
                range: link.range,
                target,
            }
        })
        .collect::<Vec<_>>();

    (highlights, Arc::from(links))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme() -> AppTheme {
        AppTheme::gitcomet_dark()
    }

    #[test]
    fn interactive_message_uses_the_same_styles_and_preserves_link_offsets() {
        let message = "Fix café at ABC1234\n\nSee https://example.org/fix";
        let (styles, links) =
            interactive_commit_message(message, theme(), 40, &IssueLinker::default());
        assert_eq!(
            styles,
            commit_message_highlights(message, theme(), 40, &IssueLinker::default())
        );
        assert_eq!(links.len(), 2);
        assert_eq!(&message[links[0].range.clone()], "ABC1234");
        assert_eq!(
            links[0].target,
            components::LinkTarget::Commit {
                commit_id: CommitId("abc1234".into()),
            }
        );
        let url = &message[links[1].range.clone()];
        assert_eq!(url, "https://example.org/fix");
        assert_eq!(
            links[1].target,
            components::LinkTarget::Url(url.to_owned().into())
        );
    }

    #[test]
    fn an_issue_reference_links_to_its_address() {
        let remotes = [gitcomet_core::domain::Remote {
            name: "origin".into(),
            url: Some("https://github.com/o/r".into()),
            default_branch: None,
        }];
        let issues = IssueLinker::new(gitcomet_core::permalink::issue_links(
            &remotes,
            &Default::default(),
        ));
        let message = "Fix café (#12)";
        let (styles, links) = interactive_commit_message(message, theme(), 40, &issues);
        assert!(styles.iter().any(|(range, _)| *range == links[0].range));
        assert_eq!(&message[links[0].range.clone()], "#12");
        assert_eq!(
            links[0].target,
            components::LinkTarget::Url("https://github.com/o/r/issues/12".into())
        );
    }

    #[test]
    fn summary_line_is_emphasised_and_body_is_not() {
        let message = "Fix the thing\n\nA longer explanation.";
        let highlights = commit_message_highlights(message, theme(), 40, &IssueLinker::default());

        assert!(
            highlights
                .iter()
                .any(|(range, _)| *range == (0..message.find('\n').unwrap()))
        );
        let body_start = message.len() - "A longer explanation.".len();
        assert!(
            !highlights
                .iter()
                .any(|(range, _)| range.contains(&body_start))
        );
    }

    #[test]
    fn summary_emphasis_does_not_overlap_a_link_in_the_summary() {
        let message = "Revert 1234567890abcdef1234567890abcdef12345678 for now\n\nbody";
        let highlights = commit_message_highlights(message, theme(), 40, &IssueLinker::default());

        for pair in highlights.windows(2) {
            assert!(
                pair[0].0.end <= pair[1].0.start,
                "highlights overlap: {:?} then {:?}",
                pair[0].0,
                pair[1].0
            );
        }
    }

    #[test]
    fn highlights_survive_multibyte_text() {
        // A range landing mid-character would abort the process when shaped.
        let message = "Fix “smart quotes” and émoji 🎉\n\nbody é";
        let highlights = commit_message_highlights(message, theme(), 40, &IssueLinker::default());

        assert!(crate::text_runs::highlights_are_shapeable(
            message,
            &highlights
        ));
    }

    #[test]
    fn empty_summary_produces_no_highlights() {
        assert!(
            commit_message_highlights("\nbody only", theme(), 40, &IssueLinker::default())
                .is_empty()
        );
    }
}
