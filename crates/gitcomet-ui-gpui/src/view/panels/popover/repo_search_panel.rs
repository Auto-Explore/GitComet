//! The Search repositories panel: one search box over the commit messages
//! and hashes of many repositories, results newest first, a read-only
//! preview of the selected commit, and Locate to reveal it in its tab.

use super::picker_nav::PickerNavKeys;
use super::{
    ConfirmDialog, PopoverHost, PopoverKind, PopoverWidthSpec, cancel_button_labeled, checkbox_row,
    popover_ui_scale,
};
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::kit::{Scrollbar, ScrollbarAxis};
use crate::theme::AppTheme;
use crate::view::components;
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use crate::view::repo_search::{
    DateRange, PARTIAL_RESULTS, SearchScope, build_query, known_repositories, summary_line,
};
use gitcomet_core::domain::CommitId;
use gitcomet_state::model::Loadable;
use gitcomet_state::msg::Msg;
use gitcomet_state::repo_search::{RepoSearchHit, RepoSearchMsg, RepoSearchStatus};
use gitcomet_state::session;
use gitcomet_text::date_time::{self, DateTimeFormat, Timezone};
use gitcomet_ui_kit::focus_order;
use gpui::{
    AnyElement, ClickEvent, Entity, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement as _, ParentElement as _, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window, div, px,
    uniform_list,
};
use std::collections::BTreeSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

const DIALOG_WIDTH_PX: f32 = 1000.0;
const DIALOG_HEIGHT_PX: f32 = 720.0;
const RESULTS_WIDTH_PX: f32 = 420.0;
const ROW_HEIGHT_PX: f32 = 48.0;
/// Typing searches once the keys stop for this long.
const TYPING_PAUSE: Duration = Duration::from_millis(450);
/// The most patch lines the preview draws.
const PATCH_LINE_LIMIT: usize = 4000;
pub(super) const WIDTH: PopoverWidthSpec = PopoverWidthSpec::range(480.0, 480.0, DIALOG_WIDTH_PX);

/// The panel's fields. Results live in the store, so closing and opening
/// the panel again shows them as they were.
pub(super) struct State {
    term: Option<Entity<components::TextInput>>,
    start: Option<Entity<components::TextInput>>,
    end: Option<Entity<components::TextInput>>,
    range: DateRange,
    scope: SearchScope,
    /// Every repository "All repositories" covers, gathered on open.
    known: Vec<PathBuf>,
    chosen: BTreeSet<PathBuf>,
    chosen_focus: Vec<FocusHandle>,
    selected: Option<usize>,
    error: Option<&'static str>,
    typing: u64,
    results_scroll: UniformListScrollHandle,
    preview_scroll: ScrollHandle,
    scope_scroll: ScrollHandle,
    _subscriptions: Vec<gpui::Subscription>,
}

impl State {
    pub(super) fn new() -> Self {
        Self {
            term: None,
            start: None,
            end: None,
            range: DateRange::default(),
            scope: SearchScope::default(),
            known: Vec::new(),
            chosen: BTreeSet::new(),
            chosen_focus: Vec::new(),
            selected: None,
            error: None,
            typing: 0,
            results_scroll: UniformListScrollHandle::new(),
            preview_scroll: ScrollHandle::new(),
            scope_scroll: ScrollHandle::new(),
            _subscriptions: Vec::new(),
        }
    }
}

fn text(input: Option<&Entity<components::TextInput>>, cx: &gpui::App) -> String {
    input
        .map(|input| input.read(cx).text().to_string())
        .unwrap_or_default()
}

/// Gathers the repositories the scope picker offers and focuses the search
/// box; part of `open_popover`.
pub(super) fn open(
    this: &mut PopoverHost,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    ensure_inputs(this, window, cx);
    let ui_session = session::load();
    let workspaces = crate::workspaces::workspaces(cx);
    let open: Vec<PathBuf> = this
        .state
        .repos
        .iter()
        .map(|repo| repo.spec.workdir.clone())
        .collect();
    let panel = &mut this.repo_search;
    panel.known = known_repositories(
        &open,
        workspaces
            .iter()
            .flat_map(|workspace| workspace.repositories.iter()),
        &ui_session.pinned_repos,
        &ui_session.recent_repos,
    );
    panel.chosen.retain(|path| panel.known.contains(path));
    panel.chosen_focus = panel.known.iter().map(|_| focus_order::field(cx)).collect();
    panel.error = None;
    if let Some(term) = panel.term.clone() {
        let focus = term.read_with(cx, |input, _| input.focus_handle());
        window.focus(&focus, cx);
    }
}

