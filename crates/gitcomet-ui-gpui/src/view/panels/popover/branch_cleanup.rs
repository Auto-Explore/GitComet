//! Lists the local branches that can go and deletes the ones the user checks.

use super::{
    AppTheme, CheckState, ConfirmDialog, DIALOG_640_WIDTH, Loadable, Msg, PopoverAnchor,
    PopoverHost, RepoId, RepoState, SharedString, Window, checkbox_mark, checkbox_slot, components,
    dialog_cancel_button, disabled_checkbox_mark, div, popover_scaled_px_fn, px,
};
use crate::kit::interaction::{ControlActivation, ControlInteractionExt as _, focus_outline};
use crate::view::date_time::format_relative_time;
use crate::view::icons::svg_spinner;
use crate::view::path_display::home_relative_display;
use gitcomet_core::branch_cleanup::{
    BranchCleanupChoice, CleanupBranch, CleanupReason, LostCommits, list_cleanup_branches,
};
use gitcomet_core::services::CancellationToken;
use gitcomet_state::msg::FetchMsg;
use gitcomet_ui_kit::focus_order;
use gpui::{
    AnyElement, FocusHandle, FontWeight, KeyDownEvent, ListAlignment, ListSizingBehavior,
    ListState, prelude::*,
};
use std::time::SystemTime;

const WAIT_FOR_FETCH: &str = "Wait for the fetch to finish.";

pub(super) struct BranchCleanup {
    repo_id: RepoId,
    lifetime: u64,
    cancellation: CancellationToken,
    rows: Loadable<Vec<Row>>,
    refresh: Refresh,
    listed_at: SystemTime,
    /// The row the arrow keys are on.
    cursor: usize,
    scroll: ListState,
    focus: FocusHandle,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Refresh {
    Done,
    /// **Fetch and prune** was pressed at this `ops_rev` of the repository.
    Fetching(u64),
    Reading,
}

impl Drop for BranchCleanup {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

struct Row {
    branch: CleanupBranch,
    age: Option<SharedString>,
    checked: bool,
}

impl Row {
    fn new(branch: CleanupBranch, now: SystemTime) -> Self {
        Self {
            checked: branch.reason == CleanupReason::RemoteDeleted
                && branch.can_delete()
                && branch.worktree.is_none(),
            age: branch
                .committed_at
                .map(|seconds| format_relative_time(seconds, now).into()),
            branch,
        }
    }

    fn selected(&self) -> bool {
        self.checked && self.branch.can_delete()
    }

    fn reason(&self) -> String {
        match &self.branch.reason {
            CleanupReason::RemoteDeleted => "Remote branch deleted".into(),
            CleanupReason::UpstreamMissing => {
                "Upstream missing locally. Fetch and prune to verify.".into()
            }
            CleanupReason::MergedInto(name) => format!("Merged into {name}"),
            CleanupReason::Inactive => "No commits for 6 months".into(),
        }
    }

    fn lost_commits(&self) -> Option<String> {
        match self.branch.lost_commits {
            LostCommits::Counted(0) => None,
            LostCommits::Counted(1) => {
                Some("Kept because 1 commit has no other verified local copy".into())
            }
            LostCommits::Counted(count) => Some(format!(
                "Kept because {count} commits have no other verified local copy"
            )),
            LostCommits::UnverifiedReflog => {
                Some("Kept because earlier commits in its reflog may be lost".into())
            }
            LostCommits::Unknown => Some("Kept because commit safety could not be verified".into()),
        }
    }

    /// What happens to its worktree, and the worktree's path.
    fn worktree(&self) -> Option<(String, SharedString)> {
        let worktree = self.branch.worktree.as_ref()?;
        let text = match worktree.blocked {
            None if self.branch.can_delete() => "Also removes the clean worktree at".to_string(),
            None => "Keeps the worktree at".to_string(),
            Some(blocker) => format!("Its worktree {}:", blocker.reason()),
        };
        Some((text, home_relative_display(&worktree.path)))
    }
}

#[derive(Default)]
struct SelectionCounts {
    branches: usize,
    worktrees: usize,
}

impl SelectionCounts {
    fn from_rows(rows: &[Row]) -> Self {
        let mut counts = Self::default();
        for row in rows.iter().filter(|row| row.selected()) {
            counts.branches += 1;
            counts.worktrees += usize::from(row.branch.worktree.is_some());
        }
        counts
    }

