//! Shared ordering and embedded sort controls for Checkout and Upstream.

use super::*;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(super) enum BranchPickerSort {
    #[default]
    Recent,
    NameAscending,
    NameDescending,
}

impl BranchPickerSort {
    pub(super) const ALL: [Self; 3] = [Self::Recent, Self::NameAscending, Self::NameDescending];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Recent => "Recent first",
            Self::NameAscending => "Name (A–Z)",
            Self::NameDescending => "Name (Z–A)",
        }
    }

    fn storage_key(self) -> &'static str {
        match self {
            Self::Recent => "recent",
            Self::NameAscending => "name_ascending",
            Self::NameDescending => "name_descending",
        }
    }

    pub(super) fn from_session(session: &session::UiSession) -> Self {
        Self::ALL
            .into_iter()
            .find(|sort| session.branch_picker_sort.as_deref() == Some(sort.storage_key()))
            .unwrap_or_default()
    }

    /// Compute names, folded keys and metadata lookups once per row, rather
    /// than allocating strings or looking up dates inside the comparator.
    pub(super) fn ordered<T>(
        self,
        repo: &RepoState,
        values: impl IntoIterator<Item = T>,
        name: impl Fn(&T) -> String,
    ) -> Vec<T> {
        let mut keyed = values
            .into_iter()
            .map(|value| {
                let name = name(&value);
                let folded = name.to_lowercase();
                let date = repo
                    .ref_metadata
                    .ready()
                    .and_then(|metadata| metadata.get(&name))
                    .map(|metadata| metadata.committed_at);
                (value, name, folded, date)
            })
            .collect::<Vec<_>>();
        keyed.sort_by(|a, b| {
            let by_name = || a.2.cmp(&b.2).then_with(|| a.1.cmp(&b.1));
            match self {
                Self::Recent => b.3.cmp(&a.3).then_with(by_name),
                Self::NameAscending => by_name(),
                Self::NameDescending => by_name().reverse(),
            }
        });
        keyed.into_iter().map(|(value, ..)| value).collect()
    }
}

fn search(this: &PopoverHost) -> Option<&Entity<components::TextInput>> {
    if branch_picker::is_checkout_picker(this) {
        this.branch_picker_search_input.as_ref()
    } else if matches!(this.popover, Some(PopoverKind::UpstreamPicker { .. })) {
        this.remote_picker_search_input.as_ref()
    } else {
        None
    }
}

pub(super) fn focus_search(this: &PopoverHost, window: &mut Window, cx: &mut App) {
    if let Some(search) = search(this) {
        window.focus(&search.read(cx).focus_handle(), cx);
    }
}

pub(super) fn toggle(
    this: &mut PopoverHost,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    picker_row_menu::close(this, cx);
    this.branch_picker_sort_menu_open = !this.branch_picker_sort_menu_open;
    this.branch_picker_sort_selected_index = BranchPickerSort::ALL
        .iter()
        .position(|sort| *sort == this.branch_picker_sort);
    focus_search(this, window, cx);
    cx.notify();
}

pub(super) fn dismiss(this: &mut PopoverHost, cx: &mut gpui::Context<PopoverHost>) {
    if this.branch_picker_sort_menu_open {
        this.branch_picker_sort_menu_open = false;
        cx.notify();
    } else if this.picker_row_menu.is_some() {
        picker_row_menu::close(this, cx);
    } else {
        this.close_popover(cx);
    }
}

pub(super) fn query_changed(this: &mut PopoverHost, query: &str) -> bool {
    if this.branch_picker_sort_query == query {
        return false;
    }
    this.branch_picker_sort_query = query.to_owned();
    this.branch_picker_sort_menu_open = false;
    this.picker_prompt_scroll
        .set_offset(point(px(0.0), px(0.0)));
    true
}

pub(super) fn apply(
    this: &mut PopoverHost,
    sort: BranchPickerSort,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    this.branch_picker_sort = sort;
    this.branch_picker_sort_menu_open = false;
    this.branch_picker_selected_index = None;
    this.upstream_picker_selected_index = match this.popover.as_ref() {
        Some(PopoverKind::UpstreamPicker { repo_id, branch }) => {
            if this.branch_picker_sort_query.is_empty() {
                upstream_picker::initial_selected_index(this, *repo_id, branch)
            } else {
                let leading = upstream_picker::leading_action_count(this, *repo_id, branch);
                (!upstream_picker::cached(this, *repo_id, branch, &this.branch_picker_sort_query)
                    .layout
                    .item_indices
                    .is_empty())
                .then_some(leading)
            }
        }
        _ => None,
    };
    this.picker_prompt_scroll
        .set_offset(point(px(0.0), px(0.0)));
    let _ = session::persist_ui_settings(session::UiSettings {
        branch_picker_sort: Some(sort.storage_key().to_owned()),
        ..Default::default()
    });
    focus_search(this, window, cx);
    cx.notify();
}

pub(super) fn button(this: &PopoverHost, cx: &mut gpui::Context<PopoverHost>) -> impl IntoElement {
    let theme = this.theme;
    let ui_scale = super::popover_ui_scale(cx);
    components::Button::new("branch_picker_sort_button", "")
        .style(components::ButtonStyle::Transparent)
        .focus_handle(this.branch_picker_sort_focus_handle.clone())
        .open(this.branch_picker_sort_menu_open)
        .start_slot(crate::view::icons::svg_icon(
            "icons/sort.svg",
            theme.colors.foreground.secondary,
            ui_scale.px(14.0),
        ))
        .on_click(theme, cx, |this, _event, window, cx| {
            toggle(this, window, cx)
        })
        .debug_selector(|| "branch_picker_sort_button".to_string())
        .gitcomet_tooltip(
            theme,
            format!("Sort: {}", this.branch_picker_sort.label()).into(),
        )
}

