use super::presentation::{self, Description, Tone};
use super::{
    CheckState, Item, Layout, Line, PopoverHost, Selection, SyncAction, SyncPhase, SyncRepository,
    WorkspaceSync, checkbox_mark, choose_group, components, dispatch, path_name,
};
use crate::kit::interaction as controls;
use crate::view::components::ControlInteractionExt as _;
use crate::view::path_display::home_relative_display;
use gitcomet_ui_kit::tooltip::GitCometTooltipExt as _;
use gpui::prelude::*;
use gpui::{AnyElement, ClickEvent, Div, FontWeight, Pixels, SharedString, div, px};
use std::path::Path;

const CHEVRON: f32 = 14.;
const CHEVRON_GAP: f32 = 8.;

#[derive(Clone, Copy)]
pub(super) struct Columns {
    l: Layout,
    branch: Pixels,
    worktree: Pixels,
    status_width: Pixels,
    open: Pixels,
    mark: Pixels,
}

impl Columns {
    pub fn new(l: Layout) -> Self {
        let scale = l.scale;
        let mark = scale.px(24.);
        let open = if l.narrow {
            scale.ui_text(68.)
        } else {
            scale.ui_text(143.)
        };
        let available = (l.width - l.inset * 2. - mark - open - l.gap * 2.).max(px(0.));
        let branch = if l.stacked {
            available
        } else if l.narrow {
            available * 0.44
        } else {
            available * 0.3
        };
        let worktree = if l.narrow { px(0.) } else { available * 0.27 };
        let status_width = available - branch - worktree - l.gap * if l.narrow { 1. } else { 2. };
        Self {
            l,
            branch,
            worktree,
            status_width,
            open,
            mark,
        }
    }

    fn indent(self) -> Pixels {
        self.l.scale.px(CHEVRON) + self.l.scale.px(CHEVRON_GAP)
    }

    pub fn height(self) -> Pixels {
        self.l.row_height()
            + if self.l.stacked {
                self.l.scale.ui_text(58.)
            } else if self.l.narrow {
                self.l.scale.ui_text(19.)
            } else {
                px(0.)
            }
    }

