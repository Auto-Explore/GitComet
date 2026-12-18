use crate::git_flow::config::{BaseBranch, FlowConfig, FlowProblem, MergeStrategy, TopicType};
use crate::git_flow::inputs::ConfigEntry;
use crate::git_flow::settings::{ConfigEdit, FlowKey, FlowPreset, SettingsError};

fn entries(pairs: &[(&str, &str)]) -> Vec<ConfigEntry> {
    pairs
        .iter()
        .map(|(key, value)| ConfigEntry::new(*key, Some(value)))
        .collect()
}

/// Applies edits as `git config` would: a set replaces every value of its key.
fn apply(mut entries: Vec<ConfigEntry>, edits: &[ConfigEdit]) -> Vec<ConfigEntry> {
    for edit in edits {
        match edit {
            ConfigEdit::Set { key, value } => {
                let key = key.to_string();
                match entries.iter().position(|entry| entry.key == key) {
                    Some(position) => {
                        entries[position].value = Some(value.clone());
                        let mut index = 0;
                        entries.retain(|entry| {
                            index += 1;
                            index - 1 <= position || entry.key != key
                        });
                    }
                    None => entries.push(ConfigEntry::new(key, Some(value))),
                }
            }
            ConfigEdit::Unset { key } => {
                let key = key.to_string();
                entries.retain(|entry| entry.key != key);
            }
        }
    }
    entries
}

fn save(config: &FlowConfig, current: Vec<ConfigEntry>) -> Vec<ConfigEntry> {
    let edits = config.to_edits(&current);
    apply(current, &edits)
}

fn read(entries: &[ConfigEntry]) -> (FlowConfig, Vec<FlowProblem>) {
    let parsed = FlowConfig::parse(entries);
    (parsed.config.expect("configured"), parsed.problems)
}

fn value<'a>(entries: &'a [ConfigEntry], key: &str) -> Option<&'a str> {
    entries
        .iter()
        .find(|entry| entry.key == key)
        .and_then(|entry| entry.value.as_deref())
}

fn base(name: &str, parent: Option<&str>, auto_update: bool) -> BaseBranch {
    let strategy = match parent {
        Some(_) => MergeStrategy::Merge,
        None => MergeStrategy::None,
    };
    BaseBranch {
        name: name.to_owned(),
        parent: parent.map(str::to_owned),
        upstream_strategy: strategy,
        downstream_strategy: strategy,
        auto_update,
    }
}

fn topic(id: &str, parent: &str, start_point: &str, downstream: MergeStrategy) -> TopicType {
    TopicType {
        id: id.to_owned(),
        prefix: format!("{id}/"),
        parent: parent.to_owned(),
        start_point: start_point.to_owned(),
        upstream_strategy: MergeStrategy::Merge,
        downstream_strategy: downstream,
        tag: false,
        tag_prefix: String::new(),
        worktree: false,
    }
}

#[test]
fn test_presets_match_git_flow_next() {
    let classic = FlowPreset::Classic.config("master");
    assert_eq!(
        classic.bases,
        [
            base("master", None, false),
            base("develop", Some("master"), true)
        ]
    );
    let ids: Vec<_> = classic
        .topics
        .iter()
        .map(|topic| topic.id.as_str())
        .collect();
    assert_eq!(ids, ["feature", "bugfix", "release", "hotfix", "support"]);
    let release = &classic.topics[2];
    assert_eq!(
        (
            release.parent.as_str(),
            release.start_point.as_str(),
            release.tag
        ),
        ("master", "develop", true)
    );
    assert_eq!(classic.topics[4].upstream_strategy, MergeStrategy::None);

    let github = FlowPreset::GitHubFlow.config("main");
    assert_eq!(github.bases, [base("main", None, false)]);
    assert_eq!(
        github.topics,
        [topic("feature", "main", "main", MergeStrategy::Rebase)]
    );

    let gitlab = FlowPreset::GitLabFlow.config("master");
    assert_eq!(
        gitlab.bases,
        [
            base("production", None, false),
            base("staging", Some("production"), false),
            base("main", Some("staging"), false),
        ]
    );
    assert_eq!(
        gitlab.topics,
        [
            topic("feature", "main", "main", MergeStrategy::Rebase),
            topic("hotfix", "production", "production", MergeStrategy::Merge),
        ]
    );

    let custom = FlowPreset::Custom.config("trunk");
    assert_eq!(custom.bases, [base("trunk", None, false)]);
    assert_eq!(custom.topics, []);
}

