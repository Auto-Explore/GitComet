use crate::domain::{CommitId, UpstreamDivergence};
use crate::git_flow::config::{BaseBranch, FlowConfig, MergeStrategy};
use crate::git_flow::facts::{
    BranchWorktree, FlowFacts, GitOperation, LocalBranch, NamedTip, RemoteCopy, TopicFacts,
    WorktreeFacts,
};
use crate::git_flow::finish::{
    FinishOptions, FinishTag, MergeMethod, default_merge_method, default_rebase_first,
    finish_fetch, finish_plan, finish_target, resume_finish_plan, stale_finish_branches,
    update_candidates,
};
use crate::git_flow::plan::{
    FlowBlocker, FlowCommand, FlowFetch, FlowStep, PushBranch, RemoteDelete, UpdateSource,
};
use crate::git_flow::settings::FlowPreset;
use crate::services::{GitHooks, MergeFastForward, TagSigning};
use std::path::PathBuf;

fn id(fill: char) -> CommitId {
    CommitId(fill.to_string().repeat(40).into())
}

fn local(name: &str, fill: char) -> LocalBranch {
    LocalBranch {
        name: name.to_owned(),
        tip: id(fill),
        remote: None,
    }
}

fn with_copy(branch: LocalBranch, remote: char, ahead: usize, behind: usize) -> LocalBranch {
    LocalBranch {
        remote: Some(RemoteCopy {
            tip: id(remote),
            divergence: UpstreamDivergence { ahead, behind },
        }),
        ..branch
    }
}

fn tip(name: &str, fill: char) -> NamedTip {
    NamedTip {
        name: name.to_owned(),
        tip: id(fill),
    }
}

fn config() -> FlowConfig {
    let mut config = FlowPreset::Classic.config("main");
    for topic in &mut config.topics {
        topic.tag_prefix = "v".to_owned();
    }
    config
}

/// `gitflow.*` options as `<type>.<command>.<option>` and value pairs.
type Options<'a> = Vec<(&'a str, &'a str)>;

fn configured(options: &[(&str, &str)]) -> FlowConfig {
    let mut config = config();
    for (key, value) in options {
        config
            .options
            .insert((*key).to_owned(), Some((*value).to_owned()));
    }
    config
}

/// `main` at a, `develop` at b, `branch` at c, `ahead` commits on `branch`
/// that its target lacks and `behind` the other way; both base branches on
/// the remote where they are locally; `branch` checked out here.
fn facts(branch: &str, base: &str, ahead: usize, behind: usize) -> FlowFacts {
    let divergence = UpstreamDivergence { ahead, behind };
    FlowFacts {
        head: Some(branch.to_owned()),
        branches: vec![
            with_copy(local("main", 'a'), 'a', 0, 0),
            with_copy(local("develop", 'b'), 'b', 0, 0),
            local(branch, 'c'),
        ],
        remote_branches: Some(vec![tip("main", 'a'), tip("develop", 'b')]),
        tags: Vec::new(),
        worktrees: vec![(branch.to_owned(), PathBuf::from("/repo"))],
        main_worktree: PathBuf::from("/repo"),
        home: None,
        revisions: Vec::new(),
        topic: Some(TopicFacts {
            branch: branch.to_owned(),
            base: Some(base.to_owned()),
            against: vec![
                ("main".to_owned(), divergence),
                ("develop".to_owned(), divergence),
            ],
            worktree: None,
        }),
        worktree: Some(WorktreeFacts {
            clean: true,
            operation: None,
        }),
        defaults: None,
    }
}

/// Moves `feature/x` from this worktree to its own clean one at `/wt/x`,
/// made by Git Flow when `managed`.
fn in_its_own_worktree(facts: &mut FlowFacts, managed: bool) -> &mut BranchWorktree {
    facts.head = Some("develop".to_owned());
    facts.worktrees = vec![
        ("develop".to_owned(), PathBuf::from("/repo")),
        ("feature/x".to_owned(), PathBuf::from("/wt/x")),
    ];
    facts
        .topic
        .as_mut()
        .unwrap()
        .worktree
        .insert(BranchWorktree {
            path: PathBuf::from("/wt/x"),
            managed,
            state: WorktreeFacts {
                clean: true,
                operation: None,
            },
            untracked: false,
        })
}

fn defaults(config: &FlowConfig, branch: &str, facts: &FlowFacts) -> FinishOptions {
    let type_id = branch.split('/').next().unwrap();
    let topic = config.topics.iter().find(|t| t.id == type_id).unwrap();
    FinishOptions::defaults(config, topic, branch, facts, None)
}

fn merge(branch: &str, into: &str, fast_forward: MergeFastForward) -> FlowStep {
    FlowStep::Merge {
        branch: branch.to_owned(),
        into: into.to_owned(),
        fast_forward,
        message: format!("Merge branch '{branch}' into {into}"),
        hooks: GitHooks::Run,
    }
}

