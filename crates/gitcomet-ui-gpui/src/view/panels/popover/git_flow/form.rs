//! What the Setup and Settings dialogs edit: one row per base branch and per
//! branch type, read back into a `FlowConfig` on every render.

use super::super::PopoverHost;
use super::super::host::single_line_input;
use super::setup::SetupPreset;
use crate::view::components::TextInput;
use gitcomet_core::git_flow::config::{BaseBranch, FlowConfig, MergeStrategy, TopicType};
use gitcomet_core::git_flow::settings::SettingsError;
use gitcomet_state::model::RepoId;
use gitcomet_ui_kit::focus_order;
use gpui::{App, Entity, FocusHandle, Subscription, Window};

/// The order of the "Finish by" list.
pub(super) const MERGE_METHODS: [MergeStrategy; 4] = [
    MergeStrategy::Merge,
    MergeStrategy::Rebase,
    MergeStrategy::Squash,
    MergeStrategy::None,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum FormMode {
    Setup { preset: SetupPreset },
    Settings,
}

pub(in crate::view) struct SettingsForm {
    pub(in crate::view::panels::popover) repo_id: RepoId,
    pub(in crate::view::panels::popover) mode: FormMode,
    /// The settings the form does not edit, kept as they were.
    carried: FlowConfig,
    pub(in crate::view::panels::popover) bases: Vec<BaseRow>,
    pub(in crate::view::panels::popover) topics: Vec<TopicRow>,
    next_key: usize,
    /// "Use paths from .gitflow", unticked until the user ticks it.
    pub(in crate::view::panels::popover) trust_paths: bool,
    pub(in crate::view::panels::popover) trust_focus: FocusHandle,
    /// The type row whose "Finish by" list is open.
    pub(in crate::view::panels::popover) merge_menu: Option<usize>,
}

pub(in crate::view::panels::popover) struct BaseRow {
    /// Stable across removals, so each row keeps its element ids.
    pub(in crate::view::panels::popover) key: usize,
    pub(in crate::view::panels::popover) name: Entity<TextInput>,
    pub(in crate::view::panels::popover) parent: Entity<TextInput>,
    pub(in crate::view::panels::popover) auto_update: bool,
    pub(in crate::view::panels::popover) auto_update_focus: FocusHandle,
    original_parent: Option<String>,
    upstream: MergeStrategy,
    downstream: MergeStrategy,
    _subscriptions: [Subscription; 2],
}

pub(in crate::view::panels::popover) struct TopicRow {
    pub(in crate::view::panels::popover) key: usize,
    pub(in crate::view::panels::popover) id: Entity<TextInput>,
    pub(in crate::view::panels::popover) prefix: Entity<TextInput>,
    pub(in crate::view::panels::popover) parent: Entity<TextInput>,
    pub(in crate::view::panels::popover) start_point: Entity<TextInput>,
    pub(in crate::view::panels::popover) tag_prefix: Entity<TextInput>,
    pub(in crate::view::panels::popover) upstream: MergeStrategy,
    pub(in crate::view::panels::popover) tag: bool,
    pub(in crate::view::panels::popover) tag_focus: FocusHandle,
    pub(in crate::view::panels::popover) worktree: bool,
    pub(in crate::view::panels::popover) worktree_focus: FocusHandle,
    downstream: MergeStrategy,
    _subscriptions: [Subscription; 5],
}

/// The label of a merge method in the type table.
pub(super) fn merge_method_label(strategy: MergeStrategy) -> &'static str {
    match strategy {
        MergeStrategy::Merge => "Merge",
        MergeStrategy::Rebase => "Rebase",
        MergeStrategy::Squash => "Squash",
        MergeStrategy::None => "Never",
    }
}

/// A base branch keeps its strategy towards a parent; the trunk has none, and
/// a branch given a parent merges until set otherwise.
fn base_strategy(
    stored: MergeStrategy,
    original: Option<&str>,
    parent: Option<&str>,
) -> MergeStrategy {
    match parent {
        None => MergeStrategy::None,
        Some(_) if parent != original && stored == MergeStrategy::None => MergeStrategy::Merge,
        Some(_) => stored,
    }
}

