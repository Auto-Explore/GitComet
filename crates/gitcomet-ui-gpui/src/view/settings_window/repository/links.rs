//! The Links page: which addresses open for the issue numbers of a tracker.
use super::super::layout::card_width;
use super::{RepositoryWindow, SAVING, SECTION_INSET_PX, save_result};
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use crate::view::components::{
    self, SettingsNoteTone, SettingsTable, SettingsTableColumn, SettingsTableLayout, TextInput,
    TextInputOptions,
};
use gitcomet_core::issue_links::{IssueLink, IssueLinkRefusal};
use gpui::prelude::*;
use gpui::{AnyElement, App, Entity, SharedString, Stateful, Window, div};
use std::collections::BTreeMap;
use std::sync::Arc;

const PREFIX_COLUMN_PX: f32 = 120.0;
const ADDRESS_MIN_PX: f32 = 220.0;
const ACTION_COLUMN_PX: f32 = 76.0;

pub(super) struct LinksPage {
    saved: BTreeMap<String, String>,
    prefix: Entity<TextInput>,
    address: Entity<TextInput>,
    save: Save,
}

enum Save {
    Idle,
    Saving,
    /// Holds until the fields no longer have this text.
    Failed {
        change: Change,
        error: String,
        typed: [String; 2],
    },
}

/// Without an address the link is removed.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Change {
    prefix: String,
    address: Option<String>,
}

/// Why the typed link cannot be added yet.
#[derive(Debug, Eq, PartialEq)]
enum Problem {
    Unfinished,
    Prefix(String),
    Address(&'static str),
}

impl Problem {
    fn refused(refusal: IssueLinkRefusal) -> Self {
        match refusal {
            IssueLinkRefusal::NoPrefix => Self::Unfinished,
            IssueLinkRefusal::PrefixEndsInDigit => {
                Self::Prefix("The prefix can't end in a digit.".into())
            }
            IssueLinkRefusal::NotWebAddress => {
                Self::Address("Start the address with https:// or http://.")
            }
            IssueLinkRefusal::SpaceInAddress => Self::Address("The address can't contain spaces."),
            IssueLinkRefusal::NotOneId => {
                Self::Address("Write {id} once in the address, where the number goes.")
            }
            IssueLinkRefusal::IdInHost => {
                Self::Address("Put {id} after the site's name, such as https://example.com/{id}.")
            }
            IssueLinkRefusal::InvalidHost => {
                Self::Address("The site's name or port in the address isn't valid.")
            }
        }
    }

    fn reason(&self) -> SharedString {
        match self {
            Self::Unfinished => "Enter a prefix and an address.".into(),
            Self::Prefix(reason) => reason.clone().into(),
            Self::Address(reason) => (*reason).into(),
        }
    }
}

impl LinksPage {
    pub(super) fn new(
        saved: BTreeMap<String, String>,
        window: &mut Window,
        cx: &mut gpui::Context<RepositoryWindow>,
    ) -> Self {
        let mut field = |placeholder: &'static str| {
            let input = cx.new(|cx| {
                TextInput::new(
                    TextInputOptions {
                        placeholder: placeholder.into(),
                        ..Default::default()
                    },
                    cx,
                )
            });
            cx.observe_in(&input, window, |view, input, window, cx| {
                view.link_edited(cx);
                if input.update(cx, |input, _| input.take_enter_pressed()) {
                    view.add_link(window, cx);
                }
                cx.notify();
            })
            .detach();
            input
        };
        Self {
            saved,
            prefix: field("ABC-"),
            address: field("https://example.com/browse/ABC-{id}"),
            save: Save::Idle,
        }
    }

    pub(super) fn saving(&self) -> bool {
        matches!(self.save, Save::Saving)
    }

    /// The prefix and the address of the link being typed.
    pub(super) fn fields(&self) -> [&Entity<TextInput>; 2] {
        [&self.prefix, &self.address]
    }