    fn label(&self) -> String {
        let branches = match self.branches {
            0 => "Delete branches".to_string(),
            1 => "Delete 1 branch".to_string(),
            count => format!("Delete {count} branches"),
        };
        match self.worktrees {
            0 => branches,
            1 => format!("{branches} and 1 worktree"),
            count => format!("{branches} and {count} worktrees"),
        }
    }

    fn notice(&self) -> &'static str {
        if self.worktrees == 0 {
            "A local branch or tag must keep every commit. Ignored files block worktree removal."
        } else {
            "Stop edits and builds in selected folders first. Ignored files block removal."
        }
    }
}

impl BranchCleanup {
    fn repo<'a>(&self, repos: &'a [RepoState]) -> Option<&'a RepoState> {
        repos
            .iter()
            .find(|repo| repo.id == self.repo_id && repo.lifetime() == self.lifetime)
    }

    fn fetching(&self) -> bool {
        matches!(self.refresh, Refresh::Fetching(_))
    }

    fn status(&self) -> String {
        match (self.refresh, &self.rows) {
            (Refresh::Fetching(_), _) => "Fetching from every remote…".into(),
            (Refresh::Reading, _) | (_, Loadable::NotLoaded | Loadable::Loading) => {
                "Looking for branches…".into()
            }
            (_, Loadable::Error(error)) => format!("The branches could not be read. {error}"),
            (_, Loadable::Ready(rows)) if rows.is_empty() => "No branches to clean up.".into(),
            (_, Loadable::Ready(_)) => {
                "Choose local branches to delete. Remote defaults come from local records.".into()
            }
        }
    }

    /// The rows on screen are about to be replaced.
    fn outdated(&self) -> bool {
        self.refresh != Refresh::Done && self.rows.ready().is_some()
    }

    fn toggle(&mut self, index: usize) {
        // The rows start over once the new ones are read.
        if self.outdated() {
            return;
        }
        let Loadable::Ready(rows) = &mut self.rows else {
            return;
        };
        if let Some(row) = rows.get_mut(index)
            && row.branch.can_delete()
        {
            row.checked = !row.checked;
        }
    }

    fn move_cursor(&mut self, index: usize) {
        self.cursor = index;
        self.scroll.scroll_to_reveal_item(index);
    }
}

