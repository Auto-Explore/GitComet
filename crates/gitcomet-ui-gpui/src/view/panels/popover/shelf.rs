//! The shelf's dialogs and menus: Shelve (name, files, keep local changes),
//! an entry's files and patches with Unshelve, deleting an entry, the entry
//! menu and the Shelf section's menu.

use super::{
    ConfirmDialog, PopoverHost, PopoverKind, PopoverWidthSpec, cancel_button_labeled, checkbox_row,
    popover_ui_scale,
};
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::kit::{Scrollbar, ScrollbarAxis};
use crate::theme::AppTheme;
use crate::view::ShelfPopoverKind;
use crate::view::components;
use crate::view::panels::{ContextMenuAction, ContextMenuItem, ContextMenuModel, ShelfMenuAction};
use gitcomet_core::domain::{CommitId, FileStatusKind};
use gitcomet_core::shelf::{ShelfEntry, ShelfId, ShelfRequest};
use gitcomet_state::model::{Loadable, RepoId, RepoState};
use gitcomet_state::msg::Msg;
use gitcomet_state::shelf::ShelfMsg;
use gitcomet_ui_kit::focus_order;
use gpui::{
    AnyElement, ClickEvent, Entity, FocusHandle, InteractiveElement as _, IntoElement as _,
    ParentElement as _, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use std::collections::BTreeSet;
use std::path::PathBuf;

pub(super) const SHELVE_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(420.0, 520.0, 640.0);
pub(super) const ENTRY_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(480.0, 840.0, 1000.0);
const ENTRY_HEIGHT_PX: f32 = 560.0;
/// The most patch lines the entry panel draws.
const PATCH_LINE_LIMIT: usize = 4000;

/// The dialogs' fields; the entries themselves live in the store.
pub(super) struct State {
    pub(super) name: Option<Entity<components::TextInput>>,
    /// The changed files the dialog offered, with their status letter.
    files: Vec<(PathBuf, char)>,
    checked: BTreeSet<PathBuf>,
    file_focus: Vec<FocusHandle>,
    keep_local: bool,
    keep_local_focus: Option<FocusHandle>,
    /// `HEAD` when the dialog opened; the request is bound to it.
    head: Option<CommitId>,
    error: Option<String>,
    entry_checked: BTreeSet<PathBuf>,
    entry_focus: Vec<FocusHandle>,
    keep_entry: bool,
    keep_entry_focus: Option<FocusHandle>,
    files_scroll: ScrollHandle,
    patch_scroll: ScrollHandle,
}

impl State {
    pub(super) fn new() -> Self {
        Self {
            name: None,
            files: Vec::new(),
            checked: BTreeSet::new(),
            file_focus: Vec::new(),
            keep_local: false,
            keep_local_focus: None,
            head: None,
            error: None,
            entry_checked: BTreeSet::new(),
            entry_focus: Vec::new(),
            keep_entry: false,
            keep_entry_focus: None,
            files_scroll: ScrollHandle::new(),
            patch_scroll: ScrollHandle::new(),
        }
    }
}

fn repo(this: &PopoverHost, repo_id: RepoId) -> Option<&RepoState> {
    this.state.repos.iter().find(|repo| repo.id == repo_id)
}

fn entry(this: &PopoverHost, repo_id: RepoId, id: &ShelfId) -> Option<ShelfEntry> {
    repo(this, repo_id).and_then(|repo| repo.shelf.entry(id).cloned())
}

/// The changed files, staged and unstaged together, in status order.
pub(in crate::view) fn changed_files(repo: &RepoState) -> Vec<(PathBuf, char)> {
    let Loadable::Ready(status) = &repo.status else {
        return Vec::new();
    };
    let mut seen = BTreeSet::new();
    let mut files = Vec::new();
    for file in status.staged.iter().chain(status.unstaged.iter()) {
        if seen.insert(file.path.clone()) {
            let letter = match file.kind {
                FileStatusKind::Untracked => 'U',
                FileStatusKind::Modified => 'M',
                FileStatusKind::Added => 'A',
                FileStatusKind::Deleted => 'D',
                FileStatusKind::Renamed => 'R',
                FileStatusKind::Conflicted => '!',
            };
            files.push((file.path.clone(), letter));
        }
    }
    files
}

const NO_COMMIT: &str = "Make the first commit before shelving changes.";

/// Why `HEAD` gives no commit to shelve against: none yet, or still loading.
fn head_unavailable(repo: &RepoState) -> Option<&'static str> {
    if repo.head_commit_id().is_some() {
        return None;
    }
    let unborn = repo
        .head_branch
        .ready()
        .filter(|name| *name != "HEAD")
        .is_some_and(|name| repo.branches.ready().is_some() && repo.local_branch(name).is_none());
    Some(if unborn {
        NO_COMMIT
    } else {
        "Wait for the repository to finish loading."
    })
}

