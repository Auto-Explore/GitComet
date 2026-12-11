//! The messages of a finish's merges: the defaults, and git-flow-next's
//! `finish.mergemessage` and `finish.updatemessage` templates.

use crate::git_flow::plan::UpdateSource;

/// The message of the merge of `branch` into `target`, as Git words it.
pub fn default_merge_message(branch: &str, target: &str) -> String {
    format!("Merge branch '{branch}' into {target}")
}

/// The message of a squash of `branch` into `target`.
pub fn default_squash_message(branch: &str, target: &str) -> String {
    format!("Squash branch '{branch}' into {target}")
}

/// The message of the merge that brings `source` into `branch` after a finish.
pub fn default_update_message(source: &UpdateSource, branch: &str) -> String {
    match source {
        UpdateSource::Tag(tag) => format!("Merge tag '{tag}' into {branch}"),
        UpdateSource::Branch(source) => default_merge_message(source, branch),
    }
}

/// Expands a template as git-flow-next does: `%b` is `branch`, `%B` its full
/// refname, `%p` is `parent`, `%P` its full refname, and `%%` a percent sign.
/// Any other `%` stays as written.
pub fn expand_template(template: &str, branch: &str, parent: &str) -> String {
    let mut expanded = String::with_capacity(template.len());
    let mut chars = template.chars();
    while let Some(char) = chars.next() {
        if char != '%' {
            expanded.push(char);
            continue;
        }
        let rest = chars.clone();
        match chars.next() {
            Some('b') => expanded.push_str(branch),
            Some('B') => {
                expanded.push_str("refs/heads/");
                expanded.push_str(branch);
            }
            Some('p') => expanded.push_str(parent),
            Some('P') => {
                expanded.push_str("refs/heads/");
                expanded.push_str(parent);
            }
            Some('%') => expanded.push('%'),
            _ => {
                expanded.push('%');
                chars = rest;
            }
        }
    }
    expanded
}

#[cfg(test)]
mod tests {
    use crate::git_flow::messages::{
        default_merge_message, default_squash_message, default_update_message, expand_template,
    };
    use crate::git_flow::plan::UpdateSource;

    #[test]
    fn test_expand_template_replaces_each_placeholder_once() {
        for (template, expected) in [
            (
                "feat: merge %b into %p",
                "feat: merge feature/x into develop",
            ),
            ("%B -> %P", "refs/heads/feature/x -> refs/heads/develop"),
            ("100%% complete: %b", "100% complete: feature/x"),
            ("%%b stays", "%b stays"),
            ("odd %q and trailing %", "odd %q and trailing %"),
            ("", ""),
        ] {
            assert_eq!(
                expand_template(template, "feature/x", "develop"),
                expected,
                "{template}"
            );
        }
    }

    #[test]
    fn test_expand_template_does_not_expand_placeholders_inside_names() {
        assert_eq!(
            expand_template("%b into %p", "feature/%p", "develop"),
            "feature/%p into develop"
        );
    }

    #[test]
    fn test_default_messages_name_the_destination() {
        assert_eq!(
            default_merge_message("release/1.4", "main"),
            "Merge branch 'release/1.4' into main"
        );
        assert_eq!(
            default_squash_message("feature/x", "develop"),
            "Squash branch 'feature/x' into develop"
        );
        assert_eq!(
            default_update_message(&UpdateSource::Tag("v1.4".to_owned()), "develop"),
            "Merge tag 'v1.4' into develop"
        );
        assert_eq!(
            default_update_message(&UpdateSource::Branch("main".to_owned()), "develop"),
            "Merge branch 'main' into develop"
        );
    }
}
