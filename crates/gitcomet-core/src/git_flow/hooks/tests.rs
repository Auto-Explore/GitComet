use crate::domain::CommitId;
use crate::git_flow::config::FlowConfig;
use crate::git_flow::hooks::{FlowHookRequest, HookContext};
use crate::git_flow::plan::{FlowCommand, FlowPlan, FlowStep};
use crate::git_flow::settings::FlowPreset;
use crate::services::{GitHooks, MergeFastForward};

fn config() -> FlowConfig {
    let mut config = FlowPreset::Classic.config("main");
    for topic in &mut config.topics {
        if topic.tag {
            topic.tag_prefix = "v".to_owned();
        }
    }
    config.remote = "upstream".to_owned();
    config.hooks_path = Some(".githooks".to_owned());
    config
}

fn id(fill: char) -> CommitId {
    CommitId(fill.to_string().repeat(40).into())
}

fn plan(command: FlowCommand, steps: Vec<FlowStep>) -> FlowPlan {
    FlowPlan {
        command,
        steps,
        reads: Vec::new(),
    }
}

fn merge(branch: &str, into: &str) -> FlowStep {
    FlowStep::Merge {
        branch: branch.to_owned(),
        into: into.to_owned(),
        fast_forward: MergeFastForward::Never,
        message: String::new(),
        hooks: GitHooks::Run,
    }
}

fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect()
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

#[test]
fn test_start_hooks_get_avh_arguments_with_the_base() {
    let config = config();
    let start = plan(
        FlowCommand::Start {
            type_id: "feature".to_owned(),
            branch: "feature/ui/login".to_owned(),
        },
        vec![
            FlowStep::CreateBranch {
                branch: "feature/ui/login".to_owned(),
                start_point: "develop".to_owned(),
                at: id('a'),
            },
            FlowStep::RecordBase {
                branch: "feature/ui/login".to_owned(),
                base: "develop".to_owned(),
            },
        ],
    );
    let hook = HookContext::of(&config, &start).unwrap();

    assert_eq!(
        hook.pre(),
        FlowHookRequest {
            name: "pre-flow-feature-start".to_owned(),
            args: strings(&["ui/login", "upstream", "feature/ui/login", "develop"]),
            env: env(&[
                ("BRANCH", "feature/ui/login"),
                ("BRANCH_NAME", "ui/login"),
                ("BRANCH_TYPE", "feature"),
                ("BASE_BRANCH", "develop"),
                ("ORIGIN", "upstream"),
            ]),
            hooks_path: Some(".githooks".to_owned()),
        }
    );
    let post = hook.post(1);
    assert_eq!(post.name, "post-flow-feature-start");
    assert_eq!(
        post.env.last(),
        Some(&("EXIT_CODE".to_owned(), "1".to_owned()))
    );
}

#[test]
fn test_finish_hooks_of_a_tagged_type_name_the_tag_and_the_version() {
    let config = config();
    let finish = plan(
        FlowCommand::Finish {
            type_id: "release".to_owned(),
            branch: "release/1.2.0".to_owned(),
            worktree: None,
        },
        vec![merge("release/1.2.0", "main"), merge("v1.2.0", "develop")],
    );
    let hook = HookContext::of(&config, &finish).unwrap();

    let pre = hook.pre();
    assert_eq!(pre.name, "pre-flow-release-finish");
    assert_eq!(pre.args, strings(&["v1.2.0", "upstream", "release/1.2.0"]));
    assert_eq!(
        pre.env,
        env(&[
            ("BRANCH", "release/1.2.0"),
            ("BRANCH_NAME", "1.2.0"),
            ("BRANCH_TYPE", "release"),
            ("BASE_BRANCH", "main"),
            ("ORIGIN", "upstream"),
            ("VERSION", "1.2.0"),
        ])
    );
    assert_eq!(
        hook.post(0).env.last(),
        Some(&("EXIT_CODE".to_owned(), "0".to_owned()))
    );
}

#[test]
fn test_update_hooks_name_the_parent_for_a_merge_or_a_rebase() {
    let config = config();
    let command = FlowCommand::Update {
        type_id: "feature".to_owned(),
        branch: "feature/x".to_owned(),
    };
    let merged = plan(command.clone(), vec![merge("develop", "feature/x")]);
    let rebased = plan(
        command,
        vec![FlowStep::Rebase {
            branch: "feature/x".to_owned(),
            onto: "develop".to_owned(),
            from: id('b'),
        }],
    );
    for plan in [merged, rebased] {
        let pre = HookContext::of(&config, &plan).unwrap().pre();
        assert_eq!(pre.name, "pre-flow-feature-update");
        assert_eq!(
            pre.args,
            strings(&["x", "upstream", "feature/x", "develop"])
        );
    }
}

#[test]
fn test_integrate_runs_no_hooks() {
    let integrate = plan(
        FlowCommand::Integrate {
            branch: "develop".to_owned(),
            into: "main".to_owned(),
        },
        vec![merge("develop", "main")],
    );
    assert_eq!(HookContext::of(&config(), &integrate), None);
}
