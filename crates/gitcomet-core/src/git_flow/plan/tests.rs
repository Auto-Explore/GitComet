use crate::domain::{CommitId, UpstreamDivergence};
use crate::git_flow::config::FlowConfig;
use crate::git_flow::facts::{FlowFacts, LocalBranch, NamedTip, RemoteCopy};
use crate::git_flow::plan::{
    FlowBlocker, FlowCommand, FlowFetch, FlowPlan, FlowStep, ReadTip, START_MAX_STEPS,
    StartOptions, normalize_name, stale_start_branch, start_fetch, start_plan,
};
use crate::git_flow::settings::FlowPreset;
use std::path::PathBuf;

fn id(fill: char) -> CommitId {
    CommitId(fill.to_string().repeat(40).into())
}

fn tip(name: &str, fill: char) -> NamedTip {
    NamedTip {
        name: name.to_owned(),
        tip: id(fill),
    }
}

fn local(name: &str, fill: char) -> LocalBranch {
    LocalBranch {
        name: name.to_owned(),
        tip: id(fill),
        remote: None,
    }
}

fn tracking(name: &str, fill: char, remote: char, ahead: usize, behind: usize) -> LocalBranch {
    LocalBranch {
        remote: Some(RemoteCopy {
            tip: id(remote),
            divergence: UpstreamDivergence { ahead, behind },
        }),
        ..local(name, fill)
    }
}

fn config() -> FlowConfig {
    let mut config = FlowPreset::Classic.config("main");
    for topic in &mut config.topics {
        topic.tag_prefix = "v".to_owned();
    }
    config
}

/// `main` at a, `develop` at b; `origin/develop` at b; tag v1.0.0 at a.
fn facts() -> FlowFacts {
    FlowFacts {
        head: Some("develop".to_owned()),
        branches: vec![local("main", 'a'), tracking("develop", 'b', 'b', 0, 0)],
        remote_branches: Some(vec![tip("develop", 'b'), tip("feature/remote", 'c')]),
        tags: vec![tip("v1.0.0", 'a')],
        worktrees: Vec::new(),
        main_worktree: PathBuf::from("/repo"),
        home: None,
        revisions: vec![
            ("develop".to_owned(), Some(id('b'))),
            ("main".to_owned(), Some(id('a'))),
            ("v1.0.0".to_owned(), Some(id('a'))),
            ("dddd".to_owned(), Some(id('d'))),
        ],
        topic: None,
        worktree: None,
        defaults: None,
    }
}

fn options(type_id: &str, name: &str) -> StartOptions {
    let config = config();
    let topic = config.topics.iter().find(|t| t.id == type_id).unwrap();
    StartOptions::new(topic, name)
}

fn start_steps(branch: &str, start_point: &str, at: char, base: &str) -> Vec<FlowStep> {
    vec![
        FlowStep::CreateBranch {
            branch: branch.to_owned(),
            start_point: start_point.to_owned(),
            at: id(at),
        },
        FlowStep::RecordBase {
            branch: branch.to_owned(),
            base: base.to_owned(),
        },
        FlowStep::Checkout {
            branch: branch.to_owned(),
        },
    ]
}

#[test]
fn test_start_plan_creates_records_the_base_and_checks_out() {
    let plan = start_plan(&config(), &facts(), &options("feature", "login form")).unwrap();
    assert_eq!(
        plan,
        FlowPlan {
            command: FlowCommand::Start {
                type_id: "feature".to_owned(),
                branch: "feature/login-form".to_owned(),
            },
            steps: start_steps("feature/login-form", "develop", 'b', "develop"),
            reads: vec![ReadTip {
                branch: "develop".to_owned(),
                tip: id('b'),
            }],
        }
    );
    assert_eq!(
        plan.steps
            .iter()
            .map(FlowStep::describe)
            .collect::<Vec<_>>(),
        [
            "Create feature/login-form from develop",
            "Record develop as the base of feature/login-form",
            "Check out feature/login-form",
        ]
    );
}

#[test]
fn test_start_plan_in_a_new_worktree_creates_it_at_the_template_path_and_records_the_base() {
    let mut config = config();
    config.worktree_path = Some("/trees/{{ topicType }}-{{ branchName }}".to_owned());
    let options = StartOptions {
        worktree: true,
        ..options("feature", "login")
    };
    let path = PathBuf::from(std::path::MAIN_SEPARATOR_STR)
        .join("trees")
        .join("feature-login");
    let plan = start_plan(&config, &facts(), &options).unwrap();
    assert_eq!(
        plan.steps,
        [
            FlowStep::AddWorktree {
                branch: "feature/login".to_owned(),
                start_point: "develop".to_owned(),
                at: id('b'),
                path: path.clone(),
            },
            FlowStep::RecordBase {
                branch: "feature/login".to_owned(),
                base: "develop".to_owned(),
            },
        ]
    );
    assert_eq!(
        plan.steps[0].describe(),
        format!(
            "Create feature/login from develop in a new worktree at {}",
            path.display()
        )
    );
}

