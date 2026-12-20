//! Linked worktrees against the main worktree: the update dialog, the lock
//! prompt, and their worktree-menu entries.

use super::{
    ConfirmDialog, PopoverHost, PopoverKind, PopoverWidthSpec, cancel_button_labeled, checkbox_row,
};
use crate::kit::interaction as controls;
use crate::theme::AppTheme;
use crate::view::WorktreePopoverKind;
use crate::view::components;
use crate::view::components::ControlInteractionExt as _;
use crate::view::panels::{ContextMenuAction, ContextMenuItem, WorktreeMenuAction};
use gitcomet_core::domain::Worktree;
use gitcomet_core::worktree_update::{
    WorktreeUpdate, WorktreeUpdatePreview, WorktreeUpdateStrategy,
};
use gitcomet_state::model::{Loadable, RepoId, RepoState};
use gitcomet_state::msg::Msg;
use gitcomet_state::worktree_ops::WorktreeOpsMsg;
use gitcomet_ui_kit::focus_order;
use gpui::{
    ClickEvent, Entity, FocusHandle, InteractiveElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) const UPDATE_WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(420.0, 520.0, 640.0);
/// The most incoming commits the dialog lists.
const INCOMING_SHOWN: usize = 8;
pub(super) const UNLOCK_FIRST: &str = "The worktree is locked. Unlock it first.";

/// The dialogs' fields; the preview itself lives in the store.
pub(super) struct State {
    pub(super) reason: Option<Entity<components::TextInput>>,
    /// `None` until the preview loads, then the recommended strategy.
    pub(super) strategy: Option<WorktreeUpdateStrategy>,
    pub(super) autostash: bool,
    autostash_focus: Option<FocusHandle>,
}

impl State {
    pub(super) fn new() -> Self {
        Self {
            reason: None,
            strategy: None,
            autostash: true,
            autostash_focus: None,
        }
    }
}

fn repo(this: &PopoverHost, repo_id: RepoId) -> Option<&RepoState> {
    this.state.repos.iter().find(|repo| repo.id == repo_id)
}

/// The listed worktree at `path`, and whether it is the main worktree.
pub(in crate::view) fn listed<'a>(
    repo: &'a RepoState,
    path: &Path,
) -> Option<(&'a Worktree, bool)> {
    let Loadable::Ready(worktrees) = &repo.worktrees else {
        return None;
    };
    worktrees
        .iter()
        .enumerate()
        .find(|(_, worktree)| worktree.path == path)
        .map(|(ix, worktree)| (worktree, ix == 0))
}

/// Why the worktree at `path` is not a linked worktree of `repo`.
pub(in crate::view) fn linked_unavailable(repo: &RepoState, path: &Path) -> Option<&'static str> {
    if !matches!(repo.worktrees, Loadable::Ready(_)) {
        return Some("Wait for the worktrees to load.");
    }
    match listed(repo, path) {
        None => Some("This worktree is not listed. Refresh the worktrees."),
        Some((_, true)) => Some("This is the main worktree."),
        Some((worktree, false)) if worktree.missing => Some("The worktree folder is missing."),
        Some(_) => None,
    }
}

/// Why a linked worktree cannot be updated from or compared with the main
/// worktree, if it cannot.
pub(in crate::view) fn update_unavailable(repo: &RepoState, path: &Path) -> Option<&'static str> {
    if let Some(reason) = linked_unavailable(repo, path) {
        return Some(reason);
    }
    let Loadable::Ready(worktrees) = &repo.worktrees else {
        return None;
    };
    let main = worktrees.first()?;
    if main.bare {
        Some("A bare repository has no main worktree to update from.")
    } else if main.branch.is_none() {
        Some("The main worktree has no branch checked out.")
    } else if listed(repo, path).is_some_and(|(worktree, _)| worktree.head.is_none()) {
        Some("This worktree has no commits yet.")
    } else {
        None
    }
}

