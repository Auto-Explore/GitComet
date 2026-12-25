//! Comparing and merging short texts word by word.

use crate::word_diff::{fold_case, fold_case_char};
use gix_imara_diff::{Algorithm, Diff, InternedInput};
use std::borrow::Cow;
use std::ops::Range;

/// Texts longer than this together are not compared by word. A comparison
/// can take time that grows with the square of its length, and changes this
/// long are read by line.
const MAX_COMPARED_BYTES: usize = 32 * 1024;

/// Two texts with less of the shorter one in common than this are different
/// texts, and pointing at the words they happen to share would not help.
const MIN_COMMON_SHARE: f64 = 0.25;

/// What two texts can differ in and still count as the same.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct IgnoredDifferences {
    /// Spaces, tabs and the ends of lines.
    pub whitespace: bool,
    /// Upper and lower case.
    pub case: bool,
}

impl IgnoredDifferences {
    /// Whether two texts are the same but for what is ignored.
    pub fn is_same(self, left: &str, right: &str) -> bool {
        left == right || self != Self::default() && self.compared(left).eq(self.compared(right))
    }

    /// What of a text counts.
    fn compared(self, text: &str) -> impl Iterator<Item = char> {
        text.chars()
            .filter(move |character| !(self.whitespace && character.is_whitespace()))
            .map(move |character| match self.case {
                true => fold_case_char(character),
                false => character,
            })
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum CharKind {
    /// Part of a name or a number.
    Word,
    Space,
    /// A word of its own: a symbol, a line end, or a character of a script
    /// that puts no spaces between words.
    Single,
}

impl CharKind {
    fn of(character: char) -> Self {
        match character {
            '\n' | '\r' => Self::Single,
            // Japanese kana, and the ideographs of Chinese and Japanese.
            '\u{3040}'..='\u{30ff}'
            | '\u{3400}'..='\u{9fff}'
            | '\u{f900}'..='\u{faff}'
            | '\u{20000}'..='\u{3ffff}' => Self::Single,
            '_' => Self::Word,
            _ if character.is_alphanumeric() => Self::Word,
            _ if character.is_whitespace() => Self::Space,
            _ => Self::Single,
        }
    }
}

/// Splits `text` into names, runs of spaces, line ends and single symbols.
fn words(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        let first = text.chars().next()?;
        let kind = CharKind::of(first);
        let end = if text.starts_with("\r\n") {
            2
        } else if kind == CharKind::Single {
            first.len_utf8()
        } else {
            text.find(|character| CharKind::of(character) != kind)
                .unwrap_or(text.len())
        };
        let (word, rest) = text.split_at(end);
        text = rest;
        Some(word)
    })
}

/// A stretch of one text and what the other one has in its place, in bytes.
type Difference = (Range<usize>, Range<usize>);

/// Where `right` differs from `left`, or `None` when they are too long.
fn differences(left: &str, right: &str, ignored: IgnoredDifferences) -> Option<Vec<Difference>> {
    if left.len() + right.len() > MAX_COMPARED_BYTES {
        return None;
    }
    let fold = |text| match ignored.case {
        true => fold_case(text),
        false => Cow::Borrowed(text),
    };
    // Every character keeps its place in a folded text.
    let (left, right) = (fold(left), fold(right));
    let places = |text: &str| -> Vec<Range<usize>> {
        let mut end = 0;
        let places = words(text).map(|word| {
            let start = end;
            end += word.len();
            start..end
        });
        let counts = |place: &Range<usize>| {
            !ignored.whitespace || !text[place.clone()].chars().all(char::is_whitespace)
        };
        places.filter(counts).collect()
    };
    let (in_left, in_right) = (places(&left), places(&right));
    let mut input = InternedInput::default();
    input.update_before(in_left.iter().map(|place| &left[place.clone()]));
    input.update_after(in_right.iter().map(|place| &right[place.clone()]));
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_no_heuristic(&input);

    let bytes = |text: &str, places: &[Range<usize>], words: Range<u32>| {
        let words = words.start as usize..words.end as usize;
        let below = places.get(words.start);
        let start = below.map_or(text.len(), |place| place.start);
        start..places[words].last().map_or(start, |place| place.end)
    };
    Some(
        diff.hunks()
            .map(|hunk| {
                (
                    bytes(&left, &in_left, hunk.before),
                    bytes(&right, &in_right, hunk.after),
                )
            })
            .collect(),
    )
}

