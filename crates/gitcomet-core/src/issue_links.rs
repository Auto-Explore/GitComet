//! Issue and pull request numbers in commit messages, such as `#12`.

use std::ops::Range;

/// Longer runs of digits are timestamps and ids of other systems.
const MAX_DIGITS: usize = 10;

/// A text that makes the number after it a reference, and the address the
/// number completes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IssueLink {
    prefix: String,
    address: String,
}

impl IssueLink {
    pub(crate) fn new(prefix: impl Into<String>, address: impl Into<String>) -> Self {
        Self {
            prefix: prefix.into(),
            address: address.into(),
        }
    }
}

/// Finds the references of one repository.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct IssueLinker {
    links: Vec<IssueLink>,
}

impl IssueLinker {
    /// Of two links with the same prefix the earlier one wins.
    pub fn new(links: Vec<IssueLink>) -> Self {
        Self { links }
    }

    /// Every reference with its address, in order and without overlaps.
    pub fn find(&self, text: &str) -> Vec<(Range<usize>, String)> {
        let mut found: Vec<(Range<usize>, String)> = Vec::new();
        for digits in numbers(text) {
            let Some(link) = self.link_before(&text[..digits.start]) else {
                continue;
            };
            let range = digits.start - link.prefix.len()..digits.end;
            // A prefix can hold a number that is a reference by itself.
            while let Some((last, _)) = found.last()
                && last.end > range.start
                && last.len() < range.len()
            {
                found.pop();
            }
            if found.last().is_none_or(|(last, _)| last.end <= range.start) {
                found.push((range, format!("{}{}", link.address, &text[digits])));
            }
        }
        found
    }

    /// The link with the longest prefix that `text` ends in.
    fn link_before(&self, text: &str) -> Option<&IssueLink> {
        let mut best: Option<&IssueLink> = None;
        for link in &self.links {
            if best.is_none_or(|best| link.prefix.len() > best.prefix.len())
                && text.strip_suffix(&link.prefix).is_some_and(may_precede)
            {
                best = Some(link);
            }
        }
        best
    }
}

/// The digits of every number that can be an issue's.
fn numbers(text: &str) -> impl Iterator<Item = Range<usize>> {
    let bytes = text.as_bytes();
    let mut end = 0;
    std::iter::from_fn(move || {
        let start = end + bytes[end..].iter().position(u8::is_ascii_digit)?;
        end = bytes[start..]
            .iter()
            .position(|byte| !byte.is_ascii_digit())
            .map_or(bytes.len(), |len| start + len);
        Some(start..end)
    })
    .filter(move |digits| {
        digits.len() <= MAX_DIGITS && bytes[digits.start] != b'0' && may_follow(&text[digits.end..])
    })
}

fn may_precede(before: &str) -> bool {
    before.chars().next_back().is_none_or(|char| {
        char.is_whitespace() || matches!(char, '(' | '[' | '{' | ',' | ';' | ':' | '"' | '\'')
    })
}

fn may_follow(after: &str) -> bool {
    let mut after = after.chars();
    match after.next() {
        Some('-') => !after.next().is_some_and(char::is_alphanumeric),
        Some(char) => !char.is_alphanumeric() && char != '_',
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(links: &[(&str, &str)], text: &str) -> Vec<(String, String)> {
        let links = links
            .iter()
            .map(|(prefix, address)| IssueLink::new(*prefix, *address))
            .collect();
        IssueLinker::new(links)
            .find(text)
            .into_iter()
            .map(|(range, address)| (text[range].to_string(), address))
            .collect()
    }

    fn texts(links: &[(&str, &str)], text: &str) -> Vec<String> {
        found(links, text)
            .into_iter()
            .map(|(text, _)| text)
            .collect()
    }

    #[test]
    fn a_number_counts_by_what_is_around_it() {
        for text in [
            "#12",
            "Fix (#12)",
            "see #12, then",
            "fix: #12.",
            "body\n#12 again",
            "body\r\n#12\r\n",
            "a\t#12",
            "a\u{a0}#12",
            "[#12]",
            "{#12}",
            "\"#12\"",
            "'#12'",
            "a;#12",
            "a:#12",
            "a,#12!",
            "#12-",
            "#12- and",
            "#12…",
        ] {
            assert_eq!(texts(&[("#", "/")], text), ["#12"], "{text:?}");
        }
        for text in [
            "",
            "#",
            "12",
            "foo#12",
            "é#12",
            "#12abc",
            "#12é",
            "#12_",
            "#12-rc",
            "#12-3",
            "&#12;",
            "##12",
            "/#12",
            "#0",
            "#012",
            "#000000",
            "#12345678901",
            "# 12",
        ] {
            assert!(texts(&[("#", "/")], text).is_empty(), "{text:?}");
        }
        assert_eq!(texts(&[("#", "/")], "#1234567890"), ["#1234567890"]);
    }

    #[test]
    fn every_reference_on_a_line_gets_its_own_address() {
        assert_eq!(
            found(&[("#", "https://a/"), ("!", "https://b/")], "#1, !2 and #3"),
            [
                ("#1".into(), "https://a/1".into()),
                ("!2".into(), "https://b/2".into()),
                ("#3".into(), "https://a/3".into()),
            ]
        );
    }

    #[test]
    fn a_prefix_matches_as_typed() {
        let links = [("ABC-", "/")];
        assert_eq!(
            texts(&links, "ABC-1 abc-2 XABC-3 (ABC-4)"),
            ["ABC-1", "ABC-4"]
        );
    }

    #[test]
    fn the_longer_text_wins_and_then_the_earlier_link() {
        let links = [("#", "own/"), ("pull request #", "pr/"), ("#", "forge/")];
        assert_eq!(
            found(&links, "Merged in topic (pull request #12)"),
            [("pull request #12".into(), "pr/12".into())]
        );
        assert_eq!(found(&links, "Fix #12"), [("#12".into(), "own/12".into())]);
    }

    #[test]
    fn references_never_overlap() {
        let links = [("#", "a/"), ("#1 part ", "b/"), ("part ", "c/")];
        assert_eq!(texts(&links, "#1 part 2, #3"), ["#1 part 2", "#3"]);
        let links = [("issue number #", "a/"), ("#1 b", "b/")];
        assert_eq!(texts(&links, "issue number #1 b2"), ["issue number #1"]);
    }
}