/// Why Shelve cannot run in `repo`, if it cannot.
pub(in crate::view) fn shelve_unavailable(repo: &RepoState) -> Option<&'static str> {
    if repo.is_bare() {
        Some("A bare repository has no working folder.")
    } else if let Some(reason) = head_unavailable(repo) {
        Some(reason)
    } else if repo
        .status
        .ready()
        .is_some_and(|status| status.staged.is_empty() && status.unstaged.is_empty())
    {
        Some("No changes to shelve.")
    } else {
        None
    }
}

/// Opening a dialog: Shelve takes the current changes and `HEAD`, an entry
/// starts with all its files checked.
pub(super) fn open(
    this: &mut PopoverHost,
    repo_id: RepoId,
    kind: &ShelfPopoverKind,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    match kind {
        ShelfPopoverKind::Shelve => {
            let Some(repo) = repo(this, repo_id) else {
                return;
            };
            let files = changed_files(repo);
            let head = repo.head_commit_id();
            let name = this
                .shelf
                .name
                .get_or_insert_with(|| components::TextInput::single_line("Name", cx))
                .clone();
            name.update(cx, |input, cx| input.set_text("", cx));
            let panel = &mut this.shelf;
            panel.checked = files.iter().map(|(path, _)| path.clone()).collect();
            panel.file_focus = files.iter().map(|_| focus_order::field(cx)).collect();
            panel.files = files;
            panel.keep_local = false;
            panel.keep_local_focus = Some(focus_order::field(cx));
            panel.head = head;
            panel.error = None;
            let focus = name.read_with(cx, |input, _| input.focus_handle());
            window.focus(&focus, cx);
        }
        ShelfPopoverKind::Entry { id } => {
            let files: Vec<PathBuf> = entry(this, repo_id, id)
                .map(|entry| entry.files.into_iter().map(|file| file.path).collect())
                .unwrap_or_default();
            let panel = &mut this.shelf;
            panel.entry_focus = files.iter().map(|_| focus_order::field(cx)).collect();
            panel.entry_checked = files.iter().cloned().collect();
            panel.keep_entry = false;
            panel.keep_entry_focus = Some(focus_order::field(cx));
            if let Some(first) = files.first() {
                this.store.dispatch(Msg::Shelf(ShelfMsg::Preview {
                    repo_id,
                    id: id.clone(),
                    path: first.clone(),
                }));
            }
        }
        ShelfPopoverKind::Menu { .. }
        | ShelfPopoverKind::SectionMenu
        | ShelfPopoverKind::DeleteConfirm { .. } => {}
    }
}

pub(super) fn width(kind: &ShelfPopoverKind) -> PopoverWidthSpec {
    match kind {
        ShelfPopoverKind::Menu { .. } | ShelfPopoverKind::SectionMenu => {
            super::DEFAULT_CONTEXT_MENU_WIDTH
        }
        ShelfPopoverKind::Shelve | ShelfPopoverKind::DeleteConfirm { .. } => SHELVE_WIDTH,
        ShelfPopoverKind::Entry { .. } => ENTRY_WIDTH,
    }
}

fn age(entry: &ShelfEntry) -> String {
    crate::view::date_time::format_relative_time(entry.time, std::time::SystemTime::now())
}

