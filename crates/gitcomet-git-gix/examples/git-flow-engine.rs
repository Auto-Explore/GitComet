//! Runs Git Flow commands through GitComet's engine with the dialogs'
//! defaults, for `scripts/dev/compare_git_flow.py`.
//! Usage:
//!   git-flow-engine REPO init PRODUCTION
//!   git-flow-engine REPO start TYPE NAME [START_POINT]
//!   git-flow-engine REPO finish BRANCH [--message TEXT] [--squash] [--rebase] [--keep]
use gitcomet_core::git_flow::classify::{FlowRole, classify};
use gitcomet_core::git_flow::config::FlowConfig;
use gitcomet_core::git_flow::facts::{FlowFacts, gather};
use gitcomet_core::git_flow::finish::{FinishOptions, MergeMethod};
use gitcomet_core::git_flow::plan::{FlowOptions, StartOptions};
use gitcomet_core::git_flow::run::{FlowOutcome, execute};
use gitcomet_core::git_flow::settings::FlowPreset;
use gitcomet_core::git_flow::setup::save_settings;
use gitcomet_core::services::{CancellationToken, CommandOutput, GitBackend, GitRepository};
use gitcomet_core::submodule_push::SubmodulePushGuard;
use gitcomet_git_gix::GixBackend;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: git-flow-engine REPO (init PRODUCTION | start TYPE NAME [START_POINT] \
     | finish BRANCH [--message TEXT] [--squash] [--rebase] [--keep])";

enum Command {
    Init {
        production: String,
    },
    Start {
        type_id: String,
        name: String,
        start_point: Option<String>,
    },
    Finish {
        branch: String,
        message: Option<String>,
        squash: bool,
        rebase: bool,
        keep: bool,
    },
}

fn parse(args: &[String]) -> Option<(PathBuf, Command)> {
    let (repo, rest) = args.split_first()?;
    let (verb, rest) = rest.split_first()?;
    let command = match (verb.as_str(), rest) {
        ("init", [production]) => Command::Init {
            production: production.clone(),
        },
        ("start", [type_id, name, start_point @ ..]) if start_point.len() <= 1 => Command::Start {
            type_id: type_id.clone(),
            name: name.clone(),
            start_point: start_point.first().cloned(),
        },
        ("finish", [branch, flags @ ..]) => {
            let (mut message, mut squash, mut rebase, mut keep) = (None, false, false, false);
            let mut flags = flags.iter();
            while let Some(flag) = flags.next() {
                match flag.as_str() {
                    "--message" => message = Some(flags.next()?.clone()),
                    "--squash" => squash = true,
                    "--rebase" => rebase = true,
                    "--keep" => keep = true,
                    _ => return None,
                }
            }
            Command::Finish {
                branch: branch.clone(),
                message,
                squash,
                rebase,
                keep,
            }
        }
        _ => return None,
    };
    Some((PathBuf::from(repo), command))
}

fn config(repo: &dyn GitRepository, token: &CancellationToken) -> Result<FlowConfig, String> {
    let inputs = repo.git_flow_inputs(token).map_err(|e| e.to_string())?;
    FlowConfig::parse(&inputs.config)
        .config
        .ok_or_else(|| "the repository is not set up for Git Flow".to_owned())
}

fn completed(
    outcome: gitcomet_core::services::Result<FlowOutcome>,
) -> Result<CommandOutput, String> {
    match outcome.map_err(|e| e.to_string())? {
        FlowOutcome::Completed { output, .. } => Ok(output),
        FlowOutcome::PushFailed { error, .. } => Err(error.to_string()),
    }
}

/// Plans from the facts as the dialog would, then runs that plan.
fn planned(
    repo: &dyn GitRepository,
    options: &FlowOptions,
    config: &FlowConfig,
    facts: &FlowFacts,
    token: &CancellationToken,
) -> Result<CommandOutput, String> {
    let plan = options.plan(config, facts).map_err(|blockers| {
        blockers
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" ")
    })?;
    completed(execute(
        repo,
        options,
        &plan,
        SubmodulePushGuard::Check,
        token,
    ))
}

fn run(repo: &dyn GitRepository, command: Command) -> Result<CommandOutput, String> {
    let token = CancellationToken::new();
    match command {
        Command::Init { production } => {
            save_settings(repo, &FlowPreset::Classic.config(&production), &token)
                .map_err(|e| e.to_string())
        }
        Command::Start {
            type_id,
            name,
            start_point,
        } => {
            let config = config(repo, &token)?;
            let topic = config
                .topics
                .iter()
                .find(|topic| topic.id == type_id)
                .ok_or_else(|| format!("no branch type {type_id}"))?;
            let mut options = StartOptions::new(topic, name);
            if let Some(start_point) = start_point {
                options.start_point = start_point;
            }
            let options = FlowOptions::Start(options);
            let facts = gather(repo, &config, &options.facts_request(), &token)
                .map_err(|e| e.to_string())?;
            planned(repo, &options, &config, &facts, &token)
        }
        Command::Finish {
            branch,
            message,
            squash,
            rebase,
            keep,
        } => {
            let config = config(repo, &token)?;
            let FlowRole::Topic { topic, .. } = classify(&branch, &config) else {
                return Err(format!("{branch} is not a Git Flow topic branch"));
            };
            let request = FinishOptions::dialog_facts_request(&topic.id, &branch);
            let facts = gather(repo, &config, &request, &token).map_err(|e| e.to_string())?;
            let mut options = FinishOptions::defaults(&config, topic, &branch, &facts, None);
            if let (Some(message), Some(tag)) = (message, options.tag.as_mut()) {
                tag.message = message;
            }
            if squash {
                options.method = MergeMethod::Squash;
            }
            options.rebase_first |= rebase;
            options.delete_branch &= !keep;
            options.remove_worktree &= !keep;
            planned(repo, &FlowOptions::Finish(options), &config, &facts, &token)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((path, command)) = parse(&args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let outcome = GixBackend
        .open(&path)
        .map_err(|e| e.to_string())
        .and_then(|repo| run(repo.as_ref(), command));
    match outcome {
        Ok(output) => {
            println!("{}", output.stdout);
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