fn update(branch: &str, source: UpdateSource, message: &str) -> FlowStep {
    FlowStep::Update {
        branch: branch.to_owned(),
        source,
        message: message.to_owned(),
        hooks: GitHooks::Run,
    }
}

fn checkout(branch: &str) -> FlowStep {
    FlowStep::Checkout {
        branch: branch.to_owned(),
    }
}

fn delete(branch: &str) -> FlowStep {
    FlowStep::DeleteBranch {
        branch: branch.to_owned(),
    }
}

fn tag(name: &str, on: &str) -> FlowStep {
    FlowStep::Tag {
        tag: name.to_owned(),
        on: on.to_owned(),
        message: name.to_owned(),
        signing: TagSigning::FromConfig,
    }
}

#[test]
fn test_default_merge_method_takes_the_first_matching_rule() {
    let cases: Vec<(&str, Options, MergeMethod)> = vec![
        ("feature", vec![], MergeMethod::MergeCommitUnlessSingle),
        ("release", vec![], MergeMethod::MergeCommit),
        ("hotfix", vec![], MergeMethod::MergeCommit),
        (
            "feature",
            vec![
                ("feature.finish.squash", "true"),
                ("feature.finish.ff-only", "true"),
            ],
            MergeMethod::Squash,
        ),
        (
            "feature",
            vec![("feature.finish.merge", "squash")],
            MergeMethod::Squash,
        ),
        (
            "feature",
            vec![
                ("feature.finish.ff-only", "true"),
                ("feature.finish.no-ff", "true"),
            ],
            MergeMethod::FastForwardOnly,
        ),
        (
            "feature",
            vec![
                ("feature.finish.no-ff", "true"),
                ("feature.finish.ff", "true"),
            ],
            MergeMethod::MergeCommit,
        ),
        (
            "feature",
            vec![("feature.finish.ff", "true")],
            MergeMethod::FastForward,
        ),
        (
            "release",
            vec![("release.finish.ff", "true")],
            MergeMethod::FastForward,
        ),
        (
            "feature",
            vec![("feature.finish.ff", "false")],
            MergeMethod::MergeCommitUnlessSingle,
        ),
        (
            "release",
            vec![("release.finish.ff", "false")],
            MergeMethod::MergeCommit,
        ),
    ];
    for (type_id, options, expected) in cases {
        let config = configured(&options);
        let topic = config.topics.iter().find(|t| t.id == type_id).unwrap();
        assert_eq!(
            default_merge_method(&config, topic),
            expected,
            "{type_id} {options:?}"
        );
    }

    let mut config = config();
    config.topics[0].upstream_strategy = MergeStrategy::Squash;
    assert_eq!(
        default_merge_method(&config, &config.topics[0]),
        MergeMethod::Squash
    );
}

#[test]
fn test_rebase_first_defaults_on_from_rebase_merge_or_upstream_strategy() {
    let cases: Vec<(Options, Option<MergeStrategy>, bool)> = vec![
        (vec![], None, false),
        (vec![("feature.finish.rebase", "true")], None, true),
        (vec![("feature.finish.rebase", "false")], None, false),
        (vec![("feature.finish.merge", "rebase")], None, true),
        (vec![], Some(MergeStrategy::Rebase), true),
    ];
    for (options, strategy, expected) in cases {
        let mut config = configured(&options);
        if let Some(strategy) = strategy {
            config.topics[0].upstream_strategy = strategy;
        }
        assert_eq!(
            default_rebase_first(&config, &config.topics[0]),
            expected,
            "{options:?} {strategy:?}"
        );
    }
}

#[test]
fn test_finish_target_follows_avh_rule() {
    let config = config();
    let topic = |id: &str| config.topics.iter().find(|t| t.id == id).unwrap();
    let mut with_support = facts("hotfix/1.0.1", "support/1.x", 1, 0);
    with_support.branches.push(local("support/1.x", 'd'));
    let cases = [
        ("feature", facts("feature/x", "develop", 1, 0), "develop"),
        ("feature", facts("feature/x", "main", 1, 0), "main"),
        ("feature", facts("feature/x", "gone", 1, 0), "develop"),
        ("hotfix", with_support, "support/1.x"),
        ("hotfix", facts("hotfix/1.0.1", "develop", 1, 0), "develop"),
        ("release", facts("release/1.4", "develop", 1, 0), "main"),
    ];
    for (type_id, facts, expected) in cases {
        let branch = &facts.topic.as_ref().unwrap().branch;
        assert_eq!(
            finish_target(topic(type_id), branch, &facts),
            expected,
            "{type_id} {branch}"
        );
    }
    let mut unrecorded = facts("feature/x", "main", 1, 0);
    unrecorded.topic.as_mut().unwrap().base = None;
    assert_eq!(
        finish_target(topic("feature"), "feature/x", &unrecorded),
        "develop"
    );
}

