//! The real host name OpenSSH connects to for a host alias, from the user's
//! `~/.ssh/config`.
//!
//! Covers what decides `HostName`: `Host` patterns (`*`, `?` and `!`
//! negation), `HostName` with its `%h` and `%%` tokens, and `Include`. A
//! `Match` block is never evaluated, so its settings never apply.

use std::path::{Path, PathBuf};

/// OpenSSH's own limit on nested `Include`s.
const INCLUDE_DEPTH_LIMIT: usize = 16;

/// A parsed `ssh_config`, with each `Include`d file read in place.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SshConfig {
    directives: Vec<Directive>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Directive {
    Host(Vec<HostPattern>),
    Match,
    HostName(String),
    Include(SshConfig),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct HostPattern {
    negated: bool,
    pattern: String,
}

impl SshConfig {
    /// A config that sets nothing, as when there is no `~/.ssh/config`.
    pub const EMPTY: Self = Self {
        directives: Vec::new(),
    };

    /// The `HostName` ssh would use for `alias`, its tokens expanded, when
    /// the config sets one.
    pub fn host_name(&self, alias: &str) -> Option<String> {
        let alias = alias.to_ascii_lowercase();
        let value = first_host_name(&self.directives, &alias, true)?;
        expand_host_name_tokens(value, &alias)
    }

    /// A config from `text` alone, for tests that spell one out.
    #[cfg(any(test, feature = "test-support"))]
    pub fn from_text(text: &str) -> Self {
        Self::parse(text, &ConfigFiles::new(Path::new("/nonexistent-home")), 0)
    }

    fn parse(text: &str, files: &ConfigFiles<'_>, depth: usize) -> Self {
        let mut directives = Vec::new();
        for line in text.lines() {
            let Some((keyword, arguments)) = config_line(line) else {
                continue;
            };
            match keyword.to_ascii_lowercase().as_str() {
                "host" => directives.push(Directive::Host(
                    arguments
                        .iter()
                        .map(|word| HostPattern::new(word))
                        .collect(),
                )),
                "match" => directives.push(Directive::Match),
                "hostname" => {
                    if let Some(name) = arguments.into_iter().next() {
                        directives.push(Directive::HostName(name));
                    }
                }
                "include" if depth < INCLUDE_DEPTH_LIMIT => {
                    for argument in arguments {
                        for path in files.include_paths(&argument) {
                            if let Ok(text) = std::fs::read_to_string(&path) {
                                let included = Self::parse(&text, files, depth + 1);
                                directives.push(Directive::Include(included));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Self { directives }
    }
}

/// The first `HostName` that applies to `alias`. Settings before the first
/// `Host` line apply to every host, and an included file starts in the state
/// of the line that includes it and leaves that state unchanged, as in
/// OpenSSH's `readconf.c`.
fn first_host_name<'a>(directives: &'a [Directive], alias: &str, active: bool) -> Option<&'a str> {
    let mut active = active;
    for directive in directives {
        match directive {
            Directive::Host(patterns) => active = HostPattern::list_matches(patterns, alias),
            Directive::Match => active = false,
            Directive::HostName(name) if active => return Some(name),
            Directive::Include(config) if active => {
                if let Some(name) = first_host_name(&config.directives, alias, true) {
                    return Some(name);
                }
            }
            Directive::HostName(_) | Directive::Include(_) => {}
        }
    }
    None
}

/// `HostName` takes only the `%h` (the alias) and `%%` tokens; a value with
/// any other token names no host.
fn expand_host_name_tokens(value: &str, alias: &str) -> Option<String> {
    let mut expanded = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            expanded.push(ch);
            continue;
        }
        match chars.next()? {
            'h' => expanded.push_str(alias),
            '%' => expanded.push('%'),
            _ => return None,
        }
    }
    Some(expanded.to_ascii_lowercase())
}

impl HostPattern {
    fn new(word: &str) -> Self {
        let word = word.to_ascii_lowercase();
        match word.strip_prefix('!') {
            Some(pattern) => Self {
                negated: true,
                pattern: pattern.to_string(),
            },
            None => Self {
                negated: false,
                pattern: word,
            },
        }
    }

    /// A `Host` line matches when one of its patterns does and none of its
    /// negated patterns does.
    fn list_matches(patterns: &[Self], alias: &str) -> bool {
        let mut matched = false;
        for pattern in patterns {
            if wildcard_match(&pattern.pattern, alias) {
                if pattern.negated {
                    return false;
                }
                matched = true;
            }
        }
        matched
    }
}

/// `*` matches any run of characters and `?` any one character.
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let (pattern, text) = (pattern.as_bytes(), text.as_bytes());
    let (mut p, mut t) = (0, 0);
    let mut backtrack = None;
    while t < text.len() {
        match pattern.get(p) {
            Some(b'*') => {
                backtrack = Some((p + 1, t));
                p += 1;
            }
            Some(&byte) if byte == b'?' || byte == text[t] => {
                p += 1;
                t += 1;
            }
            _ => match backtrack {
                Some((after_star, matched_until)) => {
                    p = after_star;
                    t = matched_until + 1;
                    backtrack = Some((after_star, t));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&byte| byte == b'*')
}

/// A line's keyword and its arguments. The keyword ends at whitespace or
/// `=`; arguments split on whitespace, and double quotes keep one together.
fn config_line(line: &str) -> Option<(&str, Vec<String>)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let keyword_end = line
        .find(|ch: char| ch == '=' || ch.is_whitespace())
        .unwrap_or(line.len());
    let (keyword, rest) = line.split_at(keyword_end);
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest);
    Some((keyword, arguments(rest)))
}

fn arguments(text: &str) -> Vec<String> {
    let mut arguments = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut quoted = false;
    for ch in text.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                in_word = true;
            }
            '#' if !quoted && !in_word => break,
            ch if ch.is_whitespace() && !quoted => {
                if in_word {
                    arguments.push(std::mem::take(&mut current));
                    in_word = false;
                }
            }
            ch => {
                current.push(ch);
                in_word = true;
            }
        }
    }
    if in_word {
        arguments.push(current);
    }
    arguments
}

