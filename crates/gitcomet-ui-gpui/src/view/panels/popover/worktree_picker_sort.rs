//! Shared ordering and embedded sort controls for the worktree pickers.

use super::*;
use gitcomet_core::domain::Worktree;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(super) enum WorktreePickerSort {
    #[default]
    GitOrder,
    Recent,
    NameAscending,
    NameDescending,
    PathAscending,
    PathDescending,
}

impl WorktreePickerSort {
    pub(super) const ALL: [Self; 6] = [
        Self::GitOrder,
        Self::Recent,
        Self::NameAscending,
        Self::NameDescending,
        Self::PathAscending,
        Self::PathDescending,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::GitOrder => "Git order",
            Self::Recent => "Recent first",
            Self::NameAscending => "Name (A–Z)",
            Self::NameDescending => "Name (Z–A)",
            Self::PathAscending => "Path (A–Z)",
            Self::PathDescending => "Path (Z–A)",
        }
    }

    pub(super) fn storage_key(self) -> &'static str {
        match self {
            Self::GitOrder => "git_order",
            Self::Recent => "recent",
            Self::NameAscending => "name_ascending",
            Self::NameDescending => "name_descending",
            Self::PathAscending => "path_ascending",
            Self::PathDescending => "path_descending",
        }
    }

    pub(super) fn from_session(session: &session::UiSession) -> Self {
        Self::ALL
            .into_iter()
            .find(|sort| session.worktree_picker_sort.as_deref() == Some(sort.storage_key()))
            .unwrap_or_default()
    }

    pub(super) fn ordered<'a>(
        self,
        values: impl IntoIterator<Item = &'a Worktree>,
    ) -> Vec<&'a Worktree> {
        let values = values.into_iter().collect::<Vec<_>>();
        if self == Self::GitOrder {
            return values;
        }
        let mut keyed = values
            .into_iter()
            .map(|worktree| {
                let key = match self {
                    Self::PathAscending | Self::PathDescending => {
                        worktree.path.display().to_string()
                    }
                    _ => crate::view::path_display::repo_path_name(&worktree.path).to_string(),
                };
                let folded = key.to_lowercase();
                (worktree, key, folded)
            })
            .collect::<Vec<_>>();
        keyed.sort_by(|a, b| {
            let by_key = || {
                a.2.cmp(&b.2)
                    .then_with(|| a.1.cmp(&b.1))
                    .then_with(|| a.0.path.cmp(&b.0.path))
            };
            match self {
                // Undated worktrees last, like branches without metadata.
                Self::Recent => b.0.changed_at.cmp(&a.0.changed_at).then_with(by_key),
                Self::NameDescending | Self::PathDescending => by_key().reverse(),
                _ => by_key(),
            }
        });
        keyed.into_iter().map(|(worktree, ..)| worktree).collect()
    }
}

fn search(this: &PopoverHost) -> Option<&Entity<components::TextInput>> {
    match this.popover.as_ref()? {
        PopoverKind::Repo {
            kind: RepoPopoverKind::Worktree(WorktreePopoverKind::BadgePicker),
            ..
        } => this.worktree_badge_picker_search_input.as_ref(),
        PopoverKind::Repo {
            kind:
                RepoPopoverKind::Worktree(
                    WorktreePopoverKind::OpenPicker | WorktreePopoverKind::RemovePicker,
                ),
            ..
        } => this.worktree_picker_search_input.as_ref(),
        _ => None,
    }
}

fn focus_search(this: &PopoverHost, window: &mut Window, cx: &mut App) {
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
    this.worktree_picker_sort_menu_open = !this.worktree_picker_sort_menu_open;
    this.worktree_picker_sort_selected_index = WorktreePickerSort::ALL
        .iter()
        .position(|sort| *sort == this.worktree_picker_sort);
    focus_search(this, window, cx);
    cx.notify();
}

pub(super) fn dismiss(this: &mut PopoverHost, cx: &mut gpui::Context<PopoverHost>) {
    if this.worktree_picker_sort_menu_open {
        this.worktree_picker_sort_menu_open = false;
        cx.notify();
    } else if this.picker_row_menu.is_some() {
        picker_row_menu::close(this, cx);
    } else {
        this.close_popover(cx);
    }
}

pub(super) fn query_changed(this: &mut PopoverHost, query: &str) -> bool {
    if this.worktree_picker_sort_query == query {
        return false;
    }
    this.worktree_picker_sort_query = query.to_owned();
    this.worktree_picker_sort_menu_open = false;
    this.worktree_picker_selected_index = None;
    this.worktree_badge_picker_selected_index = None;
    this.picker_prompt_scroll
        .set_offset(point(px(0.0), px(0.0)));
    true
}