#[test]
fn test_option_defaults_follow_the_settings() {
    let facts = facts("release/1.4", "develop", 2, 0);
    let plain = defaults(&config(), "release/1.4", &facts);
    assert_eq!(
        plain,
        FinishOptions {
            type_id: "release".to_owned(),
            branch: "release/1.4".to_owned(),
            method: MergeMethod::MergeCommit,
            rebase_first: false,
            tag: Some(FinishTag {
                name: "v1.4".to_owned(),
                message: "v1.4".to_owned(),
                signing: TagSigning::FromConfig,
            }),
            update: vec!["develop".to_owned()],
            update_from_branch: false,
            delete_branch: true,
            remove_worktree: false,
            delete_remote: false,
            push: false,
            fast_forward_stale: true,
            merge_message: None,
            update_message: None,
            squash_message: None,
            hooks: GitHooks::Run,
        }
    );

    let config = configured(&[
        ("release.finish.message", "Release %b"),
        ("release.finish.sign", "true"),
        ("release.finish.signingkey", "ABC"),
        ("release.finish.nodevelopmerge", "true"),
        ("release.finish.nobackmerge", "yes"),
        ("release.finish.keeplocal", "true"),
        ("release.finish.push", "true"),
        ("release.finish.mergemessage", "chore: merge %b"),
        ("release.finish.updatemessage", ""),
        ("release.finish.noverify", "true"),
    ]);
    let set = defaults(&config, "release/1.4", &facts);
    assert_eq!(
        set.tag,
        Some(FinishTag {
            name: "v1.4".to_owned(),
            message: "Release %b".to_owned(),
            signing: TagSigning::Sign {
                key: Some("ABC".to_owned())
            },
        })
    );
    assert!(set.update.is_empty());
    assert!(set.update_from_branch);
    assert!(!set.delete_branch);
    assert!(set.push);
    assert_eq!(set.merge_message.as_deref(), Some("chore: merge %b"));
    assert_eq!(set.update_message, None);
    assert_eq!(set.hooks, GitHooks::Skip);

    let untagged = defaults(
        &configured(&[
            ("release.finish.notag", "true"),
            ("release.finish.keep", "1"),
        ]),
        "release/1.4",
        &facts,
    );
    assert_eq!(untagged.tag, None);
    assert!(!untagged.delete_branch);

    let mut without_remote = facts.clone();
    without_remote.remote_branches = None;
    assert!(!defaults(&config, "release/1.4", &without_remote).push);
}

#[test]
fn test_remote_delete_defaults_off_then_remembers_only_when_the_copy_exists() {
    let config = config();
    let topic = &config.topics[0];
    let mut published = facts("feature/x", "develop", 1, 0);
    published
        .remote_branches
        .as_mut()
        .unwrap()
        .push(tip("feature/x", 'c'));
    let unpublished = facts("feature/x", "develop", 1, 0);
    for (facts, remembered, expected) in [
        (&published, None, false),
        (&published, Some(false), false),
        (&published, Some(true), true),
        (&unpublished, Some(true), false),
    ] {
        assert_eq!(
            FinishOptions::defaults(&config, topic, "feature/x", facts, remembered).delete_remote,
            expected,
            "{remembered:?}"
        );
    }
    let keepremote = configured(&[("feature.finish.keepremote", "false")]);
    assert!(
        !FinishOptions::defaults(&keepremote, topic, "feature/x", &published, None).delete_remote,
        "keepremote is ignored"
    );
}

#[test]
fn test_update_candidates_take_auto_update_bases_and_open_releases_for_a_hotfix() {
    let config = config();
    let topic = |id: &str| config.topics.iter().find(|t| t.id == id).unwrap();
    let mut facts = facts("hotfix/1.0.1", "main", 1, 0);
    facts.branches.push(local("release/1.1", 'd'));
    facts.branches.push(local("feature/y", 'e'));

    let hotfix = update_candidates(&config, topic("hotfix"), "main", &facts);
    assert_eq!(hotfix.bases, ["develop"]);
    assert_eq!(hotfix.open, ["release/1.1"]);
    let release = update_candidates(&config, topic("release"), "main", &facts);
    assert_eq!(release.bases, ["develop"]);
    assert!(release.open.is_empty());
    assert_eq!(
        update_candidates(&config, topic("hotfix"), "support/1.x", &facts),
        Default::default(),
        "a target other than the parent skips steps 5 and 6"
    );
    let feature = update_candidates(&config, topic("feature"), "develop", &facts);
    assert!(feature.bases.is_empty() && feature.open.is_empty());
    assert_eq!(
        update_candidates(&config, topic("feature"), "main", &facts),
        Default::default(),
        "a feature finished into main by its recorded base updates nothing"
    );

    let mut no_auto = config.clone();
    no_auto.bases[1] = BaseBranch {
        auto_update: false,
        ..no_auto.bases[1].clone()
    };
    assert!(
        update_candidates(&no_auto, topic("release"), "main", &facts)
            .bases
            .is_empty()
    );
}

