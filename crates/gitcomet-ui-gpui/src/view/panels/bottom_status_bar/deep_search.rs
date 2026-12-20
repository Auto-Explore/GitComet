//! The status bar's Deep search item: the tab's search while it runs and
//! after, and the way back to its results.

use super::BottomStatusBarView;
use crate::theme::AppTheme;
use crate::view::components;
use crate::view::deep_search::grouped;
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use gitcomet_state::deep_search::{DeepSearchMsg, DeepSearchStatus};
use gitcomet_state::model::{AppState, RepoId};
use gitcomet_state::msg::Msg;
use gpui::prelude::*;
use gpui::{div, px, relative};

/// What the item shows, to tell when the bar has to draw it again: the
/// percentage, not every progress report.
pub(super) fn deep_search_summary(state: &AppState) -> Option<(RepoId, bool, u32, usize, bool)> {
    let repo = state
        .active_repo
        .and_then(|id| state.repos.iter().find(|repo| repo.id == id))?;
    let search = &repo.deep_search;
    search.query.as_ref()?;
    Some((
        repo.id,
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
        let repo = self
            .state
            .active_repo
            .and_then(|id| self.state.repos.iter().find(|repo| repo.id == id))?;
        let search = &repo.deep_search;
        search.query.as_ref()?;
        let scaled_px = crate::ui_scale::scaler(crate::ui_scale::current(cx).percent);
        let running = search.is_running();
        let fraction = search.fraction();
        let hits = match search.results.hits {
            1 => "1 match".to_owned(),
            hits => format!("{} matches", grouped(hits)),
        };
        let label = match &search.status {
            DeepSearchStatus::Idle => return None,
            DeepSearchStatus::Running => {
                format!("Searching {}% · {hits}", (fraction * 100.0) as u32)
            }
            DeepSearchStatus::Done => format!("Search: {hits}"),
            DeepSearchStatus::Cancelled => format!("Search stopped · {hits}"),
            DeepSearchStatus::Failed(_) => "Search failed".to_owned(),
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
            .on_click(theme, cx, |this, _, window, cx| {
                let _ = this
                    .root_view
                    .request(RootRequest::OpenDeepSearch, Some(window), cx);
            });
        let repo_id = repo.id;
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
                    let cancel = Msg::DeepSearch(DeepSearchMsg::Cancel { repo_id });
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
