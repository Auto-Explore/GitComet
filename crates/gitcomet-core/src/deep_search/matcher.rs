//! Byte-level matching for deep search.
//!
//! Content is searched as raw bytes so files need no UTF-8 validation or
//! decoding before a scan; only matching lines are ever decoded. A
//! case-sensitive literal uses SIMD substring search (`memchr::memmem`).
//! Everything else compiles to a `regex::bytes::Regex`, whose literal
//! prefilters make case-insensitive literals nearly as fast and whose case
//! folding is Unicode-aware.

use super::TextSearchOptions;
use memchr::memmem;
use regex::bytes::{Regex, RegexBuilder};
use std::ops::Range;

/// Compiled automata are bounded so a pathological pattern fails to compile
/// instead of exhausting memory.
const REGEX_SIZE_LIMIT: usize = 64 << 20;

enum Engine {
    Literal(memmem::Finder<'static>),
    Regex(Regex),
}

/// A compiled deep-search query.
pub struct ByteSearchMatcher {
    engine: Engine,
}

impl std::fmt::Debug for ByteSearchMatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ByteSearchMatcher")
            .field(
                "engine",
                &match self.engine {
                    Engine::Literal(_) => "literal",
                    Engine::Regex(_) => "regex",
                },
            )
            .finish()
    }
}

impl ByteSearchMatcher {
    /// Compiles `query`. Fails for an empty query or an invalid regex, with
    /// a message fit to show next to the search box.
    pub fn new(query: &str, options: TextSearchOptions) -> Result<Self, String> {
        if query.is_empty() {
            return Err("Type something to search for".into());
        }
        if !options.regex && options.match_case && !options.whole_word {
            return Ok(Self {
                engine: Engine::Literal(memmem::Finder::new(query.as_bytes()).into_owned()),
            });
        }
        let pattern = if options.regex {
            if options.whole_word {
                format!(r"\b(?:{query})\b")
            } else {
                query.to_owned()
            }
        } else {
            let escaped = regex::escape(query);
            if options.whole_word {
                // Like the quick search bars: a boundary is required only on
                // a side where the query itself starts or ends a word.
                let lead = query.chars().next().is_some_and(is_word_char);
                let tail = query.chars().last().is_some_and(is_word_char);
                format!(
                    "{}{escaped}{}",
                    if lead { r"\b" } else { "" },
                    if tail { r"\b" } else { "" }
                )
            } else {
                escaped
            }
        };
        RegexBuilder::new(&pattern)
            .case_insensitive(!options.match_case)
            .multi_line(true)
            .size_limit(REGEX_SIZE_LIMIT)
            .dfa_size_limit(REGEX_SIZE_LIMIT)
            .build()
            .map(|regex| Self {
                engine: Engine::Regex(regex),
            })
            .map_err(|error| match error {
                regex::Error::Syntax(message) => message,
                regex::Error::CompiledTooBig(_) => "The pattern is too large".into(),
                other => other.to_string(),
            })
    }

    /// The first non-empty match starting at or after `start`.
    pub fn find_at(&self, haystack: &[u8], start: usize) -> Option<Range<usize>> {
        if start > haystack.len() {
            return None;
        }
        match &self.engine {
            Engine::Literal(finder) => finder
                .find(&haystack[start..])
                .map(|at| start + at..start + at + finder.needle().len()),
            Engine::Regex(regex) => {
                let mut at = start;
                loop {
                    let found = regex.find_at(haystack, at)?;
                    if !found.range().is_empty() {
                        return Some(found.range());
                    }
                    // An empty match (`^`, `x*`) highlights nothing; look on.
                    at = found.end() + 1;
                    if at > haystack.len() {
                        return None;
                    }
                }
            }
        }
    }

    pub fn is_match(&self, haystack: &[u8]) -> bool {
        self.find_at(haystack, 0).is_some()
    }

    /// Every non-empty match in `haystack` that does not span a line break.
    pub fn for_each_match(&self, haystack: &[u8], mut found: impl FnMut(Range<usize>)) {
        let mut at = 0;
        while let Some(range) = self.find_at(haystack, at) {
            if memchr::memchr(b'\n', &haystack[range.clone()]).is_some() {
                // Matching is per line. Retry from just after the match's
                // start, so a shorter match on the same line is still found.
                at = range.start + 1;
                continue;
            }
            at = range.end;
            found(range);
        }
    }
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}