#[test]
fn test_feature_finish_fast_forwards_one_commit_and_merges_more() {
    let config = config();
    for (ahead, fast_forward) in [(1, MergeFastForward::Allow), (2, MergeFastForward::Never)] {
        let facts = facts("feature/x", "develop", ahead, 0);
        let plan = finish_plan(&config, &facts, &defaults(&config, "feature/x", &facts)).unwrap();
        assert_eq!(
            plan.command,
            FlowCommand::Finish {
                type_id: "feature".to_owned(),
                branch: "feature/x".to_owned(),
                worktree: None,
            }
        );
        assert_eq!(
            plan.steps,
            [
                merge("feature/x", "develop", fast_forward),
                checkout("develop"),
                delete("feature/x"),
            ],
            "{ahead}"
        );
    }
}

#[test]
fn test_each_merge_method_maps_to_its_step() {
    let config = config();
    let facts = facts("feature/x", "develop", 2, 0);
    let cases = [
        (MergeMethod::MergeCommit, MergeFastForward::Never),
        (MergeMethod::FastForward, MergeFastForward::Allow),
        (MergeMethod::FastForwardOnly, MergeFastForward::Only),
    ];
    for (method, fast_forward) in cases {
        let options = FinishOptions {
            method,
            ..defaults(&config, "feature/x", &facts)
        };
        assert_eq!(
            finish_plan(&config, &facts, &options).unwrap().steps[0],
            merge("feature/x", "develop", fast_forward),
            "{method:?}"
        );
    }
    let squash = FinishOptions {
        method: MergeMethod::Squash,
        squash_message: Some("Add x".to_owned()),
        hooks: GitHooks::Skip,
        ..defaults(&config, "feature/x", &facts)
    };
    assert_eq!(
        finish_plan(&config, &facts, &squash).unwrap().steps[0],
        FlowStep::Squash {
            branch: "feature/x".to_owned(),
            into: "develop".to_owned(),
            message: Some("Add x".to_owned()),
            hooks: GitHooks::Skip,
        }
    );
}

#[test]
fn test_rebase_first_rebases_only_a_branch_missing_target_commits() {
    let config = config();
    for (behind, rebases) in [(0, false), (3, true)] {
        let facts = facts("feature/x", "develop", 2, behind);
        let options = FinishOptions {
            rebase_first: true,
            ..defaults(&config, "feature/x", &facts)
        };
        let steps = finish_plan(&config, &facts, &options).unwrap().steps;
        assert_eq!(
            steps[0]
                == FlowStep::Rebase {
                    branch: "feature/x".to_owned(),
                    onto: "develop".to_owned(),
                    from: id('c'),
                },
            rebases,
            "{behind}: {steps:?}"
        );
    }
}

#[test]
fn test_release_finish_merges_tags_updates_develop_and_lands_there() {
    let config = config();
    let facts = facts("release/1.4", "develop", 2, 0);
    let options = FinishOptions {
        push: true,
        ..defaults(&config, "release/1.4", &facts)
    };
    let plan = finish_plan(&config, &facts, &options).unwrap();
    let push = FlowStep::Push {
        remote: "origin".to_owned(),
        branches: vec![
            PushBranch {
                allow_non_fast_forward: false,
                branch: "main".to_owned(),
                expected: Some(id('a')),
            },
            PushBranch {
                allow_non_fast_forward: false,
                branch: "develop".to_owned(),
                expected: Some(id('b')),
            },
        ],
        tag: Some("v1.4".to_owned()),
        delete: None,
    };
    assert_eq!(
        plan.steps,
        [
            merge("release/1.4", "main", MergeFastForward::Never),
            tag("v1.4", "main"),
            update(
                "develop",
                UpdateSource::Tag("v1.4".to_owned()),
                "Merge tag 'v1.4' into develop"
            ),
            checkout("develop"),
            delete("release/1.4"),
            push,
        ]
    );
    assert_eq!(
        plan.steps
            .iter()
            .map(FlowStep::describe)
            .collect::<Vec<_>>(),
        [
            "Merge release/1.4 into main (merge commit)",
            "Tag v1.4",
            "Merge tag v1.4 into develop",
            "Check out develop",
            "Delete release/1.4",
            "Push main, develop and v1.4 to origin",
        ]
    );
}

#[test]
fn test_hotfix_finish_reaches_an_open_release() {
    let config = config();
    let mut facts = facts("hotfix/1.0.1", "main", 1, 0);
    facts.branches.push(local("release/1.1", 'd'));
    let plan = finish_plan(&config, &facts, &defaults(&config, "hotfix/1.0.1", &facts)).unwrap();
    let source = UpdateSource::Tag("v1.0.1".to_owned());
    assert_eq!(
        plan.steps,
        [
            merge("hotfix/1.0.1", "main", MergeFastForward::Never),
            tag("v1.0.1", "main"),
            update("develop", source.clone(), "Merge tag 'v1.0.1' into develop"),
            update("release/1.1", source, "Merge tag 'v1.0.1' into release/1.1"),
            checkout("develop"),
            delete("hotfix/1.0.1"),
        ]
    );
}