fn ensure_inputs(this: &mut PopoverHost, window: &mut Window, cx: &mut gpui::Context<PopoverHost>) {
    if this.repo_search.term.is_some() {
        return;
    }
    let term = components::TextInput::single_line("Commit message text or hash…", cx);
    let start = components::TextInput::single_line("Start (YYYY-MM-DD)", cx);
    let end = components::TextInput::single_line("End (YYYY-MM-DD)", cx);
    let typed = cx.subscribe(&term, |this, _, _: &crate::kit::TextInputChanged, cx| {
        if this.popover != Some(PopoverKind::RepoSearch) {
            return;
        }
        let panel = &mut this.repo_search;
        panel.typing = panel.typing.wrapping_add(1);
        let typing = panel.typing;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            let _ = this.update(cx, |this, cx| {
                if this.repo_search.typing == typing {
                    start_search(this, false, cx);
                }
            });
        })
        .detach();
    });
    let keys = cx.observe_in(&term, window, |this, input, window, cx| {
        if this.popover != Some(PopoverKind::RepoSearch) {
            return;
        }
        let keys = input.update(cx, |input, _| PickerNavKeys::take(input));
        if keys.escape {
            this.close_popover_and_restore_focus(window, cx);
        } else if keys.enter {
            start_search(this, true, cx);
        } else if keys.arrow_down || keys.arrow_up {
            let count = this.state.repo_search.hits.len();
            if count == 0 {
                return;
            }
            let next = match this.repo_search.selected {
                None => 0,
                Some(ix) if keys.arrow_down => (ix + 1).min(count - 1),
                Some(ix) => ix.saturating_sub(1),
            };
            select(this, next, cx);
        }
    });
    let panel = &mut this.repo_search;
    panel.term = Some(term);
    panel.start = Some(start);
    panel.end = Some(end);
    panel._subscriptions = vec![typed, keys];
}

/// The working folders the scope covers.
fn targets(this: &PopoverHost) -> Vec<PathBuf> {
    let panel = &this.repo_search;
    match panel.scope {
        SearchScope::OpenTabs => this
            .state
            .repos
            .iter()
            .filter(|repo| matches!(repo.open, Loadable::Ready(())))
            .map(|repo| repo.spec.workdir.clone())
            .collect(),
        SearchScope::AllRepositories => panel.known.clone(),
        SearchScope::Chosen => panel
            .known
            .iter()
            .filter(|path| panel.chosen.contains(*path))
            .cloned()
            .collect(),
    }
}

/// Starts a search from the panel's fields. A pause in typing only starts
/// one when the fields make a query; Enter also explains why they do not.
fn start_search(this: &mut PopoverHost, explicit: bool, cx: &mut gpui::Context<PopoverHost>) {
    let panel = &this.repo_search;
    let term = text(panel.term.as_ref(), cx);
    if !explicit && term.trim().is_empty() {
        return;
    }
    let now = date_time::unix_seconds(std::time::SystemTime::now());
    let query = build_query(
        &term,
        panel.range,
        now,
        Timezone::SystemLocal,
        &text(panel.start.as_ref(), cx),
        &text(panel.end.as_ref(), cx),
    );
    let targets = targets(this);
    let result = query.and_then(|query| {
        if targets.is_empty() {
            Err(match this.repo_search.scope {
                SearchScope::OpenTabs => "Open a repository, or search all repositories.",
                SearchScope::AllRepositories => {
                    "No workspace, pinned or recent repository is known yet."
                }
                SearchScope::Chosen => "Check at least one repository.",
            })
        } else {
            Ok(query)
        }
    });
    match result {
        Ok(query) => {
            let same = this.state.repo_search.query.as_ref() == Some(&query)
                && this.state.repo_search.targets.len() == targets.len()
                && this.state.repo_search.is_searching();
            this.repo_search.error = None;
            if !same || explicit {
                this.repo_search.selected = None;
                this.store
                    .dispatch(Msg::RepoSearch(RepoSearchMsg::Start { query, targets }));
            }
        }
        Err(message) => this.repo_search.error = explicit.then_some(message),
    }
    cx.notify();
}

