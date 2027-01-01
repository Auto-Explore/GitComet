use crate::git_flow::config::FlowConfig;
use crate::git_flow::settings::FlowPreset;
use crate::git_flow::worktree_path::worktree_path;
use std::path::{Path, PathBuf};

fn config(template: Option<&str>) -> FlowConfig {
    FlowConfig {
        worktree_path: template.map(str::to_owned),
        ..FlowPreset::Classic.config("main")
    }
}

fn path(template: Option<&str>, branch: &str) -> Option<PathBuf> {
    worktree_path(
        &config(template),
        branch,
        Path::new("/work/app"),
        Some(Path::new("/home/me")),
    )
}

#[test]
fn test_worktree_path_defaults_to_a_sibling_folder_per_branch() {
    for template in [None, Some("   ")] {
        assert_eq!(
            path(template, "feature/login"),
            Some(PathBuf::from("/work/app-worktrees/feature/login"))
        );
    }
}

#[test]
fn test_worktree_path_expands_each_placeholder_with_or_without_spaces() {
    let template = "/wt/{{repo}}/{{ topicType }}/{{  branchName }}/{{ branch}}";
    assert_eq!(
        path(Some(template), "feature/a/b"),
        Some(PathBuf::from("/wt/app/feature/a/b/feature/a/b"))
    );
}

#[test]
fn test_worktree_path_gives_a_branch_of_no_type_its_full_name_and_no_type() {
    assert_eq!(
        path(Some("/wt/{{ topicType }}/{{ branchName }}"), "develop"),
        Some(PathBuf::from("/wt/develop"))
    );
    assert_eq!(
        path(Some("/wt/{{ topicType }}/{{ branchName }}"), "spike"),
        Some(PathBuf::from("/wt/spike"))
    );
}

#[test]
fn test_worktree_path_keeps_an_unknown_placeholder_as_written() {
    assert_eq!(
        path(Some("/wt/{{ branhc }}"), "feature/x"),
        Some(PathBuf::from("/wt/{{ branhc }}"))
    );
}

#[test]
fn test_worktree_path_resolves_a_relative_template_against_the_main_worktree() {
    assert_eq!(
        path(Some("./trees/../wt/{{ branchName }}"), "hotfix/1.2.1"),
        Some(PathBuf::from("/work/app/wt/1.2.1"))
    );
    assert_eq!(
        path(Some("../../../../{{ branch }}"), "feature/x"),
        Some(PathBuf::from("/feature/x"))
    );
}

#[test]
fn test_worktree_path_expands_a_leading_tilde_only() {
    assert_eq!(
        path(Some("~/wt/{{ branch }}"), "feature/x"),
        Some(PathBuf::from("/home/me/wt/feature/x"))
    );
    assert_eq!(
        path(Some("~"), "feature/x"),
        Some(PathBuf::from("/home/me"))
    );
    assert_eq!(
        path(Some("~other/{{ branch }}"), "feature/x"),
        Some(PathBuf::from("/work/app/~other/feature/x"))
    );
    assert_eq!(
        worktree_path(
            &config(Some("~/wt/{{ branch }}")),
            "feature/x",
            Path::new("/work/app"),
            None
        ),
        None
    );
}
