//! Which part of Git Flow a branch plays.

use crate::git_flow::config::{BaseBranch, FlowConfig, TopicType};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FlowRole<'a> {
    Base(&'a BaseBranch),
    Topic {
        topic: &'a TopicType,
        /// The name after the prefix, slashes included.
        short_name: &'a str,
    },
    Unrelated,
}

/// A base branch by exact name, else the topic type with the longest prefix.
pub fn classify<'a>(branch: &'a str, config: &'a FlowConfig) -> FlowRole<'a> {
    if let Some(base) = config.bases.iter().find(|base| base.name == branch) {
        return FlowRole::Base(base);
    }
    // Reversed so that, of two equal prefixes, the first defined wins.
    config
        .topics
        .iter()
        .rev()
        .filter(|topic| !topic.prefix.is_empty())
        .filter_map(|topic| {
            let short_name = branch.strip_prefix(topic.prefix.as_str())?;
            (!short_name.is_empty()).then_some((topic, short_name))
        })
        .max_by_key(|(topic, _)| topic.prefix.len())
        .map_or(FlowRole::Unrelated, |(topic, short_name)| FlowRole::Topic {
            topic,
            short_name,
        })
}

#[cfg(test)]
mod tests {
    use crate::git_flow::classify::{FlowRole, classify};
    use crate::git_flow::config::{BaseBranch, FlowConfig, FlowSource, MergeStrategy, TopicType};
    use std::collections::BTreeMap;

    fn topic(id: &str, prefix: &str) -> TopicType {
        TopicType {
            id: id.to_owned(),
            prefix: prefix.to_owned(),
            parent: "develop".to_owned(),
            start_point: "develop".to_owned(),
            upstream_strategy: MergeStrategy::Merge,
            downstream_strategy: MergeStrategy::Merge,
            tag: false,
            tag_prefix: String::new(),
            worktree: false,
        }
    }

    fn config() -> FlowConfig {
        FlowConfig {
            source: FlowSource::Next,
            remote: "origin".to_owned(),
            bases: vec![BaseBranch {
                name: "develop".to_owned(),
                parent: None,
                upstream_strategy: MergeStrategy::None,
                downstream_strategy: MergeStrategy::None,
                auto_update: false,
            }],
            topics: vec![
                topic("feature", "feature/"),
                topic("ui", "feature/ui/"),
                topic("empty", ""),
                topic("dev", "dev"),
                topic("later", "feature/"),
            ],
            options: BTreeMap::new(),
            multi_hotfix: false,
            worktree_path: None,
            hooks_path: None,
        }
    }

    #[test]
    fn test_classify_matches_bases_exactly_and_topics_by_longest_prefix() {
        let config = config();
        let cases: &[(&str, Option<(&str, &str)>)] = &[
            ("feature/login", Some(("feature", "login"))),
            ("feature/a/b", Some(("feature", "a/b"))),
            ("feature/ui/button", Some(("ui", "button"))),
            ("feature/ui", Some(("feature", "ui"))),
            ("feature/", None),
            ("features/x", None),
            ("Feature/x", None),
            ("main", None),
            ("devel", Some(("dev", "el"))),
        ];
        for (branch, expected) in cases {
            let role = classify(branch, &config);
            let actual = match role {
                FlowRole::Topic { topic, short_name } => Some((topic.id.as_str(), short_name)),
                FlowRole::Base(_) | FlowRole::Unrelated => None,
            };
            assert_eq!(actual, *expected, "{branch}");
            if expected.is_none() {
                assert_eq!(role, FlowRole::Unrelated, "{branch}");
            }
        }
    }

    #[test]
    fn test_classify_prefers_a_base_branch_over_a_matching_prefix() {
        let config = config();
        assert_eq!(
            classify("develop", &config),
            FlowRole::Base(&config.bases[0])
        );
    }
}
