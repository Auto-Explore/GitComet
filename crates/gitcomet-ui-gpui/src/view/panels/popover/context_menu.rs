#![expect(
    clippy::disallowed_methods,
    reason = "reveals a path, or its parent when the path is gone"
)]
use super::*;
use crate::view::file_paths::{path_text_for_copy, resolve_checkout_file_path};
use gitcomet_core::domain::Upstream;

mod activate;
mod annex;
mod branch;
mod branch_group;
mod branch_section;
mod browse_history;
mod change_tracking_settings;
mod commit;
mod commit_copy;
mod commit_file;
pub(super) mod commit_file_sort;
mod commit_messages;
mod commit_selection;
mod commit_sha_link;
mod conflict_resolver_chunk;
mod conflict_resolver_input_row;
mod conflict_resolver_output;
pub(super) mod diff_actions;
mod diff_editor;
mod diff_hunk;
mod diff_placement;
mod explorer_operations;
mod explorer_settings;
mod export;
mod file_browser_file;
mod file_browser_folder;
pub(super) mod file_history_commit;
mod file_list_folder;
pub(super) mod file_list_layout;
mod focus;
mod git_flow;
mod history_branch_filter;
mod history_refs;
mod large_file;
mod local_file_link;
mod mergetool_settings;
mod navigation;
mod previous_commit_messages;
pub(super) mod pull;
mod push;
mod ref_menu;
mod reflog_entry;
mod remote;
mod remote_web_picker;
mod repo_picker_row;
mod repo_tab;
mod stash;
mod stash_section;
mod status_file;
mod submodule;
mod submodule_inner_diff;
mod submodule_section;
mod tag;
mod tag_section;
mod terminal;
mod text_format_menu;
mod ui_scale_picker;
mod web_link;
mod worktree;
mod worktree_file;
mod worktree_section;

fn branch_op_entry(
    repo_id: RepoId,
    label: &'static str,
    icon: &'static str,
    offer: crate::view::branch_ops::Offer<gitcomet_state::msg::BranchOp>,
) -> ContextMenuItem {
    ContextMenuItem::Entry {
        label: label.into(),
        icon: Some(icon.into()),
        shortcut: None,
        disabled_reason: offer.as_ref().err().cloned(),
        action: Box::new(ContextMenuAction::BranchOp {
            repo_id,
            op: offer.ok(),
        }),
    }
}

fn external_diff_entry(
    repo_id: RepoId,
    target: DiffTarget,
    kind: gitcomet_core::domain::FileStatusKind,
) -> ContextMenuItem {
    ContextMenuItem::Entry {
        label: "View diff in external tool".into(),
        icon: Some("icons/open_external.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::LaunchDifftool {
            repo_id,
            target,
            kind,
        }),
    }
}

fn file_history_entry(repo_id: RepoId, path: &std::path::Path) -> ContextMenuItem {
    ContextMenuItem::Entry {
        label: "File history".into(),
        icon: Some("icons/history.svg".into()),
        // Ctrl on macOS too: Cmd+H hides the app.
        shortcut: Some("Ctrl+H".into()),
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenFileHistory {
            repo_id,
            subject: gitcomet_core::domain::HistorySubject::File(path.to_path_buf()),
        }),
    }
}

/// `from` is the commit the folder is browsed at, or `None` for `HEAD`.
fn folder_history_entry(
    repo_id: RepoId,
    folder: &std::path::Path,
    from: Option<CommitId>,
) -> ContextMenuItem {
    ContextMenuItem::Entry {
        label: "Folder history".into(),
        icon: Some("icons/history.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenFileHistory {
            repo_id,
            subject: gitcomet_core::domain::HistorySubject::Folder {
                path: folder.to_path_buf(),
                from,
            },
        }),
    }
}

/// The menu entry that compares a commit against the mark named `label`.
pub(in crate::view) fn compare_with_mark_label(label: &str) -> SharedString {
    format!("Compare with {label}").into()
}

fn comparison_submenu(
    repo_id: RepoId,
    repo: Option<&RepoState>,
    commit_id: &CommitId,
    label: &str,
    icon: &'static str,
) -> ContextMenuItem {
    let mut items = vec![
        ContextMenuItem::Entry {
            label: format!("Mark {label} for comparison").into(),
            icon: Some(icon.into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::MarkForComparison {
                repo_id,
                commit_id: commit_id.clone(),
                label: label.to_owned(),
            }),
        },
        ContextMenuItem::Entry {
            label: "Compare with working tree".into(),
            icon: Some("icons/open_external.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::CompareWithWorkingTree {
                repo_id,
                commit_id: commit_id.clone(),
                label: label.to_owned(),
            }),
        },
    ];
    let mark = repo.and_then(|repo| repo.navigation.comparison_mark.as_ref());
    items.extend(marked_comparison_entries(
        repo_id,
        commit_id,
        label,
        mark.map(|mark| (&mark.commit_id, mark.label.as_str())),
    ));
    ContextMenuItem::submenu(
        "Compare",
        "icons/git_compare.svg",
        ContextMenuModel::new(items),
    )
}

/// Comparing `commit_id` (named `label`) against the comparison mark: compare
/// and merge-base compare when the mark is another commit, and clearing the
/// mark wherever one is set, the marked commit's own row included.
fn marked_comparison_entries(
    repo_id: RepoId,
    commit_id: &CommitId,
    label: &str,
    mark: Option<(&CommitId, &str)>,
) -> Vec<ContextMenuItem> {
    let Some((mark_commit, mark_label)) = mark else {
        return Vec::new();
    };
    let mut items = Vec::new();
    if mark_commit != commit_id {
        items.push(ContextMenuItem::Entry {
            label: compare_with_mark_label(mark_label),
            icon: Some("icons/open_external.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::CompareWithMarked {
                repo_id,
                commit_id: commit_id.clone(),
                label: label.to_string(),
            }),
        });
        items.push(ContextMenuItem::Entry {
            label: "Compare with merge base".into(),
            icon: Some("icons/open_external.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::CompareWithMergeBase {
                repo_id,
                commit_id: commit_id.clone(),
                label: label.to_string(),
            }),
        });
    }
    items.push(ContextMenuItem::Entry {
        label: "Clear comparison mark".into(),
        icon: Some("icons/generic_close.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::ClearComparisonMark { repo_id }),
    });
    items
}

/// One line of the "Add to .gitignore" field as a submittable pattern, or
/// `None` when the line is blank.
///
/// Trailing spaces go through git's own rule rather than `str::trim`, which
/// would unescape a deliberate `foo\ ` back into a dangling backslash. Leading
/// whitespace is dropped: it is significant to git, but a leading space in a
/// hand-typed line is copy-paste noise far more often than intent, and the
/// resulting pattern would silently match nothing.
fn gitignore_pattern_line(line: &str) -> Option<&str> {
    let line = gitcomet_core::gitignore::trim_trailing_spaces(line.trim_start());
    (!line.is_empty()).then_some(line)
}

/// The `Copy absolute path` / `Copy relative path` pair every file-ish menu
/// ends with, for a repo-relative `path`.
///
/// Built in one place so the labels, icons and mnemonic cannot drift apart
/// between menus: the mnemonic is matched on the key alone, so `c` has to mean
/// the same thing in whichever menu is open.
pub(super) fn push_copy_path_entries(
    items: &mut Vec<ContextMenuItem>,
    host: &PopoverHost,
    repo_id: RepoId,
    path: &std::path::Path,
    relative_shortcut: Option<SharedString>,
) {
    // Offered only when the workdir join actually resolves. Falling back to the
    // repo-relative text would put identical content behind two entries whose
    // labels promise different things.
    if let Ok(absolute) = host.resolve_workdir_path(repo_id, path) {
        items.push(ContextMenuItem::Entry {
            label: "Copy absolute path".into(),
            icon: Some("icons/copy.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::copy_text(
                "Absolute path",
                path_text_for_copy(&absolute),
            )),
        });
    }
    // The root's relative path is empty text.
    if path.as_os_str().is_empty() {
        return;
    }
    items.push(ContextMenuItem::Entry {
        label: "Copy relative path".into(),
        icon: Some("icons/copy.svg".into()),
        shortcut: relative_shortcut,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::copy_text(
            "Relative path",
            path_text_for_copy(path),
        )),
    });
}

fn action_menu_title(base: &'static str, upstream: Option<&Upstream>) -> SharedString {
    match upstream {
        Some(upstream) => format!("{base} {}/{}", upstream.remote, upstream.branch).into(),
        None => base.into(),
    }
}

pub(super) fn context_menu_entry_debug_selector(label: &str) -> String {
    let mut slug = String::with_capacity(label.len());
    let mut previous_was_separator = true;

    for ch in label.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            previous_was_separator = false;
        } else if !previous_was_separator {
            slug.push('_');
            previous_was_separator = true;
        }
    }

    while slug.ends_with('_') {
        slug.pop();
    }

    if slug.is_empty() {
        "context_menu_entry".to_string()
    } else {
        format!("context_menu_{slug}")
    }
}