#[test]
fn test_start_plan_in_a_new_worktree_expands_the_home_folder_or_says_there_is_none() {
    let mut config = config();
    config.worktree_path = Some("~/trees/{{ branch }}".to_owned());
    let options = StartOptions {
        worktree: true,
        ..options("feature", "login")
    };
    let mut facts = facts();
    assert_eq!(
        start_plan(&config, &facts, &options),
        Err(vec![FlowBlocker::NoHomeFolder])
    );
    facts.home = Some(PathBuf::from("/home/me"));
    assert!(matches!(
        &start_plan(&config, &facts, &options).unwrap().steps[0],
        FlowStep::AddWorktree { path, .. } if path == &PathBuf::from("/home/me/trees/feature/login")
    ));
}

#[test]
fn test_start_options_take_the_worktree_choice_from_the_type() {
    let mut config = config();
    config.topics[0].worktree = true;
    assert!(StartOptions::new(&config.topics[0], "x").worktree);
    assert!(!StartOptions::new(&config.topics[1], "x").worktree);
}

#[test]
fn test_start_plan_records_the_type_start_point_as_base_for_a_tag_or_commit() {
    let config = config();
    let facts = facts();
    let cases = [
        ("main", 'a', "main"),
        ("v1.0.0", 'a', "develop"),
        ("dddd", 'd', "develop"),
    ];
    for (start_point, at, base) in cases {
        let options = StartOptions {
            start_point: start_point.to_owned(),
            ..options("feature", "x/y")
        };
        let plan = start_plan(&config, &facts, &options).unwrap();
        assert_eq!(
            plan.steps,
            start_steps("feature/x/y", start_point, at, base),
            "{start_point}"
        );
    }
}

#[test]
fn test_start_plan_fast_forwards_a_strictly_behind_start_branch_when_asked() {
    let config = config();
    let mut facts = facts();
    facts.branches[1] = tracking("develop", 'b', 'e', 0, 2);
    let plan = start_plan(&config, &facts, &options("feature", "x")).unwrap();
    let mut expected = vec![FlowStep::FastForward {
        branch: "develop".to_owned(),
        from: id('b'),
        to: id('e'),
    }];
    expected.extend(start_steps("feature/x", "develop", 'e', "develop"));
    assert_eq!(plan.steps, expected);
    assert_eq!(
        stale_start_branch(&facts, " develop ").map(|branch| branch.name.as_str()),
        Some("develop")
    );

    let unticked = StartOptions {
        fast_forward: false,
        ..options("feature", "x")
    };
    assert_eq!(
        start_plan(&config, &facts, &unticked).unwrap().steps,
        start_steps("feature/x", "develop", 'b', "develop")
    );
}

#[test]
fn test_a_start_plan_never_holds_more_than_start_max_steps() {
    let mut config = config();
    config.worktree_path = Some("/trees/{{ branchName }}".to_owned());
    let mut facts = facts();
    facts.branches[1] = tracking("develop", 'b', 'e', 0, 2);
    for worktree in [false, true] {
        let options = StartOptions {
            worktree,
            ..options("feature", "x")
        };
        let plan = start_plan(&config, &facts, &options).unwrap();
        assert!(plan.steps.len() <= START_MAX_STEPS, "{:?}", plan.steps);
    }
}

#[test]
fn test_start_plan_never_moves_a_diverged_or_ahead_start_branch() {
    let config = config();
    for (ahead, behind) in [(1, 2), (1, 0), (0, 0)] {
        let mut facts = facts();
        facts.branches[1] = tracking("develop", 'b', 'e', ahead, behind);
        let plan = start_plan(&config, &facts, &options("feature", "x")).unwrap();
        assert_eq!(
            plan.steps,
            start_steps("feature/x", "develop", 'b', "develop"),
            "{ahead}/{behind}"
        );
        assert!(stale_start_branch(&facts, "develop").is_none());
    }
}