/// The worktree menu's entries for comparing, updating and locking.
pub(super) fn menu_entries(
    this: &PopoverHost,
    repo_id: RepoId,
    path: &Path,
) -> Vec<ContextMenuItem> {
    let Some(repo) = repo(this, repo_id) else {
        return Vec::new();
    };
    let Some((worktree, false)) = listed(repo, path) else {
        return Vec::new();
    };
    let open = |kind| {
        Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::worktree(repo_id, kind),
        })
    };
    let reason = update_unavailable(repo, path);
    let mut items = vec![
        ContextMenuItem::Separator,
        ContextMenuItem::Entry {
            label: "Update from main worktree".into(),
            icon: Some("icons/arrow_down.svg".into()),
            shortcut: None,
            disabled_reason: reason.map(Into::into),
            action: open(WorktreePopoverKind::Update {
                path: path.to_path_buf(),
            }),
        },
        ContextMenuItem::Entry {
            label: "Compare with main worktree".into(),
            icon: Some("icons/git_compare.svg".into()),
            shortcut: None,
            disabled_reason: reason.map(Into::into),
            action: Box::new(ContextMenuAction::WorktreeOps(
                WorktreeMenuAction::CompareWithMain {
                    repo_id,
                    path: path.to_path_buf(),
                },
            )),
        },
    ];
    items.push(match &worktree.locked {
        Some(_) => ContextMenuItem::Entry {
            label: "Unlock worktree".into(),
            icon: Some("icons/lock_open.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::WorktreeOps(WorktreeMenuAction::Unlock {
                repo_id,
                path: path.to_path_buf(),
            })),
        },
        None => ContextMenuItem::Entry {
            label: "Lock worktree".into(),
            icon: Some("icons/lock.svg".into()),
            shortcut: None,
            disabled_reason: linked_unavailable(repo, path).map(Into::into),
            action: open(WorktreePopoverKind::Lock {
                path: path.to_path_buf(),
            }),
        },
    });
    items
}

/// Whether the worktree at `path` is locked, for disabling Remove.
pub(super) fn locked(this: &PopoverHost, repo_id: RepoId, path: &Path) -> bool {
    repo(this, repo_id)
        .and_then(|repo| listed(repo, path))
        .is_some_and(|(worktree, _)| worktree.locked.is_some())
}

/// Opening a dialog: Update loads a fresh preview, Lock starts with an empty
/// reason and takes focus. Other dialogs are left alone.
pub(super) fn open(
    this: &mut PopoverHost,
    kind: &PopoverKind,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let PopoverKind::Repo {
        repo_id,
        kind: crate::view::RepoPopoverKind::Worktree(kind),
    } = kind
    else {
        return;
    };
    match kind {
        WorktreePopoverKind::Update { path } => {
            this.worktree_ops.strategy = None;
            this.worktree_ops.autostash = true;
            this.worktree_ops.autostash_focus = Some(focus_order::field(cx));
            this.store
                .dispatch(Msg::WorktreeOps(WorktreeOpsMsg::Preview {
                    repo_id: *repo_id,
                    path: path.clone(),
                }));
        }
        WorktreePopoverKind::Lock { .. } => {
            let input = this
                .worktree_ops
                .reason
                .get_or_insert_with(|| components::TextInput::single_line("Reason (optional)", cx))
                .clone();
            input.update(cx, |input, cx| input.set_text("", cx));
            let focus = input.read_with(cx, |input, _| input.focus_handle());
            window.focus(&focus, cx);
        }
        _ => {}
    }
}

/// Closes the update dialog's preview in the store.
pub(super) fn close(this: &PopoverHost, kind: Option<&PopoverKind>) {
    if let Some(PopoverKind::Repo {
        repo_id,
        kind: crate::view::RepoPopoverKind::Worktree(WorktreePopoverKind::Update { .. }),
    }) = kind
    {
        this.store
            .dispatch(Msg::WorktreeOps(WorktreeOpsMsg::ClosePreview {
                repo_id: *repo_id,
            }));
    }
}

fn preview(
    this: &PopoverHost,
    repo_id: RepoId,
    path: &Path,
) -> Loadable<Arc<WorktreeUpdatePreview>> {
    repo(this, repo_id)
        .and_then(|repo| repo.worktree_ops.preview.as_ref())
        .filter(|preview| preview.path == path)
        .map(|preview| preview.preview.clone())
        .unwrap_or(Loadable::Loading)
}

