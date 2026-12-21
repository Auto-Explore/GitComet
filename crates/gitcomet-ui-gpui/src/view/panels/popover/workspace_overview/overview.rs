use super::{
    Layout, NO_REPOSITORIES, OverviewRow, OverviewSort, PopoverHost, PopoverKind, RowState,
    WorkspaceOverviewMsg, activate_row, components, counts_label, dirty_label, header,
    last_fetch_label, pull_unavailable, review, row_button, rows, upstream_unavailable,
};
use crate::kit::interaction as controls;
use crate::view::components::ControlInteractionExt as _;
use gitcomet_core::services::PullMode;
use gitcomet_state::msg::Msg;
use gitcomet_ui_kit::tooltip::GitCometTooltipExt as _;
use gpui::prelude::*;
use gpui::{ClickEvent, FontWeight, Pixels, SharedString, Window, div, px};
use std::time::SystemTime;

#[derive(Clone, Copy)]
struct Columns {
    layout: Layout,
    tracking: Pixels,
    changes: Pixels,
    fetched: Pixels,
    actions: Pixels,
}

impl Columns {
    fn new(layout: Layout) -> Self {
        let scale = layout.scale;
        let tracking = scale.ui_text(116.);
        let changes = scale.ui_text(88.);
        let fetched = scale.ui_text(174.);
        let actions = scale.ui_text(170.) + scale.px(72.);
        Self {
            layout,
            tracking,
            changes,
            fetched,
            actions,
        }
    }

    fn header(self) -> gpui::Div {
        let l = self.layout;
        let heading = l
            .heading()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .debug_selector(|| "workspace_heading_repository".into())
                    .child(if l.stacked {
                        "Repository"
                    } else {
                        "Repository / Branch"
                    }),
            )
            .child(
                div()
                    .w(self.tracking)
                    .flex_none()
                    .debug_selector(|| "workspace_heading_tracking".into())
                    .child("Tracking"),
            );
        if l.stacked {
            return heading;
        }
        let heading = heading.child(div().w(self.changes).flex_none().child("Changes"));
        if l.narrow {
            return heading;
        }
        heading
            .child(
                div()
                    .w(self.fetched)
                    .flex_none()
                    .debug_selector(|| "workspace_heading_last_fetch".into())
                    .child("Last fetch"),
            )
            .child(
                div()
                    .w(self.actions)
                    .flex_none()
                    .text_center()
                    .child("Actions"),
            )
    }

    fn height(self) -> Pixels {
        let l = self.layout;
        let extra = if l.narrow {
            components::control_height(l.scale) + l.scale.px(6.)
        } else {
            px(0.)
        };
        let last = if l.stacked {
            l.scale.ui_text(18.)
        } else {
            px(0.)
        };
        l.row_height() + extra + last
    }

    fn content(
        self,
        row: &OverviewRow,
        index: usize,
        now: SystemTime,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> gpui::Div {
        let l = self.layout;
        let theme = l.theme;
        let name = super::path_name(&row.path);
        let branch = row.branch.as_deref().unwrap_or("—");
        let primary = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .debug_selector(move || format!("workspace_repository_{index}"))
            .id(SharedString::from(format!("workspace_detail_{index}")))
            .gitcomet_overlay_tooltip(theme, format!("{}\n{branch}", row.path.display()).into())
            .child(l.line(14.).font_weight(FontWeight::MEDIUM).child(name))
            .child(l.muted().child(branch.to_owned()));
        let mut tracking = div()
            .flex()
            .items_center()
            .gap(l.scale.px(4.))
            .text_color(
                if matches!(row.state, RowState::Tracking) && row.behind() == 0 {
                    theme.colors.foreground.secondary
                } else {
                    theme.colors.foreground.primary
                },
            )
            .child(l.line(13.).child(counts_label(row)));
        if let Some(reason) = row.state.reason() {
            tracking = tracking.child(
                div()
                    .id(SharedString::from(format!(
                        "workspace_overview_reason_{}",
                        row.repo_id.0
                    )))
                    .flex_none()
                    .text_size(l.scale.ui_text(12.))
                    .gitcomet_overlay_tooltip(theme, reason.to_owned().into())
                    .child("ⓘ"),
            );
        }
        let status = div()
            .w(self.tracking)
            .flex_none()
            .flex()
            .flex_col()
            .debug_selector(move || format!("workspace_tracking_{index}"))
            .child(tracking)
            .when(l.stacked, |d| {
                d.child(
                    l.muted()
                        .child(dirty_label(row).unwrap_or_else(|| "—".into())),
                )
            });
        let left = div()
            .flex()
            .items_center()
            .gap(l.gap)
            .min_w(px(0.))
            .flex_1()
            .child(primary)
            .child(status)
            .when(!l.stacked, |d| {
                d.child(
                    l.line(13.)
                        .w(self.changes)
                        .flex_none()
                        .text_color(theme.colors.foreground.secondary)
                        .child(dirty_label(row).unwrap_or_else(|| "—".into())),
                )
            });
        let label = last_fetch_label(row, now);
        let last = l
            .muted()
            .debug_selector(move || format!("workspace_last_fetch_{index}"))
            .id(SharedString::from(format!(
                "workspace_last_tooltip_{index}"
            )))
            .gitcomet_overlay_tooltip(theme, label.clone().into())
            .child(label);
        let actions = actions(row, index, self, cx);
        let block = div().flex().w_full().items_center().gap(l.gap);
        if !l.narrow {
            return block
                .child(left)
                .child(last.w(self.fetched).flex_none())
                .child(actions);
        }
        let lines = div()
            .flex()
            .flex_col()
            .w_full()
            .gap(l.scale.px(3.))
            .child(left.w_full().flex_none());
        if l.stacked {
            lines.child(last).child(actions)
        } else {
            lines.child(block.child(last.flex_1()).child(actions))
        }
    }
}

