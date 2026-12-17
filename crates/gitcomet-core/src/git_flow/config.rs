//! The Git Flow settings model, read from git-flow-next's keys or git-flow
//! AVH's keys.

use crate::branch_name::is_valid_branch_name_component;
use crate::git_flow::inputs::ConfigEntry;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FlowSource {
    Avh,
    Next,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MergeStrategy {
    None,
    Merge,
    Rebase,
    Squash,
}

impl MergeStrategy {
    const ALL: [Self; 4] = [Self::None, Self::Merge, Self::Rebase, Self::Squash];

    /// git-flow-next's spelling in config.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Merge => "merge",
            Self::Rebase => "rebase",
            Self::Squash => "squash",
        }
    }

    pub(crate) fn from_config(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|strategy| strategy.as_str() == value)
    }
}

/// A permanent branch such as `main` or `develop`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BaseBranch {
    pub name: String,
    /// The base branch above this one; `None` for the trunk.
    pub parent: Option<String>,
    pub upstream_strategy: MergeStrategy,
    pub downstream_strategy: MergeStrategy,
    /// Takes updates from its parent after a finish into the parent.
    pub auto_update: bool,
}

/// A prefixed kind of short-lived branch such as `feature/`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TopicType {
    pub id: String,
    pub prefix: String,
    /// The base branch it finishes into.
    pub parent: String,
    pub start_point: String,
    /// `MergeStrategy::None` means it is never finished, like AVH's support.
    pub upstream_strategy: MergeStrategy,
    pub downstream_strategy: MergeStrategy,
    pub tag: bool,
    pub tag_prefix: String,
    pub worktree: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FlowConfig {
    pub source: FlowSource,
    pub remote: String,
    pub bases: Vec<BaseBranch>,
    pub topics: Vec<TopicType>,
    /// `gitflow.<type>.<command>.<option>` values keyed without `gitflow.`.
    pub options: BTreeMap<String, Option<String>>,
    pub multi_hotfix: bool,
    pub worktree_path: Option<String>,
    pub hooks_path: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FlowProblem {
    InvalidValue {
        key: String,
        value: String,
    },
    /// A branch definition without `type`'s required `parent`.
    MissingParent {
        branch: String,
    },
    UnknownParent {
        branch: String,
        parent: String,
    },
    /// A topic type whose id can't be part of a hook's file name; it is
    /// left out.
    InvalidTypeName {
        topic: String,
    },
    /// The topic type can never match a branch.
    MissingPrefix {
        topic: String,
    },
    DuplicatePrefix {
        prefix: String,
    },
    /// `gitflow.version` is set but no branch is defined; defaults are used.
    NoBranchDefinitions,
    /// An AVH key that git-flow-next's keys, which are followed, contradict.
    KeysDisagree {
        avh_key: String,
        avh_value: String,
        followed: Option<String>,
    },
    MissingBaseBranch {
        name: String,
    },
    SharedFileUnreadable {
        message: String,
    },
    /// A record of a paused finish in this worktree cannot be read.
    StateFileUnreadable {
        message: String,
    },
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FlowParse {
    /// `None` when the repository does not use Git Flow.
    pub config: Option<FlowConfig>,
    pub problems: Vec<FlowProblem>,
}

pub(crate) const VERSION_KEY: &str = "gitflow.version";
pub(crate) const REMOTE_KEY: &str = "gitflow.origin";
const MULTI_HOTFIX_KEY: &str = "gitflow.multi-hotfix";
const WORKTREE_PATH_KEY: &str = "gitflow.worktreepath";
const HOOKS_PATH_KEY: &str = "gitflow.path.hooks";
pub(crate) const BRANCH_KEY_PREFIX: &str = "gitflow.branch.";
pub(crate) const AVH_PRODUCTION_KEY: &str = "gitflow.branch.master";
pub(crate) const AVH_DEVELOP_KEY: &str = "gitflow.branch.develop";
pub(crate) const AVH_PREFIX_KEY_PREFIX: &str = "gitflow.prefix.";
const AVH_FEATURE_PREFIX_KEY: &str = "gitflow.prefix.feature";
pub(crate) const AVH_VERSION_TAG_KEY: &str = "gitflow.prefix.versiontag";
pub const DEFAULT_REMOTE: &str = "origin";
const AVH_DEFAULT_PRODUCTION: &str = "master";
pub(crate) const NEXT_DEFAULT_PRODUCTION: &str = "main";
pub(crate) const DEFAULT_DEVELOP: &str = "develop";
// git-flow-next's branch properties, lower-cased as Git reports them.
pub(crate) const TYPE: &str = "type";
pub(crate) const PARENT: &str = "parent";
pub(crate) const START_POINT: &str = "startpoint";
pub(crate) const PREFIX: &str = "prefix";
pub(crate) const UPSTREAM_STRATEGY: &str = "upstreamstrategy";
pub(crate) const DOWNSTREAM_STRATEGY: &str = "downstreamstrategy";
pub(crate) const AUTO_UPDATE: &str = "autoupdate";
pub(crate) const TAG: &str = "tag";
pub(crate) const TAG_PREFIX: &str = "tagprefix";
pub(crate) const WORKTREE: &str = "worktree";
/// Dotted subsections of these hold branch settings and state, not options.
const NON_OPTION_SUBSECTIONS: [&str; 2] = ["branch", "worktree"];

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum ClassicBase {
    Production,
    Develop,
}

pub(crate) struct ClassicTopic {
    pub(crate) id: &'static str,
    pub(crate) parent: ClassicBase,
    pub(crate) start_point: ClassicBase,
    upstream: MergeStrategy,
    downstream: MergeStrategy,
    pub(crate) tag: bool,
}

/// git-flow-next's defaults, which also describe AVH's fixed behavior.
pub(crate) const CLASSIC_TOPICS: [ClassicTopic; 5] = [
    ClassicTopic {
        id: "feature",
        parent: ClassicBase::Develop,
        start_point: ClassicBase::Develop,
        upstream: MergeStrategy::Merge,
        downstream: MergeStrategy::Rebase,
        tag: false,
    },
    ClassicTopic {
        id: "bugfix",
        parent: ClassicBase::Develop,
        start_point: ClassicBase::Develop,
        upstream: MergeStrategy::Merge,
        downstream: MergeStrategy::Rebase,
        tag: false,
    },
    ClassicTopic {
        id: "release",
        parent: ClassicBase::Production,
        start_point: ClassicBase::Develop,
        upstream: MergeStrategy::Merge,
        downstream: MergeStrategy::Merge,
        tag: true,
    },
    ClassicTopic {
        id: "hotfix",
        parent: ClassicBase::Production,
        start_point: ClassicBase::Production,
        upstream: MergeStrategy::Merge,
        downstream: MergeStrategy::Rebase,
        tag: true,
    },
    ClassicTopic {
        id: "support",
        parent: ClassicBase::Production,
        start_point: ClassicBase::Production,
        upstream: MergeStrategy::None,
        downstream: MergeStrategy::None,
        tag: false,
    },
];

impl FlowConfig {
    /// Reads git-flow-next's keys when `gitflow.version` is set, else AVH's.
    pub fn parse(entries: &[ConfigEntry]) -> FlowParse {
        let values = Values::new(entries);
        let source = if values.non_empty(VERSION_KEY).is_some() {
            FlowSource::Next
        } else if values.non_empty(AVH_PRODUCTION_KEY).is_some()
            || values.non_empty(AVH_FEATURE_PREFIX_KEY).is_some()
        {
            FlowSource::Avh
        } else {
            return FlowParse::default();
        };
        let mut problems = Vec::new();
        let (bases, topics) = match source {
            FlowSource::Next => next_branches(&values, &mut problems),
            FlowSource::Avh => avh_branches(&values),
        };
        check_branches(&bases, &topics, &mut problems);
        if source == FlowSource::Next {
            check_avh_keys(&values, &bases, &topics, &mut problems);
        }
        let multi_hotfix = read_bool(
            MULTI_HOTFIX_KEY,
            values.get(MULTI_HOTFIX_KEY),
            false,
            &mut problems,
        );
        let config = FlowConfig {
            source,
            remote: values
                .non_empty(REMOTE_KEY)
                .unwrap_or(DEFAULT_REMOTE)
                .to_owned(),
            bases,
            topics,
            options: options(&values),
            multi_hotfix,
            worktree_path: values.non_empty(WORKTREE_PATH_KEY).map(str::to_owned),
            hooks_path: values.non_empty(HOOKS_PATH_KEY).map(str::to_owned),
        };
        FlowParse {
            config: Some(config),
            problems,
        }
    }

    /// `gitflow.<type>.<command>.<option>` read as a boolean; `None` when it
    /// is unset or not a boolean.
    pub fn bool_option(&self, type_id: &str, command: &str, option: &str) -> Option<bool> {
        let value = self.options.get(&format!("{type_id}.{command}.{option}"))?;
        parse_bool(value.as_deref())
    }

    /// `gitflow.<type>.<command>.<option>` as written; `None` when unset or
    /// written without `=`.
    pub fn string_option(&self, type_id: &str, command: &str, option: &str) -> Option<&str> {
        self.options
            .get(&format!("{type_id}.{command}.{option}"))?
            .as_deref()
    }

    pub fn missing_bases<'a>(
        &self,
        local_branches: impl IntoIterator<Item = &'a str>,
    ) -> Vec<FlowProblem> {
        let local: FxHashSet<&str> = local_branches.into_iter().collect();
        self.bases
            .iter()
            .filter(|base| !local.contains(base.name.as_str()))
            .map(|base| FlowProblem::MissingBaseBranch {
                name: base.name.clone(),
            })
            .collect()
    }
}

/// The effective value of each key, kept where the key first appeared.
struct Values<'a> {
    ordered: Vec<(&'a str, Option<&'a str>)>,
    positions: FxHashMap<&'a str, usize>,
}

