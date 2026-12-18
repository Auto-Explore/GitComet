//! Writing Git Flow settings: presets, validation and the config edits a save
//! makes.

use crate::branch_name::{is_valid_branch_name, is_valid_branch_name_component};
use crate::git_flow::config::{
    AUTO_UPDATE, AVH_DEVELOP_KEY, AVH_PREFIX_KEY_PREFIX, AVH_PRODUCTION_KEY, AVH_VERSION_TAG_KEY,
    BRANCH_KEY_PREFIX, BaseBranch, CLASSIC_TOPICS, ClassicBase, DEFAULT_DEVELOP, DEFAULT_REMOTE,
    DOWNSTREAM_STRATEGY, FlowConfig, FlowSource, MergeStrategy, PARENT, PREFIX, REMOTE_KEY,
    START_POINT, TAG, TAG_PREFIX, TYPE, TopicType, UPSTREAM_STRATEGY, VERSION_KEY, WORKTREE,
    classic_branches, default_prefix,
};
use crate::git_flow::inputs::ConfigEntry;
use rustc_hash::FxHashSet;
use std::collections::BTreeMap;
use std::fmt;

const INITIALIZED_KEY: &str = "gitflow.initialized";
const VERSION_VALUE: &str = "1.0";
/// Branch properties a save owns; others, such as AVH's `base`, are state.
const BRANCH_PROPERTIES: [&str; 10] = [
    TYPE,
    PARENT,
    START_POINT,
    PREFIX,
    UPSTREAM_STRATEGY,
    DOWNSTREAM_STRATEGY,
    AUTO_UPDATE,
    TAG,
    TAG_PREFIX,
    WORKTREE,
];
const GITLAB_PRODUCTION: &str = "production";
const GITLAB_STAGING: &str = "staging";
const GITLAB_MAIN: &str = "main";
const FEATURE: &str = "feature";
const HOTFIX: &str = "hotfix";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FlowPreset {
    Classic,
    GitHubFlow,
    GitLabFlow,
    Custom,
}

impl FlowPreset {
    pub const ALL: [Self; 4] = [
        Self::Classic,
        Self::GitHubFlow,
        Self::GitLabFlow,
        Self::Custom,
    ];

    /// git-flow-next's preset; `production` names the trunk of every preset
    /// but GitLab flow, whose three base names are the point of it.
    pub fn config(self, production: &str) -> FlowConfig {
        let (bases, topics) = match self {
            Self::Classic => classic_branches(production, DEFAULT_DEVELOP, default_prefix, ""),
            Self::GitHubFlow => (
                vec![trunk(production)],
                vec![preset_topic(FEATURE, production, MergeStrategy::Rebase)],
            ),
            Self::GitLabFlow => (
                vec![
                    trunk(GITLAB_PRODUCTION),
                    child_base(GITLAB_STAGING, GITLAB_PRODUCTION),
                    child_base(GITLAB_MAIN, GITLAB_STAGING),
                ],
                vec![
                    preset_topic(FEATURE, GITLAB_MAIN, MergeStrategy::Rebase),
                    preset_topic(HOTFIX, GITLAB_PRODUCTION, MergeStrategy::Merge),
                ],
            ),
            Self::Custom => (vec![trunk(production)], Vec::new()),
        };
        FlowConfig {
            source: FlowSource::Next,
            remote: DEFAULT_REMOTE.to_owned(),
            bases,
            topics,
            options: BTreeMap::new(),
            multi_hotfix: false,
            worktree_path: None,
            hooks_path: None,
        }
    }
}

fn trunk(name: &str) -> BaseBranch {
    BaseBranch {
        name: name.to_owned(),
        parent: None,
        upstream_strategy: MergeStrategy::None,
        downstream_strategy: MergeStrategy::None,
        auto_update: false,
    }
}

fn child_base(name: &str, parent: &str) -> BaseBranch {
    BaseBranch {
        name: name.to_owned(),
        parent: Some(parent.to_owned()),
        upstream_strategy: MergeStrategy::Merge,
        downstream_strategy: MergeStrategy::Merge,
        auto_update: false,
    }
}

fn preset_topic(id: &str, parent: &str, downstream: MergeStrategy) -> TopicType {
    TopicType {
        id: id.to_owned(),
        prefix: default_prefix(id),
        parent: parent.to_owned(),
        start_point: parent.to_owned(),
        upstream_strategy: MergeStrategy::Merge,
        downstream_strategy: downstream,
        tag: false,
        tag_prefix: String::new(),
        worktree: false,
    }
}

