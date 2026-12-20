//! Include and exclude patterns for deep search paths.

use globset::{Glob, GlobBuilder, GlobSet, GlobSetBuilder};

/// Glob filters over repository-relative paths, written with `/`.
///
/// A pattern without a `/` matches a path's file name or any directory name
/// in it, the way `.gitignore` patterns do: `*.rs` matches `src/main.rs`,
/// `target` matches `target/debug/build.rs`. A pattern with a `/` matches the
/// whole path, `**` crossing directories.
#[derive(Clone, Debug, Default)]
pub struct PathFilter {
    include: Option<GlobSet>,
    exclude: Option<GlobSet>,
}

impl PathFilter {
    /// Fails with a message naming the first invalid pattern.
    pub fn new(include: &[String], exclude: &[String]) -> Result<Self, String> {
        Ok(Self {
            include: build(include)?,
            exclude: build(exclude)?,
        })
    }

    /// Whether neither list has a pattern.
    pub fn is_empty(&self) -> bool {
        self.include.is_none() && self.exclude.is_none()
    }

    /// Whether `path` passes: matches an include pattern, if any were given,
    /// and no exclude pattern.
    pub fn matches(&self, path: &str) -> bool {
        if let Some(exclude) = &self.exclude
            && matches_any(exclude, path)
        {
            return false;
        }
        self.include
            .as_ref()
            .is_none_or(|include| matches_any(include, path))
    }

    /// Whether a directory can be skipped whole: it is excluded itself.
    pub fn excludes_directory(&self, path: &str) -> bool {
        self.exclude
            .as_ref()
            .is_some_and(|exclude| matches_any(exclude, path))
    }
}

/// Patterns without a slash were also compiled as `**/pattern` and
/// `**/pattern/**`, so one match call covers the name and directory forms.
fn matches_any(set: &GlobSet, path: &str) -> bool {
    set.is_match(path)
}

fn build(patterns: &[String]) -> Result<Option<GlobSet>, String> {
    let mut builder = GlobSetBuilder::new();
    let mut any = false;
    for pattern in patterns {
        let pattern = pattern.trim();
        if pattern.is_empty() {
            continue;
        }
        let pattern = pattern.trim_start_matches("./");
        let anchored = pattern.trim_start_matches('/');
        let forms: Vec<String> = if pattern.contains('/') {
            let anchored = anchored.trim_end_matches('/');
            vec![anchored.to_owned(), format!("{anchored}/**")]
        } else {
            vec![
                pattern.to_owned(),
                format!("**/{pattern}"),
                format!("{pattern}/**"),
                format!("**/{pattern}/**"),
            ]
        };
        for form in forms {
            builder
                .add(glob(&form).map_err(|error| format!("Invalid pattern {pattern}: {error}"))?);
        }
        any = true;
    }
    if !any {
        return Ok(None);
    }
    builder
        .build()
        .map(Some)
        .map_err(|error| format!("Invalid pattern: {error}"))
}

fn glob(pattern: &str) -> Result<Glob, globset::Error> {
    GlobBuilder::new(pattern)
        .literal_separator(true)
        .backslash_escape(true)
        .build()
}