#[test]
fn test_nobackmerge_merges_the_branch_and_nodevelopmerge_lands_on_the_target() {
    let config = configured(&[("release.finish.nobackmerge", "true")]);
    let facts = facts("release/1.4", "develop", 2, 0);
    let steps = finish_plan(&config, &facts, &defaults(&config, "release/1.4", &facts))
        .unwrap()
        .steps;
    assert_eq!(
        steps[2],
        update(
            "develop",
            UpdateSource::Branch("release/1.4".to_owned()),
            "Merge branch 'release/1.4' into develop"
        )
    );

    let config = configured(&[("release.finish.nodevelopmerge", "true")]);
    let steps = finish_plan(&config, &facts, &defaults(&config, "release/1.4", &facts))
        .unwrap()
        .steps;
    assert_eq!(
        steps,
        [
            merge("release/1.4", "main", MergeFastForward::Never),
            tag("v1.4", "main"),
            checkout("main"),
            delete("release/1.4"),
        ]
    );

    let untagged = FinishOptions {
        tag: None,
        ..defaults(&configured(&[]), "release/1.4", &facts)
    };
    assert_eq!(
        finish_plan(&configured(&[]), &facts, &untagged)
            .unwrap()
            .steps[1],
        update(
            "develop",
            UpdateSource::Branch("main".to_owned()),
            "Merge branch 'main' into develop"
        )
    );
}

#[test]
fn test_message_templates_name_each_destination() {
    let config = configured(&[
        ("release.finish.mergemessage", "chore: merge %b into %p"),
        ("release.finish.updatemessage", "chore: sync %b from %p"),
    ]);
    let facts = facts("release/1.4", "develop", 2, 0);
    let steps = finish_plan(&config, &facts, &defaults(&config, "release/1.4", &facts))
        .unwrap()
        .steps;
    assert!(
        matches!(&steps[0], FlowStep::Merge { message, .. } if message == "chore: merge release/1.4 into main")
    );
    assert!(
        matches!(&steps[2], FlowStep::Update { message, .. } if message == "chore: sync develop from main")
    );
}

#[test]
fn test_stale_target_and_updates_fast_forward_first_unless_unticked() {
    let config = config();
    let mut facts = facts("release/1.4", "develop", 2, 0);
    facts.branches[0] = with_copy(local("main", 'a'), 'e', 0, 1);
    facts.branches[1] = with_copy(local("develop", 'b'), 'f', 0, 2);
    let options = defaults(&config, "release/1.4", &facts);
    let steps = finish_plan(&config, &facts, &options).unwrap().steps;
    assert_eq!(
        steps[..2],
        [
            FlowStep::FastForward {
                branch: "main".to_owned(),
                from: id('a'),
                to: id('e'),
            },
            FlowStep::FastForward {
                branch: "develop".to_owned(),
                from: id('b'),
                to: id('f'),
            },
        ]
    );
    let unticked = FinishOptions {
        fast_forward_stale: false,
        ..options
    };
    assert!(matches!(
        finish_plan(&config, &facts, &unticked).unwrap().steps[0],
        FlowStep::Merge { .. }
    ));
}

#[test]
fn test_stale_branches_are_the_target_and_chosen_updates_behind_their_copies() {
    let config = config();
    let mut facts = facts("release/1.4", "develop", 2, 0);
    facts.branches[0] = with_copy(local("main", 'a'), 'e', 0, 1);
    facts.branches[1] = with_copy(local("develop", 'b'), 'f', 0, 2);
    let options = defaults(&config, "release/1.4", &facts);
    let unticked = FinishOptions {
        fast_forward_stale: false,
        ..options.clone()
    };
    assert_eq!(
        stale_finish_branches(&config, &facts, &unticked),
        ["main", "develop"]
    );
    let main_only = FinishOptions {
        update: Vec::new(),
        ..options.clone()
    };
    assert_eq!(stale_finish_branches(&config, &facts, &main_only), ["main"]);
    facts.branches[0] = with_copy(local("main", 'a'), 'e', 1, 1);
    assert_eq!(
        stale_finish_branches(&config, &facts, &options),
        ["develop"],
        "a diverged target is refused, not fast-forwarded"
    );
    let missing = FinishOptions {
        branch: "release/9".to_owned(),
        ..options
    };
    assert!(stale_finish_branches(&config, &facts, &missing).is_empty());
}