fn reset_submenu(repo_id: RepoId, target: &str) -> ContextMenuItem {
    let entries = [
        ("Reset soft", "icons/refresh.svg", ResetMode::Soft),
        ("Reset mixed", "icons/refresh.svg", ResetMode::Mixed),
        ("Reset hard", "icons/warning.svg", ResetMode::Hard),
    ]
    .into_iter()
    .map(|(label, icon, mode)| ContextMenuItem::Entry {
        label: label.into(),
        icon: Some(icon.into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::ResetPrompt {
                repo_id,
                target: target.to_owned(),
                mode,
            },
        }),
    })
    .collect();
    ContextMenuItem::Submenu {
        label: "Reset".into(),
        icon: "icons/refresh.svg",
        tone: components::ContextMenuTone::Danger,
        menu: Rc::new(ContextMenuModel::new(entries)),
    }
}

#[derive(PartialEq)]
pub(super) enum SelectionKey {
    Entry(std::mem::Discriminant<ContextMenuAction>, SharedString),
    HistoryRef(HistoryMenuRef),
    Submenu(SharedString, Option<HistoryMenuRef>),
}

pub(super) fn selection_key(model: &ContextMenuModel, ix: usize) -> Option<SelectionKey> {
    let item = model.items.get(ix)?;
    if let ContextMenuItem::Submenu { label, .. } = item {
        let group = model.groups.iter().find(|range| range.contains(&ix));
        let target =
            group.and_then(
                |range| match context_menu_entry_action_at(model, range.start) {
                    Some(ContextMenuAction::ToggleHistoryRefGroup { target }) => Some(target),
                    _ => None,
                },
            );
        return Some(SelectionKey::Submenu(label.clone(), target));
    }
    let ContextMenuItem::Entry { label, action, .. } = item else {
        return None;
    };
    let identity = match action.as_ref() {
        ContextMenuAction::ToggleHistoryRefGroup { target } => {
            return Some(SelectionKey::HistoryRef(target.clone()));
        }
        ContextMenuAction::PushWithTags { mode, .. } => mode.label().into(),
        _ => label.clone(),
    };
    Some(SelectionKey::Entry(
        std::mem::discriminant(action.as_ref()),
        identity,
    ))
}

pub(super) fn context_menu_entry_action_at(
    model: &ContextMenuModel,
    ix: usize,
) -> Option<ContextMenuAction> {
    match model.items.get(ix) {
        Some(ContextMenuItem::Entry { action, .. }) => Some((**action).clone()),
        _ => None,
    }
}

fn context_menu_entry_tooltip(action: &ContextMenuAction) -> Option<SharedString> {
    match action {
        ContextMenuAction::UseCommitMessage { message } => {
            let text = message.trim();
            (!text.is_empty()).then(|| text.to_owned().into())
        }
        _ => None,
    }
}

/// Text these actions show in the shortcut column; it is not a key to press.
fn menu_entry_annotation(
    action: &ContextMenuAction,
    shortcut: Option<&SharedString>,
) -> Option<SharedString> {
    match action {
        ContextMenuAction::BrowseRepositoryAtCommit { .. }
        | ContextMenuAction::ConflictResolverSplitSelection => shortcut.cloned(),
        _ => None,
    }
}

fn render_menu_annotation(
    annotation: SharedString,
    theme: AppTheme,
    scale: ui_scale::UiScale,
) -> gpui::Div {
    div()
        .flex_shrink_0()
        .font_family(crate::font_preferences::EDITOR_MONOSPACE_FONT_FAMILY)
        .text_size(theme.ui_text(12.0))
        .line_height(scale.ui_text(14.0))
        .text_color(theme.colors.foreground.secondary)
        .child(annotation)
}

pub(in super::super) fn context_menu_activate_entry_ix(
    model: &ContextMenuModel,
    selected_ix: Option<usize>,
) -> Option<usize> {
    match selected_ix {
        Some(ix) => model.is_selectable(ix).then_some(ix),
        None => model.first_selectable(),
    }
}

pub(in super::super) fn context_menu_shortcut_entry_ix(
    model: &ContextMenuModel,
    key: &str,
) -> Option<usize> {
    if key.chars().count() != 1 {
        return None;
    }

    model.items.iter().enumerate().find_map(|(ix, item)| {
        let ContextMenuItem::Entry {
            shortcut: Some(shortcut),
            disabled_reason: None,
            action,
            ..
        } = item
        else {
            return None;
        };
        // Plain E already opens the external editor. Edit file uses Alt+E.
        if matches!(action.as_ref(), ContextMenuAction::EditFile { .. }) {
            return None;
        }
        let shortcut_key = shortcut
            .as_ref()
            .rsplit('+')
            .next()
            .unwrap_or(shortcut.as_ref());
        shortcut_key.eq_ignore_ascii_case(key).then_some(ix)
    })
}

pub(in super::super) fn context_menu_shortcut_target<'a>(
    model: &'a ContextMenuModel,
    key: &str,
) -> Option<(&'a ContextMenuModel, usize)> {
    if let Some(ix) = context_menu_shortcut_entry_ix(model, key) {
        return Some((model, ix));
    }
    model.items.iter().find_map(|item| match item {
        ContextMenuItem::Submenu { menu, .. } => context_menu_shortcut_target(menu, key),
        _ => None,
    })
}