fn actions(
    row: &OverviewRow,
    index: usize,
    columns: Columns,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let branch = row.branch.clone();
    let repo_id = row.repo_id;
    let theme = columns.layout.theme;
    div()
        .flex()
        .items_center()
        .justify_between()
        .flex_none()
        .w(columns.actions)
        .debug_selector(move || format!("workspace_row_actions_{index}"))
        .child(row_button(
            format!("workspace_overview_fetch_{}", repo_id.0),
            "Fetch",
            (row.fetching || row.queued).then_some("Already fetching."),
            theme,
            cx,
            move |this, _, cx| {
                this.store
                    .dispatch(Msg::WorkspaceOverview(WorkspaceOverviewMsg::Fetch {
                        repo_id,
                    }));
                cx.notify();
            },
        ))
        .child(row_button(
            format!("workspace_overview_pull_{}", repo_id.0),
            "Pull",
            pull_unavailable(row),
            theme,
            cx,
            move |this, window, cx| {
                this.close_popover_and_restore_focus(window, cx);
                this.store.dispatch(Msg::Pull {
                    repo_id,
                    mode: PullMode::FastForwardOnly,
                });
            },
        ))
        .child(row_button(
            format!("workspace_overview_upstream_{}", repo_id.0),
            "Set upstream",
            upstream_unavailable(row),
            theme,
            cx,
            move |this, window, cx| {
                if let Some(branch) = branch.clone() {
                    this.open_popover_centered(
                        PopoverKind::upstream_picker(repo_id, branch),
                        window,
                        cx,
                    );
                }
            },
        ))
}