fn text(input: &Entity<TextInput>, cx: &App) -> String {
    input.read(cx).text().trim().to_owned()
}

/// A field that repaints the dialog as it changes and submits it on Enter.
fn field(
    value: &str,
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) -> (Entity<TextInput>, Subscription) {
    let input = single_line_input(placeholder, window, cx);
    input.update(cx, |input, cx| input.set_text(value.to_owned(), cx));
    let subscription = cx.observe_in(&input, window, |this, input, window, cx| {
        let enter_pressed = input.update(cx, |input, _| input.take_enter_pressed());
        if enter_pressed {
            this.submit_git_flow_settings(window, cx);
            return;
        }
        if let Some(form) = this.git_flow.settings.as_ref() {
            form.mark_invalid_fields(cx);
        }
        cx.notify();
    });
    (input, subscription)
}

/// Which fields of one row hold a value that stops the save.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct RowMarks {
    name: bool,
    prefix: bool,
    parent: bool,
    start_point: bool,
}

/// The marks of each base row, then of each type row, in `config`'s order.
fn invalid_fields(config: &FlowConfig, errors: &[SettingsError]) -> (Vec<RowMarks>, Vec<RowMarks>) {
    let mut bases = vec![RowMarks::default(); config.bases.len()];
    let mut topics = vec![RowMarks::default(); config.topics.len()];
    for error in errors {
        for (marks, base) in bases.iter_mut().zip(&config.bases) {
            let parent = base.parent.as_deref();
            match error {
                SettingsError::InvalidName { name } | SettingsError::DuplicateName { name } => {
                    marks.name |= base.name == *name;
                }
                SettingsError::UnknownParent { branch, parent: p } => {
                    marks.parent |= base.name == *branch && parent == Some(p.as_str());
                }
                SettingsError::ParentCycle { branch } => marks.parent |= base.name == *branch,
                _ => {}
            }
        }
        for (marks, topic) in topics.iter_mut().zip(&config.topics) {
            match error {
                SettingsError::InvalidName { name }
                | SettingsError::SlashInTypeName { name }
                | SettingsError::DuplicateName { name } => {
                    marks.name |= topic.id == *name;
                }
                SettingsError::EmptyPrefix { topic: id }
                | SettingsError::InvalidPrefix { topic: id, .. } => {
                    marks.prefix |= topic.id == *id;
                }
                SettingsError::DuplicatePrefix { prefix } => {
                    marks.prefix |= topic.prefix == *prefix
                }
                SettingsError::UnknownParent { branch, parent } => {
                    marks.parent |= topic.id == *branch && topic.parent == *parent;
                }
                SettingsError::UnknownStartPoint {
                    topic: id,
                    start_point,
                } => {
                    marks.start_point |= topic.id == *id && topic.start_point == *start_point;
                }
                _ => {}
            }
        }
    }
    (bases, topics)
}

fn mark(input: &Entity<TextInput>, invalid: bool, cx: &mut App) {
    input.update(cx, |input, cx| input.set_invalid(invalid, cx));
}

impl SettingsForm {
    /// Gives each field behind a validation error the danger border.
    fn mark_invalid_fields(&self, cx: &mut App) {
        let config = self.config(cx);
        let (bases, topics) = invalid_fields(&config, &config.validate());
        for (row, marks) in self.bases.iter().zip(bases) {
            mark(&row.name, marks.name, cx);
            mark(&row.parent, marks.parent, cx);
        }
        for (row, marks) in self.topics.iter().zip(topics) {
            mark(&row.id, marks.name, cx);
            mark(&row.prefix, marks.prefix, cx);
            mark(&row.parent, marks.parent, cx);
            mark(&row.start_point, marks.start_point, cx);
        }
    }