impl PopoverHost {
    pub(super) fn sidebar_pin_overflow_view(
        &mut self,
        repo_id: RepoId,
        bottom: bool,
        max_height: Pixels,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        if !self
            .pin_menu_entries
            .as_ref()
            .is_some_and(|(repo, edge, _)| *repo == repo_id && *edge == bottom)
        {
            let entries = self
                .sidebar_pane
                .read(cx)
                .sidebar_pin_overflow_entries(bottom);
            self.pin_menu_entries = Some((repo_id, bottom, entries.into()));
            self.pin_menu_scroll
                .scroll_to_item(0, gpui::ScrollStrategy::Top);
        }
        let entries = self.pin_menu_entries.as_ref().unwrap().2.clone();
        let for_keys = entries.clone();
        let theme = AppTheme::current(cx);
        let scale = super::popover_ui_scale(cx);
        let row_height = components::control_height(scale);
        let height =
            (row_height * entries.len().min(8)).min((max_height - scale.px(40.0)).max(row_height));
        let list = uniform_list(
            "sidebar_pin_overflow_list",
            entries.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range
                    .map(|ix| {
                        let (label, key) = entries[ix].clone();
                        let selected = this.context_menu_selected_ix == Some(ix);
                        components::Button::new(format!("pin_overflow_entry_{ix}"), label)
                            .borderless()
                            .selected(selected)
                            .on_click(theme, cx, move |this, _, window, cx| {
                                this.sidebar_pane.update(cx, |pane, cx| {
                                    pane.navigate_sidebar_row_key(key.clone(), cx)
                                });
                                this.close_popover_and_restore_focus(window, cx);
                            })
                            .w_full()
                            .h(row_height)
                            .into_any_element()
                    })
                    .collect()
            }),
        )
        .h_full()
        .track_scroll(&self.pin_menu_scroll);
        div()
            .w(scale.px(280.0))
            .flex()
            .flex_col()
            .min_h(px(0.0))
            .track_focus(&self.context_menu_focus_handle)
            // A menu keeps Tab, as menus do; the arrows move here.
            .key_context(gitcomet_ui_kit::focus_order::key_context(
                "ContextMenu",
                true,
            ))
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    match event.keystroke.key.as_str() {
                        "escape" => this.close_popover_and_restore_focus(window, cx),
                        "enter" | "space" => {
                            if let Some((_, key)) = this
                                .context_menu_selected_ix
                                .and_then(|ix| for_keys.get(ix))
                            {
                                this.sidebar_pane.update(cx, |pane, cx| {
                                    pane.navigate_sidebar_row_key(key.clone(), cx)
                                });
                                this.close_popover_and_restore_focus(window, cx);
                            }
                        }
                        "up" | "down" | "home" | "end" | "tab" if !for_keys.is_empty() => {
                            let key = event.keystroke.key.as_str();
                            let next = match key {
                                "home" => 0,
                                "end" => for_keys.len() - 1,
                                _ if key == "up"
                                    || (key == "tab" && event.keystroke.modifiers.shift) =>
                                {
                                    this.context_menu_selected_ix
                                        .unwrap_or(for_keys.len())
                                        .saturating_sub(1)
                                }
                                _ => this
                                    .context_menu_selected_ix
                                    .map_or(0, |ix| (ix + 1).min(for_keys.len() - 1)),
                            };
                            this.context_menu_selected_ix = Some(next);
                            this.pin_menu_scroll
                                .scroll_to_item(next, gpui::ScrollStrategy::Center);
                            cx.notify();
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .px(scale.px(8.0))
                    .py(scale.px(6.0))
                    .text_size(theme.ui_text(12.0))
                    .child("More pinned items"),
            )
            .child(
                div().relative().h(height).min_h(px(0.0)).child(list).child(
                    components::Scrollbar::new(
                        "pin_overflow_scrollbar",
                        self.pin_menu_scroll.clone(),
                    )
                    .render(theme),
                ),
            )
    }

    pub(super) fn workdir_for_repo(&self, repo_id: RepoId) -> Option<std::path::PathBuf> {
        if let Some(binding) = self.store.binding {
            let repo = binding
                .repository(&self.state)
                .filter(|repo| repo.id == repo_id)?;
            return Some(
                repo.diff_sessions
                    .get(&binding.view)?
                    .worktree()
                    .unwrap_or(&repo.spec.workdir)
                    .to_path_buf(),
            );
        }
        self.state
            .repos
            .iter()
            .find(|r| r.id == repo_id)
            .map(|r| r.spec.workdir.clone())
    }

    fn resolve_workdir_path(
        &self,
        repo_id: RepoId,
        path: &std::path::Path,
    ) -> Result<std::path::PathBuf, String> {
        let workdir = self
            .workdir_for_repo(repo_id)
            .ok_or_else(|| "Repository is not available".to_string())?;
        resolve_checkout_file_path(&workdir, path)
    }

    fn open_path_default(&mut self, path: std::path::PathBuf, cx: &mut gpui::Context<Self>) {
        crate::view::platform_open::spawn_launch(
            cx,
            move || crate::view::platform_open::open_path_blocking(&path),
            |this, result, cx| {
                if let Err(err) = result {
                    this.push_toast(
                        components::ToastKind::Error,
                        format!("Failed to open: {err}"),
                        cx,
                    );
                }
            },
        );
    }

    fn open_file_location(&mut self, path: std::path::PathBuf, cx: &mut gpui::Context<Self>) {
        crate::view::platform_open::spawn_launch(
            cx,
            move || crate::view::platform_open::open_file_location_blocking(&path),
            |this, result, cx| {
                if let Err(err) = result {
                    this.push_toast(
                        components::ToastKind::Error,
                        format!("Failed to open location: {err}"),
                        cx,
                    );
                }
            },
        );
    }

    fn reveal_path_in_file_manager(
        &mut self,
        path: std::path::PathBuf,
        fallback: Option<std::path::PathBuf>,
        cx: &mut gpui::Context<Self>,
    ) {
        let target = if path.exists() {
            path
        } else {
            path.parent()
                .map(ToOwned::to_owned)
                .or(fallback)
                .unwrap_or(path)
        };

        if !target.exists() {
            self.push_toast(
                components::ToastKind::Error,
                format!("Path not found: {}", target.display()),
                cx,
            );
        } else {
            self.open_file_location(target, cx);
        }
    }

    /// The paths a context-menu action on `clicked_path` covers, plus whether
    /// they came out of the row selection. Reads only — see
    /// [`Self::clear_status_multi_selection`] for the other half.
    /// The screen point a follow-up popover should open at, derived from the
    /// anchor of the menu that is currently open.
    ///
    /// Every context-menu action that opens a dialog needs this, and the six
    /// copies it replaced all carried the same duplicated fallback constant.
    fn popover_anchor_point(&self) -> gpui::Point<Pixels> {
        self.popover_anchor
            .as_ref()
            .map(|anchor| match anchor {
                PopoverAnchor::Point(point) => *point,
                PopoverAnchor::Bounds(bounds) => bounds.bottom_right(),
                PopoverAnchor::Centered => point(px(64.0), px(64.0)),
            })
            .unwrap_or_else(|| point(px(64.0), px(64.0)))
    }

    fn status_paths_for_action(
        &self,
        repo_id: RepoId,
        area: DiffArea,
        clicked_path: &std::path::PathBuf,
        cx: &gpui::App,
    ) -> (Vec<std::path::PathBuf>, bool) {
        if self.menu.diff_file.is_some() {
            return (vec![clicked_path.clone()], false);
        }
        self.details_pane
            .read(cx)
            .status_selected_paths_for_action(repo_id, area, clicked_path)
    }

    /// Drop the row selection because an action has gone ahead with it. Never
    /// call this before the action is settled: a confirmation the user cancels
    /// must leave the selection standing.
    pub(super) fn clear_status_multi_selection(
        &mut self,
        repo_id: RepoId,
        cx: &mut gpui::Context<Self>,
    ) {
        self.details_pane.update(cx, |pane, cx| {
            pane.clear_status_multi_selection(repo_id);
            cx.notify();
        });
    }

    fn take_status_paths_for_action(
        &mut self,
        repo_id: RepoId,
        area: DiffArea,
        clicked_path: &std::path::PathBuf,
        cx: &mut gpui::Context<Self>,
    ) -> (Vec<std::path::PathBuf>, bool) {
        let (paths, used_selection) = self.status_paths_for_action(repo_id, area, clicked_path, cx);
        if used_selection {
            self.clear_status_multi_selection(repo_id, cx);
        }
        (paths, used_selection)
    }

    fn repo_is_open(&self, repo_id: RepoId) -> bool {
        self.state.repos.iter().any(|repo| repo.id == repo_id)
    }

    /// A toast rather than an error banner: nothing failed, the row just went
    /// stale, and the banner belongs to whichever repository is active now — not
    /// to the one that left.
    fn warn_repository_gone(&mut self, cx: &mut gpui::Context<Self>) {
        self.push_toast(
            components::ToastKind::Warning,
            "That repository is no longer open.".to_owned(),
            cx,
        );
    }

    /// The menu a repository row in the picker offers. Not reachable through
    /// [`Self::context_menu_model`] because it has no popover kind of its own:
    /// it is only ever floated over the picker by
    /// [`super::picker_row_menu`](crate::view::panels::popover), never opened as
    /// a popover in its own right.
    pub(super) fn repo_picker_row_menu_model(
        &self,
        entry: &repo_picker::RepoPickerEntry,
    ) -> ContextMenuModel {
        repo_picker_row::model(self, entry)
    }

    /// The actions of the entries of the menu `kind` opens, for tests.
    #[cfg(test)]
    pub(in crate::view) fn context_menu_actions_for_test(
        &self,
        kind: &PopoverKind,
        cx: &gpui::Context<Self>,
    ) -> Vec<ContextMenuAction> {
        let model = self.context_menu_model(kind, cx).unwrap();
        model
            .items
            .iter()
            .filter_map(|item| match item {
                ContextMenuItem::Entry { action, .. } => Some((**action).clone()),
                _ => None,
            })
            .collect()
    }

    fn remote_image_to_offer<'a>(
        &self,
        url: Option<&'a str>,
        cx: &gpui::Context<Self>,
    ) -> Option<&'a str> {
        url.filter(|_| {
            self.diff_renderer.read(cx).remote_markdown_images.policy
                == RemoteMarkdownImagePolicy::AskBeforeLoading
        })
    }

    fn repo_context_menu(
        &self,
        repo_id: RepoId,
        kind: &RepoPopoverKind,
    ) -> Option<ContextMenuModel> {
        match kind {
            RepoPopoverKind::RepositoryModeMenu => Some(bare_mode::menu(self, repo_id)),
            RepoPopoverKind::GitFlow(GitFlowPopoverKind::NextActionMenu) => {
                Some(git_flow::next_action_menu(self, repo_id))
            }
            RepoPopoverKind::Remote(RemotePopoverKind::Menu { name }) => {
                Some(remote::model(self, repo_id, name))
            }
            RepoPopoverKind::Remote(RemotePopoverKind::OpenInBrowserMenu) => {
                Some(remote_web_picker::model(self, repo_id))
            }
            RepoPopoverKind::Worktree(WorktreePopoverKind::SectionMenu) => {
                Some(worktree_section::model(repo_id))
            }
            RepoPopoverKind::Worktree(WorktreePopoverKind::CommitMenu { commit_id }) => {
                Some(worktree::commit_model(self, repo_id, commit_id))
            }
            RepoPopoverKind::Worktree(WorktreePopoverKind::Menu { path, branch }) => {
                Some(worktree::row_model(self, repo_id, path, branch.as_deref()))
            }
            RepoPopoverKind::Submodule(kind) => submodule::menu_model(self, repo_id, kind),
            RepoPopoverKind::Annex(kind) => annex::menu_model(self, repo_id, kind),
            _ => None,
        }
    }

    pub(in super::super) fn context_menu_model(
        &self,
        kind: &PopoverKind,
        cx: &gpui::Context<Self>,
    ) -> Option<ContextMenuModel> {
        if let Some(target) = self.menu.diff_file.as_deref()
            && matches!(
                kind,
                PopoverKind::StatusFileMenu { .. } | PopoverKind::ChangeFileMenu { .. }
            )
            && self.store.binding.is_some()
        {
            return diff_editor::hosted_file(self, target, cx)
                .map(|model| self.decorate_context_menu(kind, model));
        }
        let model = match kind {
            PopoverKind::Repo { repo_id, kind } => self.repo_context_menu(*repo_id, kind),
            PopoverKind::Hosted { id, menu: true } => self
                .extension_dialog
                .as_ref()
                .filter(|dialog| dialog.id == *id)
                .and_then(|dialog| dialog.menu.clone()),
            PopoverKind::AppMenu => Some(app_menu::model(self)),
            PopoverKind::AddRepoMenu => Some(add_repo_menu::model()),
            PopoverKind::PullPicker => Some(pull::model(self)),
            PopoverKind::PushPicker => Some(push::model(self)),
            PopoverKind::PreviousCommitMessagesMenu { repo_id } => {
                Some(previous_commit_messages::model(self, *repo_id))
            }
            PopoverKind::RepoTabMenu { repo_id } => Some(repo_tab::model(self, *repo_id)),
            PopoverKind::RepoTabGroupMenu(group) => Some(repo_tab::group_model(self, group, cx)),
            PopoverKind::CommitMenu {
                repo_id,
                commit_id,
                refs,
            } => Some(history_refs::model(self, *repo_id, commit_id, refs)),
            PopoverKind::ReflogEntryMenu {
                repo_id,
                target,
                selector,
            } => Some(reflog_entry::model(*repo_id, selector, target)),
            PopoverKind::FileHistoryCommitMenu {
                repo_id,
                commit_id,
                subject,
            } => Some(file_history_commit::model(
                self, *repo_id, commit_id, subject,
            )),
            PopoverKind::TagMenu {
                repo_id,
                commit_id,
                name,
            } => Some(match name {
                Some(name) => tag::model_for_tag(self, *repo_id, commit_id, name),
                None => tag::model(self, *repo_id, commit_id),
            }),
            PopoverKind::StatusFileMenu {
                repo_id,
                area,
                path,
            } => Some(status_file::model(self, *repo_id, *area, path, None, cx)),
            PopoverKind::StatusConflictMenu {
                repo_id,
                area,
                path,
            } => Some(status_file::conflict_model(self, *repo_id, *area, path, cx)),
            PopoverKind::BranchMenu { repo_id, target } => {
                Some(branch::model(self, *repo_id, target))
            }
            PopoverKind::BranchSectionMenu { repo_id, section } => {
                Some(branch_section::model(self, *repo_id, *section))
            }
            PopoverKind::WebLinkMenu {
                url,
                load_remote_image_url,
            } => Some(web_link::model(
                url,
                self.remote_image_to_offer(load_remote_image_url.as_deref(), cx),
            )),
            PopoverKind::LocalFileLinkMenu {
                repo_id,
                source,
                path,
                missing,
                load_remote_image_url,
            } => Some(local_file_link::model(
                *repo_id,
                source,
                path,
                *missing,
                self.remote_image_to_offer(load_remote_image_url.as_deref(), cx),
            )),
            PopoverKind::CommitShaLinkMenu {
                repo_id,
                commit_id,
                edit_message,
            } => Some(commit_sha_link::model(
                self,
                *repo_id,
                commit_id,
                *edit_message,
            )),
            PopoverKind::StashMenu { repo_id, stash } => Some(stash::model(*repo_id, stash)),
            PopoverKind::StashSectionMenu { repo_id } => Some(stash_section::model(self, *repo_id)),
            PopoverKind::TagSectionMenu { repo_id } => Some(tag_section::model(self, *repo_id)),
            PopoverKind::ChangeFileMenu {
                repo_id,
                target,
                kind,
                is_submodule,
            } => commit_file::model(self, *repo_id, target, *kind, *is_submodule, cx),
            PopoverKind::WorktreeFileMenu {
                repo_id,
                worktree_path,
                target,
            } => Some(worktree_file::model(self, *repo_id, worktree_path, target)),
            PopoverKind::CommitFileSortMenu { list } => {
                Some(commit_file_sort::model(self, *list, cx))
            }
            PopoverKind::FileListLayoutMenu { repo_id, list } => {
                Some(file_list_layout::model(self, *repo_id, *list, cx))
            }
            PopoverKind::FileBrowserFileMenu { repo_id, path } => {
                Some(file_browser_file::model(self, *repo_id, path, cx))
            }
            PopoverKind::FileBrowserFolderMenu {
                repo_id,
                path,
                is_expanded,
            } => Some(file_browser_folder::model(
                self,
                *repo_id,
                path,
                *is_expanded,
            )),
            PopoverKind::FileListFolderMenu {
                repo_id,
                list,
                key,
                chain,
                collapsed,
                apply_source,
            } => Some(file_list_folder::model(
                self,
                file_list_folder::FolderMenu {
                    repo_id: *repo_id,
                    list: *list,
                    key,
                    chain,
                    collapsed: *collapsed,
                    apply_source: apply_source.as_ref(),
                },
                cx,
            )),
            PopoverKind::BranchGroupMenu {
                repo_id,
                section,
                collapsed,
                remote,
                path,
            } => Some(branch_group::model(
                self,
                *repo_id,
                *section,
                remote.as_deref(),
                path,
                *collapsed,
            )),
            PopoverKind::SidebarAncestorMenu { section, .. } => {
                let mut items = vec![ContextMenuItem::Header("Active branch groups".into())];
                for (label, key) in self
                    .sidebar_pane
                    .read(cx)
                    .sidebar_ancestor_menu_entries(*section)
                {
                    items.push(ContextMenuItem::Entry {
                        label: format!("Collapse {label}").into(),
                        icon: Some("icons/chevron_down.svg".into()),
                        shortcut: None,
                        disabled_reason: None,
                        action: Box::new(ContextMenuAction::SetSidebarCollapseKey {
                            collapse_key: key,
                            collapsed: true,
                        }),
                    });
                }
                Some(ContextMenuModel::new(items))
            }
            PopoverKind::SidebarSectionMenu { title, .. } => {
                Some(ContextMenuModel::new(vec![ContextMenuItem::Header(
                    title.clone().into(),
                )]))
            }
            PopoverKind::BrowseHistoryMenu { repo_id } => {
                Some(browse_history::model(self, *repo_id))
            }
            PopoverKind::NavigationMenu { forward, rows } => {
                Some(navigation::model(*forward, rows))
            }
            PopoverKind::SubmoduleInnerDiffMenu {
                repo_id,
                submodule_repo_path,
                target,
            } => Some(submodule_inner_diff::model(
                *repo_id,
                submodule_repo_path,
                target,
            )),
            PopoverKind::DiffHunkMenu { repo_id, src_ix } => {
                Some(diff_hunk::model(self, *repo_id, *src_ix, cx))
            }
            PopoverKind::DiffStructuralMenu { .. } | PopoverKind::DiffEditorMenu { .. } => {
                diff_editor::model(self, kind, cx)
            }
            PopoverKind::ConflictResolverInputRowMenu {
                line_label,
                line_target,
                chunk_label,
                chunk_target,
            } => Some(conflict_resolver_input_row::model(
                line_label,
                line_target,
                chunk_label,
                chunk_target,
            )),
            PopoverKind::ConflictResolverChunkMenu {
                conflict_ix,
                has_base,
                is_three_way,
                selected_choices,
                output_line_ix,
                split_selection_rows,
                join_previous_region,
                join_next_region,
                alignment_marked_columns,
                has_manual_alignments,
                output_is_protected,
            } => Some(conflict_resolver_chunk::model(
                *conflict_ix,
                *has_base,
                *is_three_way,
                selected_choices,
                *output_line_ix,
                *split_selection_rows,
                join_previous_region.clone(),
                join_next_region.clone(),
                *alignment_marked_columns,
                *has_manual_alignments,
                *output_is_protected,
            )),
            PopoverKind::ConflictResolverOutputMenu {
                cursor_line,
                selected_text,
                has_source_a,
                has_source_b,
                has_source_c,
                is_three_way,
            } => Some(conflict_resolver_output::model(
                *cursor_line,
                selected_text,
                *has_source_a,
                *has_source_b,
                *has_source_c,
                *is_three_way,
            )),
            PopoverKind::HistoryBranchFilter { repo_id } => {
                Some(history_branch_filter::model(self, *repo_id))
            }
            PopoverKind::DiffMenu => Some(diff_actions::model(self, cx)),
            PopoverKind::ExplorerSettingsMenu { repo_id } => {
                Some(explorer_settings::model(self, *repo_id))
            }
            PopoverKind::MergetoolSettingsMenu => Some(mergetool_settings::model(self, cx)),
            PopoverKind::TextFormatMenu { section } => {
                Some(text_format_menu::model(self, *section, cx))
            }
            PopoverKind::ChangeTrackingSettings => Some(change_tracking_settings::model(self)),
            PopoverKind::UiScalePicker => Some(ui_scale_picker::model(cx)),
            PopoverKind::InteractiveRebaseActionMenu {
                ix,
                can_squash,
                can_drop,
            } => {
                let pick_locked = self
                    .main_pane
                    .read_with(cx, |pane, _| pane.active_entry_pick_locked(*ix));
                Some(interactive_rebase_action_menu_model(
                    *ix,
                    *can_squash,
                    *can_drop,
                    pick_locked,
                ))
            }
            PopoverKind::InteractiveRebaseAutosquashMenu => {
                Some(interactive_rebase_autosquash_menu_model())
            }
            PopoverKind::TerminalMenu {
                repo_id,
                session_seq,
                context,
            } => Some(terminal::model(*repo_id, *session_seq, *context, cx)),
            _ => None,
        }?;
        Some(self.decorate_context_menu(kind, model))
    }

    fn decorate_context_menu(
        &self,
        kind: &PopoverKind,
        model: ContextMenuModel,
    ) -> ContextMenuModel {
        let model = self
            .gate_bare_menu(model)
            .with_extension_entries(self.menu.extension_items.clone());
        // A section header's menu ends with hiding the section.
        let section = crate::view::panes::hidden_sections::section_of_menu(kind, &self.state.repos);
        match section {
            Some(section) => model.with_hide_section(section.key, &section.title),
            None => model,
        }
    }

    /// What an "Add to .gitignore" action on `path` would cover, or `None` when
    /// the action does not apply.
    ///
    /// The single source of truth for eligibility: the menu uses it to decide
    /// whether to show the entry and the dialog uses it to seed itself. Two
    /// copies of this rule would let the menu offer an action the dialog then
    /// refuses (or the reverse), and nothing would catch the drift.
    ///
    /// The selection is read but *not* consumed — the dialog is cancellable, and
    /// losing a selection to a dialog the user backed out of is exactly the
    /// failure the read/take split documented above exists to prevent.
    pub(super) fn add_to_gitignore_target(
        &self,
        repo_id: RepoId,
        area: DiffArea,
        path: &std::path::PathBuf,
        cx: &gpui::App,
    ) -> Option<(
        Vec<std::path::PathBuf>,
        gitcomet_core::gitignore::GitignoreSuggestions,
    )> {
        use gitcomet_core::domain::FileStatusKind;

        // `.gitignore` has no effect on anything already in the index, so a
        // pattern for a tracked path is a line that changes nothing and leaves
        // the row exactly where it was.
        if area != DiffArea::Unstaged {
            return None;
        }
        let repo = self.state.repos.iter().find(|r| r.id == repo_id)?;
        let (paths, used_selection) = self.status_paths_for_action(repo_id, area, path, cx);

        // Every targeted path must be untracked, not just the clicked one: the
        // untracked and unstaged buckets are separate, and a tracked path that
        // snuck into the selection is a silent no-op the user would debug.
        // Indexed when there is a selection to check, because one
        // `status_entry_for_path` per path is a linear scan of the whole status
        // list each time and this runs on every right-click.
        let all_untracked = if used_selection {
            let untracked: FxHashSet<&std::path::Path> = repo
                .status_entries_for_area(area)
                .unwrap_or(&[])
                .iter()
                .filter(|entry| entry.kind == FileStatusKind::Untracked)
                .map(|entry| entry.path.as_path())
                .collect();
            paths.iter().all(|p| untracked.contains(p.as_path()))
        } else {
            paths.first().is_some_and(|p| {
                matches!(
                    repo.status_entry_for_path(area, p).map(|s| s.kind),
                    Some(FileStatusKind::Untracked)
                )
            })
        };
        if !all_untracked {
            return None;
        }

        // Rules out anything with no expressible pattern at all: a non-UTF-8
        // path, or a name containing a line break.
        let suggestions = gitcomet_core::gitignore::suggestions_for_paths(&paths)?;
        Some((paths, suggestions))
    }

    pub(super) fn explorer_gitignore_target(
        &self,
        repo_id: RepoId,
        path: &std::path::Path,
    ) -> std::result::Result<
        (
            Vec<std::path::PathBuf>,
            gitcomet_core::gitignore::GitignoreSuggestions,
        ),
        &'static str,
    > {
        let repo = self
            .state
            .repos
            .iter()
            .find(|r| r.id == repo_id)
            .ok_or(OPEN_REPO_REASON)?;
        if repo.file_browser.source != gitcomet_core::domain::FileSource::WorkingDirectory
            || path.as_os_str().is_empty()
        {
            return Err("Select a file or folder in the working tree.");
        }
        let paths: Vec<_> = if repo.file_browser.selection.paths.contains(path) {
            repo.file_browser.selection.paths.iter().cloned().collect()
        } else {
            vec![path.to_path_buf()]
        };
        let Loadable::Ready(entries) = &repo.file_browser.entries else {
            return Err("The file list is unavailable. Refresh the working tree first.");
        };
        let mut targets = Vec::new();
        for path in &paths {
            if matches!(&repo.submodules, Loadable::Ready(submodules) if submodules.iter().any(|submodule| submodule.path.as_path() == path))
            {
                return Err("Submodules cannot be added to .gitignore here.");
            }
            let directory = entries.iter().any(|e| {
                e.path.as_path() == path
                    && e.kind == gitcomet_core::domain::FileEntryKind::Directory
            });
            if !directory
                && !repo
                    .status_entry_for_path(DiffArea::Unstaged, path)
                    .is_some_and(|s| s.kind == gitcomet_core::domain::FileStatusKind::Untracked)
            {
                return Err("Select only untracked files or folders.");
            }
            targets.push((path.clone(), directory));
        }
        let suggestions = gitcomet_core::gitignore::suggestions_for_entries(&targets)
            .ok_or("A selected path cannot be represented in .gitignore.")?;
        Ok((paths, suggestions))
    }

    /// Seed the "Add to .gitignore" dialog when it opens.
    pub(super) fn prepare_add_to_gitignore(
        &mut self,
        repo_id: RepoId,
        area: DiffArea,
        path: &std::path::PathBuf,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let target = if self.gitignore_explorer {
            self.explorer_gitignore_target(repo_id, path).ok()
        } else {
            self.add_to_gitignore_target(repo_id, area, path, cx)
        };
        let scope = gitcomet_core::gitignore::GitignoreScope::File;
        let text = target
            .as_ref()
            .map(|(_, suggestions)| suggestions.lines_for(scope).join("\n"))
            .unwrap_or_default();
        let (paths, suggestions) = match target {
            Some((paths, suggestions)) => (paths, Some(suggestions)),
            None => (vec![path.clone()], None),
        };

        self.gitignore_paths = paths;
        self.gitignore_suggestions = suggestions;
        self.gitignore_scope = scope;

        self.gitignore_patterns_input.update(cx, |input, cx| {
            input.clear_transient_key_presses();
            input.set_text(&text, cx);
            cx.notify();
        });
        // `set_text` resets only the horizontal offset, so a dialog reopened
        // after scrolling a long selection would show blank space where the
        // patterns are.
        self.gitignore_patterns_scroll
            .set_offset(gpui::point(px(0.0), px(0.0)));
        let focus = self
            .gitignore_patterns_input
            .read_with(cx, |i, _| i.focus_handle());
        window.focus(&focus, cx);
    }

    /// Re-seed the pattern field after the user picks a different scope.
    ///
    /// This overwrites whatever is in the field. That is the point: the user
    /// just asked for a different pattern, and merging the old text into the
    /// new scope would leave a field matching neither.
    pub(super) fn set_add_to_gitignore_scope(
        &mut self,
        scope: gitcomet_core::gitignore::GitignoreScope,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(text) = self
            .gitignore_suggestions
            .as_ref()
            .map(|s| s.lines_for(scope).join("\n"))
        else {
            return;
        };
        self.gitignore_scope = scope;
        self.gitignore_patterns_input.update(cx, |input, cx| {
            input.set_text(&text, cx);
            cx.notify();
        });
        // As in `prepare_add_to_gitignore`: the new text is usually shorter than
        // what it replaced, so a stale vertical offset would scroll it off.
        self.gitignore_patterns_scroll
            .set_offset(gpui::point(px(0.0), px(0.0)));
        cx.notify();
    }

    /// The non-blank lines currently in the pattern field.
    pub(super) fn add_to_gitignore_patterns(&self, cx: &gpui::App) -> Vec<String> {
        self.gitignore_patterns_input.read_with(cx, |input, _| {
            input
                .text()
                .lines()
                .filter_map(gitignore_pattern_line)
                .map(ToOwned::to_owned)
                .collect()
        })
    }

    /// Whether the pattern field holds anything submittable.
    ///
    /// Separate from [`Self::add_to_gitignore_patterns`] because this runs every
    /// frame the dialog is on screen, and building the whole `Vec<String>` just
    /// to ask whether it is empty allocates one `String` per selected file per
    /// frame.
    pub(super) fn can_submit_add_to_gitignore(&self, cx: &gpui::App) -> bool {
        self.gitignore_patterns_input.read_with(cx, |input, _| {
            input
                .text()
                .lines()
                .any(|line| gitignore_pattern_line(line).is_some())
        })
    }

    pub(super) fn submit_add_to_gitignore(
        &mut self,
        repo_id: RepoId,
        area: DiffArea,
        path: std::path::PathBuf,
        cx: &mut gpui::Context<Self>,
    ) {
        let patterns = self.add_to_gitignore_patterns(cx);
        if patterns.is_empty() {
            return;
        }
        // Now that the action is going ahead, the row selection has served its
        // purpose and is cleared. The returned paths are unused — the patterns
        // come from the field, which the user may have edited.
        if !self.gitignore_explorer {
            let _ = self.take_status_paths_for_action(repo_id, area, &path, cx);
        }
        self.store
            .dispatch(Msg::AppendGitignorePatterns { repo_id, patterns });
        self.close_popover(cx);
    }

    /// A Stage, Unstage or Discard from a menu or dialog, sent through the
    /// diff so it can open the next file once the open one is left empty.
    pub(super) fn dispatch_open_file_change(&self, msg: Msg, cx: &mut gpui::Context<Self>) {
        self.diff_renderer
            .update(cx, |pane, cx| pane.dispatch_open_file_change(msg, cx));
    }

    pub(super) fn discard_worktree_changes_confirmed(
        &mut self,
        repo_id: RepoId,
        area: DiffArea,
        path: Option<std::path::PathBuf>,
        cx: &mut gpui::Context<Self>,
    ) {
        let (paths, _used_selection) = match path.as_ref() {
            Some(path) if self.menu.diff_file.is_some() => (vec![path.clone()], false),
            Some(clicked_path) => {
                let selection = self.details_pane.update(cx, |pane, cx| {
                    let selection = pane
                        .status_multi_selection
                        .get(&repo_id)
                        .map(|sel| sel.selected_paths_for_area(area))
                        .unwrap_or(&[]);

                    if !discard_changes_confirm::discard_takes_selection(
                        area,
                        selection,
                        clicked_path,
                    ) {
                        return None;
                    }

                    let sel = pane.status_multi_selection.remove(&repo_id)?;
                    cx.notify();
                    Some(sel.take_selected_paths_for_area(area))
                });

                match selection {
                    Some(paths) if !paths.is_empty() => (paths, true),
                    _ => (vec![clicked_path.clone()], false),
                }
            }
            None => {
                let paths = self
                    .details_pane
                    .update(cx, |pane, cx| {
                        let sel = pane.status_multi_selection.remove(&repo_id)?;
                        cx.notify();
                        Some(sel.take_selected_paths_for_area(area))
                    })
                    .unwrap_or_default();
                if paths.is_empty() {
                    return;
                }
                (paths, true)
            }
        };

        // The staged list's discard drops a staged submodule pointer too.
        if paths.len() > 1 || area == DiffArea::Staged {
            let target = match area {
                DiffArea::Staged => gitcomet_core::submodule_checkout::DiscardTarget::Head,
                DiffArea::Unstaged => gitcomet_core::submodule_checkout::DiscardTarget::Index,
            };
            self.dispatch_open_file_change(
                Msg::DiscardWorktreeChangesPaths {
                    repo_id,
                    paths,
                    target,
                },
                cx,
            );
            return;
        }

        let Some(path) = paths.into_iter().next() else {
            return;
        };

        self.dispatch_open_file_change(Msg::DiscardWorktreeChangesPath { repo_id, path }, cx);
    }

    pub(super) fn build_unified_patch_for_hunk_src_ix(
        &self,
        repo_id: RepoId,
        hunk_src_ix: usize,
        cx: &gpui::App,
    ) -> Option<gitcomet_state::msg::ContentBytes> {
        let pane = self.diff_renderer.read(cx);
        // Payload row numbers do not address hunks in the Git pointer patch.
        if pane.active_repo_id() != Some(repo_id)
            || pane.is_inline_submodule_diff_active()
            || pane.displays_converted_payload()
        {
            return None;
        }
        let Some(Loadable::Ready(diff)) = pane.rendered_patch_diff_loadable() else {
            return None;
        };
        crate::view::diff_utils::build_unified_patch_for_hunk(diff.lines.as_slice(), hunk_src_ix)
            .map(Into::into)
    }

    pub(super) fn context_menu_view(
        &mut self,
        kind: PopoverKind,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let model = self
            .context_menu_model(&kind, cx)
            .unwrap_or_else(|| ContextMenuModel::new(vec![]));
        let menu_model = Rc::new(model);
        self.submenus.sync(&menu_model);
        self.menu_rows(menu_model, 0, cx).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _e: &MouseDownEvent, window, cx| {
                // Entries activate on mouse-*up*, so without this the press
                // would collapse the very selection a Copy entry reads.
                crate::text_selection_owner::preserve(cx);
                window.focus(&this.context_menu_focus_handle, cx);
            }),
        )
    }

    pub(super) fn menu_rows(
        &self,
        menu_model: Rc<ContextMenuModel>,
        depth: usize,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let theme = AppTheme::current(cx);
        let ui_scale = super::popover_ui_scale(cx);
        let (menu_scroll, row_extents, selected) = self.menu_rows_state(depth, &menu_model);
        let tooltip_host = self.tooltip_host.clone();
        let slots = context_menu_slots(menu_model.items.len(), &menu_model.groups);
        let reserve_icon_column = menu_model.has_icons();
        let selected_for_render = selected.filter(|&ix| menu_model.is_selectable(ix));
        div()
            .flex()
            .flex_col()
            .items_stretch()
            .text_color(theme.colors.foreground.primary)
            .on_children_prepainted({
                let slots = slots.clone();
                record_row_extents(row_extents.clone(), menu_scroll.clone(), move |child| {
                    match slots.get(child) {
                        Some(MenuSlot::Row(ix)) => Some(*ix),
                        _ => None,
                    }
                })
            })
            .children(group_context_menu_rows(
                menu_model
                    .items
                    .iter()
                    .enumerate()
                    .map(|(ix, item)| match item {
                        ContextMenuItem::Separator => {
                            components::context_menu_separator(theme, ui_scale)
                                .id(("context_menu_sep", ix))
                                .into_any_element()
                        }
                        ContextMenuItem::Header(title) => components::context_menu_header(
                            theme,
                            ui_scale,
                            title.clone(),
                            Some(tooltip_host.clone()),
                            cx,
                        )
                        .id(("context_menu_header", ix))
                        .into_any_element(),
                        ContextMenuItem::Description(text) => components::context_menu_description(
                            theme,
                            ui_scale,
                            text.clone(),
                            Some(tooltip_host.clone()),
                            cx,
                        )
                        .id(("context_menu_description", ix))
                        .into_any_element(),
                        ContextMenuItem::Label(text) => components::context_menu_label(
                            theme,
                            ui_scale,
                            text.clone(),
                            Some(tooltip_host.clone()),
                            cx,
                        )
                        .id(("context_menu_label", ix))
                        .into_any_element(),
                        ContextMenuItem::Segmented { label, segments } => {
                            self.menu_segments(ix, label, segments, theme, ui_scale, cx)
                        }
                        ContextMenuItem::Submenu { .. } | ContextMenuItem::Entry { .. } => self
                            .menu_action_row(
                                &menu_model,
                                depth,
                                ix,
                                selected_for_render == Some(ix),
                                reserve_icon_column,
                                theme,
                                ui_scale,
                                cx,
                            ),
                    }),
                &slots,
                theme,
                ui_scale,
                &row_extents,
                &menu_scroll,
            ))
    }

    fn menu_segments(
        &self,
        ix: usize,
        label: &SharedString,
        segments: &[ContextMenuSegment],
        theme: AppTheme,
        ui_scale: crate::ui_scale::UiScale,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let mut control = components::SegmentedControl::new(SharedString::from(format!(
            "context_menu_segmented_{ix}"
        )));
        let mut actions = Vec::with_capacity(segments.len());
        for segment in segments.iter().cloned() {
            let ContextMenuSegment {
                id,
                label,
                tooltip,
                selected,
                action,
            } = segment;
            actions.push(action);
            let mut part = components::Segment::new(id, label).selected(selected);
            if let Some(tooltip) = tooltip {
                part = part.tooltip(tooltip, Vec::new());
            }
            control = control.segment(part);
        }
        let control = control.render(theme, ui_scale, cx, move |this, index, window, cx| {
            if let Some(action) = actions.get(index) {
                if this.picker_row_menu.is_some() {
                    picker_row_menu::activate(this, action.clone(), window, cx);
                } else {
                    this.context_menu_activate_action(action.clone(), window, cx);
                }
            }
        });
        components::context_menu_label(
            theme,
            ui_scale,
            label.clone(),
            Some(self.tooltip_host.clone()),
            cx,
        )
        .id(("context_menu_segmented_row", ix))
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(control)
        .into_any_element()
    }

    fn menu_action_row(
        &self,
        menu_model: &Rc<ContextMenuModel>,
        depth: usize,
        ix: usize,
        selected: bool,
        reserve_icon_column: bool,
        theme: AppTheme,
        ui_scale: crate::ui_scale::UiScale,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let item = &menu_model.items[ix];
        let generation = self.menu_generation;
        let picker_root = self.picker_row_menu.is_some() && depth == 0;
        let disabled = !item.is_selectable();
        let (label, entry, default_tooltip, annotation) = match item {
            ContextMenuItem::Submenu {
                label, icon, tone, ..
            } => {
                let entry =
                    components::ContextMenuEntry::new(("context_menu_entry", ix), label.clone())
                        .icon(components::ContextMenuIconSlot::Icon((*icon).into()))
                        .tone(*tone)
                        .submenu(self.submenus.expanded(depth, ix));
                (label.as_ref(), entry, None, None)
            }
            ContextMenuItem::Entry {
                label,
                icon,
                shortcut,
                action,
                ..
            } => {
                let (icon_slot, tone) = crate::view::menu_presentation::entry_presentation(
                    label.as_ref(),
                    icon.clone(),
                    action.as_ref(),
                    reserve_icon_column,
                );
                let annotation = menu_entry_annotation(action, shortcut.as_ref());
                let entry =
                    components::ContextMenuEntry::new(("context_menu_entry", ix), label.clone())
                        .icon(icon_slot)
                        .tone(tone)
                        .shortcut(shortcut.clone().filter(|_| annotation.is_none()));
                (
                    label.as_ref(),
                    entry,
                    context_menu_entry_tooltip(action),
                    annotation,
                )
            }
            _ => unreachable!(),
        };
        let selector = if picker_root {
            format!("picker_row_action_{ix}")
        } else {
            menu_model
                .entry_debug_selectors
                .get(&ix)
                .map(ToString::to_string)
                .unwrap_or_else(|| context_menu_entry_debug_selector(label))
        };
        let tooltip_text = menu_model
            .tooltip(ix)
            .cloned()
            .or(default_tooltip)
            .or_else(|| disabled.then_some("There are no actions for this selection.".into()));
        let has_tooltip = tooltip_text.is_some();
        let move_model = menu_model.clone();
        let activate_model = menu_model.clone();
        entry
            .detail(menu_model.entry_details.get(&ix).cloned())
            .selected(selected)
            .disabled_reason(tooltip_text.clone().filter(|_| disabled))
            .tooltip_host(self.tooltip_host.clone())
            .render(theme, ui_scale, cx)
            .when_some(annotation, |row, text| {
                row.child(render_menu_annotation(text, theme, ui_scale))
            })
            .role(gpui::Role::MenuItem)
            .when(selected && depth == self.submenus.active_depth(), |row| {
                row.aria_active_descendant()
            })
            .debug_selector(move || selector.clone())
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                this.hover_menu_row(depth, &move_model, ix, cx);
                if has_tooltip {
                    let _ = this.tooltip_host.update(cx, |host, cx| {
                        host.on_mouse_moved(event.position, cx);
                    });
                }
            }))
            .on_hover_region(
                move |_, _| Some(tooltip_text.clone()),
                cx.listener(move |this, hovered, window, cx| {
                    this.menu_row_hover_changed(depth, ix, hovered, window, cx);
                }),
            )
            .on_menu_activate(
                disabled,
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.activate_menu_row(generation, depth, &activate_model, ix, window, cx);
                }),
            )
            .into_any_element()
    }
}