/// Why settings cannot be saved.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SettingsError {
    NoBaseBranch,
    /// A base branch or type name that is not a valid branch name.
    InvalidName {
        name: String,
    },
    /// A type name that is a branch name with `/`, which can't be part of
    /// its hooks' file names.
    SlashInTypeName {
        name: String,
    },
    /// Base branch and type names share one key space.
    DuplicateName {
        name: String,
    },
    EmptyPrefix {
        topic: String,
    },
    InvalidPrefix {
        topic: String,
        prefix: String,
    },
    DuplicatePrefix {
        prefix: String,
    },
    UnknownParent {
        branch: String,
        parent: String,
    },
    UnknownStartPoint {
        topic: String,
        start_point: String,
    },
    /// A base branch that is its own parent, directly or through others.
    ParentCycle {
        branch: String,
    },
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoBaseBranch => write!(f, "Add at least one base branch."),
            Self::InvalidName { name } if name.is_empty() => {
                write!(f, "Give every base branch and branch type a name.")
            }
            Self::InvalidName { name } => write!(f, "\"{name}\" is not a valid branch name."),
            Self::SlashInTypeName { name } => {
                write!(f, "Leave the / out of the branch type \"{name}\".")
            }
            Self::DuplicateName { name } => write!(f, "\"{name}\" is used twice."),
            Self::EmptyPrefix { topic } => write!(f, "Give {topic} a prefix."),
            Self::InvalidPrefix { topic, prefix } => {
                write!(
                    f,
                    "The {topic} prefix \"{prefix}\" can't start a branch name."
                )
            }
            Self::DuplicatePrefix { prefix } => {
                write!(f, "The prefix \"{prefix}\" is used twice.")
            }
            Self::UnknownParent { branch, parent } => {
                write!(
                    f,
                    "{branch} finishes into \"{parent}\", which is not a base branch."
                )
            }
            Self::UnknownStartPoint { topic, start_point } => {
                write!(
                    f,
                    "{topic} starts from \"{start_point}\", which is not a base branch."
                )
            }
            Self::ParentCycle { branch } => {
                write!(f, "{branch} is its own parent through other base branches.")
            }
        }
    }
}

/// One `gitflow.*` key, split as Git stores it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FlowKey {
    /// `branch.develop` in `gitflow.branch.develop.parent`; `None` in
    /// `gitflow.version`.
    pub subsection: Option<String>,
    pub name: String,
}

impl FlowKey {
    pub const SECTION: &str = "gitflow";

    /// Splits a full key at its first and last dot; `None` outside `gitflow`.
    pub fn parse(key: &str) -> Option<Self> {
        let rest = key.strip_prefix(Self::SECTION)?.strip_prefix('.')?;
        Some(match rest.rsplit_once('.') {
            Some((subsection, name)) => Self {
                subsection: Some(subsection.to_owned()),
                name: name.to_owned(),
            },
            None => Self {
                subsection: None,
                name: rest.to_owned(),
            },
        })
    }

    pub(crate) fn branch(branch: &str, property: &str) -> Self {
        Self {
            subsection: Some(format!("branch.{branch}")),
            name: property.to_owned(),
        }
    }

    /// `gitflow.worktree.<branch>.<property>`.
    pub(crate) fn worktree(branch: &str, property: &str) -> Self {
        Self {
            subsection: Some(format!("{WORKTREE}.{branch}")),
            name: property.to_owned(),
        }
    }
}

impl fmt::Display for FlowKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.subsection {
            Some(subsection) => write!(f, "{}.{subsection}.{}", Self::SECTION, self.name),
            None => write!(f, "{}.{}", Self::SECTION, self.name),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ConfigEdit {
    Set {
        key: FlowKey,
        value: String,
    },
    /// Removes every value of the key.
    Unset {
        key: FlowKey,
    },
}

impl FlowConfig {
    pub fn validate(&self) -> Vec<SettingsError> {
        let mut errors = Vec::new();
        if self.bases.is_empty() {
            errors.push(SettingsError::NoBaseBranch);
        }
        let names = self
            .bases
            .iter()
            .map(|base| (&base.name, false))
            .chain(self.topics.iter().map(|topic| (&topic.id, true)));
        let mut seen = FxHashSet::default();
        for (name, is_type) in names {
            if !is_valid_branch_name(name) {
                errors.push(SettingsError::InvalidName { name: name.clone() });
            } else if is_type && !is_valid_branch_name_component(name) {
                errors.push(SettingsError::SlashInTypeName { name: name.clone() });
            } else if !seen.insert(name.as_str()) {
                errors.push(SettingsError::DuplicateName { name: name.clone() });
            }
        }
        self.validate_prefixes(&mut errors);
        self.validate_parents(&mut errors);
        errors
    }