#[test]
fn test_start_plan_blocks_what_cannot_start() {
    let config = config();
    let mut facts = facts();
    facts.branches.push(local("feature/taken", 'b'));
    facts.tags.push(tip("v1.1.0", 'b'));
    let cases: Vec<(StartOptions, Vec<FlowBlocker>)> = vec![
        (options("feature", "  "), vec![FlowBlocker::EmptyName]),
        (
            options("feature", "a..b"),
            vec![FlowBlocker::InvalidName {
                branch: "feature/a..b".to_owned(),
            }],
        ),
        (
            options("feature", "taken"),
            vec![FlowBlocker::BranchExists {
                branch: "feature/taken".to_owned(),
            }],
        ),
        (
            options("feature", "remote"),
            vec![FlowBlocker::RemoteBranchExists {
                remote: "origin".to_owned(),
                branch: "feature/remote".to_owned(),
            }],
        ),
        (
            options("release", "1.1.0"),
            vec![FlowBlocker::TagExists {
                tag: "v1.1.0".to_owned(),
            }],
        ),
        (
            StartOptions {
                start_point: "nowhere".to_owned(),
                ..options("feature", "x")
            },
            vec![FlowBlocker::UnknownStartPoint {
                start_point: "nowhere".to_owned(),
            }],
        ),
        (
            StartOptions {
                type_id: "chore".to_owned(),
                ..options("feature", "x")
            },
            vec![FlowBlocker::UnknownType {
                type_id: "chore".to_owned(),
            }],
        ),
    ];
    for (options, expected) in cases {
        assert_eq!(
            start_plan(&config, &facts, &options),
            Err(expected),
            "{options:?}"
        );
    }
}

#[test]
fn test_start_plan_asks_before_a_second_branch_of_a_tagged_type() {
    let mut config = config();
    let mut facts = facts();
    facts.branches.push(local("release/1.1", 'b'));
    facts.branches.push(local("hotfix/1.0.1", 'a'));
    let another = |type_id: &str, open: &str| FlowBlocker::AnotherOpen {
        type_id: type_id.to_owned(),
        open: vec![open.to_owned()],
    };
    assert_eq!(
        start_plan(&config, &facts, &options("release", "1.2")),
        Err(vec![another("release", "release/1.1")])
    );
    assert_eq!(
        start_plan(&config, &facts, &options("hotfix", "1.0.2")),
        Err(vec![another("hotfix", "hotfix/1.0.1")])
    );
    let agreed = StartOptions {
        allow_another: true,
        ..options("release", "1.2")
    };
    assert!(start_plan(&config, &facts, &agreed).is_ok());

    config.multi_hotfix = true;
    assert!(start_plan(&config, &facts, &options("hotfix", "1.0.2")).is_ok());
    facts.branches.push(local("feature/a", 'b'));
    assert!(start_plan(&config, &facts, &options("feature", "b")).is_ok());
}

#[test]
fn test_normalize_name_turns_spaces_into_hyphens() {
    assert_eq!(normalize_name("  login form  page "), "login-form--page");
}

#[test]
fn test_start_fetch_refreshes_bases_and_checks_topic_names_unless_turned_off() {
    let mut config = config();
    let fetch = |refspecs: &[&str]| {
        Some(FlowFetch {
            remote: "origin".to_owned(),
            refspecs: refspecs
                .iter()
                .map(|refspec| (*refspec).to_owned())
                .collect(),
        })
    };
    let develop = "+refs/heads/develop:refs/remotes/origin/develop";
    let main = "+refs/heads/main:refs/remotes/origin/main";
    let both: &[&str] = &["main", "develop", "feature/x"];
    let feature = "+refs/heads/feature/*:refs/remotes/origin/feature/*";
    let bugfix = "+refs/heads/bugfix/*:refs/remotes/origin/bugfix/*";
    let release = "+refs/heads/release/*:refs/remotes/origin/release/*";
    let hotfix = "+refs/heads/hotfix/*:refs/remotes/origin/hotfix/*";
    let support = "+refs/heads/support/*:refs/remotes/origin/support/*";
    assert_eq!(
        start_fetch(&config, Some(both)),
        fetch(&[develop, main, feature, bugfix, release, hotfix, support])
    );
    let first = start_fetch(&config, Some(&[])).unwrap();
    assert!(
        first
            .refspecs
            .contains(&"+refs/heads/main*:refs/remotes/origin/main*".to_owned())
    );
    assert!(first.refspecs.contains(&feature.to_owned()));
    assert_eq!(start_fetch(&config, None), None);
    for type_id in ["hotfix", "support"] {
        config
            .options
            .insert(format!("{type_id}.start.fetch"), Some("false".to_owned()));
    }
    assert_eq!(
        start_fetch(&config, Some(both)),
        fetch(&[develop, feature, bugfix, release])
    );
    for type_id in ["feature", "bugfix", "release"] {
        config
            .options
            .insert(format!("{type_id}.start.fetch"), Some("no".to_owned()));
    }
    assert_eq!(start_fetch(&config, Some(both)), None);
}

#[test]
fn test_start_plan_asks_for_and_uses_the_trimmed_start_point() {
    let options = StartOptions {
        start_point: "  main ".to_owned(),
        ..options("feature", "x")
    };
    assert_eq!(options.facts_request().revisions, ["main"]);
    assert_eq!(
        start_plan(&config(), &facts(), &options).unwrap().steps,
        start_steps("feature/x", "main", 'a', "main")
    );
}
