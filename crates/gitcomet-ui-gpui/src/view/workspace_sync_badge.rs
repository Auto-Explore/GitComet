//! The last known sync counts of each open workspace, for Home. Each window
//! publishes its own when its state changes; a workspace that is not open in
//! any window keeps what it last published, and nothing is read for it.

use gitcomet_state::session::WorkspaceId;
use gitcomet_state::workspace_overview::SyncBadge;
use rustc_hash::FxHashMap;

#[derive(Default)]
pub(crate) struct WorkspaceSyncBadges(FxHashMap<WorkspaceId, SyncBadge>);

gitcomet_ui_kit::observed_global_state!(WorkspaceSyncBadges);

/// Records `badge` for `workspace`, telling Home only when it changed.
pub(crate) fn publish(cx: &mut gpui::App, workspace: WorkspaceId, badge: SyncBadge) {
    let unchanged =
        gitcomet_ui_kit::globals::read_default::<WorkspaceSyncBadges, _>(cx, |badges| {
            badges.0.get(&workspace) == Some(&badge)
        });
    if !unchanged {
        gitcomet_ui_kit::globals::update_default::<WorkspaceSyncBadges, _>(cx, |badges| {
            badges.0.insert(workspace, badge);
        });
    }
}

/// "2 to sync · 1 modified" for a workspace, when there is something to say.
pub(crate) fn label(cx: &mut gpui::App, workspace: WorkspaceId) -> Option<String> {
    gitcomet_ui_kit::globals::read_default::<WorkspaceSyncBadges, _>(cx, |badges| {
        badges.0.get(&workspace).and_then(SyncBadge::label)
    })
}