/// The first incoming commits, short id and subject, and how many more.
fn incoming_lines(preview: &WorktreeUpdatePreview) -> Vec<SharedString> {
    let mut lines: Vec<SharedString> = preview
        .incoming
        .iter()
        .take(INCOMING_SHOWN)
        .map(|commit| {
            let id = commit.id.as_ref();
            format!("{}  {}", id.get(..8).unwrap_or(id), commit.summary).into()
        })
        .collect();
    if preview.behind > lines.len() {
        lines.push(format!("…and {} more", preview.behind - lines.len()).into());
    }
    lines
}

fn commits(n: usize) -> String {
    match n {
        1 => "1 commit".into(),
        n => format!("{n} commits"),
    }
}

pub(super) fn update_panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    path: PathBuf,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let display = crate::view::path_display::home_relative_display(&path).to_string();
    let dialog =
        ConfirmDialog::new("Update from main worktree", UPDATE_WIDTH).mono_value(theme, display);
    let cancel = cancel_button_labeled(
        "worktree_update_cancel",
        "worktree_update_cancel_hint",
        "Close",
        theme,
    )
    .on_click(theme, cx, |this, _, window, cx| {
        this.close_popover_and_restore_focus(window, cx);
    });
    let (note, reason) = match preview(this, repo_id, &path) {
        Loadable::Ready(preview) => {
            return ready_panel(this, repo_id, dialog, cancel, &preview, cx);
        }
        Loadable::Error(error) => (error, "The worktree could not be compared."),
        Loadable::Loading | Loadable::NotLoaded => (
            "Comparing with the main worktree…".to_owned(),
            "Comparing with the main worktree.",
        ),
    };
    let confirm = components::Button::new("worktree_update_go", "Update")
        .style(components::ButtonStyle::Filled)
        .disabled_reason(Some(reason))
        .on_click(theme, cx, |_, _, _, _| {});
    dialog
        .note(theme, note)
        .render(theme, cancel, confirm, cx)
        .debug_selector(|| "worktree_update_dialog".to_string())
}

/// The dialog once the preview has loaded.
fn ready_panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    mut dialog: ConfirmDialog,
    cancel: gpui::Stateful<gpui::Div>,
    preview: &WorktreeUpdatePreview,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let strategy = *this
        .worktree_ops
        .strategy
        .get_or_insert_with(|| preview.recommended());
    dialog = dialog.text(
        theme,
        format!(
            "{} has {} that {} lacks, and {} of its own.",
            preview.base_branch,
            commits(preview.behind),
            preview.label(),
            commits(preview.ahead),
        ),
    );
    if !preview.incoming.is_empty() {
        dialog = dialog
            .divider(theme)
            .file_list(theme, &incoming_lines(preview));
    }
    if let Some(blocker) = &preview.blocker {
        dialog = dialog.note(theme, blocker.clone());
    }
    let strategies =
        div()
            .px_2()
            .py_1()
            .flex()
            .gap_1()
            .children(WorktreeUpdateStrategy::ALL.into_iter().map(|choice| {
                let refusal = preview
                    .refusal(choice)
                    .filter(|_| preview.blocker.is_none() && preview.behind > 0);
                components::Button::new(
                    SharedString::from(format!("worktree_update_strategy_{choice:?}")),
                    choice.label(),
                )
                .style(if choice == strategy {
                    components::ButtonStyle::Filled
                } else {
                    components::ButtonStyle::Outlined
                })
                .disabled_reason(refusal.map(str::to_owned))
                .on_click(theme, cx, move |this, _, _, cx| {
                    this.worktree_ops.strategy = Some(choice);
                    cx.notify();
                })
            }));
    dialog = dialog.divider(theme).section(strategies);
    if strategy == WorktreeUpdateStrategy::Rebase && preview.has_upstream {
        dialog = dialog.note(
            theme,
            "This branch has an upstream. Rebasing rewrites commits that may already be pushed.",
        );
    }
    if preview.dirty_files > 0 {
        let focus = this
            .worktree_ops
            .autostash_focus
            .clone()
            .unwrap_or_else(|| focus_order::field(cx));
        dialog = dialog.section(
            div().px_1().child(
                checkbox_row(
                    "worktree_update_autostash",
                    "worktree_update_autostash",
                    format!(
                        "Stash {} first",
                        match preview.dirty_files {
                            1 => "1 uncommitted file".to_owned(),
                            n => format!("{n} uncommitted files"),
                        }
                    ),
                    this.worktree_ops.autostash,
                    &focus,
                    theme,
                    cx,
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(|this, _e: &ClickEvent, _w, cx| {
                        this.worktree_ops.autostash = !this.worktree_ops.autostash;
                        cx.notify();
                    }),
                ),
            ),
        );
    }
    dialog = dialog.note(
        theme,
        "Runs in the linked worktree only; the main worktree is not touched.",
    );
    let reason = preview.refusal(strategy).map(str::to_owned);
    let update = WorktreeUpdate {
        path: preview.path.clone(),
        expected_head: preview.head.clone(),
        base: preview.base.clone(),
        strategy,
        autostash: false,
    };
    let confirm = components::Button::new("worktree_update_go", "Update")
        .style(components::ButtonStyle::Filled)
        .disabled_reason(reason)
        .on_click(theme, cx, move |this, _, window, cx| {
            let mut update = update.clone();
            update.autostash = this.worktree_ops.autostash;
            this.store
                .dispatch(Msg::WorktreeOps(WorktreeOpsMsg::Update { repo_id, update }));
            this.close_popover_and_restore_focus(window, cx);
        });
    dialog
        .render(theme, cancel, confirm, cx)
        .debug_selector(|| "worktree_update_dialog".to_string())
}

