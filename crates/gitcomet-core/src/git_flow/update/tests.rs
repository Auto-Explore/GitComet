use crate::domain::{CommitId, UpstreamDivergence};
use crate::git_flow::config::{FlowConfig, MergeStrategy};
use crate::git_flow::facts::{
    FlowFacts, GitOperation, LocalBranch, NamedTip, RemoteCopy, TopicFacts, WorktreeFacts,
};
use crate::git_flow::finish::finish_target;
use crate::git_flow::plan::{FlowBlocker, FlowCommand, FlowFetch, FlowStep};
use crate::git_flow::settings::FlowPreset;
use crate::git_flow::update::{
    UpdateMethod, UpdateOptions, default_update_method, rewrites_published, stale_update_parent,
    update_fetch, update_plan,
};
use crate::services::{GitHooks, MergeFastForward};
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

/// `main` at a and `develop` at b, both published; `branch` at c, checked
/// out, recorded as started from `base` and lacking `behind` commits of
/// every base branch.
fn facts(branch: &str, base: &str, behind: usize) -> FlowFacts {
    let divergence = UpstreamDivergence { ahead: 1, behind };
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

fn options(config: &FlowConfig, branch: &str, method: UpdateMethod) -> UpdateOptions {
    let type_id = branch.split('/').next().unwrap();
    let topic = config.topics.iter().find(|t| t.id == type_id).unwrap();
    UpdateOptions {
        method,
        ..UpdateOptions::defaults(config, topic, branch)
    }
}

fn merge(parent: &str, branch: &str) -> FlowStep {
    FlowStep::Merge {
        branch: parent.to_owned(),
        into: branch.to_owned(),
        fast_forward: MergeFastForward::Allow,
        message: format!("Merge branch '{parent}' into {branch}"),
        hooks: GitHooks::Run,
    }
}

#[test]
fn test_default_update_method_follows_the_option_then_the_type_then_merge() {
    let mut config = FlowPreset::Classic.config("main");
    let method = |config: &FlowConfig, type_id: &str| {
        default_update_method(
            config,
            config.topics.iter().find(|t| t.id == type_id).unwrap(),
        )
    };
    assert_eq!(method(&config, "feature"), UpdateMethod::Rebase);
    assert_eq!(method(&config, "release"), UpdateMethod::Merge);
    assert_eq!(method(&config, "support"), UpdateMethod::Merge);
    config.options.insert(
        "feature.update.downstreamstrategy".to_owned(),
        Some("merge".to_owned()),
    );
    config.options.insert(
        "release.update.downstreamstrategy".to_owned(),
        Some("rebase".to_owned()),
    );
    config.options.insert(
        "hotfix.update.downstreamstrategy".to_owned(),
        Some("sideways".to_owned()),
    );
    assert_eq!(method(&config, "feature"), UpdateMethod::Merge);
    assert_eq!(method(&config, "release"), UpdateMethod::Rebase);
    assert_eq!(method(&config, "hotfix"), UpdateMethod::Rebase);
    for topic in &mut config.topics {
        topic.downstream_strategy = MergeStrategy::Squash;
    }
    assert_eq!(method(&config, "bugfix"), UpdateMethod::Merge);
}

#[test]
fn test_update_plan_merges_or_rebases_onto_where_the_branch_finishes() {
    let config = FlowPreset::Classic.config("main");
    let feature = facts("feature/x", "develop", 2);
    assert_eq!(
        update_plan(
            &config,
            &feature,
            &options(&config, "feature/x", UpdateMethod::Merge)
        )
        .unwrap()
        .steps,
        vec![merge("develop", "feature/x")]
    );
    let plan = update_plan(
        &config,
        &feature,
        &options(&config, "feature/x", UpdateMethod::Rebase),
    )
    .unwrap();
    assert_eq!(
        plan.command,
        FlowCommand::Update {
            type_id: "feature".to_owned(),
            branch: "feature/x".to_owned(),
        }
    );
    assert_eq!(
        plan.steps,
        vec![FlowStep::Rebase {
            branch: "feature/x".to_owned(),
            onto: "develop".to_owned(),
            from: id('c'),
        }]
    );

    let hotfix_from_develop = facts("hotfix/1.0.1", "develop", 1);
    let topic = config.topics.iter().find(|t| t.id == "hotfix").unwrap();
    assert_eq!(
        finish_target(topic, "hotfix/1.0.1", &hotfix_from_develop),
        "develop"
    );
    let release = facts("release/1.0", "develop", 1);
    let topic = config.topics.iter().find(|t| t.id == "release").unwrap();
    assert_eq!(finish_target(topic, "release/1.0", &release), "main");
}

#[test]
fn test_update_plan_updates_a_type_that_is_never_finished() {
    let config = FlowPreset::Classic.config("main");
    let support = facts("support/1.x", "main", 2);
    assert_eq!(
        update_plan(
            &config,
            &support,
            &options(&config, "support/1.x", UpdateMethod::Merge)
        )
        .unwrap()
        .steps,
        vec![merge("main", "support/1.x")]
    );
}

#[test]
fn test_update_plan_fast_forwards_a_stale_parent_only_when_asked() {
    let config = FlowPreset::Classic.config("main");
    let mut facts = facts("feature/x", "develop", 0);
    facts.branches[1] = with_copy(local("develop", 'b'), 'd', 0, 3);
    let mut options = options(&config, "feature/x", UpdateMethod::Merge);
    assert_eq!(
        stale_update_parent(&config, &facts, &options).as_deref(),
        Some("develop")
    );
    assert_eq!(
        update_plan(&config, &facts, &options).unwrap().steps,
        vec![
            FlowStep::FastForward {
                branch: "develop".to_owned(),
                from: id('b'),
                to: id('d'),
            },
            merge("develop", "feature/x"),
        ]
    );
    options.fast_forward_stale = false;
    assert_eq!(
        update_plan(&config, &facts, &options),
        Err(vec![FlowBlocker::UpToDate {
            branch: "feature/x".to_owned(),
            parent: "develop".to_owned(),
        }])
    );
    let up_to_date = FlowBlocker::UpToDate {
        branch: "feature/x".to_owned(),
        parent: "develop".to_owned(),
    };
    assert_eq!(
        up_to_date.to_string(),
        "feature/x is up to date with develop."
    );
}

#[test]
fn test_update_plan_lists_what_stops_a_fresh_update() {
    let config = FlowPreset::Classic.config("main");
    let mut facts = facts("feature/x", "develop", 1);
    facts.worktree = Some(WorktreeFacts {
        clean: false,
        operation: Some(GitOperation::Rebase),
    });
    facts.head = Some("develop".to_owned());
    facts.worktrees = vec![("feature/x".to_owned(), PathBuf::from("/other"))];
    facts.branches[2] = with_copy(local("feature/x", 'c'), 'e', 1, 2);
    let options = options(&config, "feature/x", UpdateMethod::Merge);
    assert_eq!(
        update_plan(&config, &facts, &options),
        Err(vec![
            FlowBlocker::DirtyWorktree,
            FlowBlocker::OperationInProgress {
                operation: GitOperation::Rebase,
            },
            FlowBlocker::CheckedOutElsewhere {
                branch: "feature/x".to_owned(),
                worktree: PathBuf::from("/other"),
            },
            FlowBlocker::BehindRemote {
                branch: "feature/x".to_owned(),
                diverged: true,
            },
        ])
    );
}

#[test]
fn test_update_plan_refuses_a_branch_of_another_type_or_a_missing_one() {
    let config = FlowPreset::Classic.config("main");
    let facts = facts("feature/x", "develop", 1);
    let mut wrong = options(&config, "feature/x", UpdateMethod::Merge);
    wrong.type_id = "bugfix".to_owned();
    assert_eq!(
        update_plan(&config, &facts, &wrong),
        Err(vec![FlowBlocker::WrongType {
            branch: "feature/x".to_owned(),
            type_id: "bugfix".to_owned(),
        }])
    );
    let missing = options(&config, "feature/y", UpdateMethod::Merge);
    assert_eq!(
        update_plan(&config, &facts, &missing),
        Err(vec![FlowBlocker::MissingBranch {
            branch: "feature/y".to_owned(),
        }])
    );
}

#[test]
fn test_rewrites_published_only_for_a_rebase_of_a_published_branch() {
    let config = FlowPreset::Classic.config("main");
    let mut facts = facts("feature/x", "develop", 1);
    let rebase = options(&config, "feature/x", UpdateMethod::Rebase);
    let merge = options(&config, "feature/x", UpdateMethod::Merge);
    assert!(!rewrites_published(&facts, &rebase));
    facts
        .remote_branches
        .as_mut()
        .unwrap()
        .push(tip("feature/x", 'c'));
    assert!(rewrites_published(&facts, &rebase));
    assert!(!rewrites_published(&facts, &merge));
}

#[test]
fn test_update_fetch_discovers_newly_published_branches_unless_turned_off() {
    let mut config = FlowPreset::Classic.config("main");
    let topic = config.topics[0].clone();
    let refspec = |name: &str| format!("+refs/heads/{name}:refs/remotes/origin/{name}");
    assert_eq!(
        update_fetch(&config, &topic, "feature/x", "develop", Some(&["develop"])),
        Some(FlowFetch {
            remote: "origin".to_owned(),
            refspecs: vec![refspec("feature/x*"), refspec("develop")],
        })
    );
    assert_eq!(
        update_fetch(
            &config,
            &topic,
            "feature/x",
            "develop",
            Some(&["feature/x", "develop"])
        )
        .map(|fetch| fetch.refspecs),
        Some(vec![refspec("feature/x"), refspec("develop")])
    );
    assert_eq!(
        update_fetch(&config, &topic, "feature/x", "develop", Some(&[])),
        Some(FlowFetch {
            remote: "origin".to_owned(),
            refspecs: vec![refspec("feature/x*"), refspec("develop*")],
        })
    );
    assert_eq!(
        update_fetch(&config, &topic, "feature/x", "develop", None),
        None
    );
    config
        .options
        .insert("feature.update.fetch".to_owned(), Some("false".to_owned()));
    assert_eq!(
        update_fetch(&config, &topic, "feature/x", "develop", Some(&["develop"])),
        None
    );
}
