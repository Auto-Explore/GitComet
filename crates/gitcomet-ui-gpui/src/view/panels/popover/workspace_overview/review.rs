mod presentation;
mod rows;

use super::super::{CheckState, checkbox_mark};
use super::{
    Layout, PopoverHost, Table, WorkspaceOverviewMsg, activate_row, components, path_name,
};
use gitcomet_core::workspace_sync::BranchSyncResult;
use gitcomet_state::model::RepoId;
use gitcomet_state::msg::Msg;
use gitcomet_state::workspace_sync::{
    Selection, SyncAction, SyncPhase, SyncRepository, WorkspaceSync, selectable,
};
use gitcomet_ui_kit::tooltip::GitCometTooltipExt as _;
use gpui::prelude::*;
use gpui::{Div, Window, div};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Review {
    generation: u64,
    collapsed: HashSet<RepoId>,
    selected: usize,
    focus: Option<(RepoId, Item)>,
    table: Table,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Item {
    Group,
    Issue(usize),
    Branch(usize),
    Worktree(usize, usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Line {
    group: usize,
    item: Item,
}

impl Line {
    fn path(self, repo: &SyncRepository) -> (&Path, bool) {
        let path = repo.preview().and_then(|preview| match self.item {
            Item::Branch(i) => preview.branches[i].worktrees.first(),
            Item::Worktree(i, j) => preview.branches[i].worktrees.get(j),
            Item::Issue(i) => preview.issues[i].worktree.as_ref(),
            Item::Group => None,
        });
        path.map_or((&repo.representative().workdir, false), |path| {
            (path.as_path(), true)
        })
    }

    fn toggle(self, sync: &WorkspaceSync) -> Option<SyncAction> {
        if sync.phase != SyncPhase::Review {
            return None;
        }
        let repo = &sync.repositories[self.group];
        let generation = sync.generation;
        match self.item {
            Item::Group if repo.safe_selection().available > 0 => Some(SyncAction::ToggleSafe {
                generation,
                repo_id: Some(repo.id),
            }),
            Item::Branch(index) if selectable(&repo.preview()?.branches[index]) => {
                Some(SyncAction::Toggle {
                    generation,
                    repo_id: repo.id,
                    index,
                })
            }
            _ => None,
        }
    }
}

impl Review {
    fn focus_choice(&mut self, action: &SyncAction) {
        match action {
            SyncAction::Toggle { repo_id, index, .. } => {
                self.focus = Some((*repo_id, Item::Branch(*index)))
            }
            SyncAction::ToggleSafe {
                repo_id: Some(id), ..
            } => self.focus = Some((*id, Item::Group)),
            _ => {}
        }
    }

    fn list(&mut self, sync: &WorkspaceSync) -> Vec<Line> {
        let mut lines = Vec::new();
        for (group, repo) in sync.repositories.iter().enumerate() {
            let mut add = |item| lines.push(Line { group, item });
            add(Item::Group);
            if matches!(sync.phase, SyncPhase::Discovering | SyncPhase::Previewing)
                || self.collapsed.contains(&repo.id)
            {
                continue;
            }
            if let Some(preview) = repo.preview() {
                if !repo.rows.iter().any(|row| {
                    matches!(
                        row.result,
                        Some(BranchSyncResult::Recovered | BranchSyncResult::Acknowledged)
                    )
                }) {
                    for i in 0..preview.issues.len() {
                        add(Item::Issue(i));
                    }
                }
                for (i, plan) in preview.branches.iter().enumerate() {
                    add(Item::Branch(i));
                    for j in 1..plan.worktrees.len() {
                        add(Item::Worktree(i, j));
                    }
                }
            }
        }
        let position = self
            .focus
            .and_then(|(id, item)| {
                let group = sync.repositories.iter().position(|repo| repo.id == id)?;
                lines
                    .iter()
                    .position(|line| *line == Line { group, item })
                    .or_else(|| lines.iter().position(|line| line.group == group))
            })
            .unwrap_or_default();
        if self.selected != position {
            self.selected = position;
            self.table.reveal(position);
        }
        lines
    }
}

fn choose_group(
    this: &mut PopoverHost,
    group: usize,
    expand: bool,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let Some(sync) = this.state.workspace_overview.sync.as_ref() else {
        return;
    };
    let Some(repo) = sync.repositories.get(group) else {
        return;
    };
    let review = &mut this.workspace_overview.review;
    if expand {
        review.collapsed.remove(&repo.id);
    } else {
        review.collapsed.insert(repo.id);
    }
    review.focus = Some((repo.id, Item::Group));
    window.focus(this.tab_scope.container(), cx);
    cx.notify();
}

pub(super) fn dispatch(
    this: &mut PopoverHost,
    action: SyncAction,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    this.workspace_overview.review.focus_choice(&action);
    window.focus(this.tab_scope.container(), cx);
    this.store
        .dispatch(Msg::WorkspaceOverview(WorkspaceOverviewMsg::Sync(action)));
    cx.notify();
}

fn open(
    this: &mut PopoverHost,
    path: &Path,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    if let Some(tab) = this.state.repos.iter().find(|r| r.spec.workdir == path) {
        activate_row(this, tab.id, window, cx);
    } else {
        crate::app::open_repository_from_view(
            cx,
            window.window_handle().window_id(),
            path.to_owned(),
        );
        this.close_popover(cx);
    }
}

pub(super) fn key_down(
    this: &mut PopoverHost,
    event: &gpui::KeyDownEvent,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let Some(sync) = this.state.workspace_overview.sync.clone() else {
        return;
    };
    let review = &mut this.workspace_overview.review;
    let lines = review.list(&sync);
    let at = review.selected;
    let Some(&line) = lines.get(at) else {
        return;
    };
    let key = event.keystroke.key.as_str();
    match key {
        "left" | "right" => choose_group(this, line.group, key == "right", window, cx),
        "enter" => open(
            this,
            line.path(&sync.repositories[line.group]).0,
            window,
            cx,
        ),
        "space" | " " => {
            if let Some(action) = line.toggle(&sync) {
                dispatch(this, action, window, cx);
            }
        }
        "up" | "down" | "home" | "end" => {
            let next = match key {
                "up" => at.saturating_sub(1),
                "down" => (at + 1).min(lines.len() - 1),
                "home" => 0,
                _ => lines.len() - 1,
            };
            let line = lines[next];
            review.focus = Some((sync.repositories[line.group].id, line.item));
            review.table.reveal(next);
            window.focus(this.tab_scope.container(), cx);
            cx.notify();
        }
        _ => return,
    }
    cx.stop_propagation();
}

fn back(l: Layout, sync: &WorkspaceSync, cx: &mut gpui::Context<PopoverHost>) -> Div {
    let generation = sync.generation;
    div().when(!sync.running(), |d| {
        d.child(
            components::Button::new("workspace_sync_back", "Back")
                .style(components::ButtonStyle::Subtle)
                .on_click(l.theme, cx, move |host, _, window, cx| {
                    dispatch(host, SyncAction::Back { generation }, window, cx)
                })
                .gitcomet_overlay_tooltip(l.theme, "Back to repositories".into()),
        )
    })
}

fn apply(
    this: &mut PopoverHost,
    sync: &WorkspaceSync,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let paths = sync
        .selected()
        .flat_map(|plan| plan.worktrees.iter().cloned())
        .collect::<Vec<_>>();
    let unsaved = crate::app::filesystem_unsaved_buffer_paths(&paths, cx);
    dispatch(
        this,
        SyncAction::Apply {
            generation: sync.generation,
            selected: sync.selected_rows(),
            unsaved,
        },
        window,
        cx,
    );
}

fn footer(
    l: Layout,
    sync: &Arc<WorkspaceSync>,
    confirmation: Option<(String, String)>,
    cx: &mut gpui::Context<PopoverHost>,
) -> Div {
    let generation = sync.generation;
    let theme = l.theme;
    let footer = l.footer().child(l.close(cx));
    if sync.running() {
        return footer.child(
            components::Button::new("workspace_sync_cancel", "Cancel")
                .style(components::ButtonStyle::Outlined)
                .disabled_when(sync.cancelled, "Finishing work in progress.")
                .on_click(theme, cx, move |host, _, window, cx| {
                    dispatch(host, SyncAction::Cancel { generation }, window, cx)
                })
                .when(!sync.cancelled, |button| {
                    button.gitcomet_overlay_tooltip(
                        theme,
                        "Skip pending work and finish any update already writing files".into(),
                    )
                }),
        );
    }
    let Some((label, detail)) = confirmation else {
        return footer.child(
            components::Button::new("workspace_sync_again", "Preview again")
                .style(components::ButtonStyle::Filled)
                .on_click(theme, cx, |host, _, window, cx| {
                    dispatch(host, SyncAction::Preview, window, cx)
                }),
        );
    };
    let empty = sync.selected().next().is_none();
    let reviewed = Arc::clone(sync);
    let summary = l
        .muted()
        .text_right()
        .id("workspace_sync_confirmation")
        .debug_selector(|| "workspace_sync_confirmation".into())
        .gitcomet_overlay_tooltip(theme, detail.clone().into())
        .child(detail.clone());
    let apply = components::Button::new("workspace_sync_apply", label)
        .style(components::ButtonStyle::Filled)
        .disabled_when(empty, "Select an action to continue.")
        .on_click(theme, cx, move |host, _, window, cx| {
            apply(host, &reviewed, window, cx)
        })
        .when(!empty, |button| {
            button.gitcomet_overlay_tooltip(theme, detail.into())
        });
    if l.stacked {
        return div()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .justify_center()
            .gap(l.scale.px(4.))
            .child(summary.px(l.inset).w_full())
            .child(footer.child(apply));
    }
    footer.child(summary.flex_1()).child(apply)
}

pub(super) fn panel(
    this: &mut PopoverHost,
    l: Layout,
    sync: Arc<WorkspaceSync>,
    cx: &mut gpui::Context<PopoverHost>,
) -> Div {
    let review = &mut this.workspace_overview.review;
    if review.generation != sync.generation {
        *review = Review {
            generation: sync.generation,
            ..Review::default()
        };
    }
    let lines = review.list(&sync);
    let count = lines.len();
    let confirmation = (sync.phase == SyncPhase::Review
        && sync.entries().any(|(plan, _)| selectable(plan)))
    .then(|| presentation::confirmation(&sync, l.stacked));
    let l = l.fit_rows(
        count,
        rows::Columns::extra_height(l),
        confirmation.is_some(),
    );
    let columns = rows::Columns::new(l);
    let choice = columns.select_all(&sync, cx);
    let (leading, header) = if l.short {
        (Some(choice), None)
    } else {
        (None, Some(columns.header(&sync, choice)))
    };
    let title = l.title(presentation::subtitle(&sync), back(l, &sync, cx), leading);
    let footer = footer(l, &sync, confirmation, cx);
    let body = review
        .table
        .rows(l.theme, count, cx, move |host, index, cx| {
            columns.render(host, &sync, lines[index], index, cx)
        });
    l.frame(title, header, body, footer)
}