pub(super) fn lock_panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    path: PathBuf,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let display = crate::view::path_display::home_relative_display(&path).to_string();
    let dialog = ConfirmDialog::new("Lock worktree", UPDATE_WIDTH)
        .mono_value(theme, display)
        .note(
            theme,
            "Git keeps a locked worktree's records when its folder is missing, for a worktree on removable or network storage, and refuses to remove or move it.",
        )
        .section(div().px_2().children(this.worktree_ops.reason.clone()));
    let cancel = cancel_button_labeled(
        "worktree_lock_cancel",
        "worktree_lock_cancel_hint",
        "Cancel",
        theme,
    )
    .on_click(theme, cx, |this, _, window, cx| {
        this.close_popover_and_restore_focus(window, cx);
    });
    let confirm = components::Button::new("worktree_lock_go", "Lock")
        .style(components::ButtonStyle::Filled)
        .on_click(theme, cx, move |this, _, window, cx| {
            submit_lock(this, repo_id, path.clone(), window, cx);
        });
    dialog
        .render(theme, cancel, confirm, cx)
        .debug_selector(|| "worktree_lock_dialog".to_string())
}

pub(super) fn submit_lock(
    this: &mut PopoverHost,
    repo_id: RepoId,
    path: PathBuf,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let reason = this
        .worktree_ops
        .reason
        .as_ref()
        .map(|input| input.read(cx).text().trim().to_owned())
        .filter(|reason| !reason.is_empty());
    this.store.dispatch(Msg::WorktreeOps(WorktreeOpsMsg::Lock {
        repo_id,
        path,
        reason,
    }));
    this.close_popover_and_restore_focus(window, cx);
}

/// Runs a worktree menu action.
pub(super) fn activate(this: &mut PopoverHost, action: WorktreeMenuAction) {
    match action {
        WorktreeMenuAction::Unlock { repo_id, path } => {
            this.store
                .dispatch(Msg::WorktreeOps(WorktreeOpsMsg::Unlock { repo_id, path }));
        }
        WorktreeMenuAction::CompareWithMain { repo_id, path } => {
            let Some(repo) = repo(this, repo_id) else {
                return;
            };
            let Loadable::Ready(worktrees) = &repo.worktrees else {
                return;
            };
            let (Some(main), Some((linked, _))) = (worktrees.first(), listed(repo, &path)) else {
                return;
            };
            let (Some(from), Some(to)) = (main.head.clone(), linked.head.clone()) else {
                return;
            };
            let label = |worktree: &Worktree| {
                worktree.branch.clone().unwrap_or_else(|| {
                    worktree
                        .head
                        .as_ref()
                        .map(|id| id.as_ref().chars().take(8).collect())
                        .unwrap_or_default()
                })
            };
            this.store.dispatch(Msg::CompareWithOptions {
                repo_id,
                from,
                to: Some(to),
                options: gitcomet_core::services::ComparisonOptions::merge_base(),
                from_label: label(main),
                to_label: label(linked),
            });
        }
    }
}