impl PopoverHost {
    pub(super) fn open_branch_cleanup(
        &mut self,
        repo_id: RepoId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        window.focus(self.tab_scope.container(), cx);
        self.popover_anchor = Some(PopoverAnchor::Centered);
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == repo_id) else {
            return;
        };
        self.branch_cleanup = Some(Box::new(BranchCleanup {
            repo_id,
            lifetime: repo.lifetime(),
            cancellation: CancellationToken::new(),
            rows: Loadable::NotLoaded,
            refresh: Refresh::Done,
            listed_at: SystemTime::UNIX_EPOCH,
            cursor: 0,
            // The first layout measures the rows within the overdraw.
            scroll: ListState::new(0, ListAlignment::Top, window.viewport_size().height),
            focus: focus_order::field(cx),
        }));
        self.read_cleanup_branches(cx);
    }

    fn read_cleanup_branches(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(cleanup) = self.branch_cleanup.as_mut() else {
            return;
        };
        cleanup.cancellation.cancel();
        let cancellation = CancellationToken::new();
        cleanup.cancellation = cancellation.clone();
        cleanup.refresh = Refresh::Reading;
        // Rows that are there stay on screen until the new ones are read.
        if cleanup.rows.ready().is_none() {
            cleanup.rows = Loadable::Loading;
        }
        let listed_at = SystemTime::now();
        cleanup.listed_at = listed_at;
        cx.notify();
        let request = self
            .store
            .repository_read(cleanup.repo_id, cleanup.lifetime);
        cx.spawn(async move |host, cx| {
            let read = request.run(cancellation.clone(), move |repo, cancellation| {
                let repo = repo.ok_or_else(|| "The repository was closed.".to_string())?;
                list_cleanup_branches(repo, listed_at, cancellation)
                    .map_err(|error| error.to_string())
            });
            let Some(result) = read.await else {
                return;
            };
            let _ = host.update(cx, |host, cx| {
                let Some(cleanup) = host.branch_cleanup.as_mut() else {
                    return;
                };
                // The dialog was opened again, or reads a newer list.
                if cancellation.is_cancelled() {
                    return;
                }
                cleanup.refresh = Refresh::Done;
                cleanup.rows = match result {
                    Ok(branches) => {
                        let rows = branches.into_iter();
                        let mut rows: Vec<Row> =
                            rows.map(|branch| Row::new(branch, listed_at)).collect();
                        // What Delete would take must not hide below the fold.
                        rows.sort_by_key(|row| !row.checked);
                        Loadable::Ready(rows)
                    }
                    Err(error) => Loadable::Error(error),
                };
                cleanup.cursor = 0;
                cleanup.scroll.reset(match &cleanup.rows {
                    Loadable::Ready(rows) => rows.len(),
                    _ => 0,
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the list again once the fetch is over, and closes the dialog with
    /// its repository.
    pub(super) fn sync_branch_cleanup(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(cleanup) = self.branch_cleanup.as_ref() else {
            return;
        };
        let Some(repo) = cleanup.repo(&self.state.repos) else {
            self.close_resolved_popover(cx);
            return;
        };
        // A command moves `ops_rev` when it starts and when it ends. A fetch
        // that asks for a password ends and starts again.
        let fetched = matches!(cleanup.refresh, Refresh::Fetching(before)
            if repo.pull_in_flight == 0
                && repo.ops_rev.wrapping_sub(before) >= 2
                && self.state.auth_prompt.is_none());
        if fetched {
            self.read_cleanup_branches(cx);
        }
    }

    fn fetch_for_cleanup(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(cleanup) = self.branch_cleanup.as_mut() else {
            return;
        };
        let Some(repo) = cleanup.repo(&self.state.repos) else {
            return;
        };
        if cleanup.fetching() {
            return;
        }
        // A list read before the fetch must not end the wait for it.
        cleanup.cancellation.cancel();
        cleanup.refresh = Refresh::Fetching(repo.ops_rev);
        self.store.dispatch(Msg::Fetch(FetchMsg::AllAndPrune {
            repo_id: cleanup.repo_id,
        }));
        cx.notify();
    }

    fn submit_branch_cleanup(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let Some(cleanup) = self.branch_cleanup.as_ref() else {
            return;
        };
        let Loadable::Ready(rows) = &cleanup.rows else {
            return;
        };
        let targets: Vec<_> = rows
            .iter()
            .filter(|row| row.selected())
            .map(|row| row.branch.target())
            .collect();
        if cleanup.outdated() || targets.is_empty() {
            return;
        }
        self.store.dispatch(Msg::CleanUpBranches {
            repo_id: cleanup.repo_id,
            choice: BranchCleanupChoice {
                listed_at: cleanup.listed_at,
                targets,
            },
        });
        self.close_popover_and_restore_focus(window, cx);
    }

    fn branch_cleanup_key(
        &mut self,
        event: &KeyDownEvent,
        _: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(cleanup) = self.branch_cleanup.as_mut() else {
            return;
        };
        let count = cleanup.scroll.item_count();
        if event.keystroke.modifiers.modified() || count == 0 {
            return;
        }
        let last = count - 1;
        match event.keystroke.key.as_str() {
            "up" => cleanup.move_cursor(cleanup.cursor.saturating_sub(1)),
            "down" => cleanup.move_cursor((cleanup.cursor + 1).min(last)),
            "home" => cleanup.move_cursor(0),
            "end" => cleanup.move_cursor(last),
            "space" => cleanup.toggle(cleanup.cursor),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

fn row(
    this: &PopoverHost,
    index: usize,
    window: &Window,
    cx: &mut gpui::Context<PopoverHost>,
) -> AnyElement {
    let Some(cleanup) = this.branch_cleanup.as_deref() else {
        return div().into_any_element();
    };
    let Some(row) = cleanup.rows.ready().and_then(|rows| rows.get(index)) else {
        return div().into_any_element();
    };
    let theme = AppTheme::current(cx);
    let blocked = !row.branch.can_delete();
    let outdated = cleanup.outdated();
    let unless_outdated = |color| {
        if outdated {
            theme.colors.foreground.disabled
        } else {
            color
        }
    };
    let secondary = unless_outdated(theme.colors.foreground.secondary);
    let warning = unless_outdated(theme.colors.status.warning.foreground);
    let line = |id: &'static str, text: String, color| {
        div().flex().min_w_0().child(
            components::TruncatedText::new(text, theme.ui_text(12.0))
                .id((id, index))
                .text_color(color)
                .full_text_tooltip(this.tooltip_host.clone())
                .render(cx),
        )
    };
    let title = div()
        .flex()
        .items_baseline()
        .gap_2()
        .child(
            div().flex().flex_1().min_w_0().child(
                components::TruncatedText::new(row.branch.name.clone(), theme.ui_text(14.0))
                    .id(("branch_cleanup_name", index))
                    .text_color(if blocked {
                        secondary
                    } else {
                        unless_outdated(theme.colors.foreground.primary)
                    })
                    .font_weight(FontWeight::MEDIUM)
                    .full_text_tooltip(this.tooltip_host.clone())
                    .render(cx),
            ),
        )
        .children(row.age.clone().map(|age| {
            div()
                .flex_none()
                .text_size(theme.ui_text(12.0))
                .text_color(secondary)
                .child(age)
        }));
    let text = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(title)
        .child(line("branch_cleanup_reason", row.reason(), secondary))
        .children(
            row.lost_commits()
                .map(|text| line("branch_cleanup_lost", text, warning)),
        )
        .children(row.worktree().map(|(text, path)| {
            div()
                .flex()
                .gap_1()
                .min_w_0()
                .child(
                    div()
                        .flex_none()
                        .text_size(theme.ui_text(12.0))
                        .text_color(secondary)
                        .child(text),
                )
                .child(
                    div().flex().flex_1().min_w_0().child(
                        components::TruncatedText::path(path, theme.ui_text(12.0))
                            .id(("branch_cleanup_worktree", index))
                            .text_color(secondary)
                            .full_text_tooltip(this.tooltip_host.clone())
                            .render(cx),
                    ),
                )
        }));
    let state = if row.selected() {
        CheckState::Checked
    } else {
        CheckState::Clear
    };
    let on_cursor = cleanup.cursor == index && cleanup.focus.is_focused(window);
    div()
        .id(("branch_cleanup_row", index))
        .debug_selector(move || format!("branch_cleanup_row_{index}"))
        .w_full()
        .px_2()
        .py_1()
        .flex()
        .items_start()
        .gap_2()
        .rounded(px(theme.radii.row))
        .control_interaction(
            components::InteractionStyle::new(theme),
            components::InteractionState::default().disabled(blocked || outdated),
        )
        .when(on_cursor, |row| {
            row.shadow(vec![focus_outline(theme.colors.interaction.focus_ring)])
        })
        .child(
            checkbox_slot(theme, cx)
                // A blocked branch has no box to check; its row says why.
                .when(blocked, |slot| slot.invisible())
                .child(if outdated {
                    disabled_checkbox_mark(state, theme, cx)
                } else {
                    checkbox_mark(state, theme, cx)
                }),
        )
        .child(text)
        .on_activate(
            blocked,
            ControlActivation::PreserveFocus,
            cx.listener(move |this, _, window, cx| {
                if let Some(cleanup) = this.branch_cleanup.as_mut() {
                    cleanup.cursor = index;
                    cleanup.toggle(index);
                    window.focus(&cleanup.focus, cx);
                    cx.notify();
                }
            }),
        )
        .into_any_element()
}

fn list(
    cleanup: &BranchCleanup,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let scroll = cleanup.scroll.clone();
    let rows = gpui::list(
        scroll.clone(),
        cx.processor(|this, index, window, cx| row(this, index, window, cx)),
    )
    .with_sizing_behavior(ListSizingBehavior::Infer)
    .w_full()
    .min_h(px(0.0));
    div()
        .relative()
        .flex()
        .flex_col()
        .min_h(px(0.0))
        .child(
            div()
                .id("branch_cleanup_list")
                .debug_selector(|| "branch_cleanup_list".into())
                .track_focus(&cleanup.focus)
                .on_key_down(cx.listener(PopoverHost::branch_cleanup_key))
                .flex()
                .flex_col()
                .min_h(px(0.0))
                .w_full()
                .pr(components::Scrollbar::visible_gutter(
                    &scroll,
                    components::ScrollbarAxis::Vertical,
                ))
                .child(rows),
        )
        .child(components::Scrollbar::new("branch_cleanup_scrollbar", scroll).render(theme))
}

pub(super) fn panel(this: &mut PopoverHost, cx: &mut gpui::Context<PopoverHost>) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let Some(cleanup) = this.branch_cleanup.as_deref() else {
        return div();
    };
    let no_remote = cleanup
        .repo(&this.state.repos)
        .and_then(|repo| repo.remotes.ready())
        .is_some_and(|remotes| remotes.is_empty());
    let fetching = cleanup.fetching();
    let rows = cleanup.rows.ready().map_or(&[][..], Vec::as_slice);
    let selection = SelectionCounts::from_rows(rows);
    let spinner = (cleanup.refresh != Refresh::Done).then(|| {
        svg_spinner(
            "branch_cleanup_spinner",
            theme.colors.foreground.secondary,
            popover_scaled_px_fn(cx)(14.0),
        )
    });
    let header = div()
        .px_2()
        .py_1()
        .flex()
        .items_center()
        .gap_2()
        .children(spinner)
        .child(
            div()
                .debug_selector(|| "branch_cleanup_status".into())
                .flex_1()
                .min_w_0()
                .text_size(theme.ui_text(14.0))
                .text_color(theme.colors.foreground.secondary)
                .child(cleanup.status()),
        )
        .child(
            components::Button::new("branch_cleanup_fetch", "Fetch and prune")
                .style(components::ButtonStyle::Outlined)
                .disabled_reason(if fetching {
                    Some(WAIT_FOR_FETCH)
                } else {
                    no_remote.then_some("This repository has no remote.")
                })
                .on_click(theme, cx, |this, _, _, cx| this.fetch_for_cleanup(cx))
                .debug_selector(|| "branch_cleanup_fetch".into()),
        );
    let disabled_reason = if fetching || cleanup.outdated() {
        Some(WAIT_FOR_FETCH)
    } else {
        (selection.branches == 0).then_some("Check the branches to delete.")
    };

    let mut dialog = ConfirmDialog::new("Clean up branches", DIALOG_640_WIDTH).section(header);
    if !rows.is_empty() {
        dialog = dialog.section(list(cleanup, theme, cx)).section(
            div()
                .flex_none()
                .px_2()
                .py_1()
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .child(selection.notice()),
        );
    }
    dialog.render(
        theme,
        dialog_cancel_button(
            "branch_cleanup_cancel",
            "branch_cleanup_cancel_hint",
            theme,
            cx,
        ),
        components::Button::new("branch_cleanup_go", selection.label())
            .style(components::ButtonStyle::Danger)
            .disabled_reason(disabled_reason)
            .on_click(theme, cx, |this, _, window, cx| {
                this.submit_branch_cleanup(window, cx);
            })
            .debug_selector(|| "branch_cleanup_go".into()),
        cx,
    )
}

#[cfg(test)]
mod tests;