#[test]
fn test_every_preset_reads_back_as_saved() {
    for preset in FlowPreset::ALL {
        let config = preset.config("main");
        let (read_back, problems) = read(&save(&config, Vec::new()));
        assert_eq!(read_back, config, "{preset:?}");
        assert_eq!(problems, [], "{preset:?}");
    }
}

#[test]
fn test_save_marks_the_repository_as_git_flow_next() {
    let saved = save(&FlowPreset::GitHubFlow.config("main"), Vec::new());
    assert_eq!(value(&saved, "gitflow.version"), Some("1.0"));
    assert_eq!(value(&saved, "gitflow.initialized"), Some("true"));
}

#[test]
fn test_save_writes_avh_keys_only_for_the_classic_shape() {
    let mut classic = FlowPreset::Classic.config("main");
    classic.topics[0].prefix = "feat/".to_owned();
    for topic in classic.topics.iter_mut().filter(|topic| topic.tag) {
        topic.tag_prefix = "v".to_owned();
    }
    let saved = save(&classic, Vec::new());
    for (key, expected) in [
        ("gitflow.branch.master", "main"),
        ("gitflow.branch.develop", "develop"),
        ("gitflow.prefix.feature", "feat/"),
        ("gitflow.prefix.bugfix", "bugfix/"),
        ("gitflow.prefix.release", "release/"),
        ("gitflow.prefix.hotfix", "hotfix/"),
        ("gitflow.prefix.support", "support/"),
        ("gitflow.prefix.versiontag", "v"),
    ] {
        assert_eq!(value(&saved, key), Some(expected), "{key}");
    }
    assert_eq!(read(&saved).1, []);

    let github = save(&FlowPreset::GitHubFlow.config("main"), Vec::new());
    assert!(
        github
            .iter()
            .all(|entry| !entry.key.starts_with("gitflow.prefix.")
                && entry.key != "gitflow.branch.master"
                && entry.key != "gitflow.branch.develop"),
        "{github:?}"
    );
}

#[test]
fn test_a_non_classic_save_removes_avh_keys_so_none_disagree() {
    let avh = entries(&[
        ("gitflow.branch.master", "master"),
        ("gitflow.branch.develop", "develop"),
        ("gitflow.prefix.feature", "feature/"),
        ("gitflow.prefix.release", "release/"),
        ("gitflow.prefix.versiontag", "v"),
        ("gitflow.branch.feature/x.base", "develop"),
        ("gitflow.feature.finish.no-ff", "true"),
    ]);
    let saved = save(&FlowPreset::GitHubFlow.config("master"), avh);
    let (read_back, problems) = read(&saved);
    assert_eq!(problems, []);
    assert_eq!(read_back.bases, [base("master", None, false)]);
    assert_eq!(value(&saved, "gitflow.prefix.feature"), None);
    assert_eq!(
        value(&saved, "gitflow.branch.feature/x.base"),
        Some("develop")
    );
    assert_eq!(value(&saved, "gitflow.feature.finish.no-ff"), Some("true"));
}

#[test]
fn test_classic_shape_needs_every_classic_type_where_avh_puts_it() {
    assert!(FlowPreset::Classic.config("main").has_classic_shape());
    let broken: [Breaks; 6] = [
        |config| {
            config.topics.pop();
        },
        |config| config.topics[0].parent = "main".to_owned(),
        |config| config.topics[2].start_point = "main".to_owned(),
        |config| config.topics[3].tag_prefix = "v".to_owned(),
        |config| config.bases[1].auto_update = false,
        |config| config.bases.push(base("staging", Some("main"), false)),
    ];
    for (index, breaks) in broken.into_iter().enumerate() {
        let mut config = FlowPreset::Classic.config("main");
        breaks(&mut config);
        assert!(!config.has_classic_shape(), "case {index}");
    }
}