#[test]
fn test_push_carries_the_chosen_remote_delete_alone_or_with_the_branches() {
    let config = config();
    let mut facts = facts("feature/x", "develop", 2, 0);
    facts
        .remote_branches
        .as_mut()
        .unwrap()
        .push(tip("feature/x", 'c'));
    let delete_only = FinishOptions {
        delete_remote: true,
        ..defaults(&config, "feature/x", &facts)
    };
    let remote_delete = Some(RemoteDelete {
        branch: "feature/x".to_owned(),
        expected: id('c'),
    });
    assert_eq!(
        finish_plan(&config, &facts, &delete_only)
            .unwrap()
            .steps
            .last(),
        Some(&FlowStep::Push {
            remote: "origin".to_owned(),
            branches: Vec::new(),
            tag: None,
            delete: remote_delete.clone(),
        })
    );
    let both = FinishOptions {
        push: true,
        ..delete_only.clone()
    };
    let last = finish_plan(&config, &facts, &both).unwrap().steps.pop();
    assert_eq!(
        last.as_ref().map(FlowStep::describe).as_deref(),
        Some("Push develop to origin and delete feature/x there")
    );
    let mut release = facts.clone();
    release.branches[2].name = "release/1.4".to_owned();
    release.topic.as_mut().unwrap().branch = "release/1.4".to_owned();
    release
        .remote_branches
        .as_mut()
        .unwrap()
        .push(tip("release/1.4", 'c'));
    let release_delete = FinishOptions {
        delete_remote: true,
        ..defaults(&config, "release/1.4", &release)
    };
    assert!(matches!(
        finish_plan(&config, &release, &release_delete).unwrap().steps.last(),
        Some(FlowStep::Push { tag: None, branches, .. }) if branches.is_empty()
    ));
    let mut no_remote = facts.clone();
    no_remote.remote_branches = None;
    assert!(matches!(
        finish_plan(&config, &no_remote, &both)
            .unwrap()
            .steps
            .last(),
        Some(FlowStep::DeleteBranch { .. })
    ));
}

#[test]
fn test_finish_fetch_brings_the_branch_bases_and_open_releases() {
    let config = config();
    let topic = |id: &str| config.topics.iter().find(|t| t.id == id).unwrap();
    let published = ["main", "develop", "hotfix/1.0.1", "feature/x"];
    assert_eq!(
        finish_fetch(&config, topic("hotfix"), "hotfix/1.0.1", Some(&published)),
        Some(FlowFetch {
            remote: "origin".to_owned(),
            refspecs: vec![
                "+refs/heads/hotfix/1.0.1:refs/remotes/origin/hotfix/1.0.1".to_owned(),
                "+refs/heads/main:refs/remotes/origin/main".to_owned(),
                "+refs/heads/develop:refs/remotes/origin/develop".to_owned(),
                "+refs/heads/release/*:refs/remotes/origin/release/*".to_owned(),
            ],
        })
    );
    assert_eq!(
        finish_fetch(&config, topic("feature"), "feature/x", Some(&published))
            .map(|f| f.refspecs.len()),
        Some(3)
    );
    assert_eq!(
        finish_fetch(&config, topic("feature"), "feature/x", None),
        None
    );
    let off = configured(&[("feature.finish.fetch", "false")]);
    assert_eq!(
        finish_fetch(&off, &off.topics[0], "feature/x", Some(&published)),
        None
    );
}

#[test]
fn test_finish_fetch_includes_optional_patterns_for_unseen_heads() {
    let config = config();
    let feature = config.topics.iter().find(|t| t.id == "feature").unwrap();
    assert_eq!(
        finish_fetch(&config, feature, "feature/x", Some(&["main"])),
        Some(FlowFetch {
            remote: "origin".to_owned(),
            refspecs: vec![
                "+refs/heads/feature/x*:refs/remotes/origin/feature/x*".to_owned(),
                "+refs/heads/main:refs/remotes/origin/main".to_owned(),
                "+refs/heads/develop*:refs/remotes/origin/develop*".to_owned(),
            ],
        }),
        "an unpublished branch would fail the whole fetch"
    );
    let first = finish_fetch(&config, feature, "feature/x", Some(&[])).unwrap();
    assert!(first.refspecs.iter().all(|spec| spec.ends_with('*')));
}