/// Content-space `(top, height)` of each menu row from the last prepaint.
pub(super) type RowExtents = Rc<std::cell::RefCell<Vec<Option<(Pixels, Pixels)>>>>;

/// A direct child of the menu column: one row, or one group block of rows.
#[derive(Clone, Debug, PartialEq)]
enum MenuSlot {
    Row(usize),
    Group(std::ops::Range<usize>),
}

/// How `len` rows lay out once each model group is wrapped in one block. A
/// group that runs past the last row stays unwrapped.
fn context_menu_slots(len: usize, groups: &[std::ops::Range<usize>]) -> Vec<MenuSlot> {
    let mut slots = Vec::new();
    let mut groups = groups.iter().filter(|range| !range.is_empty()).peekable();
    let mut block_start = None;
    for ix in 0..len {
        let Some(range) = groups.peek().filter(|range| range.start <= ix) else {
            slots.push(MenuSlot::Row(ix));
            continue;
        };
        let start = *block_start.get_or_insert(ix);
        if ix + 1 == range.end {
            slots.push(MenuSlot::Group(start..ix + 1));
            block_start = None;
            groups.next();
        }
    }
    if let Some(start) = block_start {
        slots.extend((start..len).map(MenuSlot::Row));
    }
    slots
}

/// Records the content-space extents of a column's children; `row_of` maps a
/// child index to the menu row it is, if it is one.
pub(super) fn record_row_extents(
    extents: RowExtents,
    scroll: ScrollHandle,
    row_of: impl Fn(usize) -> Option<usize> + 'static,
) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut gpui::App) + 'static {
    move |bounds, _window, _cx| {
        let content_top = scroll.bounds().top() + scroll.offset().y;
        let mut extents = extents.borrow_mut();
        for (child, bounds) in bounds.iter().enumerate() {
            if let Some(slot) = row_of(child).and_then(|ix| extents.get_mut(ix)) {
                *slot = Some((bounds.top() - content_top, bounds.size.height));
            }
        }
    }
}

