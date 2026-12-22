//! The file `commit.template` names: the text a project starts its commit
//! messages from.

use super::GixRepo;
use super::config::configured_comment_prefixes;
use gitcomet_core::domain::RepositoryMode;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::Result;
use std::io::Read as _;
use std::path::Path;

/// Far beyond any real template; a larger file is a wrong path.
const MAX_TEMPLATE_BYTES: u64 = 64 * 1024;

impl GixRepo {
    /// The template, or `None` without one. It is often configured for every
    /// repository, so one that cannot be read must not get in the way of
    /// work here: that is said on stderr, once until the reason changes.
    pub(super) fn commit_template_impl(&self) -> Option<String> {
        let (template, failure) = match self.read_commit_template() {
            Ok(template) => (template, None),
            Err(error) => (None, Some(error.to_string())),
        };
        if let Some(failure) = self.new_template_failure(failure) {
            eprintln!(
                "Could not read the commit template for {}: {failure}",
                self.spec.workdir.display()
            );
        }
        template
    }

    /// `failure`, unless it is what the last read ended with too.
    fn new_template_failure(&self, failure: Option<String>) -> Option<String> {
        let mut last = self
            .commit_template_failure
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if *last == failure {
            return None;
        }
        last.clone_from(&failure);
        failure
    }

    fn read_commit_template(&self) -> Result<Option<String>> {
        let _operation = self.operation_lease()?;
        if self.repository_mode_impl()? == RepositoryMode::Bare {
            return Ok(None);
        }
        let repo = self.repo_with_current_config()?;
        let Some(path) = repo
            .config_snapshot()
            .trusted_path("commit.template")
            .map_err(|error| Error::new(ErrorKind::Backend(format!("commit.template: {error}"))))?
        else {
            return Ok(None);
        };
        // An absolute path replaces the worktree's; Git reads a relative one
        // from its root too.
        let text = read_template(&self.spec.workdir.join(path))?;
        Ok(Some(without_comment_lines(
            &text,
            &configured_comment_prefixes(&repo),
        )))
    }
}

fn read_template(path: &Path) -> Result<String> {
    let refuse =
        |reason: &str| Error::new(ErrorKind::Backend(format!("{} {reason}", path.display())));
    let failed = |error: std::io::Error| refuse(&format!("can't be read: {error}"));
    // Opening a named pipe would wait for its writer.
    if !std::fs::metadata(path).map_err(failed)?.is_file() {
        return Err(refuse("is not a file"));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_TEMPLATE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(failed)?;
    if bytes.len() as u64 > MAX_TEMPLATE_BYTES {
        return Err(refuse("is over 64 KiB"));
    }
    String::from_utf8(bytes).map_err(|_| refuse("is not UTF-8"))
}

/// `text` without the lines Git's default cleanup leaves out of the commit.
/// With `auto` Git picks a prefix no line starts with, so it keeps them all.
fn without_comment_lines(text: &str, prefixes: &[Vec<u8>]) -> String {
    if prefixes
        .iter()
        .any(|prefix| prefix.eq_ignore_ascii_case(b"auto"))
    {
        return text.to_string();
    }
    text.split_inclusive('\n')
        .filter(|line| {
            !prefixes
                .iter()
                .any(|prefix| !prefix.is_empty() && line.as_bytes().starts_with(prefix))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::test_support::{git_success, init_test_repo, open_repo};

    #[test]
    fn a_failure_is_reported_once_until_it_changes() {
        let dir = tempfile::tempdir().unwrap();
        init_test_repo(dir.path());
        let repo = open_repo(dir.path());
        let read = || {
            let failure = repo.read_commit_template().err().map(|e| e.to_string());
            repo.new_template_failure(failure)
        };
        assert_eq!(read(), None);

        git_success(dir.path(), &["config", "commit.template", "template"]);
        let template = dir.path().join("template");
        assert!(read().unwrap().contains("can't be read"));
        assert_eq!(read(), None);
        std::fs::write(&template, b"\xff").unwrap();
        assert!(read().unwrap().ends_with("is not UTF-8"));
        assert_eq!(read(), None);
        std::fs::write(&template, "ok").unwrap();
        assert_eq!(read(), None);
        std::fs::write(&template, b"\xff").unwrap();
        assert!(read().is_some(), "a failure after a good read is new");
    }

    #[test]
    fn a_tilde_is_the_home_directory() {
        let dir = tempfile::tempdir().unwrap();
        init_test_repo(dir.path());
        let missing = "~/gitcomet-no-such-commit-template";
        git_success(dir.path(), &["config", "commit.template", missing]);
        let failure = open_repo(dir.path()).read_commit_template().unwrap_err();
        assert!(!failure.to_string().contains('~'), "{failure}");
        assert!(!failure.to_string().contains(dir.path().to_str().unwrap()));
    }
}