pub(super) fn menu(this: &PopoverHost, cx: &mut gpui::Context<PopoverHost>) -> impl IntoElement {
    let theme = this.theme;
    let ui_scale = super::popover_ui_scale(cx);
    let mut menu = div()
        .id("branch_picker_sort_menu")
        .flex()
        .flex_col()
        .w_full();
    for (ix, sort) in BranchPickerSort::ALL.into_iter().enumerate() {
        menu = menu.child(
            components::ContextMenuEntry::new(
                ("branch_picker_sort_option", ix),
                components::ContextMenuText::new(sort.label()),
            )
            .icon(if sort == this.branch_picker_sort {
                components::ContextMenuIconSlot::Icon("icons/check.svg".into())
            } else {
                components::ContextMenuIconSlot::Reserved
            })
            .selected(this.branch_picker_sort_selected_index == Some(ix))
            .on_select(theme, ui_scale, cx, move |this, _event, window, cx| {
                apply(this, sort, window, cx);
            })
            .debug_selector(move || format!("branch_picker_sort_option_{ix}")),
        );
    }
    menu
}

/// Store the selected payload before a state refresh can reorder dated rows.
pub(super) enum Selection {
    Checkout(RepoId, String, branch_picker::BranchPickerNavTarget),
    Upstream(RepoId, String, String, upstream_picker::UpstreamNavTarget),
}

pub(super) fn selection(this: &PopoverHost, cx: &App) -> Option<Selection> {
    if this.branch_picker_sort_menu_open || this.picker_row_menu.is_some() {
        return None;
    }
    let query = search(this)?.read(cx).text().trim().to_owned();
    if branch_picker::is_checkout_picker(this) {
        let repo_id = this.active_repo()?.id;
        let target = branch_picker::nav_targets(this, &query)
            .get(this.branch_picker_selected_index?)
            .cloned()?;
        Some(Selection::Checkout(repo_id, query, target))
    } else if let Some(PopoverKind::UpstreamPicker { repo_id, branch }) = this.popover.as_ref() {
        let target = upstream_picker::nav_targets(this, *repo_id, branch, &query)
            .get(this.upstream_picker_selected_index?)
            .cloned()?;
        Some(Selection::Upstream(*repo_id, branch.clone(), query, target))
    } else {
        None
    }
}

pub(super) fn restore_selection(this: &mut PopoverHost, selected: Option<Selection>) {
    match selected {
        Some(Selection::Checkout(repo_id, query, target)) => {
            this.branch_picker_selected_index = this
                .active_repo()
                .filter(|repo| repo.id == repo_id)
                .and_then(|_| {
                    branch_picker::nav_targets(this, &query)
                        .iter()
                        .position(|row| *row == target)
                });
        }
        Some(Selection::Upstream(repo_id, branch, query, target)) => {
            this.upstream_picker_selected_index =
                upstream_picker::nav_targets(this, repo_id, &branch, &query)
                    .iter()
                    .position(|row| *row == target);
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_core::domain::RefMetadata;

    #[test]
    fn recency_orders_committer_dates_with_missing_dates_last_and_name_ties() {
        let mut repo = crate::view::panels::tests::opening_repo_state(
            RepoId(1),
            std::path::Path::new("/tmp/branch-sort"),
        );
        repo.ref_metadata = Loadable::Ready(Arc::new(
            [
                (
                    "zulu".into(),
                    RefMetadata {
                        committed_at: 200,
                        author: String::new(),
                        summary: String::new(),
                    },
                ),
                (
                    "Alpha".into(),
                    RefMetadata {
                        committed_at: 200,
                        author: String::new(),
                        summary: String::new(),
                    },
                ),
                (
                    "old".into(),
                    RefMetadata {
                        committed_at: -100,
                        author: String::new(),
                        summary: String::new(),
                    },
                ),
            ]
            .into_iter()
            .collect(),
        ));
        let names = ["unknown", "zulu", "old", "Alpha"];
        assert_eq!(
            BranchPickerSort::Recent.ordered(&repo, names, |name| (*name).into()),
            ["Alpha", "zulu", "old", "unknown"]
        );
        assert_eq!(
            BranchPickerSort::NameAscending.ordered(&repo, names, |name| (*name).into()),
            ["Alpha", "old", "unknown", "zulu"]
        );
        assert_eq!(
            BranchPickerSort::NameDescending.ordered(&repo, names, |name| (*name).into()),
            ["zulu", "unknown", "old", "Alpha"]
        );
    }

    #[test]
    fn missing_or_unknown_session_sort_defaults_to_recent() {
        let mut session = session::UiSession::default();
        assert_eq!(
            BranchPickerSort::from_session(&session),
            BranchPickerSort::Recent
        );
        session.branch_picker_sort = Some("unsupported".into());
        assert_eq!(
            BranchPickerSort::from_session(&session),
            BranchPickerSort::Recent
        );
        for sort in BranchPickerSort::ALL {
            session.branch_picker_sort = Some(sort.storage_key().into());
            assert_eq!(BranchPickerSort::from_session(&session), sort);
        }
    }
}