fn select(this: &mut PopoverHost, ix: usize, cx: &mut gpui::Context<PopoverHost>) {
    let Some(hit) = this.state.repo_search.hits.get(ix).cloned() else {
        return;
    };
    this.repo_search.selected = Some(ix);
    this.repo_search
        .results_scroll
        .scroll_to_item(ix, gpui::ScrollStrategy::Center);
    this.repo_search
        .preview_scroll
        .set_offset(gpui::point(px(0.0), px(0.0)));
    this.store.dispatch(Msg::RepoSearch(RepoSearchMsg::Preview {
        repo: hit.repo,
        commit: hit.hit.id,
        path: None,
    }));
    cx.notify();
}

/// Keeps the preview on a file: once the selected commit's files arrive,
/// shows the first. Called on every new state.
pub(super) fn follow_state(this: &mut PopoverHost) {
    if this.popover != Some(PopoverKind::RepoSearch) {
        return;
    }
    let preview = &this.state.repo_search.preview;
    if preview.path.is_some() {
        return;
    }
    let (Some(repo), Some(commit), Loadable::Ready(files)) =
        (&preview.repo, &preview.commit, &preview.files)
    else {
        return;
    };
    if let Some(first) = files.first() {
        this.store.dispatch(Msg::RepoSearch(RepoSearchMsg::Preview {
            repo: repo.clone(),
            commit: commit.clone(),
            path: Some(first.path.clone()),
        }));
    }
}

fn selected_hit(this: &PopoverHost) -> Option<RepoSearchHit> {
    let hits = &this.state.repo_search.hits;
    this.repo_search
        .selected
        .and_then(|ix| hits.get(ix))
        .cloned()
}

fn repo_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn choice_button<T: Copy + PartialEq + 'static>(
    id: String,
    label: &'static str,
    active: bool,
    value: T,
    apply: fn(&mut PopoverHost, T, &mut gpui::Context<PopoverHost>),
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> AnyElement {
    components::Button::new(id, label)
        .style(if active {
            components::ButtonStyle::Subtle
        } else {
            components::ButtonStyle::Transparent
        })
        .on_click(theme, cx, move |this, _, _, cx| {
            apply(this, value, cx);
            cx.notify();
        })
        .into_any_element()
}

fn set_range(this: &mut PopoverHost, range: DateRange, _cx: &mut gpui::Context<PopoverHost>) {
    this.repo_search.range = range;
    this.repo_search.error = None;
}

fn set_scope(this: &mut PopoverHost, scope: SearchScope, _cx: &mut gpui::Context<PopoverHost>) {
    this.repo_search.scope = scope;
    this.repo_search.error = None;
}

fn filters(
    this: &mut PopoverHost,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let scale = popover_ui_scale(cx);
    let panel = &this.repo_search;
    let (range, scope) = (panel.range, panel.scope);
    let ranges: Vec<_> = DateRange::ALL
        .into_iter()
        .map(|value| {
            choice_button(
                format!("repo_search_range_{}", value.key()),
                value.label(),
                value == range,
                value,
                set_range,
                theme,
                cx,
            )
        })
        .collect();
    let scopes: Vec<_> = SearchScope::ALL
        .into_iter()
        .map(|value| {
            choice_button(
                format!("repo_search_scope_{}", value.key()),
                value.label(),
                value == scope,
                value,
                set_scope,
                theme,
                cx,
            )
        })
        .collect();
    let label = |text: &'static str| {
        div()
            .w(scale.px(64.0))
            .flex_none()
            .text_size(theme.ui_text(12.0))
            .text_color(theme.colors.foreground.secondary)
            .child(text)
    };
    let mut range_row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(label("Dates"))
        .children(ranges);
    if range == DateRange::Custom {
        range_row = range_row
            .child(
                div()
                    .w(scale.px(150.0))
                    .children(this.repo_search.start.clone()),
            )
            .child(
                div()
                    .w(scale.px(150.0))
                    .children(this.repo_search.end.clone()),
            );
    }
    let mut column = div()
        .flex()
        .flex_col()
        .gap_1()
        .px_2()
        .child(range_row)
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(label("Search in"))
                .children(scopes),
        );
    if scope == SearchScope::Chosen {
        column = column.child(scope_checklist(this, theme, cx));
    }
    column
}

