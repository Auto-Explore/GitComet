use super::extension_panels::repo_key;
use super::repository_views::MainSlot;
use super::side_panels::{Owner, Panel};
use super::{DiffPlacement, DiffRenderer, GitCometView};
use gpui::{App, Context, Pixels};

const FEATURE: &str = "history_diff";

impl GitCometView {
    pub(super) fn sync_diff_side_panel(&self, cx: &mut App) -> bool {
        let Some(repo) = self.active_repo() else {
            return false;
        };
        let owner = Owner {
            repo: repo_key(repo),
            slot: MainSlot::History,
        };
        let wanted = match self.diff_renderer.read(cx).effective_placement() {
            DiffPlacement::Side(placement) => Some(placement),
            _ => None,
        };
        let current = self
            .repositories
            .side_panels
            .read(cx)
            .visible(owner)
            .find(|(_, panel)| panel.feature == FEATURE)
            .map(|(id, panel)| (id, panel.placement));
        if current.map(|(_, placement)| placement) == wanted {
            return false;
        }
        let diff = self.diff_renderer.clone();
        let focus = diff.read(cx).diff_panel_focus_handle.clone();
        self.repositories.side_panels.update(cx, |panels, _| {
            if let Some((id, _)) = current {
                panels.close(id);
            }
            if let Some(placement) = wanted {
                panels.open(Panel {
                    feature: FEATURE.into(),
                    owner,
                    placement,
                    focus,
                    focus_target: None,
                    view_id: diff.entity_id(),
                    mount: Box::new(move || DiffRenderer::measured_view(diff.clone())),
                });
            }
        });
        true
    }

    pub(super) fn set_canvas_width(&self, width: Option<Pixels>, cx: &mut Context<Self>) {
        self.main_pane
            .update(cx, |pane, _| pane.canvas_width = width);
        self.diff_renderer.update(cx, |pane, _| {
            if !matches!(
                pane.effective_placement(),
                DiffPlacement::Side(_) | DiffPlacement::ExternalWindow
            ) {
                pane.measured_content_width = width;
            }
        });
    }
}