#[test]
fn test_finish_plan_blocks_what_admission_refuses() {
    let config = config();
    let base = facts("feature/x", "develop", 2, 0);
    type Case = (
        &'static str,
        Box<dyn Fn(&mut FlowFacts, &mut FinishOptions)>,
        Vec<FlowBlocker>,
    );
    let cases: Vec<Case> = vec![
        (
            "dirty",
            Box::new(|facts, _| facts.worktree.as_mut().unwrap().clean = false),
            vec![FlowBlocker::DirtyWorktree],
        ),
        (
            "merging",
            Box::new(|facts, _| {
                facts.worktree.as_mut().unwrap().operation = Some(GitOperation::Merge)
            }),
            vec![FlowBlocker::OperationInProgress {
                operation: GitOperation::Merge,
            }],
        ),
        (
            "target elsewhere",
            Box::new(|facts, _| {
                facts
                    .worktrees
                    .push(("develop".to_owned(), PathBuf::from("/other")))
            }),
            vec![FlowBlocker::CheckedOutElsewhere {
                branch: "develop".to_owned(),
                worktree: PathBuf::from("/other"),
            }],
        ),
        (
            "inside the branch's own linked worktree",
            Box::new(|facts, _| {
                facts.worktrees = vec![
                    ("main".to_owned(), PathBuf::from("/repo")),
                    ("feature/x".to_owned(), PathBuf::from("/wt/x")),
                ]
            }),
            vec![FlowBlocker::InBranchWorktree {
                branch: "feature/x".to_owned(),
                main_worktree: PathBuf::from("/repo"),
            }],
        ),
        (
            "branch worktree dirty and busy",
            Box::new(|facts, _| {
                let worktree = in_its_own_worktree(facts, true);
                worktree.state.clean = false;
                worktree.state.operation = Some(GitOperation::Rebase);
            }),
            vec![
                FlowBlocker::BranchWorktreeDirty {
                    branch: "feature/x".to_owned(),
                    worktree: PathBuf::from("/wt/x"),
                },
                FlowBlocker::BranchWorktreeBusy {
                    branch: "feature/x".to_owned(),
                    worktree: PathBuf::from("/wt/x"),
                    operation: GitOperation::Rebase,
                },
            ],
        ),
        (
            "rebase beside the branch worktree",
            Box::new(|facts, options| {
                in_its_own_worktree(facts, true);
                facts.topic.as_mut().unwrap().against[1].1.behind = 1;
                options.rebase_first = true;
            }),
            vec![FlowBlocker::RebaseInOtherWorktree {
                branch: "feature/x".to_owned(),
                worktree: PathBuf::from("/wt/x"),
            }],
        ),
        (
            "branch behind",
            Box::new(|facts, _| facts.branches[2] = with_copy(local("feature/x", 'c'), 'e', 0, 1)),
            vec![FlowBlocker::BehindRemote {
                branch: "feature/x".to_owned(),
                diverged: false,
            }],
        ),
        (
            "branch diverged",
            Box::new(|facts, _| facts.branches[2] = with_copy(local("feature/x", 'c'), 'e', 1, 1)),
            vec![FlowBlocker::BehindRemote {
                branch: "feature/x".to_owned(),
                diverged: true,
            }],
        ),
        (
            "target diverged",
            Box::new(|facts, _| facts.branches[1] = with_copy(local("develop", 'b'), 'e', 1, 1)),
            vec![FlowBlocker::BehindRemote {
                branch: "develop".to_owned(),
                diverged: true,
            }],
        ),
        (
            "ff-only impossible",
            Box::new(|facts, options| {
                options.method = MergeMethod::FastForwardOnly;
                facts.topic.as_mut().unwrap().against[1].1.behind = 1;
            }),
            vec![FlowBlocker::CannotFastForward {
                branch: "feature/x".to_owned(),
                into: "develop".to_owned(),
            }],
        ),
    ];
    for (name, change, expected) in cases {
        let mut facts = base.clone();
        let mut options = defaults(&config, "feature/x", &facts);
        change(&mut facts, &mut options);
        assert_eq!(
            finish_plan(&config, &facts, &options),
            Err(expected),
            "{name}"
        );
        assert!(
            resume_finish_plan(&config, &facts, &options, "develop").is_ok(),
            "{name}"
        );
    }
}