fn scope_checklist(
    this: &mut PopoverHost,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> AnyElement {
    let scale = popover_ui_scale(cx);
    let panel = &this.repo_search;
    if panel.known.is_empty() {
        return div()
            .text_color(theme.colors.foreground.secondary)
            .child("No repositories yet. Open or pin one first.")
            .into_any_element();
    }
    let rows: Vec<_> = panel
        .known
        .iter()
        .zip(&panel.chosen_focus)
        .enumerate()
        .map(|(ix, (path, focus))| {
            let path = path.clone();
            checkbox_row(
                ("repo_search_choose", ix),
                format!("repo_search_choose_{ix}"),
                path.display().to_string(),
                panel.chosen.contains(&path),
                focus,
                theme,
                cx,
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                    let chosen = &mut this.repo_search.chosen;
                    if !chosen.remove(&path) {
                        chosen.insert(path.clone());
                    }
                    cx.notify();
                }),
            )
            .into_any_element()
        })
        .collect();
    let scroll = panel.scope_scroll.clone();
    div()
        .relative()
        .child(
            div()
                .id("repo_search_choose_list")
                .flex()
                .flex_col()
                .max_h(scale.px(150.0))
                .pr(Scrollbar::visible_gutter(&scroll, ScrollbarAxis::Vertical))
                .track_scroll(&scroll)
                .overflow_y_scroll()
                .children(rows),
        )
        .child(Scrollbar::new("repo_search_choose_scrollbar", scroll).render(theme))
        .into_any_element()
}

