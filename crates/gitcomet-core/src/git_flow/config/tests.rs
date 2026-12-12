use crate::git_flow::config::{
    BaseBranch, FlowConfig, FlowParse, FlowProblem, FlowSource, MergeStrategy, TopicType,
};
use crate::git_flow::inputs::ConfigEntry;
use std::collections::BTreeMap;

/// Config keys and values; `None` is a key without `=`.
type Pairs<'a> = &'a [(&'a str, Option<&'a str>)];

fn entries(pairs: Pairs) -> Vec<ConfigEntry> {
    pairs
        .iter()
        .map(|(key, value)| ConfigEntry::new(*key, *value))
        .collect()
}

fn parse(pairs: Pairs) -> FlowParse {
    FlowConfig::parse(&entries(pairs))
}

fn config(pairs: Pairs) -> FlowConfig {
    let parsed = parse(pairs);
    parsed.config.expect("configured")
}

fn base(name: &str, parent: Option<&str>, auto_update: bool) -> BaseBranch {
    let (upstream_strategy, downstream_strategy) = match parent {
        Some(_) => (MergeStrategy::Merge, MergeStrategy::Merge),
        None => (MergeStrategy::None, MergeStrategy::None),
    };
    BaseBranch {
        name: name.to_owned(),
        parent: parent.map(str::to_owned),
        upstream_strategy,
        downstream_strategy,
        auto_update,
    }
}

fn topic(id: &str, prefix: &str, parent: &str, start_point: &str) -> TopicType {
    TopicType {
        id: id.to_owned(),
        prefix: prefix.to_owned(),
        parent: parent.to_owned(),
        start_point: start_point.to_owned(),
        upstream_strategy: MergeStrategy::Merge,
        downstream_strategy: MergeStrategy::Merge,
        tag: false,
        tag_prefix: String::new(),
        worktree: false,
    }
}

fn avh_topics(production: &str, develop: &str, prefix: &str, tag_prefix: &str) -> Vec<TopicType> {
    vec![
        TopicType {
            downstream_strategy: MergeStrategy::Rebase,
            ..topic("feature", &format!("{prefix}feature/"), develop, develop)
        },
        TopicType {
            downstream_strategy: MergeStrategy::Rebase,
            ..topic("bugfix", &format!("{prefix}bugfix/"), develop, develop)
        },
        TopicType {
            tag: true,
            tag_prefix: tag_prefix.to_owned(),
            ..topic("release", &format!("{prefix}release/"), production, develop)
        },
        TopicType {
            downstream_strategy: MergeStrategy::Rebase,
            tag: true,
            tag_prefix: tag_prefix.to_owned(),
            ..topic(
                "hotfix",
                &format!("{prefix}hotfix/"),
                production,
                production,
            )
        },
        TopicType {
            upstream_strategy: MergeStrategy::None,
            downstream_strategy: MergeStrategy::None,
            ..topic(
                "support",
                &format!("{prefix}support/"),
                production,
                production,
            )
        },
    ]
}

#[test]
fn test_parse_reports_not_configured_without_a_marker_key() {
    let cases: &[(&str, Pairs)] = &[
        ("no keys", &[]),
        ("empty version", &[("gitflow.version", Some(""))]),
        ("empty master", &[("gitflow.branch.master", Some(""))]),
        (
            "empty feature prefix",
            &[("gitflow.prefix.feature", Some(""))],
        ),
        (
            "only a start record",
            &[("gitflow.branch.feature/x.base", Some("develop"))],
        ),
        (
            "only a command option",
            &[("gitflow.feature.finish.squash", Some("true"))],
        ),
        (
            "only another prefix",
            &[("gitflow.prefix.release", Some("rel/"))],
        ),
    ];
    for (name, pairs) in cases {
        assert_eq!(parse(pairs), FlowParse::default(), "{name}");
    }
}

#[test]
fn test_parse_picks_the_key_set_by_the_marker_key() {
    let cases: &[(&str, Pairs, FlowSource)] = &[
        (
            "version",
            &[("gitflow.version", Some("1.0"))],
            FlowSource::Next,
        ),
        (
            "master",
            &[("gitflow.branch.master", Some("main"))],
            FlowSource::Avh,
        ),
        (
            "feature prefix",
            &[("gitflow.prefix.feature", Some("f/"))],
            FlowSource::Avh,
        ),
        (
            "version beside AVH keys",
            &[
                ("gitflow.branch.master", Some("master")),
                ("gitflow.version", Some("1.0")),
            ],
            FlowSource::Next,
        ),
    ];
    for (name, pairs, source) in cases {
        assert_eq!(config(pairs).source, *source, "{name}");
    }
}