fn row_element(
    row: &OverviewRow,
    index: usize,
    selected: bool,
    now: SystemTime,
    columns: Columns,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::AnyElement {
    let repo_id = row.repo_id;
    let theme = columns.layout.theme;
    columns
        .layout
        .band()
        .id(SharedString::from(format!(
            "workspace_overview_row_{}",
            repo_id.0
        )))
        .debug_selector(move || format!("workspace_overview_row_{index}"))
        .h(columns.height())
        .rounded(px(theme.radii.control))
        .when(selected, |d| {
            d.bg(theme.colors.interaction.selected_background)
        })
        .control_interaction(
            controls::InteractionStyle::new(theme).hover(
                gpui::StyleRefinement::default().bg(theme.colors.interaction.hover_background),
            ),
            controls::InteractionState::default(),
        )
        .child(columns.content(row, index, now, cx))
        .on_activate(
            false,
            controls::ControlActivation::Action,
            cx.listener(move |this, _: &ClickEvent, window, cx| {
                activate_row(this, repo_id, window, cx)
            }),
        )
        .into_any_element()
}

pub(super) fn panel(
    this: &mut PopoverHost,
    window: &Window,
    l: Layout,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = l.theme;
    let sort = this.workspace_overview.sort;
    let listed = rows(&this.state, sort);
    this.workspace_overview.restore_selection(&listed);
    let count = listed.len();
    let now = SystemTime::now();
    let columns = Columns::new(l);
    let fetch = this.state.workspace_overview.fetch.as_ref();
    let fetching = fetch.is_some();
    let cancelling = fetch.is_some_and(|fetch| fetch.cancelling);
    let sort_toggle = components::Button::new(
        "workspace_overview_sort",
        match (l.stacked, sort) {
            (true, OverviewSort::NeedsAttention) => "Attention",
            (_, OverviewSort::TabOrder) => "Tab order",
            (_, OverviewSort::NeedsAttention) => "Needs attention first",
        },
    )
    .style(components::ButtonStyle::Subtle)
    .tooltip("Change the order of the rows")
    .on_click(theme, cx, |this, _, window, cx| {
        let state = &mut this.workspace_overview;
        state.sort = match state.sort {
            OverviewSort::TabOrder => OverviewSort::NeedsAttention,
            OverviewSort::NeedsAttention => OverviewSort::TabOrder,
        };
        state.reset();
        window.focus(this.tab_scope.container(), cx);
        cx.notify();
    });
    let summary = header(this, count);
    let subtitle =
        crate::workspaces::borrow_workspace_for_window(cx, window.window_handle().window_id())
            .map_or_else(
                || summary.clone(),
                |workspace| format!("{} · {summary}", workspace.display_name()),
            );
    let title = l.title(subtitle, sort_toggle);
    let body = this
        .workspace_overview
        .table
        .rows(theme, count, cx, move |host, index, cx| {
            let selected = host
                .workspace_overview
                .selected
                .min(count.saturating_sub(1));
            row_element(&listed[index], index, index == selected, now, columns, cx)
        });
    let action = if fetching {
        components::Button::new("workspace_overview_cancel", "Cancel")
            .style(components::ButtonStyle::Outlined)
            .disabled_reason(cancelling.then_some("Finishing the fetches already running."))
            .on_click(theme, cx, |this, _, window, cx| {
                window.focus(this.tab_scope.container(), cx);
                this.store
                    .dispatch(Msg::WorkspaceOverview(WorkspaceOverviewMsg::CancelFetch));
                cx.notify();
            })
            .when(!cancelling, |b| {
                b.gitcomet_overlay_tooltip(theme, "Skip the repositories not yet started".into())
            })
    } else {
        components::Button::new("workspace_overview_fetch_all", "Fetch all")
            .style(components::ButtonStyle::Outlined)
            .disabled_reason((count == 0).then_some(NO_REPOSITORIES))
            .on_click(theme, cx, |this, _, window, cx| {
                window.focus(this.tab_scope.container(), cx);
                this.store
                    .dispatch(Msg::WorkspaceOverview(WorkspaceOverviewMsg::FetchAll));
                cx.notify();
            })
            .when(count > 0, |b| {
                b.gitcomet_overlay_tooltip(
                    theme,
                    "Use each repository’s fetch and pruning settings without pulling".into(),
                )
            })
    };

    let actions = div()
        .flex()
        .items_center()
        .gap(l.scale.px(8.))
        .child(action)
        .when(!fetching, |d| {
            d.child(
                components::Button::new(
                    "workspace_sync_preview",
                    if l.stacked {
                        "Update all…"
                    } else {
                        "Update all branches…"
                    },
                )
                .style(components::ButtonStyle::Filled)
                .disabled_when(count == 0, NO_REPOSITORIES)
                .on_click(theme, cx, |host, _, window, cx| {
                    review::dispatch(
                        host,
                        gitcomet_state::workspace_sync::SyncAction::Preview,
                        window,
                        cx,
                    )
                })
                .when(count > 0, |b| {
                    b.gitcomet_overlay_tooltip(
                        theme,
                        "Fetch and review every local branch and linked worktree before updating"
                            .into(),
                    )
                }),
            )
        });
    let footer = l.footer().child(l.close(cx)).child(actions);
    l.frame(
        title,
        columns.header(),
        body,
        footer,
        columns.height() * count as f32,
    )
}