    fn texts(&self, cx: &App) -> [String; 2] {
        self.fields().map(|input| input.read(cx).text().to_owned())
    }

    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.fields()
            .iter()
            .any(|input| !input.read(cx).text().trim().is_empty())
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.prefix.read(cx).focus_handle(), cx);
    }

    /// A prefix counts as typed, since "bug " needs its space.
    fn typed(&self, cx: &App) -> Result<Change, Problem> {
        let prefix = self.prefix.read(cx).text();
        let address = self.address.read(cx).text().trim();
        if address.is_empty() {
            return Err(Problem::Unfinished);
        }
        IssueLink::parse(prefix, address).map_err(Problem::refused)?;
        if self.saved.contains_key(prefix) {
            return Err(Problem::Prefix(format!(
                "{} already has a link. Remove that one first.",
                shown_prefix(prefix)
            )));
        }
        Ok(Change {
            prefix: prefix.to_owned(),
            address: Some(address.to_owned()),
        })
    }

    fn mark_invalid_field(&self, cx: &mut App) {
        let typed = self.typed(cx);
        let prefix = matches!(typed, Err(Problem::Prefix(_)));
        let address = matches!(typed, Err(Problem::Address(_)));
        for (input, invalid) in self.fields().into_iter().zip([prefix, address]) {
            input.update(cx, |input, cx| input.set_invalid(invalid, cx));
        }
    }

    fn set_fields_disabled(&self, reason: Option<&'static str>, cx: &mut App) {
        for input in self.fields() {
            input.update(cx, |input, cx| input.set_edit_disabled_reason(reason, cx));
        }
    }
}

impl RepositoryWindow {
    fn link_edited(&mut self, cx: &mut gpui::Context<Self>) {
        self.links.mark_invalid_field(cx);
        if let Save::Failed { typed, .. } = &self.links.save
            && *typed != self.links.texts(cx)
        {
            self.links.save = Save::Idle;
        }
    }

    fn add_link(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if let Ok(change) = self.links.typed(cx) {
            self.save_link(change, window, cx);
        }
    }

