use crate::domain::{CommitId, UpstreamDivergence};
use crate::git_flow::config::FlowConfig;
use crate::git_flow::facts::{
    FlowFacts, LocalBranch, NamedTip, RemoteCopy, TopicFacts, WorktreeFacts,
};
use crate::git_flow::integrate::{
    IntegrateOptions, integrate_fetch, integrate_parent, integrate_plan, integrate_updates,
    stale_integrate_branches,
};
use crate::git_flow::plan::{
    FlowBlocker, FlowCommand, FlowFetch, FlowStep, PushBranch, UpdateSource,
};
use crate::git_flow::settings::FlowPreset;
use crate::services::{GitHooks, MergeFastForward, TagSigning};
use std::path::PathBuf;

fn id(fill: char) -> CommitId {
    CommitId(fill.to_string().repeat(40).into())
}

fn published(name: &str, fill: char, remote: char, ahead: usize, behind: usize) -> LocalBranch {
    LocalBranch {
        name: name.to_owned(),
        tip: id(fill),
        remote: Some(RemoteCopy {
            tip: id(remote),
            divergence: UpstreamDivergence { ahead, behind },
        }),
    }
}

fn tip(name: &str, fill: char) -> NamedTip {
    NamedTip {
        name: name.to_owned(),
        tip: id(fill),
    }
}

/// GitLab flow, with `review` as a second auto-updating child of `staging`.
fn config() -> FlowConfig {
    let mut config = FlowPreset::GitLabFlow.config("production");
    let mut review = config
        .bases
        .iter()
        .find(|base| base.name == "main")
        .unwrap()
        .clone();
    review.name = "review".to_owned();
    review.auto_update = true;
    config.bases.push(review);
    config
}