#[test]
fn test_parse_maps_avh_defaults_onto_the_model() {
    let parsed = parse(&[("gitflow.prefix.feature", Some("feature/"))]);
    assert_eq!(parsed.problems, []);
    let config = parsed.config.unwrap();
    assert_eq!(
        config,
        FlowConfig {
            source: FlowSource::Avh,
            remote: "origin".to_owned(),
            bases: vec![
                base("master", None, false),
                base("develop", Some("master"), true),
            ],
            topics: avh_topics("master", "develop", "", ""),
            options: BTreeMap::new(),
            multi_hotfix: false,
            worktree_path: None,
            hooks_path: None,
        }
    );
}

#[test]
fn test_parse_maps_avh_custom_keys_onto_the_model() {
    let parsed = parse(&[
        ("gitflow.branch.master", Some("main")),
        ("gitflow.branch.develop", Some("dev")),
        ("gitflow.prefix.feature", Some("x/feature/")),
        ("gitflow.prefix.bugfix", Some("x/bugfix/")),
        ("gitflow.prefix.release", Some("x/release/")),
        ("gitflow.prefix.hotfix", Some("x/hotfix/")),
        ("gitflow.prefix.support", Some("x/support/")),
        ("gitflow.prefix.versiontag", Some("v")),
        ("gitflow.origin", Some("upstream")),
        ("gitflow.multi-hotfix", None),
        ("gitflow.path.hooks", Some("/hooks")),
    ]);
    assert_eq!(parsed.problems, []);
    let config = parsed.config.unwrap();
    assert_eq!(config.remote, "upstream");
    assert_eq!(
        config.bases,
        [base("main", None, false), base("dev", Some("main"), true)]
    );
    assert_eq!(config.topics, avh_topics("main", "dev", "x/", "v"));
    assert!(config.multi_hotfix);
    assert_eq!(config.hooks_path.as_deref(), Some("/hooks"));
}

#[test]
fn test_parse_keeps_an_explicitly_empty_avh_prefix_and_reports_it() {
    let parsed = parse(&[
        ("gitflow.branch.master", Some("master")),
        ("gitflow.prefix.bugfix", Some("")),
    ]);
    let config = parsed.config.unwrap();
    assert_eq!(config.topics[1].id, "bugfix");
    assert_eq!(config.topics[1].prefix, "");
    assert_eq!(
        parsed.problems,
        [FlowProblem::MissingPrefix {
            topic: "bugfix".to_owned()
        }]
    );
}

fn classic_next() -> Vec<(&'static str, Option<&'static str>)> {
    vec![
        ("gitflow.version", Some("1.0")),
        ("gitflow.branch.main.type", Some("base")),
        ("gitflow.branch.develop.type", Some("base")),
        ("gitflow.branch.develop.parent", Some("main")),
        ("gitflow.branch.develop.autoupdate", Some("true")),
        ("gitflow.branch.develop.upstreamstrategy", Some("merge")),
        ("gitflow.branch.develop.downstreamstrategy", Some("merge")),
        ("gitflow.branch.feature.type", Some("topic")),
        ("gitflow.branch.feature.parent", Some("develop")),
        ("gitflow.branch.feature.startpoint", Some("develop")),
        ("gitflow.branch.feature.prefix", Some("feat/")),
        ("gitflow.branch.feature.upstreamstrategy", Some("squash")),
        ("gitflow.branch.feature.downstreamstrategy", Some("rebase")),
        ("gitflow.branch.feature.worktree", Some("yes")),
        ("gitflow.branch.release.type", Some("topic")),
        ("gitflow.branch.release.parent", Some("main")),
        ("gitflow.branch.release.startpoint", Some("develop")),
        ("gitflow.branch.release.prefix", Some("release/")),
        ("gitflow.branch.release.tag", None),
        ("gitflow.branch.release.tagprefix", Some("v")),
    ]
}

