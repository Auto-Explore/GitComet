//! The status bar's Deep search item: the workspace search while it runs,
//! else the tab's search while it runs and after, and the way back to its
//! results.

use super::BottomStatusBarView;
use crate::theme::AppTheme;
use crate::view::components;
use crate::view::deep_search::grouped;
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use gitcomet_state::deep_search::{
    DeepSearchMsg, DeepSearchScope, DeepSearchState, DeepSearchStatus,
};
use gitcomet_state::model::AppState;
use gitcomet_state::msg::Msg;
use gpui::prelude::*;
use gpui::{div, px, relative};

/// The search the item shows: a running workspace search, else the tab's
/// search, else a finished workspace search.
fn shown_search(state: &AppState) -> Option<(DeepSearchScope, &DeepSearchState)> {
    let workspace = &state.workspace_search;
    let tab = state
        .active_repo
        .and_then(|id| state.repos.iter().find(|repo| repo.id == id))
        .filter(|repo| repo.deep_search.query.is_some())
        .map(|repo| (DeepSearchScope::Repository(repo.id), &repo.deep_search));
    let workspace = workspace
        .query
        .is_some()
        .then_some((DeepSearchScope::Workspace, workspace));
    match (workspace, tab) {
        (Some(workspace), _) if workspace.1.is_running() => Some(workspace),
        (workspace, tab) => tab.or(workspace),
    }
}

/// What the item shows, to tell when the bar has to draw it again: the
/// percentage, not every progress report.
pub(super) fn deep_search_summary(
    state: &AppState,
) -> Option<(DeepSearchScope, bool, u32, usize, bool)> {
    let (scope, search) = shown_search(state)?;
    Some((
        scope,
        search.is_running(),
        (search.fraction() * 100.0) as u32,
        search.results.hits,
        matches!(search.status, DeepSearchStatus::Failed(_)),
    ))
}

impl BottomStatusBarView {
    pub(super) fn deep_search_item(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Option<impl IntoElement> {
        let (scope, search) = shown_search(&self.state)?;
        let workspace = scope == DeepSearchScope::Workspace;
        let scaled_px = crate::ui_scale::scaler(crate::ui_scale::current(cx).percent);
        let running = search.is_running();
        let fraction = search.fraction();
        let hits = match search.results.hits {
            1 => "1 match".to_owned(),
            hits => format!("{} matches", grouped(hits)),
        };
        let what = if workspace {
            "Workspace search"
        } else {
            "Search"
        };
        let label = match &search.status {
            DeepSearchStatus::Idle => return None,
            DeepSearchStatus::Running if workspace => {
                format!(
                    "Searching workspace {}% · {hits}",
                    (fraction * 100.0) as u32
                )
            }
            DeepSearchStatus::Running => {
                format!("Searching {}% · {hits}", (fraction * 100.0) as u32)
            }
            DeepSearchStatus::Done => format!("{what}: {hits}"),
            DeepSearchStatus::Cancelled => format!("{what} stopped · {hits}"),
            DeepSearchStatus::Failed(_) => format!("{what} failed"),
        };
        let icon_color = theme.colors.foreground.secondary;
        let slot = if running {
            components::ButtonSlot::spinner(
                "deep_search_spinner",
                theme.colors.accent.foreground,
                scaled_px(12.0),
            )
        } else {
            components::ButtonSlot::from(crate::view::svg_icon(
                components::QUICK_SEARCH_ICON,
                icon_color,
                scaled_px(12.0),
            ))
        };
        let open = components::Button::new("deep_search_progress", label)
            .borderless()
            .start_slot(slot)
            .tooltip_keyed(
                "Show Deep search results",
                vec![components::secondary_shortcut("Shift+F").into()],
            )
            .on_click(theme, cx, move |this, _, window, cx| {
                let request = RootRequest::OpenDeepSearch { workspace };
                let _ = this.root_view.request(request, Some(window), cx);
            });
        let stop = running.then(|| {
            components::Button::new("deep_search_stop", "")
                .borderless()
                .start_slot(crate::view::svg_icon(
                    "icons/generic_close.svg",
                    icon_color,
                    scaled_px(10.0),
                ))
                .tooltip("Stop searching")
                .on_click(theme, cx, move |this, _, _, cx| {
                    let cancel = Msg::DeepSearch(DeepSearchMsg::Cancel { scope });
                    let _ =
                        this.root_view
                            .request(RootRequest::Dispatch(Box::new(cancel)), None, cx);
                })
        });
        Some(
            div()
                .debug_selector(|| "deep_search_status_item".to_string())
                .relative()
                .flex()
                .items_center()
                .child(open)
                .children(stop)
                .when(running, |item| {
                    item.child(
                        div()
                            .absolute()
                            .left_0()
                            .bottom_0()
                            .h(px(2.0))
                            .w(relative(fraction.max(0.02)))
                            .bg(theme.colors.accent.foreground),
                    )
                }),
        )
    }
}