/// Branch and age, for menus and the entry panel.
pub(in crate::view) fn facts(entry: &ShelfEntry) -> String {
    let branch = match &entry.branch {
        Some(branch) => format!("from {branch}"),
        None => "from a detached HEAD".to_owned(),
    };
    let files = match entry.files.len() {
        1 => "1 file".to_owned(),
        n => format!("{n} files"),
    };
    format!("{branch} · {} · {files}", age(entry))
}

pub(super) fn menu_model(
    this: &PopoverHost,
    repo_id: RepoId,
    kind: &ShelfPopoverKind,
) -> Option<ContextMenuModel> {
    let open = |kind| {
        Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::shelf(repo_id, kind),
        })
    };
    match kind {
        ShelfPopoverKind::SectionMenu => {
            let reason = repo(this, repo_id).and_then(shelve_unavailable);
            Some(ContextMenuModel::new(vec![
                ContextMenuItem::Header("Shelf".into()),
                ContextMenuItem::Separator,
                ContextMenuItem::Entry {
                    label: "Shelve changes".into(),
                    icon: Some("icons/plus.svg".into()),
                    shortcut: Some("S".into()),
                    disabled_reason: reason.map(Into::into),
                    action: open(ShelfPopoverKind::Shelve),
                },
                ContextMenuItem::Separator,
                ContextMenuItem::Entry {
                    label: "Refresh shelf".into(),
                    icon: Some("icons/refresh.svg".into()),
                    shortcut: None,
                    disabled_reason: None,
                    action: Box::new(ContextMenuAction::Shelf(ShelfMenuAction::Refresh {
                        repo_id,
                    })),
                },
            ]))
        }
        ShelfPopoverKind::Menu { id } => {
            let entry = entry(this, repo_id, id)?;
            let unshelve = |keep| {
                Box::new(ContextMenuAction::Shelf(ShelfMenuAction::Unshelve {
                    repo_id,
                    id: id.clone(),
                    keep,
                }))
            };
            Some(ContextMenuModel::new(vec![
                ContextMenuItem::Header("Shelf entry".into()),
                ContextMenuItem::Label(
                    components::ContextMenuText::new(entry.name.clone()).max_lines(2),
                ),
                ContextMenuItem::Description(facts(&entry).into()),
                ContextMenuItem::Separator,
                ContextMenuItem::Entry {
                    label: "Show files".into(),
                    icon: Some("icons/file.svg".into()),
                    shortcut: Some("O".into()),
                    disabled_reason: None,
                    action: open(ShelfPopoverKind::Entry { id: id.clone() }),
                },
                ContextMenuItem::Entry {
                    label: "Unshelve".into(),
                    icon: Some("icons/arrow_up.svg".into()),
                    shortcut: Some("U".into()),
                    disabled_reason: None,
                    action: unshelve(false),
                },
                ContextMenuItem::Entry {
                    label: "Unshelve and keep entry".into(),
                    icon: Some("icons/refresh.svg".into()),
                    shortcut: Some("K".into()),
                    disabled_reason: None,
                    action: unshelve(true),
                },
                ContextMenuItem::Separator,
                ContextMenuItem::Entry {
                    label: "Delete".into(),
                    icon: Some("icons/trash.svg".into()),
                    shortcut: None,
                    disabled_reason: None,
                    action: open(ShelfPopoverKind::DeleteConfirm { id: id.clone() }),
                },
            ]))
        }
        ShelfPopoverKind::Shelve
        | ShelfPopoverKind::Entry { .. }
        | ShelfPopoverKind::DeleteConfirm { .. } => None,
    }
}

pub(super) fn panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    kind: ShelfPopoverKind,
    window: &Window,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    match kind {
        ShelfPopoverKind::Shelve => shelve_panel(this, repo_id, cx),
        ShelfPopoverKind::Entry { id } => entry_panel(this, repo_id, id, window, cx),
        ShelfPopoverKind::DeleteConfirm { id } => delete_panel(this, repo_id, id, cx),
        kind @ (ShelfPopoverKind::Menu { .. } | ShelfPopoverKind::SectionMenu) => {
            this.context_menu_view(PopoverKind::shelf(repo_id, kind), cx)
        }
    }
}