    fn validate_prefixes(&self, errors: &mut Vec<SettingsError>) {
        let mut seen = FxHashSet::default();
        for topic in &self.topics {
            if topic.prefix.is_empty() {
                errors.push(SettingsError::EmptyPrefix {
                    topic: topic.id.clone(),
                });
            } else if !is_valid_branch_name(&format!("{}x", topic.prefix)) {
                errors.push(SettingsError::InvalidPrefix {
                    topic: topic.id.clone(),
                    prefix: topic.prefix.clone(),
                });
            } else if !seen.insert(topic.prefix.as_str()) {
                errors.push(SettingsError::DuplicatePrefix {
                    prefix: topic.prefix.clone(),
                });
            }
        }
    }

    fn validate_parents(&self, errors: &mut Vec<SettingsError>) {
        let base = |name: &str| self.bases.iter().find(|base| base.name == name);
        for branch in &self.bases {
            let Some(parent) = &branch.parent else {
                continue;
            };
            if base(parent).is_none() {
                errors.push(SettingsError::UnknownParent {
                    branch: branch.name.clone(),
                    parent: parent.clone(),
                });
                continue;
            }
            let mut ancestor = branch.parent.as_deref();
            for _ in 0..self.bases.len() {
                match ancestor.and_then(base) {
                    Some(found) if found.name == branch.name => {
                        errors.push(SettingsError::ParentCycle {
                            branch: branch.name.clone(),
                        });
                        break;
                    }
                    Some(found) => ancestor = found.parent.as_deref(),
                    None => break,
                }
            }
        }
        for topic in &self.topics {
            if base(&topic.parent).is_none() {
                errors.push(SettingsError::UnknownParent {
                    branch: topic.id.clone(),
                    parent: topic.parent.clone(),
                });
            }
            if base(&topic.start_point).is_none() {
                errors.push(SettingsError::UnknownStartPoint {
                    topic: topic.id.clone(),
                    start_point: topic.start_point.clone(),
                });
            }
        }
    }

    /// Whether git-flow AVH, which knows only the classic setup, would act on
    /// these settings as git-flow-next does.
    pub fn has_classic_shape(&self) -> bool {
        let [production, develop] = self.bases.as_slice() else {
            return false;
        };
        let classic_name = |base: ClassicBase| match base {
            ClassicBase::Production => &production.name,
            ClassicBase::Develop => &develop.name,
        };
        let topic = |id: &str| self.topics.iter().find(|topic| topic.id == id);
        let topics_match = self.topics.len() == CLASSIC_TOPICS.len()
            && CLASSIC_TOPICS.iter().all(|classic| {
                topic(classic.id).is_some_and(|topic| {
                    topic.parent == *classic_name(classic.parent)
                        && topic.start_point == *classic_name(classic.start_point)
                        && topic.tag == classic.tag
                })
            });
        let tagged = CLASSIC_TOPICS
            .iter()
            .filter(|classic| classic.tag)
            .filter_map(|classic| topic(classic.id))
            .map(|topic| topic.tag_prefix.as_str())
            .collect::<FxHashSet<_>>();
        production.parent.is_none()
            && develop.parent.as_ref() == Some(&production.name)
            && develop.auto_update
            && topics_match
            && tagged.len() == 1
    }

    /// The edits that make `current` read back as these settings: git-flow-next's
    /// keys, and AVH's keys only for the classic shape.
    pub fn to_edits(&self, current: &[ConfigEntry]) -> Vec<ConfigEdit> {
        let present: FxHashSet<&str> = current.iter().map(|entry| entry.key.as_str()).collect();
        let mut edits = Edits {
            present,
            edits: Vec::new(),
        };
        edits.set_key(VERSION_KEY, VERSION_VALUE);
        edits.set_key(INITIALIZED_KEY, "true");
        edits.set_key(REMOTE_KEY, &self.remote);
        for base in &self.bases {
            edits.base(base);
        }
        for topic in &self.topics {
            edits.topic(topic);
        }
        let kept: FxHashSet<&str> = self
            .bases
            .iter()
            .map(|base| base.name.as_str())
            .chain(self.topics.iter().map(|topic| topic.id.as_str()))
            .collect();
        for entry in current {
            let Some((branch, property)) = entry
                .key
                .strip_prefix(BRANCH_KEY_PREFIX)
                .and_then(|rest| rest.rsplit_once('.'))
            else {
                continue;
            };
            if !kept.contains(branch) && BRANCH_PROPERTIES.contains(&property) {
                edits.unset_branch(branch, property);
            }
        }
        self.avh_edits(&mut edits);
        edits.edits
    }

