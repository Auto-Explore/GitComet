//! What the Git Flow badge recommends, and what it is called.

use crate::git_flow::classify::{FlowRole, classify};
use crate::git_flow::config::{FlowConfig, MergeStrategy, TopicType};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FlowAction {
    Start { type_id: String },
    Finish { branch: String },
    UpdateFromParent { branch: String },
    Continue,
    Abort,
}

/// The badge menu: the recommended actions, then a Start for each type not
/// recommended.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct NextActions {
    pub recommended: Vec<FlowAction>,
    pub others: Vec<FlowAction>,
}

fn finishable(topic: &TopicType) -> bool {
    topic.upstream_strategy != MergeStrategy::None
}

fn start(topic: &TopicType) -> FlowAction {
    FlowAction::Start {
        type_id: topic.id.clone(),
    }
}

/// The types worth starting from `branch`: finishable ones that start there,
/// untagged first. Anywhere else, the first type.
fn recommended_starts(config: &FlowConfig, branch: Option<&str>) -> Vec<FlowAction> {
    let mut starting_here: Vec<&TopicType> = config
        .topics
        .iter()
        .filter(|topic| finishable(topic) && Some(topic.start_point.as_str()) == branch)
        .collect();
    starting_here.sort_by_key(|topic| topic.tag);
    if starting_here.is_empty() {
        return config.topics.first().map(start).into_iter().collect();
    }
    starting_here.into_iter().map(start).collect()
}

/// §6's table. `head` is the checked-out branch, `None` when detached;
/// `paused` is whether a finish is paused in this worktree.
pub fn next_actions(config: &FlowConfig, head: Option<&str>, paused: bool) -> NextActions {
    let recommended = match head.map(|branch| (branch, classify(branch, config))) {
        _ if paused => vec![FlowAction::Continue, FlowAction::Abort],
        Some((branch, FlowRole::Topic { topic, .. })) => {
            let mut actions = Vec::new();
            if finishable(topic) {
                actions.push(FlowAction::Finish {
                    branch: branch.to_owned(),
                });
            }
            if !topic.parent.is_empty() {
                actions.push(FlowAction::UpdateFromParent {
                    branch: branch.to_owned(),
                });
            }
            actions
        }
        Some((branch, FlowRole::Base(_))) => recommended_starts(config, Some(branch)),
        _ => recommended_starts(config, None),
    };
    let others = config
        .topics
        .iter()
        .map(start)
        .filter(|action| !recommended.contains(action))
        .collect();
    NextActions {
        recommended,
        others,
    }
}

/// A type's id as a label: `feature` reads "Feature".
pub fn type_label(type_id: &str) -> String {
    let mut chars = type_id.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// The badge's label: the type of the checked-out topic branch, with its name
/// for a tagged type ("Release 1.4"), else "Git Flow".
pub fn badge_label(config: &FlowConfig, head: Option<&str>) -> String {
    match head.map(|branch| classify(branch, config)) {
        Some(FlowRole::Topic { topic, short_name }) if topic.tag => {
            format!("{} {short_name}", type_label(&topic.id))
        }
        Some(FlowRole::Topic { topic, .. }) => type_label(&topic.id),
        _ => "Git Flow".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use crate::git_flow::next_action::{
        FlowAction, NextActions, badge_label, next_actions, type_label,
    };
    use crate::git_flow::settings::FlowPreset;

    fn start(type_id: &str) -> FlowAction {
        FlowAction::Start {
            type_id: type_id.to_owned(),
        }
    }

    fn starts(ids: &[&str]) -> Vec<FlowAction> {
        ids.iter().map(|id| start(id)).collect()
    }

    #[test]
    fn test_next_actions_follow_the_recommendation_table() {
        let config = FlowPreset::Classic.config("main");
        let all = ["feature", "bugfix", "release", "hotfix", "support"];
        let others = |recommended: &[&str]| -> Vec<FlowAction> {
            all.iter()
                .filter(|id| !recommended.contains(id))
                .map(|id| start(id))
                .collect()
        };
        let finish = |branch: &str| {
            vec![
                FlowAction::Finish {
                    branch: branch.to_owned(),
                },
                FlowAction::UpdateFromParent {
                    branch: branch.to_owned(),
                },
            ]
        };
        let cases: Vec<(Option<&str>, bool, NextActions)> = vec![
            (
                Some("feature/x"),
                true,
                NextActions {
                    recommended: vec![FlowAction::Continue, FlowAction::Abort],
                    others: starts(&all),
                },
            ),
            (
                Some("release/1.4"),
                false,
                NextActions {
                    recommended: finish("release/1.4"),
                    others: starts(&all),
                },
            ),
            (
                Some("develop"),
                false,
                NextActions {
                    recommended: starts(&["feature", "bugfix", "release"]),
                    others: others(&["feature", "bugfix", "release"]),
                },
            ),
            (
                Some("main"),
                false,
                NextActions {
                    recommended: starts(&["hotfix"]),
                    others: others(&["hotfix"]),
                },
            ),
            (
                Some("support/1.x"),
                false,
                NextActions {
                    recommended: vec![FlowAction::UpdateFromParent {
                        branch: "support/1.x".to_owned(),
                    }],
                    others: others(&[]),
                },
            ),
            (
                Some("wip"),
                false,
                NextActions {
                    recommended: starts(&["feature"]),
                    others: others(&["feature"]),
                },
            ),
            (
                None,
                false,
                NextActions {
                    recommended: starts(&["feature"]),
                    others: others(&["feature"]),
                },
            ),
        ];
        for (head, paused, expected) in cases {
            assert_eq!(next_actions(&config, head, paused), expected, "{head:?}");
        }
    }

    #[test]
    fn test_next_actions_put_untagged_types_first() {
        let mut config = FlowPreset::Classic.config("main");
        config.topics.rotate_left(2);
        assert_eq!(
            next_actions(&config, Some("develop"), false).recommended,
            starts(&["feature", "bugfix", "release"])
        );
    }

    #[test]
    fn test_badge_label_names_the_type_and_a_tagged_branch() {
        let config = FlowPreset::Classic.config("main");
        let cases = [
            (Some("feature/login"), "Feature"),
            (Some("release/1.4"), "Release 1.4"),
            (Some("hotfix/1.4.1"), "Hotfix 1.4.1"),
            (Some("develop"), "Git Flow"),
            (Some("wip"), "Git Flow"),
            (None, "Git Flow"),
        ];
        for (head, expected) in cases {
            assert_eq!(badge_label(&config, head), expected, "{head:?}");
        }
        assert_eq!(type_label(""), "");
    }
}