#[test]
fn test_parse_reads_git_flow_next_definitions() {
    let parsed = parse(&classic_next());
    assert_eq!(parsed.problems, []);
    let config = parsed.config.unwrap();
    assert_eq!(config.source, FlowSource::Next);
    assert_eq!(
        config.bases,
        [
            base("main", None, false),
            base("develop", Some("main"), true)
        ]
    );
    assert_eq!(
        config.topics,
        [
            TopicType {
                upstream_strategy: MergeStrategy::Squash,
                downstream_strategy: MergeStrategy::Rebase,
                worktree: true,
                ..topic("feature", "feat/", "develop", "develop")
            },
            TopicType {
                tag: true,
                tag_prefix: "v".to_owned(),
                ..topic("release", "release/", "main", "develop")
            },
        ]
    );
}

#[test]
fn test_parse_fills_git_flow_next_omissions_as_git_flow_next_does() {
    let config = config(&[
        ("gitflow.version", Some("1.0")),
        ("gitflow.branch.trunk.type", Some("base")),
        ("gitflow.branch.next.type", Some("base")),
        ("gitflow.branch.next.parent", Some("trunk")),
        ("gitflow.branch.topic.type", Some("topic")),
        ("gitflow.branch.topic.parent", Some("next")),
        ("gitflow.branch.topic.prefix", Some("topic/")),
    ]);
    assert_eq!(
        config.bases,
        [
            base("trunk", None, false),
            base("next", Some("trunk"), false)
        ]
    );
    assert_eq!(config.topics, [topic("topic", "topic/", "next", "next")]);
}

#[test]
fn test_parse_keeps_dots_in_branch_names_inside_keys() {
    let config = config(&[
        ("gitflow.version", Some("1.0")),
        ("gitflow.branch.main.v2.type", Some("base")),
        ("gitflow.branch.fix.ui.type", Some("topic")),
        ("gitflow.branch.fix.ui.parent", Some("main.v2")),
        ("gitflow.branch.fix.ui.prefix", Some("fix.ui/")),
    ]);
    assert_eq!(config.bases, [base("main.v2", None, false)]);
    assert_eq!(
        config.topics,
        [topic("fix.ui", "fix.ui/", "main.v2", "main.v2")]
    );
}

#[test]
fn test_parse_reports_invalid_git_flow_next_values() {
    let cases: &[(&str, (&str, &str))] = &[
        (
            "gitflow.branch.develop.type",
            ("gitflow.branch.develop.type", "Base"),
        ),
        (
            "gitflow.branch.develop.upstreamstrategy",
            ("gitflow.branch.develop.upstreamstrategy", "octopus"),
        ),
        (
            "gitflow.branch.develop.downstreamstrategy",
            ("gitflow.branch.develop.downstreamstrategy", "Merge"),
        ),
        (
            "gitflow.branch.develop.autoupdate",
            ("gitflow.branch.develop.autoupdate", "maybe"),
        ),
        ("gitflow.multi-hotfix", ("gitflow.multi-hotfix", "2x")),
    ];
    for (key, (expected_key, value)) in cases {
        let mut pairs = vec![
            ("gitflow.version", Some("1.0")),
            ("gitflow.branch.main.type", Some("base")),
            ("gitflow.branch.develop.type", Some("base")),
            ("gitflow.branch.develop.parent", Some("main")),
        ];
        pairs.push((key, Some(value)));
        assert_eq!(
            parse(&pairs).problems,
            [FlowProblem::InvalidValue {
                key: (*expected_key).to_owned(),
                value: (*value).to_owned(),
            }],
            "{key}"
        );
    }
}

#[test]
fn test_parse_reads_git_booleans() {
    let cases: &[(Option<&str>, bool)] = &[
        (None, true),
        (Some("true"), true),
        (Some("YES"), true),
        (Some("on"), true),
        (Some("1"), true),
        (Some("-3"), true),
        (Some("false"), false),
        (Some("No"), false),
        (Some("off"), false),
        (Some("0"), false),
        (Some(""), false),
    ];
    for (value, expected) in cases {
        let parsed = parse(&[
            ("gitflow.prefix.feature", Some("feature/")),
            ("gitflow.multi-hotfix", *value),
        ]);
        assert_eq!(parsed.problems, [], "{value:?}");
        assert_eq!(parsed.config.unwrap().multi_hotfix, *expected, "{value:?}");
    }
}