#[test]
fn test_finish_plan_frees_the_branch_worktree_before_landing_and_deleting() {
    let config = config();
    let base = facts("feature/x", "develop", 2, 0);
    let remove = FlowStep::RemoveWorktree {
        branch: "feature/x".to_owned(),
        path: PathBuf::from("/wt/x"),
    };
    let detach = FlowStep::DetachWorktree {
        branch: "feature/x".to_owned(),
        path: PathBuf::from("/wt/x"),
    };
    type Case = (&'static str, Box<dyn Fn(&mut FlowFacts)>, FlowStep);
    let cases: Vec<Case> = vec![
        (
            "managed and clean",
            Box::new(|facts| {
                in_its_own_worktree(facts, true);
            }),
            remove.clone(),
        ),
        (
            "not managed",
            Box::new(|facts| {
                in_its_own_worktree(facts, false);
            }),
            detach.clone(),
        ),
        (
            "untracked files",
            Box::new(|facts| {
                in_its_own_worktree(facts, true).untracked = true;
            }),
            detach.clone(),
        ),
        (
            "the main worktree",
            Box::new(|facts| {
                in_its_own_worktree(facts, true);
                facts.main_worktree = PathBuf::from("/wt/x");
            }),
            detach.clone(),
        ),
    ];
    for (name, change, freed) in cases {
        let mut facts = base.clone();
        change(&mut facts);
        let options = defaults(&config, "feature/x", &facts);
        let steps = finish_plan(&config, &facts, &options).unwrap().steps;
        assert_eq!(
            steps[1..],
            [
                freed,
                checkout("develop"),
                FlowStep::DeleteBranch {
                    branch: "feature/x".to_owned(),
                }
            ],
            "{name}"
        );
    }

    let mut kept = base.clone();
    in_its_own_worktree(&mut kept, true);
    let options = FinishOptions {
        delete_branch: false,
        remove_worktree: false,
        ..defaults(&config, "feature/x", &kept)
    };
    assert_eq!(
        finish_plan(&config, &kept, &options).unwrap().steps[1..],
        [checkout("develop")]
    );
    assert_eq!(
        remove.describe(),
        "Remove the worktree of feature/x at /wt/x"
    );
    assert_eq!(
        detach.describe(),
        "Detach the worktree at /wt/x from feature/x"
    );
}

#[test]
fn test_ahead_branches_and_a_rebased_ff_only_finish_are_admitted() {
    let config = config();
    let mut facts = facts("feature/x", "develop", 2, 1);
    facts.branches[2] = with_copy(local("feature/x", 'c'), 'e', 2, 0);
    let options = FinishOptions {
        method: MergeMethod::FastForwardOnly,
        rebase_first: true,
        ..defaults(&config, "feature/x", &facts)
    };
    assert!(finish_plan(&config, &facts, &options).is_ok());
}

#[test]
fn test_an_existing_tag_blocks_unless_it_already_marks_the_merged_target() {
    let config = config();
    let mut facts = facts("release/1.4", "develop", 2, 0);
    facts.tags.push(tip("v1.4", 'a'));
    let options = defaults(&config, "release/1.4", &facts);
    assert_eq!(
        finish_plan(&config, &facts, &options),
        Err(vec![FlowBlocker::TagExists {
            tag: "v1.4".to_owned()
        }])
    );
    let mut merged = facts.clone();
    merged.topic.as_mut().unwrap().against[0].1.ahead = 0;
    assert!(finish_plan(&config, &merged, &options).is_ok());
    let mut stale = merged.clone();
    stale.branches[0] = with_copy(local("main", 'a'), 'e', 0, 1);
    assert!(
        finish_plan(&config, &stale, &options).is_err(),
        "a fast-forwarded target moves the tag's place"
    );
}

#[test]
fn test_finish_plan_blocks_what_cannot_finish_at_all() {
    let config = config();
    let facts = facts("feature/x", "develop", 2, 0);
    let options = defaults(&config, "feature/x", &facts);
    let mut no_develop = facts.clone();
    no_develop.branches.remove(1);
    let cases = [
        (
            FinishOptions {
                type_id: "support".to_owned(),
                branch: "support/1.x".to_owned(),
                ..options.clone()
            },
            &facts,
            FlowBlocker::NotFinishable {
                type_id: "support".to_owned(),
            },
        ),
        (
            FinishOptions {
                branch: "feature/gone".to_owned(),
                ..options.clone()
            },
            &facts,
            FlowBlocker::MissingBranch {
                branch: "feature/gone".to_owned(),
            },
        ),
        (
            FinishOptions {
                type_id: "bugfix".to_owned(),
                ..options.clone()
            },
            &facts,
            FlowBlocker::WrongType {
                branch: "feature/x".to_owned(),
                type_id: "bugfix".to_owned(),
            },
        ),
        (
            options.clone(),
            &no_develop,
            FlowBlocker::MissingBranch {
                branch: "develop".to_owned(),
            },
        ),
    ];
    for (options, facts, expected) in cases {
        assert_eq!(
            finish_plan(&config, facts, &options),
            Err(vec![expected.clone()]),
            "{expected:?}"
        );
        assert_eq!(
            resume_finish_plan(&config, facts, &options, "develop"),
            Err(vec![expected])
        );
    }
}

#[test]
fn test_resume_plan_skips_fast_forwards_and_the_remote_delete() {
    let config = config();
    let mut facts = facts("feature/x", "develop", 2, 0);
    facts.branches[1] = with_copy(local("develop", 'b'), 'e', 0, 1);
    facts
        .remote_branches
        .as_mut()
        .unwrap()
        .push(tip("feature/x", 'c'));
    let options = FinishOptions {
        delete_remote: true,
        ..defaults(&config, "feature/x", &facts)
    };
    let fresh = finish_plan(&config, &facts, &options).unwrap();
    assert!(matches!(fresh.steps[0], FlowStep::FastForward { .. }));
    assert!(matches!(fresh.steps.last(), Some(FlowStep::Push { .. })));
    assert_eq!(
        resume_finish_plan(&config, &facts, &options, "develop")
            .unwrap()
            .steps,
        [
            merge("feature/x", "develop", MergeFastForward::Never),
            checkout("develop"),
            delete("feature/x"),
        ]
    );
}