    fn checkbox(
        self,
        id: String,
        label: String,
        selection: Selection,
        action: Option<SyncAction>,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Div {
        let l = self.l;
        let cell = div()
            .flex()
            .flex_none()
            .w(self.mark)
            .items_center()
            .justify_center();
        let Some(action) = action.filter(|_| selection.available > 0) else {
            return cell;
        };
        let state = if selection.selected == 0 {
            CheckState::Clear
        } else if selection.selected == selection.available {
            CheckState::Checked
        } else {
            CheckState::Mixed
        };
        let toggled = match state {
            CheckState::Clear => gpui::Toggled::False,
            CheckState::Checked => gpui::Toggled::True,
            CheckState::Mixed => gpui::Toggled::Mixed,
        };
        let mark = checkbox_mark(state, l.theme, cx);
        cell.child(
            div()
                .id(SharedString::from(id.clone()))
                .debug_selector(move || id)
                .role(gpui::Role::CheckBox)
                .aria_label(label.clone())
                .aria_toggled(toggled)
                .size(self.mark)
                .flex()
                .items_center()
                .justify_center()
                .rounded(l.scale.px(4.))
                .gitcomet_overlay_tooltip(l.theme, label.into())
                .control_interaction(
                    controls::InteractionStyle::new(l.theme).hover(
                        gpui::StyleRefinement::default().bg(l
                            .theme
                            .colors
                            .interaction
                            .hover_background),
                    ),
                    controls::InteractionState::default(),
                )
                .child(mark)
                .on_activate(
                    false,
                    controls::ControlActivation::Nested,
                    cx.listener(move |host, _: &ClickEvent, window, cx| {
                        dispatch(host, action.clone(), window, cx);
                    }),
                ),
        )
    }

    fn layout(
        self,
        branch: impl IntoElement,
        worktree: impl IntoElement,
        status: impl IntoElement,
        heading: bool,
    ) -> Div {
        let l = self.l;
        let left = div()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .pl(self.indent())
            .when(!l.stacked, |d| d.w(self.branch).flex_none())
            .when(l.stacked, |d| d.w_full())
            .child(branch);
        let mut content = div()
            .min_w(px(0.))
            .flex_1()
            .flex()
            .gap(l.gap)
            .items_center();
        if l.narrow {
            let left = left.when(!heading, |d| d.child(worktree));
            if l.stacked {
                return content
                    .flex_col()
                    .items_start()
                    .gap(l.scale.px(3.))
                    .child(left)
                    .when(!heading, |d| {
                        d.child(div().w_full().pl(self.indent()).child(status))
                    });
            }
            content = content.child(left);
        } else {
            content = content.child(left).child(
                div()
                    .w(self.worktree)
                    .flex_none()
                    .overflow_hidden()
                    .child(worktree),
            );
        }
        content.child(div().flex_1().min_w(px(0.)).child(status))
    }

    pub fn header(self, sync: &WorkspaceSync, cx: &mut gpui::Context<PopoverHost>) -> Div {
        let l = self.l;
        let loading = matches!(sync.phase, SyncPhase::Discovering | SyncPhase::Previewing);
        let action = (sync.phase == SyncPhase::Review).then_some(SyncAction::ToggleSafe {
            generation: sync.generation,
            repo_id: None,
        });
        let choice = self.checkbox(
            "workspace_sync_toggle_all".into(),
            "Select or clear safe tracked branches in all repositories".into(),
            sync.safe_selection(None),
            action,
            cx,
        );
        let headings = self.layout(
            div()
                .truncate()
                .debug_selector(|| "workspace_sync_heading_branch".into())
                .child(if loading {
                    "Repository"
                } else if l.stacked {
                    "Branch and status"
                } else {
                    "Branch / Upstream"
                }),
            div()
                .truncate()
                .child(if loading { "" } else { "Worktree" }),
            div()
                .truncate()
                .debug_selector(|| "workspace_sync_heading_status".into())
                .child(if sync.phase == SyncPhase::Finished {
                    "Result"
                } else {
                    "Status"
                }),
            true,
        );
        l.heading()
            .child(choice)
            .child(headings)
            .child(div().w(self.open).flex_none().text_center().child("Open"))
    }

    fn open_button(
        self,
        line: Line,
        repo: &SyncRepository,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Div {
        let l = self.l;
        let (path, worktree) = line.path(repo);
        let label = if worktree {
            "Open worktree"
        } else {
            "Open repository"
        };
        let path = path.to_owned();
        let id = match line.item {
            Item::Branch(i) => format!("workspace_sync_open_{}_{i}", repo.id.0),
            Item::Group => format!("workspace_sync_open_repo_{}", repo.id.0),
            Item::Issue(i) => format!("workspace_sync_open_issue_{}_{i}", repo.id.0),
            Item::Worktree(i, j) => format!("workspace_sync_open_worktree_{}_{i}_{j}", repo.id.0),
        };
        let tooltip = format!("{label}\n{}", path.display());
        let open = components::Button::new(id, if l.narrow { "Open" } else { label })
            .style(components::ButtonStyle::Subtle)
            .on_click(l.theme, cx, move |host, _, window, cx| {
                super::open(host, &path, window, cx)
            })
            .w_full()
            .gitcomet_overlay_tooltip(l.theme, tooltip.into())
            .aria_label(label);
        div().flex_none().w(self.open).child(open)
    }

    pub fn render(
        self,
        host: &mut PopoverHost,
        sync: &WorkspaceSync,
        line: Line,
        index: usize,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> AnyElement {
        let l = self.l;
        let repo = &sync.repositories[line.group];
        let selected = host.workspace_overview.review.selected == index;
        let base = l
            .band()
            .h(self.height())
            .overflow_hidden()
            .when(line.item == Item::Group, |d| {
                d.bg(l.theme.colors.surface.chrome)
            })
            .when(selected, |d| {
                d.bg(l.theme.colors.interaction.selected_background)
            })
            .border_b_1()
            .border_color(l.theme.colors.stroke.subtle);
        let row = match line.item {
            Item::Group => self.group(base, host, sync, line, cx),
            Item::Branch(i) => self.branch_row(base, host, sync, line, i, cx),
            Item::Issue(i) | Item::Worktree(i, _) => {
                let preview = repo
                    .preview()
                    .expect("only reviewed repositories have detail rows");
                let (path, _) = line.path(repo);
                let label = match line.item {
                    Item::Issue(_) => preview.issues[i].reason.clone(),
                    _ => format!("Another checkout of {}", preview.branches[i].name),
                };
                base.child(div().w(self.mark).flex_none()).child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .pl(self.indent())
                        .id(SharedString::from(format!("workspace_sync_note_{index}")))
                        .gitcomet_overlay_tooltip(l.theme, label.clone().into())
                        .child(
                            l.line(13.)
                                .debug_selector(move || {
                                    format!("workspace_sync_note_label_{index}")
                                })
                                .text_color(l.theme.colors.status.warning.foreground)
                                .child(label),
                        )
                        .child(l.muted().child(home_relative_display(path))),
                )
            }
        };
        row.child(self.open_button(line, repo, cx))
            .into_any_element()
    }

    fn group(
        self,
        base: Div,
        host: &PopoverHost,
        sync: &WorkspaceSync,
        line: Line,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Div {
        let l = self.l;
        let repo = &sync.repositories[line.group];
        let id = repo.id.0;
        let path = &repo.representative().workdir;
        let status = presentation::group_status(repo, sync.phase);
        let failed = matches!(
            repo.stage,
            gitcomet_state::workspace_sync::RepositoryStage::Failed(_)
        );
        let collapsed = host.workspace_overview.review.collapsed.contains(&repo.id);
        let toggle = self.checkbox(
            format!("workspace_sync_toggle_group_{id}"),
            format!(
                "Select or clear safe tracked branches in {}",
                path_name(path)
            ),
            repo.safe_selection(),
            line.toggle(sync),
            cx,
        );
        let title = div()
            .min_w(px(0.))
            .flex_1()
            .flex()
            .flex_col()
            .child(
                l.line(14.)
                    .font_weight(FontWeight::SEMIBOLD)
                    .debug_selector(move || format!("workspace_sync_group_name_{id}"))
                    .child(path_name(path)),
            )
            .child(l.muted().child(home_relative_display(path)));
        let note = l
            .line(12.)
            .debug_selector(move || format!("workspace_sync_group_note_{id}"))
            .text_color(if failed {
                l.theme.colors.status.danger.foreground
            } else {
                l.theme.colors.foreground.secondary
            })
            .child(status.clone());
        let expand = !matches!(sync.phase, SyncPhase::Discovering | SyncPhase::Previewing)
            && repo
                .preview()
                .is_some_and(|p| !p.branches.is_empty() || !p.issues.is_empty());
        let icon = if collapsed {
            "icons/chevron_right.svg"
        } else {
            "icons/chevron_down.svg"
        };
        let mut label = div()
            .min_w(px(0.))
            .flex_1()
            .flex()
            .items_center()
            .gap(l.scale.px(CHEVRON_GAP))
            .when(!expand, |d| {
                d.child(div().flex_none().w(l.scale.px(CHEVRON)))
            })
            .when(expand, |d| {
                d.child(crate::view::icons::svg_icon(
                    icon,
                    l.theme.colors.foreground.secondary,
                    l.scale.px(CHEVRON),
                ))
            })
            .child(title);
        if l.stacked {
            label = div()
                .flex()
                .flex_col()
                .min_w(px(0.))
                .flex_1()
                .child(label.w_full().flex_none())
                .child(note.pl(self.indent()));
        } else {
            label = label.child(note.w(self.status_width).flex_none());
        }
        let details = label
            .id(SharedString::from(format!("workspace_sync_group_{id}")))
            .debug_selector(move || format!("workspace_sync_group_{id}"))
            .gitcomet_overlay_tooltip(l.theme, format!("{}\n{status}", path.display()).into())
            .when(expand, |d| {
                d.role(gpui::Role::Button)
                    .aria_expanded(!collapsed)
                    .cursor_pointer()
                    .on_activate(
                        false,
                        controls::ControlActivation::Action,
                        cx.listener(move |host, _: &ClickEvent, window, cx| {
                            choose_group(host, line.group, collapsed, window, cx)
                        }),
                    )
            });
        base.child(toggle).child(details)
    }
}

impl Columns {
    fn branch_row(
        self,
        base: Div,
        host: &PopoverHost,
        sync: &WorkspaceSync,
        line: Line,
        i: usize,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Div {
        let l = self.l;
        let repo = &sync.repositories[line.group];
        let id = repo.id.0;
        let plan = &repo
            .preview()
            .expect("only reviewed repositories have branches")
            .branches[i];
        let row = &repo.rows[i];
        let action = line.toggle(sync);
        let description = presentation::describe(plan, row, sync.phase, repo.applying == Some(i));
        let tooltip = description.tooltip();
        let check_label = format!("{} · {}", plan.name, description.title);
        let choice = self.checkbox(
            format!("workspace_sync_choice_{id}_{i}"),
            check_label,
            Selection {
                selected: usize::from(row.selected),
                available: 1,
            },
            action.clone(),
            cx,
        );
        let upstream = plan
            .upstream
            .as_ref()
            .map(|u| format!("{}/{}", u.remote, u.branch))
            .unwrap_or_else(|| "—".into());
        let name = div()
            .flex()
            .flex_col()
            .min_w(px(0.))
            .w_full()
            .id(SharedString::from(format!("workspace_sync_name_{id}_{i}")))
            .gitcomet_overlay_tooltip(l.theme, format!("{}\n{upstream}", plan.name).into())
            .child(
                l.line(14.)
                    .font_weight(FontWeight::MEDIUM)
                    .debug_selector(move || format!("workspace_sync_branch_name_{id}_{i}"))
                    .child(plan.name.clone()),
            )
            .child(l.muted().child(upstream));
        let worktree = self.worktree(plan.worktrees.first().map(|p| p.as_path()), host, id, i);
        let status = self.status(description, id, i);
        let content = self
            .layout(name, worktree, status, false)
            .id(SharedString::from(format!(
                "workspace_sync_branch_{id}_{i}"
            )))
            .debug_selector(move || format!("workspace_sync_branch_{id}_{i}"))
            .gitcomet_overlay_tooltip(l.theme, tooltip.into())
            .when_some(action, |d, action| {
                d.cursor_pointer()
                    .control_interaction(
                        controls::InteractionStyle::new(l.theme).hover(
                            gpui::StyleRefinement::default().bg(l
                                .theme
                                .colors
                                .interaction
                                .hover_background),
                        ),
                        controls::InteractionState::default(),
                    )
                    .on_activate(
                        false,
                        controls::ControlActivation::PreserveFocus,
                        cx.listener(move |host, _: &ClickEvent, window, cx| {
                            dispatch(host, action.clone(), window, cx)
                        }),
                    )
            });
        base.debug_selector(move || format!("workspace_sync_line_{id}_{i}"))
            .child(choice)
            .child(content)
    }

    fn worktree(self, path: Option<&Path>, host: &PopoverHost, id: u64, i: usize) -> AnyElement {
        let l = self.l;
        let Some(path) = path else {
            return l.muted().child("Not checked out").into_any_element();
        };
        let outside = !host
            .state
            .repos
            .iter()
            .any(|repo| repo.spec.workdir == path);
        let place = if outside {
            "Outside workspace"
        } else {
            "Checked out"
        };
        let label = home_relative_display(path);
        let content = if l.narrow {
            l.muted().child(format!("{place} · {label}"))
        } else {
            div()
                .w_full()
                .flex()
                .flex_col()
                .child(l.line(13.).child(place))
                .child(l.muted().child(label))
        };
        content
            .id(SharedString::from(format!(
                "workspace_sync_worktree_{id}_{i}"
            )))
            .gitcomet_overlay_tooltip(l.theme, path.display().to_string().into())
            .into_any_element()
    }

    fn status(self, description: Description, id: u64, i: usize) -> Div {
        let l = self.l;
        let colors = l.theme.colors;
        let color = match description.tone {
            Tone::Quiet => colors.foreground.secondary,
            Tone::Ready => colors.status.success.foreground,
            Tone::Choice => colors.accent.foreground,
            Tone::Warning => colors.status.warning.foreground,
            Tone::Error => colors.status.danger.foreground,
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w(px(0.))
            .debug_selector(move || format!("workspace_sync_status_{id}_{i}"))
            .child(
                l.line(13.)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color)
                    .child(description.title),
            )
            .when(!description.detail.is_empty(), |d| {
                d.child(l.muted().child(description.detail))
            })
    }
}