fn file_list(
    rows: Vec<AnyElement>,
    scroll: &ScrollHandle,
    id: &'static str,
    max_height: f32,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> AnyElement {
    let scale = popover_ui_scale(cx);
    div()
        .relative()
        .child(
            div()
                .id(id)
                .flex()
                .flex_col()
                .max_h(scale.px(max_height))
                .pr(Scrollbar::visible_gutter(scroll, ScrollbarAxis::Vertical))
                .track_scroll(scroll)
                .overflow_y_scroll()
                .children(rows),
        )
        .child(
            Scrollbar::new(
                SharedString::from(format!("{id}_scrollbar")),
                scroll.clone(),
            )
            .render(theme),
        )
        .into_any_element()
}

fn shelve_panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    // HEAD may finish loading after the dialog opened.
    if this.shelf.head.is_none() {
        this.shelf.head = repo(this, repo_id).and_then(RepoState::head_commit_id);
    }
    let panel = &this.shelf;
    let rows: Vec<AnyElement> = panel
        .files
        .iter()
        .zip(&panel.file_focus)
        .enumerate()
        .map(|(ix, ((path, letter), focus))| {
            let path = path.clone();
            checkbox_row(
                ("shelve_file", ix),
                format!("shelve_file_{ix}"),
                format!("{letter}  {}", path.display()),
                panel.checked.contains(&path),
                focus,
                theme,
                cx,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                    let checked = &mut this.shelf.checked;
                    if !checked.remove(&path) {
                        checked.insert(path.clone());
                    }
                    cx.notify();
                }),
            )
            .into_any_element()
        })
        .collect();
    let keep_focus = panel
        .keep_local_focus
        .clone()
        .unwrap_or_else(|| focus_order::field(cx));
    let keep = checkbox_row(
        "shelve_keep_local",
        "shelve_keep_local",
        "Keep local changes",
        panel.keep_local,
        &keep_focus,
        theme,
        cx,
    )
    .on_activate(
        false,
        controls::ControlActivation::Action,
        cx.listener(|this, _e: &ClickEvent, _w, cx| {
            this.shelf.keep_local = !this.shelf.keep_local;
            cx.notify();
        }),
    );
    let all_checked = !panel.files.is_empty() && panel.checked.len() == panel.files.len();
    let toggle_all = components::Button::new(
        "shelve_toggle_all",
        if all_checked {
            "Select none"
        } else {
            "Select all"
        },
    )
    .on_click(theme, cx, move |this, _, _, cx| {
        let panel = &mut this.shelf;
        panel.checked = if all_checked {
            BTreeSet::new()
        } else {
            panel.files.iter().map(|(path, _)| path.clone()).collect()
        };
        cx.notify();
    });
    let mut dialog = ConfirmDialog::new("Shelve changes", SHELVE_WIDTH)
        .section(
            div()
                .px_2()
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .child(
                    "Saves the checked files as patches on the shelf, apart from the stash. \
                     Untracked files are included.",
                ),
        )
        .section(div().px_2().children(panel.name.clone()))
        .section(
            div()
                .px_2()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child(format!(
                            "{} of {} files",
                            panel.checked.len(),
                            panel.files.len()
                        )),
                )
                .child(toggle_all),
        )
        .section(file_list(
            rows,
            &panel.files_scroll,
            "shelve_files",
            260.0,
            theme,
            cx,
        ))
        .section(keep);
    if let Some(error) = &panel.error {
        dialog = dialog.section(
            div()
                .px_2()
                .debug_selector(|| "shelve_error".into())
                .text_color(theme.colors.status.danger.foreground)
                .child(error.clone()),
        );
    }
    let cancel = cancel_button_labeled("shelve_cancel", "shelve_cancel_hint", "Cancel", theme)
        .on_click(theme, cx, |this, _, window, cx| {
            this.close_popover_and_restore_focus(window, cx);
        });
    let reason = if panel.checked.is_empty() {
        Some("Check at least one file.")
    } else if panel.head.is_none() {
        Some(
            repo(this, repo_id)
                .and_then(head_unavailable)
                .unwrap_or(NO_COMMIT),
        )
    } else {
        None
    };
    let confirm = components::Button::new("shelve_confirm", "Shelve")
        .style(components::ButtonStyle::Filled)
        .disabled_reason(reason)
        .on_click(theme, cx, move |this, _, window, cx| {
            submit_shelve(this, repo_id, window, cx);
        });
    dialog
        .render(theme, cancel, confirm, cx)
        .debug_selector(|| "shelve_dialog".to_string())
}