/// Where words are in a text, in bytes.
type WordRanges = Vec<Range<usize>>;

/// The parts of `left` and of `right` that the other one does not have, but for
/// what is `ignored`. `None` when that says nothing: for long texts, and for two
/// that have little in common.
pub fn differing_word_ranges(
    left: &str,
    right: &str,
    ignored: IgnoredDifferences,
) -> Option<(WordRanges, WordRanges)> {
    let differences = differences(left, right, ignored)?;
    let printed = |text: &str| text.chars().filter(|c| !c.is_whitespace()).count();
    let shorter = printed(left).min(printed(right));
    let only_left: usize = differences
        .iter()
        .map(|(range, _)| printed(&left[range.clone()]))
        .sum();
    let common = printed(left) - only_left;
    if shorter > 0 && (common as f64) < shorter as f64 * MIN_COMMON_SHARE {
        return None;
    }

    // A space between two changed words belongs to neither of them, and one
    // highlight for all three is easier to read.
    let mut joined: Vec<Difference> = Vec::with_capacity(differences.len());
    for (in_left, in_right) in differences {
        let is_space = |between: &str| {
            between
                .chars()
                .all(|character| CharKind::of(character) == CharKind::Space)
        };
        match joined.last_mut() {
            Some(last)
                if is_space(&left[last.0.end..in_left.start])
                    && is_space(&right[last.1.end..in_right.start]) =>
            {
                last.0.end = in_left.end;
                last.1.end = in_right.end;
            }
            _ => joined.push((in_left, in_right)),
        }
    }
    let shown = |range: &Range<usize>| !range.is_empty();
    let (left, right): (Vec<_>, Vec<_>) = joined.into_iter().unzip();
    Some((
        left.into_iter().filter(shown).collect(),
        right.into_iter().filter(shown).collect(),
    ))
}