    pub(in crate::view) fn new(
        repo_id: RepoId,
        mode: FormMode,
        config: FlowConfig,
        window: &mut Window,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Self {
        let mut form = Self {
            repo_id,
            mode,
            carried: config.clone(),
            bases: Vec::new(),
            topics: Vec::new(),
            next_key: 0,
            trust_paths: false,
            trust_focus: focus_order::field(cx),
            merge_menu: None,
        };
        form.set_rows(&config, window, cx);
        form
    }

    /// Replaces every row with `config`'s branches.
    pub(super) fn set_rows(
        &mut self,
        config: &FlowConfig,
        window: &mut Window,
        cx: &mut gpui::Context<PopoverHost>,
    ) {
        self.bases.clear();
        self.topics.clear();
        for base in &config.bases {
            self.push_base(base, window, cx);
        }
        for topic in &config.topics {
            self.push_topic(topic, window, cx);
        }
        self.mark_invalid_fields(cx);
    }

    fn take_key(&mut self) -> usize {
        self.next_key += 1;
        self.next_key
    }

    fn push_base(
        &mut self,
        base: &BaseBranch,
        window: &mut Window,
        cx: &mut gpui::Context<PopoverHost>,
    ) {
        let key = self.take_key();
        let (name, name_subscription) = field(&base.name, "branch", window, cx);
        let parent_name = base.parent.as_deref().unwrap_or_default();
        let (parent, parent_subscription) = field(parent_name, "none", window, cx);
        self.bases.push(BaseRow {
            key,
            name,
            parent,
            auto_update: base.auto_update,
            auto_update_focus: focus_order::field(cx),
            original_parent: base.parent.clone(),
            upstream: base.upstream_strategy,
            downstream: base.downstream_strategy,
            _subscriptions: [name_subscription, parent_subscription],
        });
    }

    fn push_topic(
        &mut self,
        topic: &TopicType,
        window: &mut Window,
        cx: &mut gpui::Context<PopoverHost>,
    ) {
        let key = self.take_key();
        let (id, id_subscription) = field(&topic.id, "type", window, cx);
        let (prefix, prefix_subscription) = field(&topic.prefix, "prefix/", window, cx);
        let (parent, parent_subscription) = field(&topic.parent, "branch", window, cx);
        let (start_point, start_subscription) = field(&topic.start_point, "branch", window, cx);
        let (tag_prefix, tag_prefix_subscription) = field(&topic.tag_prefix, "none", window, cx);
        self.topics.push(TopicRow {
            key,
            id,
            prefix,
            parent,
            start_point,
            tag_prefix,
            upstream: topic.upstream_strategy,
            tag: topic.tag,
            tag_focus: focus_order::field(cx),
            worktree: topic.worktree,
            worktree_focus: focus_order::field(cx),
            downstream: topic.downstream_strategy,
            _subscriptions: [
                id_subscription,
                prefix_subscription,
                parent_subscription,
                start_subscription,
                tag_prefix_subscription,
            ],
        });
    }

    /// A new base branch under the first one, the trunk in every preset.
    pub(super) fn add_base(&mut self, window: &mut Window, cx: &mut gpui::Context<PopoverHost>) {
        let parent = self.bases.first().map(|row| text(&row.name, cx));
        self.push_base(
            &BaseBranch {
                name: String::new(),
                parent,
                upstream_strategy: MergeStrategy::Merge,
                downstream_strategy: MergeStrategy::Merge,
                auto_update: false,
            },
            window,
            cx,
        );
        self.mark_invalid_fields(cx);
    }

    /// A new branch type that starts from and finishes into the last base
    /// branch, the development branch in the classic setup.
    pub(super) fn add_topic(&mut self, window: &mut Window, cx: &mut gpui::Context<PopoverHost>) {
        let base = self
            .bases
            .last()
            .map(|row| text(&row.name, cx))
            .unwrap_or_default();
        self.push_topic(
            &TopicType {
                id: String::new(),
                prefix: String::new(),
                parent: base.clone(),
                start_point: base,
                upstream_strategy: MergeStrategy::Merge,
                downstream_strategy: MergeStrategy::Merge,
                tag: false,
                tag_prefix: String::new(),
                worktree: false,
            },
            window,
            cx,
        );
        self.mark_invalid_fields(cx);
    }

    /// The remote the settings name, which the form does not edit.
    pub(super) fn remote(&self) -> &str {
        &self.carried.remote
    }

    pub(super) fn remove_base(&mut self, key: usize, cx: &mut App) {
        self.bases.retain(|row| row.key != key);
        self.mark_invalid_fields(cx);
    }

    pub(super) fn remove_topic(&mut self, key: usize, cx: &mut App) {
        self.topics.retain(|row| row.key != key);
        self.mark_invalid_fields(cx);
    }

    pub(super) fn toggle_auto_update(&mut self, key: usize) {
        if let Some(row) = self.bases.iter_mut().find(|row| row.key == key) {
            row.auto_update = !row.auto_update;
        }
    }

    pub(super) fn toggle_tag(&mut self, key: usize) {
        if let Some(row) = self.topics.iter_mut().find(|row| row.key == key) {
            row.tag = !row.tag;
        }
    }

    pub(super) fn toggle_worktree(&mut self, key: usize) {
        if let Some(row) = self.topics.iter_mut().find(|row| row.key == key) {
            row.worktree = !row.worktree;
        }
    }

    /// Opens the row's "Finish by" list, or closes it when it is open.
    pub(super) fn toggle_merge_menu(&mut self, key: usize) {
        self.merge_menu = (self.merge_menu != Some(key)).then_some(key);
    }

    /// Picks the row's merge method from its list, which then closes.
    pub(super) fn choose_merge_method(&mut self, key: usize, method: MergeStrategy) {
        if let Some(row) = self.topics.iter_mut().find(|row| row.key == key) {
            row.upstream = method;
        }
        self.merge_menu = None;
    }

    /// The settings the rows describe, with everything else kept.
    pub(in crate::view) fn config(&self, cx: &App) -> FlowConfig {
        let bases = self
            .bases
            .iter()
            .map(|row| {
                let parent = Some(text(&row.parent, cx)).filter(|parent| !parent.is_empty());
                let strategy = |stored| {
                    base_strategy(stored, row.original_parent.as_deref(), parent.as_deref())
                };
                BaseBranch {
                    name: text(&row.name, cx),
                    upstream_strategy: strategy(row.upstream),
                    downstream_strategy: strategy(row.downstream),
                    parent,
                    auto_update: row.auto_update,
                }
            })
            .collect();
        let topics = self
            .topics
            .iter()
            .map(|row| TopicType {
                id: text(&row.id, cx),
                prefix: text(&row.prefix, cx),
                parent: text(&row.parent, cx),
                start_point: text(&row.start_point, cx),
                upstream_strategy: row.upstream,
                downstream_strategy: row.downstream,
                tag: row.tag,
                tag_prefix: text(&row.tag_prefix, cx),
                worktree: row.worktree,
            })
            .collect();
        FlowConfig {
            bases,
            topics,
            ..self.carried.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{RowMarks, invalid_fields};
    use gitcomet_core::git_flow::settings::FlowPreset;

    #[test]
    fn each_error_marks_only_the_field_behind_it() {
        let mut config = FlowPreset::Classic.config("main");
        config.bases[1].parent = Some("trunk".to_owned());
        config.topics[0].id = "release".to_owned();
        config.topics[1].prefix.clear();
        config.topics[2].start_point = "nowhere".to_owned();
        let (bases, topics) = invalid_fields(&config, &config.validate());

        let none = RowMarks::default();
        assert_eq!(
            bases,
            [
                none,
                RowMarks {
                    parent: true,
                    ..none
                }
            ]
        );
        let name = RowMarks { name: true, ..none };
        assert_eq!(
            topics,
            [
                name,
                RowMarks {
                    prefix: true,
                    ..none
                },
                RowMarks {
                    start_point: true,
                    ..name
                },
                none,
                none,
            ],
            "a duplicate type name marks both rows; a start point marks only its own row"
        );
    }
}