#[test]
fn test_parse_reports_broken_git_flow_next_parents() {
    let parsed = parse(&[
        ("gitflow.version", Some("1.0")),
        ("gitflow.branch.main.type", Some("base")),
        ("gitflow.branch.develop.type", Some("base")),
        ("gitflow.branch.develop.parent", Some("mian")),
        ("gitflow.branch.feature.type", Some("topic")),
        ("gitflow.branch.feature.prefix", Some("feature/")),
        ("gitflow.branch.hotfix.type", Some("topic")),
        ("gitflow.branch.hotfix.parent", Some("feature")),
        ("gitflow.branch.hotfix.prefix", Some("hotfix/")),
    ]);
    assert_eq!(
        parsed.problems,
        [
            FlowProblem::MissingParent {
                branch: "feature".to_owned()
            },
            FlowProblem::UnknownParent {
                branch: "develop".to_owned(),
                parent: "mian".to_owned()
            },
            FlowProblem::UnknownParent {
                branch: "hotfix".to_owned(),
                parent: "feature".to_owned()
            },
        ]
    );
    let config = parsed.config.unwrap();
    assert_eq!(
        config
            .topics
            .iter()
            .map(|topic| topic.id.as_str())
            .collect::<Vec<_>>(),
        ["hotfix"]
    );
}

#[test]
fn test_parse_drops_and_reports_a_type_whose_id_cannot_name_a_hook() {
    let parsed = parse(&[
        ("gitflow.version", Some("1.0")),
        ("gitflow.branch.main.type", Some("base")),
        ("gitflow.branch.x\\..\\..\\evil.type", Some("topic")),
        ("gitflow.branch.x\\..\\..\\evil.parent", Some("main")),
        ("gitflow.branch.x\\..\\..\\evil.prefix", Some("a/")),
        ("gitflow.branch.x/y.type", Some("topic")),
        ("gitflow.branch.x/y.parent", Some("main")),
        ("gitflow.branch.x/y.prefix", Some("b/")),
        ("gitflow.branch.feature.type", Some("topic")),
        ("gitflow.branch.feature.parent", Some("main")),
        ("gitflow.branch.feature.prefix", Some("feature/")),
    ]);
    assert_eq!(
        parsed.problems,
        [
            FlowProblem::InvalidTypeName {
                topic: "x\\..\\..\\evil".to_owned()
            },
            FlowProblem::InvalidTypeName {
                topic: "x/y".to_owned()
            },
        ]
    );
    assert_eq!(
        parsed.config.unwrap().topics,
        [topic("feature", "feature/", "main", "main")]
    );
}

#[test]
fn test_parse_reports_topic_prefix_problems() {
    let parsed = parse(&[
        ("gitflow.version", Some("1.0")),
        ("gitflow.branch.main.type", Some("base")),
        ("gitflow.branch.a.type", Some("topic")),
        ("gitflow.branch.a.parent", Some("main")),
        ("gitflow.branch.a.prefix", Some("x/")),
        ("gitflow.branch.b.type", Some("topic")),
        ("gitflow.branch.b.parent", Some("main")),
        ("gitflow.branch.b.prefix", Some("x/")),
        ("gitflow.branch.c.type", Some("topic")),
        ("gitflow.branch.c.parent", Some("main")),
    ]);
    assert_eq!(
        parsed.problems,
        [
            FlowProblem::MissingPrefix {
                topic: "c".to_owned()
            },
            FlowProblem::DuplicatePrefix {
                prefix: "x/".to_owned()
            },
        ]
    );
}

#[test]
fn test_parse_falls_back_to_defaults_when_git_flow_next_defines_no_branch() {
    let parsed = parse(&[
        ("gitflow.version", Some("1.0")),
        ("gitflow.branch.feature/x.base", Some("develop")),
    ]);
    assert_eq!(parsed.problems, [FlowProblem::NoBranchDefinitions]);
    let config = parsed.config.unwrap();
    assert_eq!(config.source, FlowSource::Next);
    assert_eq!(
        config.bases,
        [
            base("main", None, false),
            base("develop", Some("main"), true)
        ]
    );
    assert_eq!(config.topics, avh_topics("main", "develop", "", ""));
}