    fn avh_edits(&self, edits: &mut Edits<'_>) {
        let prefix_key = |id: &str| format!("{AVH_PREFIX_KEY_PREFIX}{id}");
        if !self.has_classic_shape() {
            edits.unset_key(AVH_PRODUCTION_KEY);
            edits.unset_key(AVH_DEVELOP_KEY);
            edits.unset_key(AVH_VERSION_TAG_KEY);
            for classic in &CLASSIC_TOPICS {
                edits.unset_key(&prefix_key(classic.id));
            }
            return;
        }
        edits.set_key(AVH_PRODUCTION_KEY, &self.bases[0].name);
        edits.set_key(AVH_DEVELOP_KEY, &self.bases[1].name);
        for topic in &self.topics {
            edits.set_key(&prefix_key(&topic.id), &topic.prefix);
        }
        if let Some(tagged) = self.topics.iter().find(|topic| topic.tag) {
            edits.set_key(AVH_VERSION_TAG_KEY, &tagged.tag_prefix);
        }
    }
}

struct Edits<'a> {
    present: FxHashSet<&'a str>,
    edits: Vec<ConfigEdit>,
}

impl Edits<'_> {
    fn set_key(&mut self, key: &str, value: &str) {
        if let Some(key) = FlowKey::parse(key) {
            self.set(key, value);
        }
    }

    fn set(&mut self, key: FlowKey, value: &str) {
        self.edits.push(ConfigEdit::Set {
            key,
            value: value.to_owned(),
        });
    }

    fn unset_key(&mut self, key: &str) {
        if self.present.remove(key)
            && let Some(key) = FlowKey::parse(key)
        {
            self.edits.push(ConfigEdit::Unset { key });
        }
    }

    fn set_branch(&mut self, branch: &str, property: &str, value: &str) {
        self.set(FlowKey::branch(branch, property), value);
    }

    fn unset_branch(&mut self, branch: &str, property: &str) {
        self.unset_key(&format!("{BRANCH_KEY_PREFIX}{branch}.{property}"));
    }

    fn set_or_unset_branch(&mut self, branch: &str, property: &str, value: &str) {
        if value.is_empty() {
            self.unset_branch(branch, property);
        } else {
            self.set_branch(branch, property, value);
        }
    }

    fn base(&mut self, base: &BaseBranch) {
        let name = base.name.as_str();
        self.set_branch(name, TYPE, "base");
        self.set_or_unset_branch(name, PARENT, base.parent.as_deref().unwrap_or_default());
        self.set_branch(name, UPSTREAM_STRATEGY, base.upstream_strategy.as_str());
        self.set_branch(name, DOWNSTREAM_STRATEGY, base.downstream_strategy.as_str());
        self.set_branch(name, AUTO_UPDATE, boolean(base.auto_update));
        for property in [START_POINT, PREFIX, TAG, TAG_PREFIX, WORKTREE] {
            self.unset_branch(name, property);
        }
    }

    fn topic(&mut self, topic: &TopicType) {
        let id = topic.id.as_str();
        self.set_branch(id, TYPE, "topic");
        self.set_branch(id, PARENT, &topic.parent);
        self.set_branch(id, START_POINT, &topic.start_point);
        self.set_branch(id, PREFIX, &topic.prefix);
        self.set_branch(id, UPSTREAM_STRATEGY, topic.upstream_strategy.as_str());
        self.set_branch(id, DOWNSTREAM_STRATEGY, topic.downstream_strategy.as_str());
        self.set_branch(id, TAG, boolean(topic.tag));
        self.set_or_unset_branch(id, TAG_PREFIX, &topic.tag_prefix);
        self.set_branch(id, WORKTREE, boolean(topic.worktree));
        self.unset_branch(id, AUTO_UPDATE);
    }
}

fn boolean(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

#[cfg(test)]
mod tests;