impl<'a> Values<'a> {
    fn new(entries: &'a [ConfigEntry]) -> Self {
        let mut values = Self {
            ordered: Vec::with_capacity(entries.len()),
            positions: FxHashMap::default(),
        };
        for entry in entries {
            let value = entry.value.as_deref();
            match values.positions.get(entry.key.as_str()) {
                Some(&position) => values.ordered[position].1 = value,
                None => {
                    values
                        .positions
                        .insert(entry.key.as_str(), values.ordered.len());
                    values.ordered.push((entry.key.as_str(), value));
                }
            }
        }
        values
    }

    /// `Some(None)` for a key written without `=`.
    fn get(&self, key: &str) -> Option<Option<&'a str>> {
        self.positions
            .get(key)
            .map(|&position| self.ordered[position].1)
    }

    fn string(&self, key: &str) -> Option<&'a str> {
        self.get(key).map(|value| value.unwrap_or_default())
    }

    fn non_empty(&self, key: &str) -> Option<&'a str> {
        self.string(key).filter(|value| !value.is_empty())
    }
}

/// Git's boolean spellings; `None` is a key without `=`.
pub(crate) fn parse_bool(value: Option<&str>) -> Option<bool> {
    let Some(value) = value else {
        return Some(true);
    };
    match value.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" => Some(true),
        "false" | "no" | "off" | "" => Some(false),
        number => number.parse::<i64>().ok().map(|number| number != 0),
    }
}