#[test]
fn test_save_removes_the_definitions_of_dropped_types_and_stale_properties() {
    let current = save(&FlowPreset::Classic.config("main"), Vec::new());
    let mut config = FlowPreset::Classic.config("main");
    config.topics.retain(|topic| topic.id != "support");
    config.topics[2].tag_prefix = String::new();
    let current_with_base = apply(
        current,
        &[ConfigEdit::Set {
            key: FlowKey::parse("gitflow.branch.support/1.x.base").unwrap(),
            value: "main".to_owned(),
        }],
    );
    let saved = save(&config, current_with_base);
    let (read_back, problems) = read(&saved);
    assert_eq!(read_back, config);
    assert_eq!(problems, []);
    assert!(
        saved
            .iter()
            .all(|entry| !entry.key.starts_with("gitflow.branch.support.")),
        "{saved:?}"
    );
    assert_eq!(
        value(&saved, "gitflow.branch.support/1.x.base"),
        Some("main")
    );
}

#[test]
fn test_save_unsets_only_keys_that_exist() {
    let edits = FlowPreset::GitHubFlow.config("main").to_edits(&[]);
    assert!(
        edits
            .iter()
            .all(|edit| matches!(edit, ConfigEdit::Set { .. })),
        "{edits:?}"
    );
}

#[test]
fn test_flow_key_splits_at_the_first_and_last_dot() {
    let key = FlowKey::parse("gitflow.branch.release/1.x.parent").unwrap();
    assert_eq!(key.subsection.as_deref(), Some("branch.release/1.x"));
    assert_eq!(key.name, "parent");
    assert_eq!(key.to_string(), "gitflow.branch.release/1.x.parent");
    let key = FlowKey::parse("gitflow.version").unwrap();
    assert_eq!((key.subsection, key.name.as_str()), (None, "version"));
    assert_eq!(FlowKey::parse("core.hookspath"), None);
}

#[test]
fn test_validate_accepts_every_preset() {
    for preset in FlowPreset::ALL {
        assert_eq!(preset.config("main").validate(), [], "{preset:?}");
    }
}

/// Edits a valid config so that it breaks one rule.
type Breaks = fn(&mut FlowConfig);

#[test]
fn test_validate_reports_each_broken_rule() {
    let cases: Vec<(Breaks, SettingsError)> = vec![
        (
            |config| {
                config.bases.clear();
                config.topics.clear();
            },
            SettingsError::NoBaseBranch,
        ),
        (
            |config| config.topics[1].id = "bug fix".to_owned(),
            SettingsError::InvalidName {
                name: "bug fix".to_owned(),
            },
        ),
        (
            |config| config.topics[1].id = "bug/fix".to_owned(),
            SettingsError::SlashInTypeName {
                name: "bug/fix".to_owned(),
            },
        ),
        (
            |config| config.topics[0].id = "develop".to_owned(),
            SettingsError::DuplicateName {
                name: "develop".to_owned(),
            },
        ),
        (
            |config| config.topics[1].prefix = String::new(),
            SettingsError::EmptyPrefix {
                topic: "bugfix".to_owned(),
            },
        ),
        (
            |config| config.topics[1].prefix = "bug fix/".to_owned(),
            SettingsError::InvalidPrefix {
                topic: "bugfix".to_owned(),
                prefix: "bug fix/".to_owned(),
            },
        ),
        (
            |config| config.topics[1].prefix = "feature/".to_owned(),
            SettingsError::DuplicatePrefix {
                prefix: "feature/".to_owned(),
            },
        ),
        (
            |config| config.topics[2].parent = "trunk".to_owned(),
            SettingsError::UnknownParent {
                branch: "release".to_owned(),
                parent: "trunk".to_owned(),
            },
        ),
        (
            |config| config.bases[1].parent = Some("trunk".to_owned()),
            SettingsError::UnknownParent {
                branch: "develop".to_owned(),
                parent: "trunk".to_owned(),
            },
        ),
        (
            |config| config.topics[2].start_point = "feature".to_owned(),
            SettingsError::UnknownStartPoint {
                topic: "release".to_owned(),
                start_point: "feature".to_owned(),
            },
        ),
    ];
    for (breaks, expected) in cases {
        let mut config = FlowPreset::Classic.config("main");
        breaks(&mut config);
        assert_eq!(config.validate(), [expected]);
    }
}

#[test]
fn test_validate_reports_base_branches_in_a_parent_cycle() {
    let mut config = FlowPreset::GitLabFlow.config("main");
    config.bases[0].parent = Some("main".to_owned());
    assert_eq!(
        config.validate(),
        ["production", "staging", "main"].map(|branch| SettingsError::ParentCycle {
            branch: branch.to_owned()
        })
    );
}
