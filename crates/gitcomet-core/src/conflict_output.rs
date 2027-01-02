use crate::text_utils::{LineEndingDetectionMode, detect_line_ending_from_texts};

/// The texts of a conflict that is still open.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConflictOutputBlockRef<'a> {
    pub base: Option<&'a str>,
    pub ours: &'a str,
    pub theirs: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConflictMarkerLabels<'a> {
    pub local: &'a str,
    pub remote: &'a str,
    pub base: &'a str,
}

/// The conflict between markers that are `marker_size` long, with the line
/// endings of its texts.
pub fn render_unresolved_marker_block(
    block: ConflictOutputBlockRef<'_>,
    labels: ConflictMarkerLabels<'_>,
    marker_size: usize,
) -> String {
    let newline = detect_line_ending_from_texts(
        [block.ours, block.theirs, block.base.unwrap_or_default()],
        LineEndingDetectionMode::Presence,
    );
    let marker = |ch: char| -> String { std::iter::repeat_n(ch, marker_size).collect() };
    let mut out = String::new();
    out.push_str(&marker('<'));
    out.push(' ');
    out.push_str(labels.local);
    out.push_str(newline);
    out.push_str(block.ours);

    // Ensure each marker starts on its own line even when content lacks a
    // trailing line ending.
    if !block.ours.is_empty() && !block.ours.ends_with(newline) {
        out.push_str(newline);
    }
    if let Some(base) = block.base {
        out.push_str(&marker('|'));
        out.push(' ');
        out.push_str(labels.base);
        out.push_str(newline);
        out.push_str(base);
        if !base.is_empty() && !base.ends_with(newline) {
            out.push_str(newline);
        }
    }
    out.push_str(&marker('='));
    out.push_str(newline);
    out.push_str(block.theirs);
    if !block.theirs.is_empty() && !block.theirs.ends_with(newline) {
        out.push_str(newline);
    }
    out.push_str(&marker('>'));
    out.push(' ');
    out.push_str(labels.remote);
    out.push_str(newline);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conflict_session::{
        MarkerSize, ParsedConflictSegmentRanges, parse_conflict_marker_ranges,
    };

    fn rendered(base: Option<&str>, ours: &str, theirs: &str) -> String {
        let labels = ConflictMarkerLabels {
            local: "LOCAL",
            remote: "REMOTE",
            base: "BASE",
        };
        render_unresolved_marker_block(ConflictOutputBlockRef { base, ours, theirs }, labels, 7)
    }

    #[test]
    fn a_conflict_without_a_base_has_no_base_section() {
        assert_eq!(
            rendered(None, "ours\n", "theirs\n"),
            "<<<<<<< LOCAL\nours\n=======\ntheirs\n>>>>>>> REMOTE\n"
        );
    }

    #[test]
    fn the_markers_use_the_line_endings_of_the_texts() {
        for newline in ["\n", "\r\n", "\r"] {
            let line = |text: &str| format!("{text}{newline}");
            assert_eq!(
                rendered(Some(&line("base")), &line("ours"), &line("theirs")),
                [
                    "<<<<<<< LOCAL",
                    "ours",
                    "||||||| BASE",
                    "base",
                    "=======",
                    "theirs",
                    ">>>>>>> REMOTE",
                ]
                .map(line)
                .concat()
            );
        }
    }

    #[test]
    fn a_marker_starts_its_own_line_after_a_text_without_one() {
        assert_eq!(
            rendered(Some("base"), "ours", "theirs"),
            "<<<<<<< LOCAL\nours\n||||||| BASE\nbase\n=======\ntheirs\n>>>>>>> REMOTE\n"
        );
    }

    #[test]
    fn longer_markers_tell_a_conflict_from_text_that_looks_like_one() {
        let block = ConflictOutputBlockRef {
            base: None,
            ours: "=======\n",
            theirs: "theirs\n",
        };
        let labels = ConflictMarkerLabels {
            local: "LOCAL",
            remote: "REMOTE",
            base: "BASE",
        };
        assert_eq!(
            render_unresolved_marker_block(block, labels, 9),
            "<<<<<<<<< LOCAL\n=======\n=========\ntheirs\n>>>>>>>>> REMOTE\n"
        );
    }

    #[test]
    fn a_rendered_conflict_is_read_back_as_it_was() {
        let text = [
            rendered(None, "left one\n", "right one\n"),
            "between\n".to_string(),
            rendered(Some("base two\n"), "left two\n", "right two\n"),
        ]
        .concat();
        let read: Vec<_> = parse_conflict_marker_ranges(&text, MarkerSize::default())
            .into_iter()
            .map(|segment| match segment {
                ParsedConflictSegmentRanges::Text(range) => text[range].to_string(),
                ParsedConflictSegmentRanges::Conflict(block) => {
                    let base = block.base.map(|base| &text[base]);
                    rendered(base, &text[block.ours], &text[block.theirs])
                }
            })
            .collect();
        assert_eq!(read.len(), 3);
        assert_eq!(read.concat(), text);
    }
}