pub(super) fn submit_shelve(
    this: &mut PopoverHost,
    repo_id: RepoId,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let panel = &this.shelf;
    let name = panel
        .name
        .as_ref()
        .map(|input| input.read(cx).text().trim().to_owned())
        .unwrap_or_default();
    let Some(expected_head) = panel.head.clone() else {
        return;
    };
    let request = ShelfRequest {
        name,
        // In the order the dialog listed them.
        paths: panel
            .files
            .iter()
            .filter(|(path, _)| panel.checked.contains(path))
            .map(|(path, _)| path.clone())
            .collect(),
        keep_local: panel.keep_local,
        expected_head,
    };
    if let Err(error) = request.validate() {
        this.shelf.error = Some(error.to_string());
        cx.notify();
        return;
    }
    this.store
        .dispatch(Msg::Shelf(ShelfMsg::Shelve { repo_id, request }));
    this.close_popover_and_restore_focus(window, cx);
}

fn patch_line(line: &str, theme: AppTheme) -> AnyElement {
    let color = if line.starts_with('+') && !line.starts_with("+++") {
        theme.colors.diff.added.foreground
    } else if line.starts_with('-') && !line.starts_with("---") {
        theme.colors.diff.removed.foreground
    } else if line.starts_with("@@") {
        theme.colors.foreground.secondary
    } else {
        theme.colors.foreground.primary
    };
    div()
        .whitespace_nowrap()
        .text_color(color)
        .child(SharedString::from(line.to_string()))
        .into_any_element()
}

fn patch_view(this: &PopoverHost, repo_id: RepoId, id: &ShelfId, theme: AppTheme) -> AnyElement {
    let preview = repo(this, repo_id)
        .and_then(|repo| repo.shelf.preview.as_ref())
        .filter(|preview| preview.id == *id);
    let body: AnyElement = match preview.map(|preview| &preview.patch) {
        None => div()
            .text_color(theme.colors.foreground.secondary)
            .child("Select a file to see its patch.")
            .into_any_element(),
        Some(Loadable::Ready(text)) => {
            let mut lines: Vec<AnyElement> = text
                .lines()
                .take(PATCH_LINE_LIMIT)
                .map(|line| patch_line(line, theme))
                .collect();
            if text.lines().nth(PATCH_LINE_LIMIT).is_some() {
                lines.push(
                    div()
                        .text_color(theme.colors.foreground.secondary)
                        .child(format!(
                            "Only the first {PATCH_LINE_LIMIT} lines are shown."
                        ))
                        .into_any_element(),
                );
            }
            div()
                .debug_selector(|| "shelf_entry_patch".into())
                .font_family(crate::view::UI_MONOSPACE_FONT_FAMILY)
                .text_size(theme.ui_text(12.0))
                .children(lines)
                .into_any_element()
        }
        Some(Loadable::Error(error)) => div()
            .text_color(theme.colors.status.danger.foreground)
            .child(error.clone())
            .into_any_element(),
        Some(Loadable::Loading | Loadable::NotLoaded) => div()
            .text_color(theme.colors.foreground.secondary)
            .child("Loading…")
            .into_any_element(),
    };
    let scroll = this.shelf.patch_scroll.clone();
    div()
        .relative()
        .size_full()
        .child(
            div()
                .id("shelf_entry_patch_scroll")
                .size_full()
                .p_2()
                .track_scroll(&scroll)
                .overflow_scroll()
                .child(body),
        )
        .child(Scrollbar::new("shelf_entry_patch_scrollbar", scroll).render(theme))
        .into_any_element()
}