/// Every base branch published where it is locally; `main` checked out and
/// `ahead` commits ahead of each other base branch.
fn facts(ahead: usize) -> FlowFacts {
    let divergence = UpstreamDivergence { ahead, behind: 0 };
    FlowFacts {
        head: Some("main".to_owned()),
        branches: vec![
            published("production", 'a', 'a', 0, 0),
            published("staging", 'b', 'b', 0, 0),
            published("main", 'c', 'c', 0, 0),
            published("review", 'd', 'd', 0, 0),
        ],
        remote_branches: Some(vec![
            tip("production", 'a'),
            tip("staging", 'b'),
            tip("main", 'c'),
            tip("review", 'd'),
        ]),
        tags: Vec::new(),
        worktrees: vec![("main".to_owned(), PathBuf::from("/repo"))],
        main_worktree: PathBuf::from("/repo"),
        home: None,
        revisions: Vec::new(),
        topic: Some(TopicFacts {
            branch: "main".to_owned(),
            base: None,
            against: ["production", "staging", "review"]
                .into_iter()
                .map(|name| (name.to_owned(), divergence))
                .collect(),
            worktree: None,
        }),
        worktree: Some(WorktreeFacts {
            clean: true,
            operation: None,
        }),
        defaults: None,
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

#[test]
fn test_integrate_parent_needs_a_base_branch_that_merges_upstream() {
    let config = config();
    let parent = |branch| integrate_parent(&config, branch).map(|base| base.name.as_str());
    assert_eq!(parent("main"), Some("staging"));
    assert_eq!(parent("staging"), Some("production"));
    assert_eq!(parent("production"), None);
    assert_eq!(parent("feature/x"), None);
    let classic = FlowPreset::Classic.config("main");
    assert_eq!(
        integrate_parent(&classic, "develop").map(|base| base.name.as_str()),
        Some("main")
    );
    let mut never = classic.clone();
    never.bases[1].upstream_strategy = crate::git_flow::config::MergeStrategy::None;
    assert!(integrate_parent(&never, "develop").is_none());
}

#[test]
fn test_integrate_updates_are_the_parents_auto_updating_children_the_branch_included() {
    let config = config();
    assert_eq!(
        integrate_updates(&config, "staging").collect::<Vec<_>>(),
        ["review"]
    );
    let classic = FlowPreset::Classic.config("main");
    assert_eq!(
        integrate_updates(&classic, "main").collect::<Vec<_>>(),
        ["develop"]
    );
}

/// Classic Git Flow: `develop` integrates into `main`, then takes `main`'s
/// merge back, as git-flow-next updates every auto-updating child.
#[test]
fn test_integrate_plan_updates_the_integrated_branch_when_it_auto_updates() {
    let config = FlowPreset::Classic.config("main");
    let facts = FlowFacts {
        head: Some("develop".to_owned()),
        branches: vec![
            published("main", 'a', 'a', 0, 0),
            published("develop", 'b', 'b', 0, 0),
        ],
        remote_branches: Some(vec![tip("main", 'a'), tip("develop", 'b')]),
        worktrees: vec![("develop".to_owned(), PathBuf::from("/repo"))],
        topic: Some(TopicFacts {
            branch: "develop".to_owned(),
            base: None,
            against: vec![(
                "main".to_owned(),
                UpstreamDivergence {
                    ahead: 2,
                    behind: 0,
                },
            )],
            worktree: None,
        }),
        ..facts(0)
    };
    let options = IntegrateOptions {
        push: true,
        ..IntegrateOptions::new("develop")
    };
    let plan = integrate_plan(&config, &facts, &options).unwrap();
    assert_eq!(
        plan.steps[1..],
        [
            update(
                "develop",
                UpdateSource::Branch("main".to_owned()),
                "Merge branch 'main' into develop"
            ),
            FlowStep::Checkout {
                branch: "develop".to_owned(),
            },
            FlowStep::Push {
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
                tag: None,
                delete: None,
            },
        ]
    );

    let mut behind = facts.clone();
    behind.branches[1] = published("develop", 'b', 'e', 1, 1);
    behind.worktrees = vec![("develop".to_owned(), PathBuf::from("/other"))];
    behind.head = None;
    assert_eq!(
        integrate_plan(&config, &behind, &options),
        Err(vec![
            FlowBlocker::CheckedOutElsewhere {
                branch: "develop".to_owned(),
                worktree: PathBuf::from("/other"),
            },
            FlowBlocker::BehindRemote {
                branch: "develop".to_owned(),
                diverged: true,
            },
        ])
    );
    behind.branches[1] = published("develop", 'b', 'e', 0, 1);
    assert_eq!(
        stale_integrate_branches(&config, &behind, &options),
        Vec::<String>::new()
    );
}

#[test]
fn test_integrate_plan_merges_tags_updates_lands_and_pushes() {
    let config = config();
    let options = IntegrateOptions {
        tag: Some("v2".to_owned()),
        push: true,
        ..IntegrateOptions::new("main")
    };
    let plan = integrate_plan(&config, &facts(2), &options).unwrap();
    assert_eq!(
        plan.command,
        FlowCommand::Integrate {
            branch: "main".to_owned(),
            into: "staging".to_owned(),
        }
    );
    assert_eq!(
        plan.steps,
        vec![
            FlowStep::Merge {
                branch: "main".to_owned(),
                into: "staging".to_owned(),
                fast_forward: MergeFastForward::Never,
                message: "Merge branch 'main' into staging".to_owned(),
                hooks: GitHooks::Run,
            },
            FlowStep::Tag {
                tag: "v2".to_owned(),
                on: "staging".to_owned(),
                message: "v2".to_owned(),
                signing: TagSigning::FromConfig,
            },
            update(
                "review",
                UpdateSource::Tag("v2".to_owned()),
                "Merge tag 'v2' into review"
            ),
            FlowStep::Checkout {
                branch: "main".to_owned(),
            },
            FlowStep::Push {
                remote: "origin".to_owned(),
                branches: vec![
                    PushBranch {
                        allow_non_fast_forward: false,
                        branch: "staging".to_owned(),
                        expected: Some(id('b')),
                    },
                    PushBranch {
                        allow_non_fast_forward: false,
                        branch: "review".to_owned(),
                        expected: Some(id('d')),
                    },
                ],
                tag: Some("v2".to_owned()),
                delete: None,
            },
        ]
    );
}

#[test]
fn test_integrate_rejects_an_invalid_tag_before_merging() {
    let options = IntegrateOptions {
        tag: Some("bad tag".to_owned()),
        ..IntegrateOptions::new("main")
    };
    assert_eq!(
        integrate_plan(&config(), &facts(1), &options),
        Err(vec![FlowBlocker::InvalidTag {
            tag: "bad tag".to_owned()
        }])
    );
}

#[test]
fn test_integrate_plan_without_a_tag_or_push_updates_from_the_parent() {
    let config = config();
    let plan = integrate_plan(
        &config,
        &facts(1),
        &IntegrateOptions {
            tag: Some(String::new()),
            ..IntegrateOptions::new("main")
        },
    )
    .unwrap();
    assert_eq!(
        plan.steps[1..],
        [
            update(
                "review",
                UpdateSource::Branch("staging".to_owned()),
                "Merge branch 'staging' into review"
            ),
            FlowStep::Checkout {
                branch: "main".to_owned(),
            },
        ]
    );
}

#[test]
fn test_integrate_plan_fast_forwards_stale_branches_and_refuses_diverged_ones() {
    let config = config();
    let mut facts = facts(1);
    facts.branches[1] = published("staging", 'b', 'e', 0, 2);
    let mut options = IntegrateOptions::new("main");
    assert_eq!(
        stale_integrate_branches(&config, &facts, &options),
        ["staging"]
    );
    assert_eq!(
        integrate_plan(&config, &facts, &options).unwrap().steps[0],
        FlowStep::FastForward {
            branch: "staging".to_owned(),
            from: id('b'),
            to: id('e'),
        }
    );
    options.fast_forward_stale = false;
    assert!(matches!(
        integrate_plan(&config, &facts, &options).unwrap().steps[0],
        FlowStep::Merge { .. }
    ));

    facts.branches[3] = published("review", 'd', 'f', 1, 1);
    facts.branches[2] = published("main", 'c', 'g', 0, 1);
    assert_eq!(
        integrate_plan(&config, &facts, &options),
        Err(vec![
            FlowBlocker::BehindRemote {
                branch: "main".to_owned(),
                diverged: false,
            },
            FlowBlocker::BehindRemote {
                branch: "review".to_owned(),
                diverged: true,
            },
        ])
    );
}

#[test]
fn test_integrate_plan_refuses_an_existing_tag_unless_it_is_already_placed() {
    let config = config();
    let options = IntegrateOptions {
        tag: Some("v2".to_owned()),
        ..IntegrateOptions::new("main")
    };
    let mut facts = facts(1);
    facts.tags.push(tip("v2", 'b'));
    assert_eq!(
        integrate_plan(&config, &facts, &options),
        Err(vec![FlowBlocker::TagExists {
            tag: "v2".to_owned()
        }])
    );
    let mut merged = self::facts(0);
    merged.tags.push(tip("v2", 'b'));
    assert!(integrate_plan(&config, &merged, &options).is_ok());
}

#[test]
fn test_integrate_plan_refuses_a_branch_without_a_parent_or_a_missing_one() {
    let config = config();
    assert_eq!(
        integrate_plan(&config, &facts(1), &IntegrateOptions::new("production")),
        Err(vec![FlowBlocker::NoParent {
            branch: "production".to_owned(),
        }])
    );
    let mut facts = facts(1);
    facts.branches.remove(3);
    assert_eq!(
        integrate_plan(&config, &facts, &IntegrateOptions::new("main")),
        Err(vec![FlowBlocker::MissingBranch {
            branch: "review".to_owned(),
        }])
    );
}

#[test]
fn test_integrate_fetch_includes_new_update_branches_unless_turned_off() {
    let mut config = config();
    let refspec = |name: &str| format!("+refs/heads/{name}:refs/remotes/origin/{name}");
    assert_eq!(
        integrate_fetch(&config, "main", Some(&["main", "staging", "production"])),
        Some(FlowFetch {
            remote: "origin".to_owned(),
            refspecs: vec![refspec("main"), refspec("staging"), refspec("review*")],
        })
    );
    assert_eq!(integrate_fetch(&config, "main", None), None);
    assert_eq!(
        integrate_fetch(&config, "production", Some(&["production"])),
        None
    );
    config
        .options
        .insert("main.integrate.fetch".to_owned(), Some("false".to_owned()));
    assert_eq!(integrate_fetch(&config, "main", Some(&["main"])), None);
}
