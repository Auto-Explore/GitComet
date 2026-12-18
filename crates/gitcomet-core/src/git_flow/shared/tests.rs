use crate::git_flow::inputs::{ConfigEntry, ConfigScope, GitFlowInputs, SharedFlowFile};
use crate::git_flow::settings::{ConfigEdit, FlowKey};
use crate::git_flow::shared::{
    SharedDifference, Sharing, auto_init, shared_diff, shared_edits, shared_file_entries, sharing,
};

fn entry(key: &str, value: &str) -> ConfigEntry {
    ConfigEntry::new(key, Some(value))
}

fn set(key: &str, value: &str) -> ConfigEdit {
    ConfigEdit::Set {
        key: FlowKey::parse(key).unwrap(),
        value: value.to_owned(),
    }
}

fn unset(key: &str) -> ConfigEdit {
    ConfigEdit::Unset {
        key: FlowKey::parse(key).unwrap(),
    }
}

#[test]
fn test_only_allowlisted_keys_are_shared_and_paths_need_trust() {
    let cases = [
        ("gitflow.version", "1.0", Some(Sharing::Plain)),
        ("gitflow.origin", "upstream", Some(Sharing::Plain)),
        ("gitflow.branch.master", "main", Some(Sharing::Plain)),
        ("gitflow.prefix.versiontag", "v", Some(Sharing::Plain)),
        (
            "gitflow.branch.feature.startpoint",
            "develop",
            Some(Sharing::Plain),
        ),
        (
            "gitflow.branch.release/1.0.tagprefix",
            "v",
            Some(Sharing::Plain),
        ),
        ("gitflow.feature.finish.no-ff", "true", Some(Sharing::Plain)),
        (
            "gitflow.release.finish.merge",
            "squash",
            Some(Sharing::Plain),
        ),
        (
            "gitflow.release.finish.mergemessage",
            "Merge %b",
            Some(Sharing::Plain),
        ),
        ("gitflow.path.hooks", ".githooks", Some(Sharing::Path)),
        (
            "gitflow.worktreepath",
            "../trees/{{ branch }}",
            Some(Sharing::Path),
        ),
        (
            "gitflow.release.finish.messagefile",
            "notes",
            Some(Sharing::Path),
        ),
        (
            "gitflow.hotfix.finish.signingkey",
            "ABCD",
            Some(Sharing::Path),
        ),
        ("gitflow.release.finish.message", "Release", None),
        ("gitflow.branch.feature/x.base", "develop", None),
        ("gitflow.worktree.feature/x.managed", "true", None),
        ("gitflow.shared.trusthooks", "true", None),
        ("gitflow.shared.autoinit", "true", None),
        ("gitflow.multi-hotfix", "true", None),
        ("gitflow.unknown", "x", None),
    ];
    for (key, value, expected) in cases {
        assert_eq!(sharing(&entry(key, value)), expected, "{key}");
    }
}

#[test]
fn test_shared_diff_lists_changed_new_and_stale_keys_against_the_local_config() {
    let local = vec![
        entry("gitflow.prefix.feature", "feat/"),
        entry("gitflow.origin", "origin"),
        ConfigEntry::scoped("gitflow.prefix.bugfix", Some("fix/"), ConfigScope::Global),
        entry("gitflow.branch.feature/x.base", "develop"),
    ];
    let file = vec![
        entry("gitflow.prefix.feature", "feature/"),
        entry("gitflow.prefix.bugfix", "bugfix/"),
        entry("gitflow.path.hooks", ".githooks"),
    ];
    assert_eq!(
        shared_diff(&local, &file),
        [
            SharedDifference {
                key: "gitflow.prefix.feature".to_owned(),
                local: Some("feat/".to_owned()),
                file: Some("feature/".to_owned()),
                sharing: Sharing::Plain,
            },
            SharedDifference {
                key: "gitflow.prefix.bugfix".to_owned(),
                local: None,
                file: Some("bugfix/".to_owned()),
                sharing: Sharing::Plain,
            },
            SharedDifference {
                key: "gitflow.path.hooks".to_owned(),
                local: None,
                file: Some(".githooks".to_owned()),
                sharing: Sharing::Path,
            },
            SharedDifference {
                key: "gitflow.origin".to_owned(),
                local: Some("origin".to_owned()),
                file: None,
                sharing: Sharing::Plain,
            },
        ]
    );
}

#[test]
fn test_shared_edits_copy_paths_only_with_trust_and_remove_stale_keys() {
    let local = vec![
        entry("gitflow.origin", "origin"),
        entry("gitflow.prefix.feature", "feature/"),
    ];
    let file = vec![
        entry("gitflow.prefix.feature", "feature/"),
        entry("gitflow.prefix.hotfix", "hf/"),
        entry("gitflow.path.hooks", ".githooks"),
        entry("gitflow.release.finish.messagefile", "notes.txt"),
        entry("gitflow.worktreepath", "../trees"),
    ];
    assert_eq!(
        shared_edits(&local, &file, false),
        [set("gitflow.prefix.hotfix", "hf/"), unset("gitflow.origin")]
    );
    assert_eq!(
        shared_edits(&local, &file, true),
        [
            set("gitflow.prefix.hotfix", "hf/"),
            set("gitflow.path.hooks", ".githooks"),
            set("gitflow.release.finish.messagefile", "notes.txt"),
            set("gitflow.worktreepath", "../trees"),
            unset("gitflow.origin"),
            set("gitflow.shared.trusthooks", "true"),
        ]
    );
}

#[test]
fn test_save_writes_the_local_shared_keys_once_with_their_last_value() {
    let config = vec![
        entry("gitflow.prefix.feature", "feat/"),
        ConfigEntry::scoped("gitflow.origin", Some("up"), ConfigScope::Global),
        entry("gitflow.branch.feature/x.base", "develop"),
        entry("gitflow.prefix.feature", "feature/"),
        entry("gitflow.path.hooks", ".githooks"),
    ];
    assert_eq!(
        shared_file_entries(&config),
        [
            entry("gitflow.prefix.feature", "feature/"),
            entry("gitflow.path.hooks", ".githooks"),
        ]
    );
}

#[test]
fn test_auto_init_copies_only_into_a_clone_without_settings_when_asked() {
    let file = SharedFlowFile::Present(vec![entry("gitflow.prefix.feature", "feature/")]);
    let user = |key: &str| ConfigEntry::scoped(key, Some("true"), ConfigScope::Global);
    let inputs = |config: Vec<ConfigEntry>, shared_file: SharedFlowFile| GitFlowInputs {
        config,
        shared_file,
        ..GitFlowInputs::default()
    };
    assert_eq!(
        auto_init(&inputs(vec![user("gitflow.shared.autoinit")], file.clone())),
        Some(false)
    );
    assert_eq!(
        auto_init(&inputs(
            vec![
                user("gitflow.shared.autoinit"),
                user("gitflow.shared.trusthooks")
            ],
            file.clone()
        )),
        Some(true)
    );
    assert_eq!(auto_init(&inputs(Vec::new(), file.clone())), None);
    assert_eq!(
        auto_init(&inputs(
            vec![
                user("gitflow.shared.autoinit"),
                entry("gitflow.branch.master", "main")
            ],
            file
        )),
        None
    );
    assert_eq!(
        auto_init(&inputs(
            vec![user("gitflow.shared.autoinit")],
            SharedFlowFile::Absent
        )),
        None
    );
}
