//! The dialog's layout: the query row, the scope controls, the status line and
//! the result list.

use super::DeepSearchView;
use super::rows::ROW_HEIGHT_PX;
use crate::kit::click::PointerClickExt as _;
use crate::kit::focus_order::TabScopeExt as _;
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::kit::{Scrollbar, ScrollbarAxis};
use crate::theme::AppTheme;
use crate::ui_scale;
use crate::view::{components, restrict_scroll_to_vertical_axis};
use gitcomet_core::deep_search::{DeepSearchReach, DeepSearchSource, DeepSearchSources};
use gitcomet_state::deep_search::DeepSearchStatus;
use gpui::prelude::*;
use gpui::{
    AnyElement, FontWeight, MouseButton, MouseDownEvent, SharedString, Window, div, px,
    uniform_list,
};

/// Rows the list shows before it scrolls.
const VISIBLE_ROWS: usize = 14;

/// The source toggles, in the order the search runs them.
const SOURCE_TOGGLES: [(DeepSearchSource, &str, &str); 4] = [
    (
        DeepSearchSource::Path,
        "Paths",
        "File paths in the worktree",
    ),
    (DeepSearchSource::Message, "Messages", "Commit messages"),
    (
        DeepSearchSource::Content,
        "Contents",
        "The contents of the worktree's files",
    ),
    (
        DeepSearchSource::Change,
        "Changes",
        "Lines commits added or removed. The slowest source: it runs when you press Enter",
    ),
];

fn flip_source(sources: &mut DeepSearchSources, source: DeepSearchSource) {
    let flag = match source {
        DeepSearchSource::Path => &mut sources.paths,
        DeepSearchSource::Message => &mut sources.messages,
        DeepSearchSource::Content => &mut sources.contents,
        DeepSearchSource::Change => &mut sources.changes,
    };
    *flag = !*flag;
}

