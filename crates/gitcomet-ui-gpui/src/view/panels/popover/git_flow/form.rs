//! What the Setup and Settings dialogs edit: one row per base branch and per
//! branch type, read back into a `FlowConfig` on every render.

use super::super::PopoverHost;
use super::super::host::single_line_input;
use crate::view::components::TextInput;
use gitcomet_core::git_flow::config::{BaseBranch, FlowConfig, MergeStrategy, TopicType};
use gitcomet_core::git_flow::settings::FlowPreset;
use gitcomet_state::model::RepoId;
use gitcomet_ui_kit::focus_order;
use gpui::{App, Entity, FocusHandle, Subscription, Window};

/// The order the merge method button steps through.
const MERGE_METHODS: [MergeStrategy; 4] = [
    MergeStrategy::Merge,
    MergeStrategy::Rebase,
    MergeStrategy::Squash,
    MergeStrategy::None,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum FormMode {
    Setup { preset: FlowPreset },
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
}

pub(in crate::view::panels::popover) struct BaseRow {
    /// Stable across removals, so each row keeps its element ids.
    pub(in crate::view::panels::popover) key: usize,
    pub(in crate::view::panels::popover) name: Entity<TextInput>,
    pub(in crate::view::panels::popover) parent: Entity<TextInput>,
    pub(in crate::view::panels::popover) auto_update: bool,
    pub(in crate::view::panels::popover) auto_update_focus: FocusHandle,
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

fn next_merge_method(strategy: MergeStrategy) -> MergeStrategy {
    let index = MERGE_METHODS
        .iter()
        .position(|method| *method == strategy)
        .unwrap_or_default();
    MERGE_METHODS[(index + 1) % MERGE_METHODS.len()]
}

/// A base branch keeps its strategy towards a parent; the trunk has none, and
/// a branch given a parent merges until set otherwise.
fn base_strategy(stored: MergeStrategy, has_parent: bool) -> MergeStrategy {
    match (has_parent, stored) {
        (false, _) => MergeStrategy::None,
        (true, MergeStrategy::None) => MergeStrategy::Merge,
        (true, stored) => stored,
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
        cx.notify();
    });
    (input, subscription)
}

impl SettingsForm {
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
        let (tag_prefix, tag_prefix_subscription) = field(&topic.tag_prefix, "v", window, cx);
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
    }

    /// The remote the settings name, which the form does not edit.
    pub(super) fn remote(&self) -> &str {
        &self.carried.remote
    }

    pub(super) fn remove_base(&mut self, key: usize) {
        self.bases.retain(|row| row.key != key);
    }

    pub(super) fn remove_topic(&mut self, key: usize) {
        self.topics.retain(|row| row.key != key);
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

    pub(super) fn step_merge_method(&mut self, key: usize) {
        if let Some(row) = self.topics.iter_mut().find(|row| row.key == key) {
            row.upstream = next_merge_method(row.upstream);
        }
    }

    /// The settings the rows describe, with everything else kept.
    pub(in crate::view) fn config(&self, cx: &App) -> FlowConfig {
        let bases = self
            .bases
            .iter()
            .map(|row| {
                let parent = Some(text(&row.parent, cx)).filter(|parent| !parent.is_empty());
                let has_parent = parent.is_some();
                BaseBranch {
                    name: text(&row.name, cx),
                    parent,
                    upstream_strategy: base_strategy(row.upstream, has_parent),
                    downstream_strategy: base_strategy(row.downstream, has_parent),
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