/// `base` with the edits of both sides, when they changed different words of
/// it. `None` when two edits touch each other, because then their order and
/// their meaning are for a person to decide, and for texts too long to
/// compare.
pub fn merge_words(base: &str, ours: &str, theirs: &str) -> Option<String> {
    let edits = |side: &str| {
        let edits: Vec<_> = differences(base, side, IgnoredDifferences::default())?
            .into_iter()
            .map(|(range, replacement)| (range, side[replacement].to_string()))
            .collect();
        Some(edits.into_iter().peekable())
    };
    let (mut ours, mut theirs) = (edits(ours)?, edits(theirs)?);
    let mut merged = String::with_capacity(base.len());
    let mut copied = 0;
    loop {
        let next = match (ours.peek(), theirs.peek()) {
            (None, None) => break,
            (Some(_), None) => ours.next(),
            (None, Some(_)) => theirs.next(),
            (Some(our), Some(their)) if our == their => {
                ours.next();
                theirs.next()
            }
            // At least one unchanged word has to lie between them.
            (Some((our, _)), Some((their, _))) if our.end < their.start => ours.next(),
            (Some((our, _)), Some((their, _))) if their.end < our.start => theirs.next(),
            _ => return None,
        };
        let (range, replacement) = next?;
        merged.push_str(&base[copied..range.start]);
        merged.push_str(&replacement);
        copied = range.end;
    }
    merged.push_str(&base[copied..]);
    Some(merged)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(text: &str) -> Vec<&str> {
        words(text).collect()
    }

    #[test]
    fn text_is_split_into_words_spaces_and_symbols() {
        assert_eq!(
            split("let max_retries  = 3;\r\n\tπ2"),
            [
                "let",
                " ",
                "max_retries",
                "  ",
                "=",
                " ",
                "3",
                ";",
                "\r\n",
                "\t",
                "π2"
            ]
        );
        assert_eq!(split("再試行 a"), ["再", "試", "行", " ", "a"]);
        assert_eq!(split("a\n\n\rb"), ["a", "\n", "\n", "\r", "b"]);
        assert!(split("").is_empty());
    }

    const NOTHING: IgnoredDifferences = IgnoredDifferences {
        whitespace: false,
        case: false,
    };
    const WHITESPACE: IgnoredDifferences = IgnoredDifferences {
        whitespace: true,
        case: false,
    };
    const CASE: IgnoredDifferences = IgnoredDifferences {
        whitespace: false,
        case: true,
    };
    const BOTH: IgnoredDifferences = IgnoredDifferences {
        whitespace: true,
        case: true,
    };

    fn differing_but_for<'a>(
        ignored: IgnoredDifferences,
        left: &'a str,
        right: &'a str,
    ) -> (Vec<&'a str>, Vec<&'a str>) {
        let ranges = differing_word_ranges(left, right, ignored);
        let (in_left, in_right) = ranges.expect("comparable texts");
        (
            in_left.into_iter().map(|range| &left[range]).collect(),
            in_right.into_iter().map(|range| &right[range]).collect(),
        )
    }

    fn differing<'a>(left: &'a str, right: &'a str) -> (Vec<&'a str>, Vec<&'a str>) {
        differing_but_for(NOTHING, left, right)
    }

    #[test]
    fn only_the_changed_words_differ() {
        assert_eq!(
            differing("  retryDelay: 1000,\n", "  retryDelay: 1500,\n"),
            (vec!["1000"], vec!["1500"])
        );
        assert_eq!(
            differing("await wait(retryDelay);", "await wait(retryDelay * 2);"),
            (vec![], vec![" * 2"])
        );
        assert_eq!(differing("same text", "same text"), (vec![], vec![]));
    }

    #[test]
    fn changed_words_with_only_a_space_between_are_one_difference() {
        assert_eq!(
            differing(
                "the quick brown fox jumps over",
                "the slow red fox jumps over"
            ),
            (vec!["quick brown"], vec!["slow red"])
        );
        // Changes on two lines stay apart.
        assert_eq!(
            differing("first: 1\nsecond: 2", "first: 3\nsecond: 4"),
            (vec!["1", "2"], vec!["3", "4"])
        );
    }

    #[test]
    fn a_whole_new_line_is_one_difference() {
        let left = "    await wait(delay);\n";
        let right = "    log.warn('Upload failed', error);\n    await wait(delay);\n";
        let (in_left, in_right) = differing(left, right);
        assert!(in_left.is_empty());
        assert_eq!(in_right.len(), 1);
        assert_eq!(in_right[0].trim(), "log.warn('Upload failed', error);");
    }

    #[test]
    fn space_is_no_difference_when_it_is_ignored() {
        let left = "if (a) {\n\tcall(a,b);\n}\n";
        let right = "if (a) {\r\n    call(a, c);\r\n}";
        assert_eq!(
            differing_but_for(WHITESPACE, left, right),
            (vec!["b"], vec!["c"])
        );
        // One difference has the space between its words.
        assert_eq!(
            differing_but_for(WHITESPACE, "the quick brown fox", "the  slow   red fox"),
            (vec!["quick brown"], vec!["slow   red"])
        );
        // A new word is where it is, at the end too.
        assert_eq!(
            differing_but_for(WHITESPACE, "one two", "one  two  three"),
            (vec![], vec!["three"])
        );
        assert_eq!(
            differing_but_for(WHITESPACE, "a b\n", " a\n\n b"),
            (vec![], vec![])
        );
    }

    #[test]
    fn case_is_no_difference_when_it_is_ignored() {
        assert_eq!(
            differing_but_for(CASE, "SELECT Größe FROM a", "select GRÖßE from b"),
            (vec!["a"], vec!["b"])
        );
        assert_eq!(
            differing_but_for(CASE, "SELECT  a", "select a"),
            (vec!["  "], vec![" "])
        );
        assert_eq!(
            differing_but_for(BOTH, "SELECT  a\n", "select b"),
            (vec!["a"], vec!["b"])
        );
    }

    #[test]
    fn texts_are_the_same_but_for_what_is_ignored() {
        // Which of them are the same with nothing ignored, without the space,
        // without the case, and without both.
        for (left, right, same) in [
            ("a b", "a b", [true, true, true, true]),
            ("a b", " a\tb\r\n", [false, true, false, true]),
            ("", "\n \n", [false, true, false, true]),
            ("Straße Σ", "straße ς", [false, false, true, true]),
            ("a b", "A  B", [false, false, false, true]),
            ("a b", "a c", [false, false, false, false]),
            ("a", "", [false, false, false, false]),
            ("a", "a b", [false, false, false, false]),
        ] {
            let found = [NOTHING, WHITESPACE, CASE, BOTH].map(|ignored| {
                assert_eq!(ignored.is_same(left, right), ignored.is_same(right, left));
                ignored.is_same(left, right)
            });
            assert_eq!(found, same, "{left:?} and {right:?}");
        }
    }

    #[test]
    fn different_or_long_texts_are_not_compared() {
        assert_eq!(
            differing_word_ranges(
                "return cache.get(key);",
                "import { sync } from './sync'",
                NOTHING
            ),
            None
        );
        let long = "word ".repeat(MAX_COMPARED_BYTES / 5);
        assert_eq!(differing_word_ranges(&long, "word", NOTHING), None);
        assert_eq!(merge_words(&long, &long, &long), None);
        // Nothing on one side is a difference like any other.
        assert_eq!(differing("", "new"), (vec![], vec!["new"]));
    }

    #[test]
    fn edits_of_different_words_are_combined() {
        assert_eq!(
            merge_words(
                "fetch(url, 3, false)",
                "fetch(link, 3, false)",
                "fetch(url, 3, true)"
            )
            .as_deref(),
            Some("fetch(link, 3, true)")
        );
        // One side added a line, the other changed the line below it.
        assert_eq!(
            merge_words(
                "  wait(delay);\n",
                "  log(error);\n  wait(delay);\n",
                "  wait(delay * 2);\n"
            )
            .as_deref(),
            Some("  log(error);\n  wait(delay * 2);\n")
        );
        // Neighbouring lines, each changed by one side.
        assert_eq!(
            merge_words("a: 1\nb: 2\n", "a: 10\nb: 2\n", "a: 1\nb: 20\n").as_deref(),
            Some("a: 10\nb: 20\n")
        );
        // One side goes on where the text ends.
        assert_eq!(
            merge_words("one two", "one two three", "1 two").as_deref(),
            Some("1 two three")
        );
    }

    #[test]
    fn the_same_edit_on_both_sides_is_made_once() {
        assert_eq!(
            merge_words("a = 1; b = 2", "a = 5; b = 2", "a = 5; b = 7").as_deref(),
            Some("a = 5; b = 7")
        );
        assert_eq!(merge_words("x", "y", "y").as_deref(), Some("y"));
        assert_eq!(merge_words("", "same", "same").as_deref(), Some("same"));
    }

    #[test]
    fn an_edit_by_one_side_is_taken_whole() {
        assert_eq!(merge_words("a b", "a b", "a c").as_deref(), Some("a c"));
        assert_eq!(merge_words("a b", "", "a b").as_deref(), Some(""));
    }

    #[test]
    fn edits_that_touch_each_other_are_not_combined() {
        // The same word.
        assert_eq!(
            merge_words("delay: 1000", "delay: 1500", "delay: 2000"),
            None
        );
        // Two additions at one place.
        assert_eq!(merge_words("a c", "a b c", "a d c"), None);
        assert_eq!(merge_words("", "ours", "theirs"), None);
        // A word next to one the other side removed.
        assert_eq!(merge_words("a.b", "a.c", "a"), None);
        // One side removed what the other changed.
        assert_eq!(merge_words("keep this line", "", "keep that line"), None);
    }
}
