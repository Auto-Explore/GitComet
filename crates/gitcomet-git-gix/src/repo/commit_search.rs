//! `git log` searches of commit messages and hashes, and the read-only
//! preview of one hit. Nothing here fetches, prompts or writes a ref.

use super::GixRepo;
use crate::util::{
    push_read_only_diff_flags, run_git_capture_cancellable, run_git_parsed_stdout_cancellable,
};
use gitcomet_core::commit_search::{
    self, CommitSearchFile, CommitSearchPage, CommitSearchQuery, HASH_SCAN_LIMIT, MAX_OUTPUT_BYTES,
};
use gitcomet_core::domain::CommitId;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, Result};
use std::io::Read as _;
use std::path::Path;
use std::process::Command;

impl GixRepo {
    pub(super) fn search_commits_impl(
        &self,
        query: &CommitSearchQuery,
        cancellation: &CancellationToken,
    ) -> Result<CommitSearchPage> {
        query
            .validate()
            .map_err(|error| Error::new(ErrorKind::Backend(error.message().into())))?;
        cancellation.check_cancelled()?;
        let hash_like = query.is_hash_like();
        let term = query.trimmed_term();
        let mut cmd = self.read_only_cmd();
        cmd.args(search_args(query));
        let (output, truncated_output) = run_git_parsed_stdout_cancellable(
            cmd,
            "git log --grep",
            false,
            cancellation,
            |mut stdout| {
                let io = |error: std::io::Error| Error::new(ErrorKind::Io(error.kind()));
                let mut bytes = Vec::new();
                (&mut stdout)
                    .take(MAX_OUTPUT_BYTES as u64)
                    .read_to_end(&mut bytes)
                    .map_err(io)?;
                // Keep reading so Git can finish, without keeping the rest.
                let rest = std::io::copy(&mut stdout, &mut std::io::sink()).map_err(io)?;
                Ok((bytes, rest > 0))
            },
        )?;
        cancellation.check_cancelled()?;
        let text = String::from_utf8_lossy(&output);
        let mut hits = commit_search::parse_log_records(&text);
        if truncated_output {
            // The limit cut the last record short.
            hits.pop();
        }
        if hash_like {
            hits = commit_search::filter_hash_like(hits, term);
        }
        let mut page = commit_search::into_page(hits, query.limit);
        page.truncated_output = truncated_output;
        Ok(page)
    }

    pub(super) fn commit_search_files_impl(
        &self,
        id: &CommitId,
        cancellation: &CancellationToken,
    ) -> Result<Vec<CommitSearchFile>> {
        let mut cmd = self.preview_cmd(id)?;
        cmd.args(["--name-status", "-z"]);
        let output = run_git_capture_cancellable(cmd, "git show --name-status", cancellation)?;
        Ok(commit_search::parse_name_status(&output))
    }

    pub(super) fn commit_search_file_patch_impl(
        &self,
        id: &CommitId,
        path: &Path,
        cancellation: &CancellationToken,
    ) -> Result<String> {
        let mut cmd = self.preview_cmd(id)?;
        cmd.arg("--patch").arg("--").arg(path);
        run_git_capture_cancellable(cmd, "git show --patch", cancellation)
    }

    fn preview_cmd(&self, id: &CommitId) -> Result<Command> {
        if !commit_search::is_full_or_short_hash(&id.0) {
            return Err(Error::new(ErrorKind::Backend(format!(
                "Not a commit hash: {}",
                id.0
            ))));
        }
        let mut cmd = self.read_only_cmd();
        cmd.args([
            "show",
            "--format=",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--diff-merges=first-parent",
        ]);
        cmd.arg(id.0.as_ref());
        Ok(cmd)
    }

    /// Git that takes no locks and, in a partial clone, never fetches a
    /// missing object: the search only reads.
    fn read_only_cmd(&self) -> Command {
        let mut cmd = self.git_workdir_cmd();
        push_read_only_diff_flags(&mut cmd);
        cmd.env("GIT_NO_LAZY_FETCH", "1");
        cmd
    }
}

/// The `git log` arguments after the global options.
fn search_args(query: &CommitSearchQuery) -> Vec<String> {
    let hash_like = query.is_hash_like();
    let max_count = if hash_like {
        HASH_SCAN_LIMIT
    } else {
        query.limit.saturating_add(1)
    };
    let mut args: Vec<String> = [
        "log",
        "--no-show-signature",
        "--no-color",
        "--no-notes",
        "--no-decorate",
        "--branches",
        "--remotes",
        "-z",
        "--format=%H%x00%ct%x00%an%x00%B",
    ]
    .map(String::from)
    .into();
    if let Some(since) = query.since {
        args.push(format!("--since-as-filter=@{since}"));
    }
    if let Some(until) = query.until {
        args.push(format!("--until=@{}", until.saturating_sub(1)));
    }
    args.push(format!("--max-count={max_count}"));
    if !hash_like {
        args.push("-i".into());
        args.push("--fixed-strings".into());
        args.push(format!("--grep={}", query.trimmed_term()));
    }
    args.push("--".into());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_terms_grep_and_ask_for_one_extra_commit() {
        let mut query = CommitSearchQuery::new("Fix crash");
        query.limit = 10;
        query.since = Some(100);
        query.until = Some(200);
        let args = search_args(&query);
        assert!(args.contains(&"--since-as-filter=@100".to_string()));
        assert!(args.contains(&"--until=@199".to_string()));
        assert!(args.contains(&"--max-count=11".to_string()));
        assert!(args.contains(&"--grep=Fix crash".to_string()));
        assert!(args.contains(&"--fixed-strings".to_string()));
        assert_eq!(args.last().map(String::as_str), Some("--"));
    }

    #[test]
    fn hash_terms_read_widely_without_grep() {
        let args = search_args(&CommitSearchQuery::new("abc1"));
        assert!(args.contains(&format!("--max-count={HASH_SCAN_LIMIT}")));
        assert!(!args.iter().any(|arg| arg.starts_with("--grep")));
    }
}