fn missing_entry_panel(theme: AppTheme, cx: &mut gpui::Context<PopoverHost>) -> gpui::Div {
    let close = cancel_button_labeled(
        "shelf_entry_close",
        "shelf_entry_close_hint",
        "Close",
        theme,
    )
    .on_click(theme, cx, |this, _, window, cx| {
        this.close_popover_and_restore_focus(window, cx);
    });
    let confirm = components::Button::new("shelf_entry_unshelve", "Unshelve")
        .style(components::ButtonStyle::Filled)
        .disabled_reason(Some("The entry is no longer on the shelf."))
        .render(theme, popover_ui_scale(cx));
    ConfirmDialog::new("Shelf entry", ENTRY_WIDTH)
        .section(div().px_2().child("This entry is no longer on the shelf."))
        .render(theme, close, confirm, cx)
}

/// An entry's files: a checkbox to include each in Unshelve, and its name,
/// which shows its patch.
fn entry_file_rows(
    this: &PopoverHost,
    repo_id: RepoId,
    id: &ShelfId,
    entry: &ShelfEntry,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> Vec<AnyElement> {
    let previewed = repo(this, repo_id)
        .and_then(|repo| repo.shelf.preview.as_ref())
        .filter(|preview| preview.id == *id)
        .map(|preview| preview.path.clone());
    let panel = &this.shelf;
    entry
        .files
        .iter()
        .zip(&panel.entry_focus)
        .enumerate()
        .map(|(ix, (file, focus))| {
            let path = file.path.clone();
            let label = match &file.old_path {
                Some(old) => format!(
                    "{}  {} ← {}",
                    file.status.letter(),
                    path.display(),
                    old.display()
                ),
                None => format!("{}  {}", file.status.letter(), path.display()),
            };
            let shown = previewed.as_ref() == Some(&path);
            let check_path = path.clone();
            let show_id = id.clone();
            let check = checkbox_row(
                ("shelf_entry_check", ix),
                format!("shelf_entry_check_{ix}"),
                "",
                panel.entry_checked.contains(&path),
                focus,
                theme,
                cx,
            )
            .flex_none()
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                    let checked = &mut this.shelf.entry_checked;
                    if !checked.remove(&check_path) {
                        checked.insert(check_path.clone());
                    }
                    cx.notify();
                }),
            );
            let show = div()
                .id(("shelf_entry_show", ix))
                .debug_selector(move || format!("shelf_entry_show_{ix}"))
                .flex_1()
                .min_w(px(0.0))
                .px_1()
                .truncate()
                .control_interaction(
                    controls::InteractionStyle::new(theme),
                    controls::InteractionState::default()
                        .selected(shown, theme.colors.interaction.selected_background),
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                        this.store.dispatch(Msg::Shelf(ShelfMsg::Preview {
                            repo_id,
                            id: show_id.clone(),
                            path: path.clone(),
                        }));
                        cx.notify();
                    }),
                )
                .child(label);
            div()
                .id(("shelf_entry_file", ix))
                .flex()
                .items_center()
                .gap_1()
                .child(check)
                .child(show)
                .into_any_element()
        })
        .collect()
}

/// Keep entry and Delete, under the files.
fn entry_footer(
    this: &PopoverHost,
    repo_id: RepoId,
    id: &ShelfId,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let panel = &this.shelf;
    let keep_focus = panel
        .keep_entry_focus
        .clone()
        .unwrap_or_else(|| focus_order::field(cx));
    let keep = checkbox_row(
        "shelf_entry_keep",
        "shelf_entry_keep",
        "Keep entry on the shelf",
        panel.keep_entry,
        &keep_focus,
        theme,
        cx,
    )
    .on_activate(
        false,
        controls::ControlActivation::Action,
        cx.listener(|this, _e: &ClickEvent, _w, cx| {
            this.shelf.keep_entry = !this.shelf.keep_entry;
            cx.notify();
        }),
    );
    let id = id.clone();
    let delete = components::Button::new("shelf_entry_delete", "Delete…")
        .style(components::ButtonStyle::Danger)
        .on_click(theme, cx, move |this, _, window, cx| {
            this.open_popover_centered(
                PopoverKind::shelf(repo_id, ShelfPopoverKind::DeleteConfirm { id: id.clone() }),
                window,
                cx,
            );
        });
    div()
        .px_2()
        .flex()
        .items_center()
        .justify_between()
        .child(keep)
        .child(delete)
}