/// Where `Include` arguments are resolved: `~/` is the home directory and
/// a relative path is under `~/.ssh`.
struct ConfigFiles<'a> {
    home: &'a Path,
    ssh_dir: PathBuf,
}

impl<'a> ConfigFiles<'a> {
    fn new(home: &'a Path) -> Self {
        Self {
            home,
            ssh_dir: home.join(".ssh"),
        }
    }

    /// The files an `Include` argument names: `~/` is the home directory, a
    /// relative path is under `~/.ssh`, and `*` or `?` in the file name
    /// match each file of that directory, in name order.
    fn include_paths(&self, argument: &str) -> Vec<PathBuf> {
        let path = match argument.strip_prefix("~/") {
            Some(rest) => self.home.join(rest),
            None if Path::new(argument).is_absolute() => PathBuf::from(argument),
            None => self.ssh_dir.join(argument),
        };
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return Vec::new();
        };
        if !name.contains(['*', '?']) {
            return vec![path];
        }
        let Some(dir) = path.parent() else {
            return Vec::new();
        };
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| !kind.is_dir()))
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|file| wildcard_match(name, file))
            })
            .map(|entry| entry.path())
            .collect();
        paths.sort();
        paths
    }
}

/// The user's `~/.ssh/config` and the files it includes. A missing or
/// unreadable file sets nothing.
pub fn read_user_config() -> SshConfig {
    std::env::home_dir().map_or(SshConfig::EMPTY, |home| read_config_in_home(&home))
}

fn read_config_in_home(home: &Path) -> SshConfig {
    let files = ConfigFiles::new(home);
    let path = files.ssh_dir.join("config");
    std::fs::read_to_string(&path)
        .map_or(SshConfig::EMPTY, |text| SshConfig::parse(&text, &files, 0))
}

#[cfg(test)]
mod tests;