fn read_bool(
    key: &str,
    value: Option<Option<&str>>,
    default: bool,
    problems: &mut Vec<FlowProblem>,
) -> bool {
    let Some(value) = value else {
        return default;
    };
    parse_bool(value).unwrap_or_else(|| {
        problems.push(invalid(key, value.unwrap_or_default()));
        default
    })
}

fn read_strategy(
    key: &str,
    value: Option<Option<&str>>,
    default: MergeStrategy,
    problems: &mut Vec<FlowProblem>,
) -> MergeStrategy {
    let value = value.flatten().unwrap_or_default();
    if value.is_empty() {
        return default;
    }
    MergeStrategy::from_config(value).unwrap_or_else(|| {
        problems.push(invalid(key, value));
        default
    })
}

fn invalid(key: &str, value: &str) -> FlowProblem {
    FlowProblem::InvalidValue {
        key: key.to_owned(),
        value: value.to_owned(),
    }
}

/// The classic setup: production, develop, and the five AVH topic types.
pub(crate) fn classic_branches(
    production: &str,
    develop: &str,
    prefix: impl Fn(&str) -> String,
    tag_prefix: &str,
) -> (Vec<BaseBranch>, Vec<TopicType>) {
    let name = |base: ClassicBase| match base {
        ClassicBase::Production => production.to_owned(),
        ClassicBase::Develop => develop.to_owned(),
    };
    let bases = vec![
        BaseBranch {
            name: production.to_owned(),
            parent: None,
            upstream_strategy: MergeStrategy::None,
            downstream_strategy: MergeStrategy::None,
            auto_update: false,
        },
        BaseBranch {
            name: develop.to_owned(),
            parent: Some(production.to_owned()),
            upstream_strategy: MergeStrategy::Merge,
            downstream_strategy: MergeStrategy::Merge,
            auto_update: true,
        },
    ];
    let topics = CLASSIC_TOPICS
        .iter()
        .map(|classic| TopicType {
            id: classic.id.to_owned(),
            prefix: prefix(classic.id),
            parent: name(classic.parent),
            start_point: name(classic.start_point),
            upstream_strategy: classic.upstream,
            downstream_strategy: classic.downstream,
            tag: classic.tag,
            tag_prefix: if classic.tag {
                tag_prefix.to_owned()
            } else {
                String::new()
            },
            worktree: false,
        })
        .collect();
    (bases, topics)
}

