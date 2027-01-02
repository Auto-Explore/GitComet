//! Issue and pull request numbers in commit messages, such as `#12`.

use std::ops::Range;

/// Longer runs of digits are timestamps and ids of other systems.
const MAX_DIGITS: usize = 10;

/// Stands for the number in an address a user writes.
const ID: &str = "{id}";

/// A text that makes the number after it a reference, and the address with a
/// place for the number.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IssueLink {
    prefix: String,
    before_number: String,
    after_number: String,
}

/// Why a user's link cannot work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IssueLinkRefusal {
    NoPrefix,
    /// Its last digits could not be told from the number.
    PrefixEndsInDigit,
    NotWebAddress,
    SpaceInAddress,
    /// The address has no `{id}`, or more than one.
    NotOneId,
    /// The number would choose the site.
    IdInHost,
    /// No browser takes the site's name or its port.
    InvalidHost,
}

impl IssueLink {
    /// A link whose address ends in the number.
    pub(crate) fn new(prefix: impl Into<String>, address: impl Into<String>) -> Self {
        Self {
            prefix: prefix.into(),
            before_number: address.into(),
            after_number: String::new(),
        }
    }

    pub fn parse(prefix: &str, address: &str) -> Result<Self, IssueLinkRefusal> {
        if prefix.trim().is_empty() {
            return Err(IssueLinkRefusal::NoPrefix);
        }
        if prefix.ends_with(|char: char| char.is_ascii_digit()) {
            return Err(IssueLinkRefusal::PrefixEndsInDigit);
        }
        let host = address
            .split_once("://")
            .filter(|(scheme, _)| {
                ["http", "https"]
                    .iter()
                    .any(|web| scheme.eq_ignore_ascii_case(web))
            })
            .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or_default())
            .filter(|host| !host.is_empty())
            .ok_or(IssueLinkRefusal::NotWebAddress)?;
        if address.contains(char::is_whitespace) {
            return Err(IssueLinkRefusal::SpaceInAddress);
        }
        if host.contains(ID) {
            return Err(IssueLinkRefusal::IdInHost);
        }
        let (before, after) = address
            .split_once(ID)
            .filter(|(_, after)| !after.contains(ID))
            .ok_or(IssueLinkRefusal::NotOneId)?;
        let link = Self {
            prefix: prefix.into(),
            before_number: before.into(),
            after_number: after.into(),
        };
        url::Url::parse(&link.address("1")).map_err(|_| IssueLinkRefusal::InvalidHost)?;
        Ok(link)
    }

    fn address(&self, number: &str) -> String {
        format!("{}{number}{}", self.before_number, self.after_number)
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
                found.push((range, link.address(&text[digits])));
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
    fn a_users_link_puts_the_number_where_the_address_says() {
        for (address, opened) in [
            ("https://a.test/{id}", "https://a.test/12"),
            (
                "HTTP://a.test:8080/?id={id}&all=1",
                "HTTP://a.test:8080/?id=12&all=1",
            ),
            ("https://a.test#{id}", "https://a.test#12"),
            ("http://[::1]:3000/{id}", "http://[::1]:3000/12"),
        ] {
            let link = IssueLink::parse("bug ", address).unwrap();
            assert_eq!(
                IssueLinker::new(vec![link]).find("Fix bug 12"),
                [(4..10, opened.to_string())]
            );
        }
    }

    #[test]
    fn a_users_link_that_cannot_work_is_refused() {
        let good = "https://a.test/{id}";
        for (prefix, address, refusal) in [
            ("", good, IssueLinkRefusal::NoPrefix),
            (" ", good, IssueLinkRefusal::NoPrefix),
            ("V2", good, IssueLinkRefusal::PrefixEndsInDigit),
            ("#", "", IssueLinkRefusal::NotWebAddress),
            ("#", "a.test/{id}", IssueLinkRefusal::NotWebAddress),
            (
                "#",
                "javascript:alert({id})",
                IssueLinkRefusal::NotWebAddress,
            ),
            (
                "#",
                "javascript://a.test/{id}",
                IssueLinkRefusal::NotWebAddress,
            ),
            ("#", "file:///tmp/{id}", IssueLinkRefusal::NotWebAddress),
            ("#", "https:///{id}", IssueLinkRefusal::NotWebAddress),
            (
                "#",
                "https://a.test/b c/{id}",
                IssueLinkRefusal::SpaceInAddress,
            ),
            ("#", "https://a.test/", IssueLinkRefusal::NotOneId),
            ("#", "https://a.test/{id}/{id}", IssueLinkRefusal::NotOneId),
            ("#", "https://a{id}.test/", IssueLinkRefusal::IdInHost),
            ("#", "https://a{id}.test/{id}", IssueLinkRefusal::IdInHost),
            (
                "#",
                "https://tracker.example:bad/browse/{id}",
                IssueLinkRefusal::InvalidHost,
            ),
            (
                "#",
                "https://tracker.example:65536/{id}",
                IssueLinkRefusal::InvalidHost,
            ),
            ("#", "https://[broken/{id}", IssueLinkRefusal::InvalidHost),
        ] {
            assert_eq!(
                IssueLink::parse(prefix, address),
                Err(refusal),
                "{prefix:?} {address}"
            );
        }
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