pub(super) fn apply(
    this: &mut PopoverHost,
    sort: WorktreePickerSort,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    this.worktree_picker_sort = sort;
    this.worktree_picker_sort_menu_open = false;
    this.worktree_picker_selected_index = None;
    this.worktree_badge_picker_selected_index = None;
    this.picker_prompt_scroll
        .set_offset(point(px(0.0), px(0.0)));
    let _ = session::persist_ui_settings(session::UiSettings {
        worktree_picker_sort: Some(sort.storage_key().to_owned()),
        ..Default::default()
    });
    focus_search(this, window, cx);
    cx.notify();
}

/// Store the selected payload before a reload can reorder recent rows.
pub(super) enum Selection {
    Picker(RepoId, bool, String, worktree_picker::WorktreeNavTarget),
    Badge(RepoId, String, worktree_badge_picker::WorktreeBadgeRow),
}

pub(super) fn selection(this: &PopoverHost, cx: &App) -> Option<Selection> {
    if this.worktree_picker_sort_menu_open || this.picker_row_menu.is_some() {
        return None;
    }
    let query = search(this)?.read(cx).text().trim().to_owned();
    if let Some((repo_id, is_remove)) = search_inputs::worktree_picker_state(this) {
        let target = worktree_picker::nav_targets(this, repo_id, is_remove, &query)
            .get(this.worktree_picker_selected_index?)
            .cloned()?;
        Some(Selection::Picker(repo_id, is_remove, query, target))
    } else {
        let repo_id = search_inputs::worktree_badge_picker_state(this)?;
        let target = worktree_badge_picker::nav_targets(this, repo_id, &query)
            .get(this.worktree_badge_picker_selected_index?)
            .cloned()?;
        Some(Selection::Badge(repo_id, query, target))
    }
}

pub(super) fn restore_selection(this: &mut PopoverHost, selected: Option<Selection>) {
    match selected {
        Some(Selection::Picker(repo_id, is_remove, query, target)) => {
            this.worktree_picker_selected_index =
                worktree_picker::nav_targets(this, repo_id, is_remove, &query)
                    .iter()
                    .position(|row| *row == target);
        }
        Some(Selection::Badge(repo_id, query, target)) => {
            this.worktree_badge_picker_selected_index =
                worktree_badge_picker::nav_targets(this, repo_id, &query)
                    .iter()
                    .position(|row| *row == target);
        }
        None => {}
    }
}

pub(super) fn button(this: &PopoverHost, cx: &mut gpui::Context<PopoverHost>) -> impl IntoElement {
    let theme = this.theme;
    let ui_scale = super::popover_ui_scale(cx);
    super::button_tooltip(
        components::Button::new("worktree_picker_sort_button", "")
            .style(components::ButtonStyle::Transparent)
            .focus_handle(this.worktree_picker_sort_focus_handle.clone())
            .open(this.worktree_picker_sort_menu_open)
            .start_slot(crate::view::icons::svg_icon(
                "icons/sort.svg",
                theme.colors.foreground.secondary,
                ui_scale.px(14.0),
            ))
            .on_click(theme, cx, |this, _event, window, cx| {
                toggle(this, window, cx)
            })
            .debug_selector(|| "worktree_picker_sort_button".to_string()),
        this.tooltip_host.clone(),
        format!("Sort: {}", this.worktree_picker_sort.label()).into(),
        cx,
    )
}

pub(super) fn menu(this: &PopoverHost, cx: &mut gpui::Context<PopoverHost>) -> impl IntoElement {
    let theme = this.theme;
    let ui_scale = super::popover_ui_scale(cx);
    let mut menu = div()
        .id("worktree_picker_sort_menu")
        .flex()
        .flex_col()
        .w_full();
    for (ix, sort) in WorktreePickerSort::ALL.into_iter().enumerate() {
        menu = menu.child(
            components::ContextMenuEntry::new(
                ("worktree_picker_sort_option", ix),
                components::ContextMenuText::new(sort.label()),
            )
            .icon(if sort == this.worktree_picker_sort {
                components::ContextMenuIconSlot::Icon("icons/check.svg".into())
            } else {
                components::ContextMenuIconSlot::Reserved
            })
            .selected(this.worktree_picker_sort_selected_index == Some(ix))
            .on_select(theme, ui_scale, cx, move |this, _event, window, cx| {
                apply(this, sort, window, cx);
            })
            .debug_selector(move || format!("worktree_picker_sort_option_{ix}")),
        );
    }
    menu
}