fn result_row(
    this: &PopoverHost,
    ix: usize,
    hit: &RepoSearchHit,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> AnyElement {
    let scale = popover_ui_scale(cx);
    let selected = this.repo_search.selected == Some(ix);
    let mut time = String::new();
    date_time::format_datetime_into(
        &mut time,
        hit.hit.system_time(),
        DateTimeFormat::YmdHm,
        Timezone::SystemLocal,
        false,
    );
    let detail = format!(
        "{} · {} · {} · {}",
        repo_name(&hit.repo),
        hit.hit.author,
        time,
        hit.hit.id.0.get(..8).unwrap_or(&hit.hit.id.0)
    );
    div()
        .id(("repo_search_hit", ix))
        .debug_selector(move || format!("repo_search_hit_{ix}"))
        .h(scale.px(ROW_HEIGHT_PX))
        .w_full()
        .px_2()
        .flex()
        .flex_col()
        .justify_center()
        .overflow_hidden()
        .control_interaction(
            controls::InteractionStyle::new(theme),
            controls::InteractionState::default()
                .selected(selected, theme.colors.interaction.selected_background),
        )
        .child(
            div()
                .truncate()
                .text_size(theme.ui_text(13.0))
                .font_weight(FontWeight::MEDIUM)
                .child(hit.hit.summary.clone()),
        )
        .child(
            div()
                .truncate()
                .text_size(theme.ui_text(11.0))
                .text_color(theme.colors.foreground.secondary)
                .child(detail),
        )
        .on_activate(
            false,
            controls::ControlActivation::Action,
            cx.listener(move |this, _: &ClickEvent, _, cx| select(this, ix, cx)),
        )
        .into_any_element()
}

fn results(
    this: &mut PopoverHost,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> AnyElement {
    let count = this.state.repo_search.hits.len();
    if count == 0 {
        let message = if this.state.repo_search.query.is_none() {
            "Type text from a commit message, or the start of a commit hash."
        } else if this.state.repo_search.is_searching() {
            "Searching…"
        } else {
            "No commits match."
        };
        return div()
            .debug_selector(|| "repo_search_empty".into())
            .p_4()
            .text_color(theme.colors.foreground.secondary)
            .child(message)
            .into_any_element();
    }
    let scroll = this.repo_search.results_scroll.clone();
    let list = uniform_list(
        "repo_search_results",
        count,
        cx.processor(move |this, range: Range<usize>, _, cx| {
            let hits = std::sync::Arc::clone(&this.state.repo_search.hits);
            range
                .filter_map(|ix| hits.get(ix).map(|hit| result_row(this, ix, hit, theme, cx)))
                .collect()
        }),
    )
    .size_full()
    .track_scroll(&scroll);
    div()
        .relative()
        .size_full()
        .child(list)
        .child(Scrollbar::new("repo_search_results_scrollbar", scroll).render(theme))
        .into_any_element()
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

fn preview(
    this: &mut PopoverHost,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> AnyElement {
    let Some(hit) = selected_hit(this) else {
        return div()
            .p_4()
            .text_color(theme.colors.foreground.secondary)
            .child("Select a commit to preview its changes.")
            .into_any_element();
    };
    let state = &this.state.repo_search.preview;
    if !state.is_for(&hit.repo, &hit.hit.id) {
        return div().p_4().child("Loading…").into_any_element();
    }
    let files: AnyElement = match &state.files {
        Loadable::Ready(files) if files.is_empty() => div()
            .text_color(theme.colors.foreground.secondary)
            .child("This commit changes no files.")
            .into_any_element(),
        Loadable::Ready(files) => div()
            .flex()
            .flex_col()
            .children(files.iter().enumerate().map(|(ix, file)| {
                let selected = state.path.as_deref() == Some(file.path.as_str());
                let (repo, commit, path) =
                    (hit.repo.clone(), hit.hit.id.clone(), file.path.clone());
                div()
                    .id(("repo_search_file", ix))
                    .debug_selector(move || format!("repo_search_file_{ix}"))
                    .px_1()
                    .flex()
                    .gap_2()
                    .control_interaction(
                        controls::InteractionStyle::new(theme),
                        controls::InteractionState::default()
                            .selected(selected, theme.colors.interaction.selected_background),
                    )
                    .child(
                        div()
                            .w(px(14.0))
                            .text_color(theme.colors.foreground.secondary)
                            .child(file.status.to_string()),
                    )
                    .child(div().truncate().child(file.path.clone()))
                    .on_activate(
                        false,
                        controls::ControlActivation::Action,
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.store.dispatch(Msg::RepoSearch(RepoSearchMsg::Preview {
                                repo: repo.clone(),
                                commit: commit.clone(),
                                path: Some(path.clone()),
                            }));
                            cx.notify();
                        }),
                    )
            }))
            .into_any_element(),
        Loadable::Error(error) => div()
            .text_color(theme.colors.status.danger.foreground)
            .child(error.clone())
            .into_any_element(),
        _ => div().child("Loading files…").into_any_element(),
    };
    let patch: AnyElement = match &state.patch {
        Loadable::Ready(text) => {
            let total = text.lines().count();
            let mut body = div()
                .flex()
                .flex_col()
                .font_family(crate::view::UI_MONOSPACE_FONT_FAMILY)
                .text_size(theme.ui_text(12.0))
                .children(
                    text.lines()
                        .take(PATCH_LINE_LIMIT)
                        .map(|line| patch_line(line, theme)),
                );
            if total > PATCH_LINE_LIMIT {
                body = body.child(
                    div()
                        .pt_2()
                        .text_color(theme.colors.foreground.secondary)
                        .child(format!(
                            "{} more lines not shown.",
                            total - PATCH_LINE_LIMIT
                        )),
                );
            }
            body.into_any_element()
        }
        Loadable::Error(error) => div()
            .text_color(theme.colors.status.danger.foreground)
            .child(error.clone())
            .into_any_element(),
        Loadable::Loading => div().child("Loading changes…").into_any_element(),
        Loadable::NotLoaded => div().into_any_element(),
    };
    let scroll = this.repo_search.preview_scroll.clone();
    div()
        .relative()
        .size_full()
        .child(
            div()
                .id("repo_search_preview")
                .debug_selector(|| "repo_search_preview".into())
                .size_full()
                .p_2()
                .flex()
                .flex_col()
                .gap_2()
                .overflow_scroll()
                .track_scroll(&scroll)
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(hit.hit.message.clone()),
                )
                .child(files)
                .child(patch),
        )
        .child(Scrollbar::new("repo_search_preview_scrollbar", scroll).render(theme))
        .into_any_element()
}

fn failures(
    this: &mut PopoverHost,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> Option<gpui::Div> {
    let failed: Vec<_> = this
        .state
        .repo_search
        .targets
        .iter()
        .filter_map(|target| match &target.status {
            RepoSearchStatus::Failed(error) => Some(format!("{}: {error}", target.path.display())),
            RepoSearchStatus::Cancelled => Some(format!("{}: stopped", target.path.display())),
            _ => None,
        })
        .collect();
    if failed.is_empty() {
        return None;
    }
    Some(
        div()
            .debug_selector(|| "repo_search_failures".into())
            .px_2()
            .flex()
            .items_start()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.status.danger.foreground)
                    .children(failed.into_iter().map(|line| div().truncate().child(line))),
            )
            .child(
                components::Button::new("repo_search_retry", "Retry").on_click(
                    theme,
                    cx,
                    |this, _, _, cx| {
                        this.store.dispatch(Msg::RepoSearch(RepoSearchMsg::Retry));
                        cx.notify();
                    },
                ),
            ),
    )
}