#[test]
fn test_parse_follows_git_flow_next_keys_and_reports_avh_keys_that_disagree() {
    let disagree =
        |avh_key: &str, avh_value: &str, followed: Option<&str>| FlowProblem::KeysDisagree {
            avh_key: avh_key.to_owned(),
            avh_value: avh_value.to_owned(),
            followed: followed.map(str::to_owned),
        };
    let cases: &[((&str, &str), Option<FlowProblem>)] = &[
        (("gitflow.branch.master", "main"), None),
        (
            ("gitflow.branch.master", "master"),
            Some(disagree("gitflow.branch.master", "master", Some("main"))),
        ),
        (("gitflow.branch.develop", "develop"), None),
        (
            ("gitflow.branch.develop", "dev"),
            Some(disagree("gitflow.branch.develop", "dev", Some("develop"))),
        ),
        (("gitflow.prefix.feature", "feat/"), None),
        (
            ("gitflow.prefix.feature", "feature/"),
            Some(disagree(
                "gitflow.prefix.feature",
                "feature/",
                Some("feat/"),
            )),
        ),
        (
            ("gitflow.prefix.hotfix", "hotfix/"),
            Some(disagree("gitflow.prefix.hotfix", "hotfix/", None)),
        ),
        (("gitflow.prefix.versiontag", "v"), None),
        (
            ("gitflow.prefix.versiontag", "release-"),
            Some(disagree("gitflow.prefix.versiontag", "release-", Some("v"))),
        ),
    ];
    for ((key, value), expected) in cases {
        let mut pairs = classic_next();
        pairs.push((key, Some(value)));
        let parsed = parse(&pairs);
        assert_eq!(
            parsed.problems,
            expected.iter().cloned().collect::<Vec<_>>(),
            "{key}={value}"
        );
        assert_eq!(
            parsed.config.unwrap().topics[0].prefix,
            "feat/",
            "{key}={value}"
        );
    }
}

#[test]
fn test_parse_takes_the_last_value_at_the_first_position() {
    let config = config(&[
        ("gitflow.version", Some("1.0")),
        ("gitflow.branch.main.type", Some("base")),
        ("gitflow.branch.b.type", Some("topic")),
        ("gitflow.branch.b.parent", Some("main")),
        ("gitflow.branch.b.prefix", Some("global/")),
        ("gitflow.branch.a.type", Some("topic")),
        ("gitflow.branch.a.parent", Some("main")),
        ("gitflow.branch.a.prefix", Some("a/")),
        ("gitflow.branch.b.prefix", Some("local/")),
        ("gitflow.origin", Some("first")),
        ("gitflow.origin", Some("second")),
    ]);
    assert_eq!(
        config
            .topics
            .iter()
            .map(|topic| (topic.id.as_str(), topic.prefix.as_str()))
            .collect::<Vec<_>>(),
        [("b", "local/"), ("a", "a/")]
    );
    assert_eq!(config.remote, "second");
}

#[test]
fn test_parse_keeps_command_options_and_settings() {
    let mut pairs = classic_next();
    pairs.extend([
        ("gitflow.feature.finish.squash", None),
        ("gitflow.release.finish.message", Some("Release %b")),
        ("gitflow.release.finish.message", Some("Ship %b")),
        ("gitflow.worktree.feature/x.managed", Some("true")),
        ("gitflow.shared.autoinit", Some("true")),
        (
            "gitflow.worktreepath",
            Some("../{{ repo }}-wt/{{ branch }}"),
        ),
    ]);
    let config = config(&pairs);
    assert_eq!(
        config.options,
        BTreeMap::from([
            ("feature.finish.squash".to_owned(), None),
            (
                "release.finish.message".to_owned(),
                Some("Ship %b".to_owned())
            ),
        ])
    );
    assert_eq!(
        config.worktree_path.as_deref(),
        Some("../{{ repo }}-wt/{{ branch }}")
    );
}

#[test]
fn test_missing_bases_names_each_base_branch_not_in_the_list() {
    let config = config(&classic_next());
    assert_eq!(
        config.missing_bases(["develop", "feat/x"]),
        [FlowProblem::MissingBaseBranch {
            name: "main".to_owned()
        }]
    );
    assert_eq!(config.missing_bases(["main", "develop"]), []);
}
