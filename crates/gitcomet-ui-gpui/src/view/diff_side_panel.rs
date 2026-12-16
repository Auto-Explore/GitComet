use super::extension_panels::repo_key;
use super::repository_views::MainSlot;
use super::side_panels::{Owner, Panel};
use super::{DiffPlacement, GitCometView, stable_cached_fill_view};
use gpui::{App, Context, IntoElement, Pixels};

const FEATURE: &str = "history_diff";

impl GitCometView {
    pub(super) fn sync_diff_side_panel(&self, cx: &mut App) -> bool {
        let wanted = match (
            self.active_repo(),
            self.diff_renderer.read(cx).effective_placement(),
        ) {
            (Some(repo), DiffPlacement::Side(placement)) => Some((
                Owner {
                    repo: repo_key(repo),
                    slot: MainSlot::History,
                },
                placement,
            )),
            _ => None,
        };
        let current = self.repositories.side_panels.read(cx).find_feature(FEATURE);
        if current.map(|(_, owner, placement)| (owner, placement)) == wanted {
            return false;
        }
        let diff = self.diff_renderer.clone();
        let focus = diff.read(cx).diff_panel_focus_handle.clone();
        self.repositories.side_panels.update(cx, |panels, _| {
            if let Some((id, _, _)) = current {
                panels.close(id);
            }
            if let Some((owner, placement)) = wanted {
                panels.open(Panel {
                    feature: FEATURE.into(),
                    owner,
                    placement,
                    focus,
                    focus_target: None,
                    view_id: diff.entity_id(),
                    mount: Box::new(move || {
                        let diff = diff.clone();
                        gpui::container_query(move |size, _, cx| {
                            diff.update(cx, |pane, _| {
                                pane.measured_content_width = Some(size.width)
                            });
                            stable_cached_fill_view(diff)
                        })
                        .into_any_element()
                    }),
                });
            }
        });
        true
    }

    pub(super) fn set_canvas_width(&self, width: Option<Pixels>, cx: &mut Context<Self>) {
        self.main_pane
            .update(cx, |pane, _| pane.canvas_width = width);
        self.diff_renderer.update(cx, |pane, _| {
            if !matches!(pane.effective_placement(), DiffPlacement::Side(_)) {
                pane.measured_content_width = width;
            }
        });
    }
}