pub(super) fn panel(
    this: &mut PopoverHost,
    window: &Window,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let scale = popover_ui_scale(cx);
    let window_size = crate::kit::window_chrome::window_surface_bounds(window).size;
    let width = scale
        .px(DIALOG_WIDTH_PX)
        .min(window_size.width - scale.px(32.0))
        .max(WIDTH.preferred_px(scale));
    let height = scale
        .px(DIALOG_HEIGHT_PX)
        .min(window_size.height - scale.px(104.0))
        .max(scale.px(320.0));
    if this
        .repo_search
        .selected
        .is_some_and(|ix| ix >= this.state.repo_search.hits.len())
    {
        this.repo_search.selected = None;
    }

    let searching = this.state.repo_search.is_searching();
    let search_row = div()
        .px_2()
        .py_1()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .children(this.repo_search.term.clone()),
        )
        .child(if searching {
            components::Button::new("repo_search_stop", "Stop")
                .on_click(theme, cx, |this, _, _, cx| {
                    this.store.dispatch(Msg::RepoSearch(RepoSearchMsg::Cancel));
                    cx.notify();
                })
                .into_any_element()
        } else {
            components::Button::new("repo_search_start", "Search")
                .style(components::ButtonStyle::Filled)
                .on_click(theme, cx, |this, _, _, cx| start_search(this, true, cx))
                .into_any_element()
        });
    let mut status = div()
        .px_2()
        .flex()
        .items_center()
        .gap_3()
        .text_size(theme.ui_text(12.0))
        .text_color(theme.colors.foreground.secondary)
        .child(
            div()
                .debug_selector(|| "repo_search_summary".into())
                .child(summary_line(&this.state.repo_search)),
        );
    if this.state.repo_search.limited {
        status = status.child(
            div()
                .text_color(theme.colors.status.warning.foreground)
                .child(PARTIAL_RESULTS),
        );
    }
    if let Some(error) = this.repo_search.error {
        status = status.child(
            div()
                .debug_selector(|| "repo_search_error".into())
                .text_color(theme.colors.status.danger.foreground)
                .child(error),
        );
    }
    let body = div()
        .flex_1()
        .min_h(px(0.0))
        .flex()
        .child(
            div()
                .w(scale.px(RESULTS_WIDTH_PX))
                .flex_none()
                .min_h(px(0.0))
                .border_r_1()
                .border_color(theme.colors.stroke.default)
                .child(results(this, theme, cx)),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .child(preview(this, theme, cx)),
        );
    let mut dialog = ConfirmDialog::new("Search repositories", WIDTH)
        .section(search_row)
        .section(filters(this, theme, cx))
        .divider(theme)
        .section(status);
    if let Some(failures) = failures(this, theme, cx) {
        dialog = dialog.section(failures);
    }
    let dialog = dialog.section(body);
    let close = cancel_button_labeled(
        "repo_search_close",
        "repo_search_close_hint",
        "Close",
        theme,
    )
    .on_click(theme, cx, |this, _, window, cx| {
        this.close_popover_and_restore_focus(window, cx);
    });
    let locate_target = selected_hit(this).map(|hit| (hit.repo, hit.hit.id));
    let locate = components::Button::new("repo_search_locate", "Locate commit")
        .style(components::ButtonStyle::Filled)
        .disabled_reason(
            locate_target
                .is_none()
                .then_some("Select a commit to locate it."),
        )
        .on_click(theme, cx, move |this, _, window, cx| {
            let Some((repo, commit)) = locate_target.clone() else {
                return;
            };
            locate(this, repo, commit, window, cx);
        });
    dialog
        .render(theme, close, locate, cx)
        .debug_selector(|| "repo_search_dialog".to_string())
        .w(width)
        .h(height)
}

/// Closes the panel and opens `repo`'s tab at `commit`.
fn locate(
    this: &mut PopoverHost,
    repo: PathBuf,
    commit: CommitId,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let root = this.root_view.clone();
    this.close_popover_and_restore_focus(window, cx);
    cx.defer(move |cx| {
        let _ = root.request(RootRequest::LocateSearchHit { repo, commit }, None, cx);
    });
}