/// Wrap each model group's rows in one tinted block; other rows pass through.
fn group_context_menu_rows(
    rows: impl Iterator<Item = AnyElement>,
    slots: &[MenuSlot],
    theme: AppTheme,
    ui_scale: crate::ui_scale::UiScale,
    extents: &RowExtents,
    scroll: &ScrollHandle,
) -> Vec<AnyElement> {
    let mut rows: Vec<Option<AnyElement>> = rows.map(Some).collect();
    let mut take = |ix: usize| rows[ix].take().expect("each menu row is placed once");
    let mut previous_end = None;
    let mut out = Vec::with_capacity(slots.len());
    for slot in slots {
        match slot {
            MenuSlot::Row(ix) => out.push(take(*ix)),
            MenuSlot::Group(range) => {
                let start = range.start;
                // Neighbouring blocks would merge into one tint without a gap.
                let spaced = previous_end == Some(start);
                previous_end = Some(range.end);
                out.push(
                    components::context_menu_group(theme, ui_scale, spaced)
                        .on_children_prepainted(record_row_extents(
                            extents.clone(),
                            scroll.clone(),
                            move |child| Some(start + child),
                        ))
                        .id(("context_menu_group", start))
                        .debug_selector(move || format!("context_menu_group_{start}"))
                        .children(range.clone().map(&mut take))
                        .into_any_element(),
                );
            }
        }
    }
    out
}

