//! The dialog defaults that run a filter hook or read a file: the version a
//! Start suggests (§5.3) and a finish's tag name and message (§5.4). They
//! are read with the dialog's facts, so the dialog shows what will run: the
//! user confirms the values and the run rebuilds the same plan from them,
//! running no filter itself.

use crate::git_flow::config::{FlowConfig, TopicType};
use crate::git_flow::facts::NamedTip;
use crate::git_flow::finish::{configured_tag_message, short_name, tag_name};
use crate::git_flow::hooks::{
    Filtered, FlowHookRequest, filtered, finish_version_filter, start_version_filter,
    tag_message_filter,
};
use crate::git_flow::plan::FlowBlocker;
use crate::git_flow::version::suggest_version;
use crate::services::{CancellationToken, GitRepository, Result};
use std::path::Path;

const FINISH: &str = "finish";

/// Which defaults the dialog reads.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum DefaultsRequest {
    StartVersion { type_id: String },
    FinishTag { type_id: String, branch: String },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FlowDefaults {
    /// The version a Start offers; `None` when there is none to offer.
    StartVersion(Option<String>),
    /// `None` for a type that makes no tag.
    FinishTag(Option<TagDefaults>),
    /// A filter failed or the message file can't be read, which stops the
    /// command.
    Failed(FlowBlocker),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TagDefaults {
    pub name: String,
    pub message: String,
}

pub(crate) fn read_defaults(
    repo: &dyn GitRepository,
    config: &FlowConfig,
    request: &DefaultsRequest,
    tags: &[NamedTip],
    cancellation: &CancellationToken,
) -> Result<FlowDefaults> {
    let type_id = match request {
        DefaultsRequest::StartVersion { type_id } | DefaultsRequest::FinishTag { type_id, .. } => {
            type_id
        }
    };
    let Some(topic) = config.topics.iter().find(|topic| topic.id == *type_id) else {
        return Ok(match request {
            DefaultsRequest::StartVersion { .. } => FlowDefaults::StartVersion(None),
            DefaultsRequest::FinishTag { .. } => FlowDefaults::FinishTag(None),
        });
    };
    let read = match request {
        DefaultsRequest::StartVersion { .. } => {
            start_version(repo, config, topic, tags, cancellation)?
                .map(|version| FlowDefaults::StartVersion((!version.is_empty()).then_some(version)))
        }
        DefaultsRequest::FinishTag { branch, .. } => {
            finish_tag(repo, config, topic, branch, cancellation)?.map(FlowDefaults::FinishTag)
        }
    };
    Ok(read.unwrap_or_else(FlowDefaults::Failed))
}

/// The suggested version, or none, through the start-version filter, which
/// runs for every type as git-flow-next's does.
fn start_version(
    repo: &dyn GitRepository,
    config: &FlowConfig,
    topic: &TopicType,
    tags: &[NamedTip],
    cancellation: &CancellationToken,
) -> Result<Filtered<String>> {
    let suggested =
        suggest_version(topic, tags.iter().map(|tag| tag.name.as_str())).unwrap_or_default();
    run_filter(
        repo,
        &start_version_filter(config, topic, &suggested),
        &suggested,
        cancellation,
    )
}

/// §5.4's tag name, through the release-finish-version filter; the message
/// from `finish.message`, else the content of `finish.messagefile`, else the
/// tag name, through the tag-message filter.
fn finish_tag(
    repo: &dyn GitRepository,
    config: &FlowConfig,
    topic: &TopicType,
    branch: &str,
    cancellation: &CancellationToken,
) -> Result<Filtered<Option<TagDefaults>>> {
    if !topic.tag || config.bool_option(&topic.id, FINISH, "notag") == Some(true) {
        return Ok(Ok(None));
    }
    let mut version = short_name(config, topic, branch).to_owned();
    if let Some(filter) = finish_version_filter(config, topic, &version) {
        version = match run_filter(repo, &filter, &version, cancellation)? {
            Ok(version) => version,
            Err(blocker) => return Ok(Err(blocker)),
        };
    }
    let name = tag_name(topic, &version);
    let message = match configured_tag_message(config, topic) {
        Some(message) => message,
        None => match config.string_option(&topic.id, FINISH, "messagefile") {
            Some(path) if !path.is_empty() => {
                match repo.read_git_flow_message_file(Path::new(path)) {
                    Ok(text) => text.trim_end().to_owned(),
                    Err(error) => {
                        return Ok(Err(FlowBlocker::MessageFileUnreadable {
                            path: path.to_owned(),
                            message: error.to_string(),
                        }));
                    }
                }
            }
            _ => name.clone(),
        },
    };
    let filter = tag_message_filter(config, topic, &message, &name);
    Ok(run_filter(repo, &filter, &message, cancellation)?
        .map(|message| Some(TagDefaults { name, message })))
}

fn run_filter(
    repo: &dyn GitRepository,
    filter: &FlowHookRequest,
    original: &str,
    cancellation: &CancellationToken,
) -> Result<Filtered<String>> {
    let output = repo.run_git_flow_hook(filter, cancellation)?;
    Ok(filtered(filter, original, output.as_ref()))
}