pub(crate) fn default_prefix(id: &str) -> String {
    format!("{id}/")
}

fn avh_branches(values: &Values<'_>) -> (Vec<BaseBranch>, Vec<TopicType>) {
    classic_branches(
        values
            .non_empty(AVH_PRODUCTION_KEY)
            .unwrap_or(AVH_DEFAULT_PRODUCTION),
        values.non_empty(AVH_DEVELOP_KEY).unwrap_or(DEFAULT_DEVELOP),
        |id| {
            values
                .string(&format!("{AVH_PREFIX_KEY_PREFIX}{id}"))
                .map_or_else(|| default_prefix(id), str::to_owned)
        },
        values.string(AVH_VERSION_TAG_KEY).unwrap_or_default(),
    )
}

/// One branch's `gitflow.branch.<name>.<property>` values.
struct BranchProperties<'a> {
    name: &'a str,
    values: Vec<(&'a str, Option<&'a str>)>,
}

impl<'a> BranchProperties<'a> {
    /// `Some(None)` for a property written without `=`.
    fn get(&self, wanted: &str) -> Option<Option<&'a str>> {
        self.values
            .iter()
            .find(|(property, _)| *property == wanted)
            .map(|&(_, value)| value)
    }

    fn non_empty(&self, property: &str) -> Option<&'a str> {
        self.get(property)
            .flatten()
            .filter(|value| !value.is_empty())
    }

    fn key(&self, property: &str) -> String {
        format!("{BRANCH_KEY_PREFIX}{}.{property}", self.name)
    }

    fn bool(&self, property: &str, default: bool, problems: &mut Vec<FlowProblem>) -> bool {
        read_bool(&self.key(property), self.get(property), default, problems)
    }

    fn strategy(
        &self,
        property: &str,
        default: MergeStrategy,
        problems: &mut Vec<FlowProblem>,
    ) -> MergeStrategy {
        read_strategy(&self.key(property), self.get(property), default, problems)
    }
}

/// Branch properties grouped by branch, in key order.
fn branch_properties<'a>(values: &Values<'a>) -> Vec<BranchProperties<'a>> {
    let mut branches: Vec<BranchProperties<'a>> = Vec::new();
    for &(key, value) in &values.ordered {
        let Some((name, property)) = key
            .strip_prefix(BRANCH_KEY_PREFIX)
            .and_then(|rest| rest.rsplit_once('.'))
        else {
            continue;
        };
        match branches.iter_mut().find(|branch| branch.name == name) {
            Some(branch) => branch.values.push((property, value)),
            None => branches.push(BranchProperties {
                name,
                values: vec![(property, value)],
            }),
        }
    }
    branches
}

fn next_branches(
    values: &Values<'_>,
    problems: &mut Vec<FlowProblem>,
) -> (Vec<BaseBranch>, Vec<TopicType>) {
    let mut bases = Vec::new();
    let mut topics = Vec::new();
    let mut defined = false;
    for branch in branch_properties(values) {
        // Keys without `type`, such as AVH's `base` record, define nothing.
        let Some(kind) = branch.get(TYPE) else {
            continue;
        };
        defined = true;
        let parent = branch.non_empty(PARENT);
        let default_strategy = if parent.is_some() {
            MergeStrategy::Merge
        } else {
            MergeStrategy::None
        };
        match kind.unwrap_or_default() {
            "base" => bases.push(BaseBranch {
                name: branch.name.to_owned(),
                parent: parent.map(str::to_owned),
                upstream_strategy: branch.strategy(UPSTREAM_STRATEGY, default_strategy, problems),
                downstream_strategy: branch.strategy(
                    DOWNSTREAM_STRATEGY,
                    default_strategy,
                    problems,
                ),
                auto_update: branch.bool(AUTO_UPDATE, false, problems),
            }),
            "topic" => {
                if !is_valid_branch_name_component(branch.name) {
                    problems.push(FlowProblem::InvalidTypeName {
                        topic: branch.name.to_owned(),
                    });
                    continue;
                }
                let Some(parent) = parent else {
                    problems.push(FlowProblem::MissingParent {
                        branch: branch.name.to_owned(),
                    });
                    continue;
                };
                topics.push(TopicType {
                    id: branch.name.to_owned(),
                    prefix: branch.non_empty(PREFIX).unwrap_or_default().to_owned(),
                    parent: parent.to_owned(),
                    start_point: branch.non_empty(START_POINT).unwrap_or(parent).to_owned(),
                    upstream_strategy: branch.strategy(
                        UPSTREAM_STRATEGY,
                        MergeStrategy::Merge,
                        problems,
                    ),
                    downstream_strategy: branch.strategy(
                        DOWNSTREAM_STRATEGY,
                        MergeStrategy::Merge,
                        problems,
                    ),
                    tag: branch.bool(TAG, false, problems),
                    tag_prefix: branch.non_empty(TAG_PREFIX).unwrap_or_default().to_owned(),
                    worktree: branch.bool(WORKTREE, false, problems),
                });
            }
            other => problems.push(invalid(&branch.key(TYPE), other)),
        }
    }
    if defined {
        return (bases, topics);
    }
    // git-flow-next itself falls back to its defaults here.
    problems.push(FlowProblem::NoBranchDefinitions);
    classic_branches(NEXT_DEFAULT_PRODUCTION, DEFAULT_DEVELOP, default_prefix, "")
}