impl DiffRenderer {
    fn index_patch_disabled_reason(&self, has_patch: bool) -> Option<SharedString> {
        self.patch_disabled_reason(self.store.index_patch_disabled_reason(), has_patch)
    }

    fn discard_patch_disabled_reason(&self, has_patch: bool) -> Option<SharedString> {
        let blocked = self.store.worktree_patch_disabled_reason().or_else(|| {
            (!has_patch && !self.store.policy.allow_stage)
                .then_some("This editor requires staging access to prepare line or hunk changes.")
        });
        self.patch_disabled_reason(blocked, has_patch)
    }

    fn patch_disabled_reason(
        &self,
        blocked: Option<&'static str>,
        has_patch: bool,
    ) -> Option<SharedString> {
        if let Some(reason) = blocked {
            return Some(reason.into());
        }
        if has_patch {
            return None;
        }
        let reason = if self.displays_converted_payload() {
            "Line and hunk actions require the original, unconverted file content."
        } else if let Some(reason) = self.inline_diff_read_only_reason() {
            reason
        } else if self.is_file_preview_active() {
            "Whole-file previews do not support line or hunk actions."
        } else if !matches!(
            self.rendered_diff_target(),
            Some(DiffTarget::WorkingTree { .. })
        ) {
            "Line and hunk actions require staged or unstaged changes."
        } else {
            "Select changes that can be applied as a patch."
        };
        Some(reason.into())
    }
}

