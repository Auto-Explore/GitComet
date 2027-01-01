//! Where Start puts a branch's new worktree: the `gitflow.worktreePath`
//! template, expanded as git-flow-next expands it.

use crate::domain::fold_dot_components;
use crate::git_flow::classify::{FlowRole, classify};
use crate::git_flow::config::FlowConfig;
use regex::{Captures, Regex};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// The template when `gitflow.worktreePath` is unset or blank: a sibling of
/// the main worktree, one folder per branch.
pub const DEFAULT_TEMPLATE: &str = "../{{ repo }}-worktrees/{{ branch }}";

/// `{{ name }}` and `{{name}}` alike.
static PLACEHOLDER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{\{\s*(\w+)\s*\}\}").expect("the placeholder pattern parses"));

/// The absolute path of `branch`'s new worktree. `{{ repo }}` is the main
/// worktree's folder name, `{{ branch }}` the full branch name, and
/// `{{ branchName }}` and `{{ topicType }}` the name after the type's prefix
/// and the type, or the full name and nothing for a branch of no type. An
/// unknown placeholder stays as written, so a typo shows in the path. A
/// leading `~` is `home`, and a relative path starts at the main worktree.
/// `None` when the template starts with `~` and there is no home folder.
pub fn worktree_path(
    config: &FlowConfig,
    branch: &str,
    main_worktree: &Path,
    home: Option<&Path>,
) -> Option<PathBuf> {
    let template = config
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|template| !template.is_empty())
        .unwrap_or(DEFAULT_TEMPLATE);
    let (topic_type, branch_name) = match classify(branch, config) {
        FlowRole::Topic { topic, short_name } => (topic.id.as_str(), short_name),
        FlowRole::Base(_) | FlowRole::Unrelated => ("", branch),
    };
    let repo = main_worktree
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let expanded = PLACEHOLDER.replace_all(template, |found: &Captures<'_>| match &found[1] {
        "repo" => repo.clone(),
        "branch" => branch.to_owned(),
        "branchName" => branch_name.to_owned(),
        "topicType" => topic_type.to_owned(),
        _ => found[0].to_owned(),
    });
    if let Some(rest) = home_relative(&expanded) {
        return Some(fold_dot_components(&home?.join(rest)));
    }
    Some(fold_dot_components(&main_worktree.join(expanded.as_ref())))
}

/// What follows `~` in `~` or `~/…`; `~user` is never expanded.
fn home_relative(path: &str) -> Option<&str> {
    let rest = path.strip_prefix('~')?;
    match rest.chars().next() {
        None => Some(""),
        Some(separator) if std::path::is_separator(separator) => Some(&rest[1..]),
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests;