/// "1,234" rather than "1234": counts run into the hundreds of thousands.
pub(in crate::view) fn grouped(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (ix, digit) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

impl DeepSearchView {
    /// What the status line says about the search.
    pub(super) fn status_text(&self) -> SharedString {
        if let Some(error) = &self.pattern_error {
            return format!("Invalid pattern: {error}").into();
        }
        let results = &self.search.results;
        let found = match results.hits {
            0 => "No matches".to_owned(),
            1 => "1 match".to_owned(),
            hits => format!(
                "{} matches in {} places",
                grouped(hits),
                grouped(results.groups)
            ),
        };
        match &self.search.status {
            DeepSearchStatus::Idle => {
                if self.text.is_empty() {
                    "Type to search. Enter also searches commit changes.".into()
                } else {
                    "Waiting…".into()
                }
            }
            DeepSearchStatus::Running => {
                let reading = self.search.current_source().map(|source| {
                    let progress = self.search.progress[source.index()];
                    let counted = progress
                        .and_then(|progress| {
                            progress.total.map(|total| {
                                format!(
                                    " {}/{}",
                                    grouped(progress.scanned as usize),
                                    grouped(total as usize)
                                )
                            })
                        })
                        .unwrap_or_default();
                    format!("Searching {}{counted}", source.label().to_lowercase())
                });
                let reading = match (reading, self.workspace_place()) {
                    (Some(reading), Some(place)) => Some(format!("{place} · {reading}")),
                    (reading, place) => reading.or(place),
                };
                match reading {
                    Some(reading) => format!("{reading} · {found}").into(),
                    None => found.into(),
                }
            }
            DeepSearchStatus::Done => {
                let partial = self
                    .search
                    .query
                    .as_ref()
                    .is_some_and(|query| !query.sources.changes && self.draft.sources.changes);
                if partial {
                    format!("{found} · Enter searches commit changes too").into()
                } else {
                    found.into()
                }
            }
            DeepSearchStatus::Cancelled => format!("Stopped · {found}").into(),
            DeepSearchStatus::Failed(error) => format!("Search failed: {error}").into(),
        }
    }

    /// Which repository a workspace search is reading: its folder and its
    /// place in the order.
    fn workspace_place(&self) -> Option<String> {
        let search = &self.search;
        if !search.is_workspace() {
            return None;
        }
        let name = search
            .current_target
            .as_deref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        Some(format!(
            "{name} ({} of {})",
            (search.targets_done + 1).min(search.targets),
            search.targets
        ))
    }

    fn render_query_row(&self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let theme = AppTheme::current(cx);
        let scale = ui_scale::UiScale::current(cx);
        let scaled_px = crate::ui_scale::scaler(scale);
        let options = self.draft.options;
        let toggle = |id: &'static str, label: &'static str, tooltip: &'static str, on: bool| {
            components::Button::new(id, label)
                .selected(on)
                .selected_bg(components::quick_search_selected_bg(theme))
                .style(components::ButtonStyle::Transparent)
                .tooltip(tooltip)
        };
        div()
            .w_full()
            .h(scaled_px(44.0))
            .flex()
            .items_center()
            .gap(scaled_px(4.0))
            .px(scaled_px(14.0))
            .border_b_1()
            .border_color(theme.colors.stroke.subtle)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(self.query_input.clone()),
            )
            .child(
                toggle(
                    "deep_search_match_case",
                    "Aa",
                    "Match case",
                    options.match_case,
                )
                .on_click(theme, cx, |this, _, window, cx| {
                    this.edit_draft(|d| d.options.match_case = !d.options.match_case, window, cx);
                }),
            )
            .child(
                toggle(
                    "deep_search_whole_word",
                    "W",
                    "Whole word",
                    options.whole_word,
                )
                .on_click(theme, cx, |this, _, window, cx| {
                    this.edit_draft(|d| d.options.whole_word = !d.options.whole_word, window, cx);
                }),
            )
            .child(
                toggle(
                    "deep_search_regex",
                    ".*",
                    "Regular expression",
                    options.regex,
                )
                .on_click(theme, cx, |this, _, window, cx| {
                    this.edit_draft(|d| d.options.regex = !d.options.regex, window, cx);
                }),
            )
            .into_any_element()
    }

    fn render_scope_row(&self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let theme = AppTheme::current(cx);
        let scale = ui_scale::UiScale::current(cx);
        let scaled_px = crate::ui_scale::scaler(scale);
        let sources = self.draft.sources;
        let history_only = self.draft.history_only();
        let history_button = components::Button::new("deep_search_history_only", "History only")
            .selected(history_only)
            .tooltip(
                "Search only commits: their messages and the lines they changed, not the \
                 worktree's current files",
            )
            .on_click(theme, cx, move |this, _, window, cx| {
                this.edit_draft(|d| d.set_history_only(!history_only), window, cx);
            });
        let source_buttons = SOURCE_TOGGLES.map(|(source, label, tooltip)| {
            let id: SharedString = format!("deep_search_source_{}", source.index()).into();
            components::Button::new(id, label)
                .selected(sources.includes(source))
                .tooltip(tooltip)
                .on_click(theme, cx, move |this, _, window, cx| {
                    this.edit_draft(|d| flip_source(&mut d.sources, source), window, cx);
                })
        });
        let reach = components::SegmentedControl::new("deep_search_reach")
            .segment(
                components::Segment::new("deep_search_reach_current", "This worktree")
                    .selected(self.draft.reach == DeepSearchReach::CurrentWorktree),
            )
            .segment(
                components::Segment::new("deep_search_reach_all", "All worktrees")
                    .selected(self.draft.reach == DeepSearchReach::AllWorktrees),
            )
            .segment(
                components::Segment::new("deep_search_reach_workspace", "Workspace")
                    .selected(self.draft.reach == DeepSearchReach::Workspace),
            )
            .render(theme, scale, cx, |this, ix, window, cx| {
                let reach = match ix {
                    0 => DeepSearchReach::CurrentWorktree,
                    1 => DeepSearchReach::AllWorktrees,
                    _ => DeepSearchReach::Workspace,
                };
                this.edit_draft(|d| d.reach = reach, window, cx);
            });
        let filters_label = if self.show_filters {
            "Hide filters"
        } else {
            "Filters"
        };
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(scaled_px(4.0))
            .px(scaled_px(14.0))
            .py(scaled_px(6.0))
            .child(history_button)
            .child(
                div()
                    .w(px(1.0))
                    .h(scaled_px(16.0))
                    .mx(scaled_px(4.0))
                    .bg(theme.colors.stroke.subtle),
            )
            .children(source_buttons)
            .child(div().flex_1())
            .child(reach)
            .child(
                components::Button::new("deep_search_filters", filters_label)
                    .selected(self.show_filters || self.draft.filters_changed())
                    .style(components::ButtonStyle::Transparent)
                    .on_click(theme, cx, |this, _, window, cx| {
                        this.show_filters = !this.show_filters;
                        this.refocus_query(window, cx);
                        cx.notify();
                    }),
            )
            .into_any_element()
    }

    fn render_filters(&self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let theme = AppTheme::current(cx);
        let scale = ui_scale::UiScale::current(cx);
        let scaled_px = crate::ui_scale::scaler(scale);
        let draft = &self.draft;
        let field = |input: gpui::Entity<components::TextInput>| {
            div()
                .flex_1()
                .min_w(scaled_px(160.0))
                .h(scaled_px(28.0))
                .flex()
                .items_center()
                .px(scaled_px(8.0))
                .rounded(px(theme.radii.row))
                .border_1()
                .border_color(theme.colors.stroke.subtle)
                .child(input)
        };
        let check = |id: &'static str, label: &'static str, on: bool| {
            components::checkbox(id, Some(label.into()), on.into(), false, theme, scale)
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(scaled_px(6.0))
            .px(scaled_px(14.0))
            .pb(scaled_px(8.0))
            .child(
                div()
                    .flex()
                    .gap(scaled_px(8.0))
                    .child(field(self.include_input.clone()))
                    .child(field(self.exclude_input.clone())),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(scaled_px(12.0))
                    .child(
                        check(
                            "deep_search_untracked",
                            "Untracked files",
                            draft.include_untracked,
                        )
                        .on_activate(
                            false,
                            controls::ControlActivation::Action,
                            cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                                this.edit_draft(
                                    |d| d.include_untracked = !d.include_untracked,
                                    window,
                                    cx,
                                );
                            }),
                        ),
                    )
                    .child(
                        check(
                            "deep_search_ignored",
                            "Ignored files",
                            draft.include_ignored,
                        )
                        .on_activate(
                            false,
                            controls::ControlActivation::Action,
                            cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                                this.edit_draft(
                                    |d| d.include_ignored = !d.include_ignored,
                                    window,
                                    cx,
                                );
                            }),
                        ),
                    )
                    .child(
                        check(
                            "deep_search_all_branches",
                            "History of all branches",
                            draft.all_branches,
                        )
                        .on_activate(
                            false,
                            controls::ControlActivation::Action,
                            cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                                this.edit_draft(|d| d.all_branches = !d.all_branches, window, cx);
                            }),
                        ),
                    )
                    .child(
                        check("deep_search_merges", "Merge commits", draft.include_merges)
                            .on_activate(
                                false,
                                controls::ControlActivation::Action,
                                cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                                    this.edit_draft(
                                        |d| d.include_merges = !d.include_merges,
                                        window,
                                        cx,
                                    );
                                }),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_status_row(&self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let theme = AppTheme::current(cx);
        let scale = ui_scale::UiScale::current(cx);
        let scaled_px = crate::ui_scale::scaler(scale);
        let failed = self.pattern_error.is_some()
            || matches!(self.search.status, DeepSearchStatus::Failed(_));
        let color = if failed {
            theme.colors.status.danger.foreground
        } else {
            theme.colors.foreground.secondary
        };
        let counts = &self.search.results.hits_by_source;
        let filters = DeepSearchSource::ALL
            .into_iter()
            .filter(|source| counts[source.index()] > 0)
            .map(|source| {
                let id: SharedString = format!("deep_search_filter_{}", source.index()).into();
                let label = format!(
                    "{} {}",
                    super::rows::short_source(source),
                    grouped(counts[source.index()])
                );
                let selected = self.source_filter == Some(source);
                components::Button::new(id, label)
                    .selected(selected)
                    .style(components::ButtonStyle::Transparent)
                    .tooltip(format!("Show only {}", source.label().to_lowercase()))
                    .on_click(theme, cx, move |this, _, window, cx| {
                        let filter = (!selected).then_some(source);
                        this.set_source_filter(filter, cx);
                        this.refocus_query(window, cx);
                    })
            })
            .collect::<Vec<_>>();
        let warnings = self.search.warnings.len();
        div()
            .debug_selector(|| "deep_search_status".to_string())
            .w_full()
            .min_h(scaled_px(30.0))
            .flex()
            .items_center()
            .gap(scaled_px(6.0))
            .px(scaled_px(14.0))
            .border_t_1()
            .border_b_1()
            .border_color(theme.colors.stroke.subtle)
            .when(self.running(), |row| {
                row.child(gitcomet_ui_kit::icons::svg_spinner(
                    "deep_search_spinner",
                    theme.colors.accent.foreground,
                    scaled_px(12.0),
                ))
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(theme.ui_text(12.0))
                    .text_color(color)
                    .child(self.status_text()),
            )
            .when(warnings > 0, |row| {
                let detail = self.search.warnings.join("\n");
                row.child(
                    components::Button::new("deep_search_warnings", format!("{warnings} skipped"))
                        .style(components::ButtonStyle::Transparent)
                        .tooltip(detail)
                        .render(theme, scale),
                )
            })
            .when(filters.len() > 1, |row| row.children(filters))
            .when(self.running(), |row| {
                row.child(
                    components::Button::new("deep_search_stop", "Stop")
                        .style(components::ButtonStyle::Transparent)
                        .on_click(theme, cx, |this, _, window, cx| {
                            this.cancel(cx);
                            this.refocus_query(window, cx);
                        }),
                )
            })
            .into_any_element()
    }

    /// Recent searches, for the empty dialog to run again.
    fn render_recent(&self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let theme = AppTheme::current(cx);
        let scaled_px = crate::ui_scale::scaler(ui_scale::UiScale::current(cx));
        let rows = self.recent().iter().enumerate().map(|(ix, text)| {
            let selected = self.selected == Some(ix);
            div()
                .id(("deep_search_recent", ix))
                .debug_selector(move || format!("deep_search_recent_{ix}"))
                .h(scaled_px(ROW_HEIGHT_PX))
                .w_full()
                .px(scaled_px(6.0))
                .child(
                    div()
                        .id(("deep_search_recent_fill", ix))
                        .h_full()
                        .w_full()
                        .flex()
                        .items_center()
                        .px(scaled_px(8.0))
                        .rounded(px(theme.radii.row))
                        .font_family(crate::view::UI_MONOSPACE_FONT_FAMILY)
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.primary)
                        .control_interaction(
                            controls::InteractionStyle::new(theme),
                            controls::InteractionState::default()
                                .selected(selected, theme.active_overlay()),
                        )
                        .child(div().truncate().child(text.clone())),
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                        this.run_recent(ix, window, cx);
                    }),
                )
        });
        div()
            .w_full()
            .py(scaled_px(4.0))
            .child(
                div()
                    .px(scaled_px(14.0))
                    .pb(scaled_px(2.0))
                    .text_size(theme.ui_text(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.colors.foreground.secondary)
                    .child("Recent searches"),
            )
            .children(rows)
            .into_any_element()
    }

    fn render_list(&self, cx: &mut gpui::Context<Self>) -> AnyElement {
        if self.showing_recent() {
            return self.render_recent(cx);
        }
        let theme = AppTheme::current(cx);
        let scaled_px = crate::ui_scale::scaler(ui_scale::UiScale::current(cx));
        let rows = self.rows.len();
        if rows == 0 {
            return div().h(scaled_px(8.0)).into_any_element();
        }
        let height = scaled_px(ROW_HEIGHT_PX) * rows.min(VISIBLE_ROWS) as f32 + scaled_px(8.0);
        let gutter = Scrollbar::visible_gutter(&self.scroll_handle, ScrollbarAxis::Vertical);
        let list = uniform_list("deep_search_list", rows, cx.processor(Self::render_rows))
            .h(height)
            .py(scaled_px(4.0))
            .pr(gutter)
            .track_scroll(&self.scroll_handle);
        let list = restrict_scroll_to_vertical_axis(list);
        div()
            .id("deep_search_list_container")
            .relative()
            .w_full()
            .h(height)
            .min_w(px(0.0))
            .child(list)
            .child(
                Scrollbar::new("deep_search_scrollbar", self.scroll_handle.clone()).render(theme),
            )
            .into_any_element()
    }
}

impl Render for DeepSearchView {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }
        let theme = AppTheme::current(cx);
        let scaled_px = crate::ui_scale::scaler(ui_scale::UiScale::current(cx));
        let width = scaled_px(820.0);
        let body = components::modal_surface(theme)
            .tab_scope(&self.tab_scope)
            .child(
                div()
                    .debug_selector(|| "deep_search_title".to_string())
                    .w_full()
                    .px(scaled_px(14.0))
                    .pt(scaled_px(12.0))
                    .text_size(theme.ui_text(14.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme.colors.foreground.primary)
                    .child("Deep search"),
            )
            .child(self.render_query_row(cx))
            .child(self.render_scope_row(cx))
            .when(self.show_filters, |body| {
                body.child(self.render_filters(cx))
            })
            .child(self.render_status_row(cx))
            .child(self.render_list(cx));
        let scrim = components::modal_scrim(theme)
            .id("deep_search_scrim")
            .on_pointer_click(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.close_and_notify_root(None, window, cx);
                }),
            );
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(scrim)
            .child(
                div()
                    .absolute()
                    .top(scaled_px(48.0))
                    .left_0()
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(div().w(width).max_w(width).child(body)),
            )
            .into_any_element()
    }
}