fn edit_file_disabled_reason(path: &std::path::Path) -> Option<SharedString> {
    crate::view::should_bypass_text_file_preview_for_path(path)
        .then_some("Image files cannot be edited in the text editor.".into())
}

fn interactive_rebase_action_menu_model(
    ix: usize,
    can_squash: bool,
    can_drop: bool,
    pick_locked: bool,
) -> ContextMenuModel {
    let mut items = vec![
        ContextMenuItem::Entry {
            label: "pick".into(),
            icon: None,
            shortcut: None,
            // A squash run's target is auto-managed: it stays Reword while
            // commits squash into it, and a dropped entry in target position
            // would re-promote the instant it were picked back — so `pick`
            // locks for the position rather than turning into a surprise
            // reword. Demote a target by dropping it or removing the squash.
            disabled_reason: (pick_locked).then_some(
                "This commit is the target of a squash and must stay set to reword.".into(),
            ),
            action: Box::new(ContextMenuAction::SetInteractiveRebaseAction {
                ix,
                action: InteractiveRebaseAction::Pick,
            }),
        },
        ContextMenuItem::Entry {
            label: "reword".into(),
            icon: None,
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::SetInteractiveRebaseAction {
                ix,
                action: InteractiveRebaseAction::Reword,
            }),
        },
        ContextMenuItem::Entry {
            label: "drop".into(),
            icon: None,
            shortcut: None,
            disabled_reason: (!can_drop)
                .then_some("Keep at least one commit in the rebase.".into()),
            action: Box::new(ContextMenuAction::SetInteractiveRebaseAction {
                ix,
                action: InteractiveRebaseAction::Drop,
            }),
        },
    ];
    if can_squash {
        items.push(ContextMenuItem::Entry {
            label: "squash".into(),
            icon: None,
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::SetInteractiveRebaseAction {
                ix,
                action: InteractiveRebaseAction::Squash,
            }),
        });
    }
    ContextMenuModel::new(items)
}