    fn save_link(&mut self, change: Change, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if self.links.saving() {
            return;
        }
        self.links.save = Save::Saving;
        self.links.set_fields_disabled(Some(SAVING), cx);
        let Change { prefix, address } = change.clone();
        let saved = self
            .settings
            .save_issue_link(self.target.clone(), prefix, address);
        cx.spawn_in(window, async move |view, cx| {
            let result = save_result(saved).await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.links.set_fields_disabled(None, cx);
                match result {
                    Ok(()) => view.link_saved(change, window, cx),
                    Err(error) => {
                        view.links.save = Save::Failed {
                            change,
                            error,
                            typed: view.links.texts(cx),
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn link_saved(&mut self, change: Change, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let links = &mut self.links;
        links.save = Save::Idle;
        match change.address {
            Some(address) => {
                links.saved.insert(change.prefix, address);
                for input in links.fields() {
                    input.update(cx, |input, cx| input.set_text("", cx));
                }
                links.focus(window, cx);
            }
            None => {
                links.saved.remove(&change.prefix);
            }
        }
        links.mark_invalid_field(cx);
    }

    pub(super) fn links_card(
        &self,
        theme: AppTheme,
        percent: u32,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let scale = UiScale::from_percent(percent).with_appearance(theme.metrics);
        let note = |selector: &'static str, tone, text: SharedString| {
            components::settings_note(text, tone, theme)
                .debug_selector(move || selector.into())
                .px_2()
        };
        let mut table = SettingsTable::new(
            "repository_links",
            vec![
                SettingsTableColumn::fixed_field("Prefix", PREFIX_COLUMN_PX),
                SettingsTableColumn::field("Address", ADDRESS_MIN_PX),
                SettingsTableColumn::action(ACTION_COLUMN_PX),
            ],
            card_width(window, percent) - scale.px(SECTION_INSET_PX) * 2.0,
            scale,
        );
        let layout = table.layout();
        for (row, (prefix, address)) in self.links.saved.iter().enumerate() {
            let group = SharedString::from(format!("repository_link_{row}"));
            let text = |part: &str, text: &str| {
                let id = format!("repository_link_{part}_{row}");
                components::settings_table_text(id, text.to_owned(), theme, scale)
                    .into_any_element()
            };
            table = table.row(
                group.clone(),
                vec![
                    text("prefix", &shown_prefix(prefix)),
                    text("address", address),
                    remove_button(row, prefix, group, layout, theme, scale, cx),
                ],
            );
        }
        let typed = self.links.typed(cx);
        let add = self.add_link_button(typed.as_ref().err(), theme, cx);
        // A stacked row has room for a cross in its corner, not for a button.
        let (add, add_below) = match layout {
            SettingsTableLayout::Columns => (add.w_full().into_any_element(), None),
            SettingsTableLayout::Stacked => (div().into_any_element(), Some(add)),
        };
        table = table.row(
            "repository_link_new",
            vec![
                self.links.prefix.clone().into_any_element(),
                self.links.address.clone().into_any_element(),
                add,
            ],
        );
        if let Some(add) = add_below {
            // Lined up with the fields above it.
            table = table.footer(div().pl_1().child(add));
        }
        components::settings_card("repository_links_card", "Links", theme)
            .child(note(
                "repository_links_intro",
                SettingsNoteTone::Secondary,
                "Open an issue from a commit message that names it. Write {id} in the address where the number goes.".into(),
            ))
            .child(
                div()
                    .px(scale.px(SECTION_INSET_PX))
                    .py_2()
                    .child(table.render(theme)),
            )
            .child(note(
                "repository_links_scope",
                SettingsNoteTone::Secondary,
                "All workspaces and linked worktrees share these links.".into(),
            ))
            .children(self.link_problem(typed.err()).map(|problem| {
                note("repository_links_problem", SettingsNoteTone::Danger, problem)
            }))
    }

    /// What to say under the table: a failed save, or why the typed link is
    /// refused.
    fn link_problem(&self, typed: Option<Problem>) -> Option<SharedString> {
        if let Save::Failed { change, error, .. } = &self.links.save {
            let action = match change.address {
                Some(_) => "save the link",
                None => &format!("remove {}", shown_prefix(&change.prefix)),
            };
            return Some(format!("Could not {action}. {error}").into());
        }
        typed
            .filter(|problem| *problem != Problem::Unfinished)
            .map(|problem| problem.reason())
    }

    #[cfg(test)]
    pub(super) fn link_problem_for_test(&self, cx: &App) -> Option<String> {
        self.link_problem(self.links.typed(cx).err())
            .map(|problem| problem.to_string())
    }

    fn add_link_button(
        &self,
        problem: Option<&Problem>,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<gpui::Div> {
        let (label, reason) = match &self.links.save {
            Save::Saving => ("Add", Some(SAVING.into())),
            Save::Failed { change, .. } if change.address.is_some() => {
                ("Retry", problem.map(Problem::reason))
            }
            Save::Idle | Save::Failed { .. } => ("Add", problem.map(Problem::reason)),
        };
        components::Button::new("repository_link_add", label)
            .style(components::ButtonStyle::Filled)
            .disabled_reason(reason)
            .on_click(theme, cx, |view, _, window, cx| view.add_link(window, cx))
    }
}

/// Marks the spaces at a prefix's ends, which decide what it matches.
fn shown_prefix(prefix: &str) -> String {
    let inner = prefix.trim();
    let before = prefix.len() - prefix.trim_start().len();
    let after = prefix.trim_end().len();
    let marks = |spaces: &str| "␣".repeat(spaces.chars().count());
    format!(
        "{}{inner}{}",
        marks(&prefix[..before]),
        marks(&prefix[after..])
    )
}

fn remove_button(
    row: usize,
    prefix: &str,
    group: SharedString,
    layout: SettingsTableLayout,
    theme: AppTheme,
    scale: UiScale,
    cx: &mut gpui::Context<RepositoryWindow>,
) -> AnyElement {
    let change = Change {
        prefix: prefix.to_owned(),
        address: None,
    };
    components::remove_row_button(
        "repository_link_remove",
        theme,
        scale,
        row,
        group,
        layout == SettingsTableLayout::Stacked,
        None,
        None,
        Arc::new(move |view: &mut RepositoryWindow, _, window, cx| {
            view.save_link(change.clone(), window, cx)
        }),
        cx,
    )
    .into_any_element()
}