fn check_branches(bases: &[BaseBranch], topics: &[TopicType], problems: &mut Vec<FlowProblem>) {
    let is_base = |name: &str| bases.iter().any(|base| base.name == name);
    let parents = bases
        .iter()
        .filter_map(|base| Some((&base.name, base.parent.as_ref()?)))
        .chain(topics.iter().map(|topic| (&topic.id, &topic.parent)));
    for (branch, parent) in parents {
        if !is_base(parent) {
            problems.push(FlowProblem::UnknownParent {
                branch: branch.clone(),
                parent: parent.clone(),
            });
        }
    }
    for topic in topics.iter().filter(|topic| topic.prefix.is_empty()) {
        problems.push(FlowProblem::MissingPrefix {
            topic: topic.id.clone(),
        });
    }
    let mut seen = FxHashSet::default();
    let mut reported = FxHashSet::default();
    for topic in topics.iter().filter(|topic| !topic.prefix.is_empty()) {
        if !seen.insert(topic.prefix.as_str()) && reported.insert(topic.prefix.as_str()) {
            problems.push(FlowProblem::DuplicatePrefix {
                prefix: topic.prefix.clone(),
            });
        }
    }
}

/// AVH keys left beside git-flow-next's, compared with what they map to.
fn check_avh_keys(
    values: &Values<'_>,
    bases: &[BaseBranch],
    topics: &[TopicType],
    problems: &mut Vec<FlowProblem>,
) {
    let trunk = bases
        .iter()
        .find(|base| base.parent.is_none())
        .map(|base| base.name.as_str());
    let develop = bases
        .iter()
        .find(|base| trunk.is_some() && base.parent.as_deref() == trunk)
        .map(|base| base.name.as_str());
    let topic = |id: &str| topics.iter().find(|topic| topic.id == id);
    let version_tag = topic("release")
        .or_else(|| topic("hotfix"))
        .map(|topic| topic.tag_prefix.as_str());
    let mut checks = vec![
        (
            AVH_PRODUCTION_KEY.to_owned(),
            values.non_empty(AVH_PRODUCTION_KEY),
            trunk,
        ),
        (
            AVH_DEVELOP_KEY.to_owned(),
            values.non_empty(AVH_DEVELOP_KEY),
            develop,
        ),
        (
            AVH_VERSION_TAG_KEY.to_owned(),
            values.string(AVH_VERSION_TAG_KEY),
            version_tag,
        ),
    ];
    checks.extend(CLASSIC_TOPICS.iter().map(|classic| {
        let key = format!("{AVH_PREFIX_KEY_PREFIX}{}", classic.id);
        let value = values.string(&key);
        (
            key,
            value,
            topic(classic.id).map(|topic| topic.prefix.as_str()),
        )
    }));
    for (avh_key, value, followed) in checks {
        if let Some(value) = value
            && followed != Some(value)
        {
            problems.push(FlowProblem::KeysDisagree {
                avh_key,
                avh_value: value.to_owned(),
                followed: followed.map(str::to_owned),
            });
        }
    }
}

/// `gitflow.<type>.<command>.<option>` values, keyed without `gitflow.`.
fn options(values: &Values<'_>) -> BTreeMap<String, Option<String>> {
    values
        .ordered
        .iter()
        .filter_map(|&(key, value)| {
            let rest = key.strip_prefix("gitflow.")?;
            let (subsection, _) = rest.rsplit_once('.')?;
            let (first, _) = subsection.split_once('.')?;
            (!NON_OPTION_SUBSECTIONS.contains(&first))
                .then(|| (rest.to_owned(), value.map(str::to_owned)))
        })
        .collect()
}

#[cfg(test)]
mod tests;