fn interactive_rebase_autosquash_menu_model() -> ContextMenuModel {
    // Auto Squash is a one-shot action: pick a strategy and it folds the
    // duplicate-message commits, no persisted on/off state to display.
    let entry = |mode: AutosquashMode| ContextMenuItem::Entry {
        label: mode.label().into(),
        icon: None,
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::SetInteractiveRebaseAutosquashMode { mode }),
    };
    ContextMenuModel::new(vec![
        ContextMenuItem::Header("Auto Squash".into()),
        entry(AutosquashMode::ToTop),
        entry(AutosquashMode::Neighbor),
        entry(AutosquashMode::ToBottom),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::kit::components::secondary_shortcut;

    fn entry_labels(items: &[ContextMenuItem]) -> Vec<String> {
        items
            .iter()
            .filter_map(|item| match item {
                ContextMenuItem::Entry { label, .. } => Some(label.to_string()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_marked_commit_offers_only_to_clear_its_mark() {
        let marked = CommitId("c00".into());
        let entries = marked_comparison_entries(RepoId(1), &marked, "c00", Some((&marked, "main")));
        assert_eq!(entry_labels(&entries), ["Clear comparison mark"]);
    }

    #[test]
    fn another_commit_compares_against_the_mark() {
        let marked = CommitId("c00".into());
        let entries = marked_comparison_entries(
            RepoId(1),
            &CommitId("c01".into()),
            "c01",
            Some((&marked, "main")),
        );
        assert_eq!(
            entry_labels(&entries),
            [
                "Compare with main",
                "Compare with merge base",
                "Clear comparison mark"
            ]
        );
        assert!(marked_comparison_entries(RepoId(1), &marked, "c00", None).is_empty());
    }

    #[test]
    fn extension_menu_actions_preserve_supplied_reasons_and_handle_blank_tooltips() {
        use gitcomet_extension_api::{HostedAction, HostedMenuItem};

        let action =
            || HostedMenuItem::action(HostedAction::new("Extension action", |_| {})).disabled(true);
        let menu = ContextMenuModel::new(Vec::new()).with_extension_entries(vec![
            action().with_tooltip("Choose a destination first."),
            action().with_tooltip("  "),
            action(),
        ]);
        assert_eq!(
            menu.tooltip(1).map(AsRef::as_ref),
            Some("Choose a destination first.")
        );
        assert_eq!(
            menu.tooltip(2).map(AsRef::as_ref),
            Some("The extension disabled this action.")
        );
        assert_eq!(menu.tooltip(2), menu.tooltip(3));
        assert!(menu.first_selectable().is_none());
    }

    #[test]
    fn disabled_reasons_take_precedence_over_help_and_follow_submenus() {
        let entry = |reason: Option<&'static str>| ContextMenuItem::Entry {
            label: "Fetch".into(),
            icon: None,
            shortcut: None,
            disabled_reason: reason.map(Into::into),
            action: Box::new(ContextMenuAction::FetchAll { repo_id: RepoId(1) }),
        };
        let reason = "No remote is configured.";
        let menu = ContextMenuModel::new(vec![entry(None), entry(None), entry(Some(reason))])
            .with_entry_tooltips(FxHashMap::from_iter([
                (1, "Fetch all remotes".into()),
                (2, "Old help".into()),
            ]));
        assert_eq!(menu.tooltip(0), None);
        assert_eq!(
            menu.tooltip(1).map(AsRef::as_ref),
            Some("Fetch all remotes")
        );
        assert_eq!(menu.tooltip(2).map(AsRef::as_ref), Some(reason));
        let blocked = ContextMenuModel::new(vec![
            ContextMenuItem::Header("Remotes".into()),
            entry(Some(reason)),
        ]);
        let parent = ContextMenuModel::new(vec![
            ContextMenuItem::submenu("Enabled", "icon", menu),
            ContextMenuItem::submenu("Disabled", "icon", blocked),
        ]);
        assert_eq!(parent.tooltip(0), None);
        assert_eq!(parent.tooltip(1).map(AsRef::as_ref), Some(reason));
    }

    #[test]
    fn context_menu_shortcut_entry_ix_matches_first_enabled_single_character_entry() {
        let model = ContextMenuModel::new(vec![
            ContextMenuItem::Header("Test".into()),
            ContextMenuItem::Entry {
                label: "Disabled A".into(),
                icon: None,
                shortcut: Some("A".into()),
                disabled_reason: Some("No remote is configured.".into()),
                action: Box::new(ContextMenuAction::FetchAll { repo_id: RepoId(1) }),
            },
            ContextMenuItem::Entry {
                label: "Enter".into(),
                icon: None,
                shortcut: Some("Enter".into()),
                disabled_reason: None,
                action: Box::new(ContextMenuAction::FetchAll { repo_id: RepoId(2) }),
            },
            ContextMenuItem::Entry {
                label: "Ctrl Copy".into(),
                icon: None,
                shortcut: Some(secondary_shortcut("C").into()),
                disabled_reason: None,
                action: Box::new(ContextMenuAction::FetchAll { repo_id: RepoId(3) }),
            },
            ContextMenuItem::Entry {
                label: "Enabled A".into(),
                icon: None,
                shortcut: Some("A".into()),
                disabled_reason: None,
                action: Box::new(ContextMenuAction::FetchAll { repo_id: RepoId(4) }),
            },
        ]);

        assert_eq!(context_menu_shortcut_entry_ix(&model, "a"), Some(4));
        assert_eq!(context_menu_shortcut_entry_ix(&model, "A"), Some(4));
        assert_eq!(context_menu_shortcut_entry_ix(&model, "c"), Some(3));
        assert_eq!(context_menu_shortcut_entry_ix(&model, "e"), None);
        assert_eq!(context_menu_shortcut_entry_ix(&model, "enter"), None);
    }

    #[test]
    fn context_menu_activation_never_substitutes_another_item_for_a_disabled_or_stale_selection() {
        let model = ContextMenuModel::new(vec![
            ContextMenuItem::Header("Test".into()),
            ContextMenuItem::Entry {
                label: "Disabled".into(),
                icon: None,
                shortcut: Some("D".into()),
                disabled_reason: Some("No remote is configured.".into()),
                action: Box::new(ContextMenuAction::FetchAll { repo_id: RepoId(1) }),
            },
            ContextMenuItem::Entry {
                label: "First".into(),
                icon: None,
                shortcut: Some("Enter".into()),
                disabled_reason: None,
                action: Box::new(ContextMenuAction::FetchAll { repo_id: RepoId(2) }),
            },
            ContextMenuItem::Entry {
                label: "Second".into(),
                icon: None,
                shortcut: Some("S".into()),
                disabled_reason: None,
                action: Box::new(ContextMenuAction::FetchAll { repo_id: RepoId(3) }),
            },
        ]);

        assert_eq!(context_menu_activate_entry_ix(&model, None), Some(2));
        assert_eq!(context_menu_activate_entry_ix(&model, Some(3)), Some(3));
        assert_eq!(context_menu_activate_entry_ix(&model, Some(1)), None);
        assert_eq!(context_menu_activate_entry_ix(&model, Some(99)), None);
    }

    #[test]
    fn use_commit_message_action_exposes_full_message_tooltip() {
        let tooltip = context_menu_entry_tooltip(&ContextMenuAction::UseCommitMessage {
            message: "\n\nsubject\n\nbody".to_string(),
        });

        assert_eq!(
            tooltip.as_ref().map(|text| text.as_ref()),
            Some("subject\n\nbody")
        );
    }

    #[test]
    fn non_commit_message_actions_do_not_expose_entry_tooltips() {
        assert!(
            context_menu_entry_tooltip(&ContextMenuAction::FetchAll { repo_id: RepoId(1) })
                .is_none()
        );
    }
}