fn entry_panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    id: ShelfId,
    window: &Window,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let scale = popover_ui_scale(cx);
    let Some(entry) = entry(this, repo_id, &id) else {
        return missing_entry_panel(theme, cx);
    };
    let rows = entry_file_rows(this, repo_id, &id, &entry, theme, cx);
    let window_size = crate::kit::window_chrome::window_surface_bounds(window).size;
    let height = scale
        .px(ENTRY_HEIGHT_PX)
        .min(window_size.height - scale.px(104.0))
        .max(scale.px(300.0));
    let body = div()
        .flex_1()
        .min_h(px(0.0))
        .flex()
        .child(
            div()
                .w(scale.px(300.0))
                .flex_none()
                .border_r_1()
                .border_color(theme.colors.stroke.default)
                .child(file_list(
                    rows,
                    &this.shelf.files_scroll.clone(),
                    "shelf_entry_files",
                    ENTRY_HEIGHT_PX,
                    theme,
                    cx,
                )),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .child(patch_view(this, repo_id, &id, theme)),
        );
    let checked: Vec<PathBuf> = entry
        .files
        .iter()
        .filter(|file| this.shelf.entry_checked.contains(&file.path))
        .map(|file| file.path.clone())
        .collect();
    let partial = checked.len() < entry.files.len();
    let dialog = ConfirmDialog::new("Shelf entry", ENTRY_WIDTH)
        .section(
            div()
                .px_2()
                .flex()
                .flex_col()
                .child(div().child(entry.name.clone()))
                .child(
                    div()
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child(facts(&entry)),
                ),
        )
        .divider(theme)
        .section(body)
        .section(entry_footer(this, repo_id, &id, theme, cx));
    let close = cancel_button_labeled(
        "shelf_entry_close",
        "shelf_entry_close_hint",
        "Close",
        theme,
    )
    .on_click(theme, cx, |this, _, window, cx| {
        this.close_popover_and_restore_focus(window, cx);
    });
    let label = if partial {
        "Unshelve selected files"
    } else {
        "Unshelve"
    };
    let confirm = components::Button::new("shelf_entry_unshelve", label)
        .style(components::ButtonStyle::Filled)
        .disabled_reason(checked.is_empty().then_some("Check at least one file."))
        .on_click(theme, cx, move |this, _, window, cx| {
            let keep = this.shelf.keep_entry;
            this.store.dispatch(Msg::Shelf(ShelfMsg::Unshelve {
                repo_id,
                id: id.clone(),
                paths: partial.then(|| checked.clone()),
                keep,
            }));
            this.store
                .dispatch(Msg::Shelf(ShelfMsg::ClosePreview { repo_id }));
            this.close_popover_and_restore_focus(window, cx);
        });
    dialog
        .render(theme, close, confirm, cx)
        .debug_selector(|| "shelf_entry_dialog".to_string())
        .h(height)
}

fn delete_panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    id: ShelfId,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let entry = entry(this, repo_id, &id);
    let message = match &entry {
        Some(entry) => format!(
            "Delete “{}” ({}) from the shelf? Its changes are gone for good.",
            entry.name,
            facts(entry)
        ),
        None => "This entry is no longer on the shelf.".to_owned(),
    };
    let cancel = cancel_button_labeled(
        "shelf_delete_cancel",
        "shelf_delete_cancel_hint",
        "Cancel",
        theme,
    )
    .on_click(theme, cx, |this, _, window, cx| {
        this.close_popover_and_restore_focus(window, cx);
    });
    let confirm = components::Button::new("shelf_delete_confirm", "Delete")
        .style(components::ButtonStyle::Danger)
        .disabled_reason(
            entry
                .is_none()
                .then_some("The entry is no longer on the shelf."),
        )
        .on_click(theme, cx, move |this, _, window, cx| {
            this.store.dispatch(Msg::Shelf(ShelfMsg::Delete {
                repo_id,
                id: id.clone(),
            }));
            this.close_popover_and_restore_focus(window, cx);
        });
    ConfirmDialog::new("Delete shelf entry", SHELVE_WIDTH)
        .section(div().px_2().child(message))
        .render(theme, cancel, confirm, cx)
        .debug_selector(|| "shelf_delete_dialog".to_string())
}
