use super::repo_management::persist_session_effect;
use crate::model::{AppState, RepoId, RepoTabMode};
use crate::msg::{Effect, RepoTabSource, RepoTabsMsg};
use rustc_hash::FxHashMap;
use smallvec::SmallVec;

pub(crate) type RepoTabEffects = SmallVec<[Effect; 1]>;

pub(crate) fn update_repo_tabs(state: &mut AppState, message: RepoTabsMsg) -> RepoTabEffects {
    let mut effects = RepoTabEffects::new();
    match message {
        RepoTabsMsg::SetMode(mode) => state.repo_tab_mode = mode,
        RepoTabsMsg::Locations(locations) => {
            let mut locations: FxHashMap<_, _> = locations
                .into_iter()
                .map(|location| (location.lifetime, location))
                .collect();
            for repo in &mut state.repos {
                if let Some(location) = locations.remove(&repo.lifetime_id())
                    && location.workdir == repo.spec.workdir
                {
                    if repo.can_identify_checkout()
                        && let Some(parents) = location.superprojects
                    {
                        repo.superprojects = parents;
                    }
                    if repo.accepts_restored_tab_location() {
                        repo.restored_tab_common_dir = location.common_dir;
                        repo.restored_tab_branch = location.branch;
                    }
                }
            }
        }
        RepoTabsMsg::Reorder {
            source,
            insert_before,
        } => {
            if reorder(state, source, insert_before) {
                effects.push(persist_session_effect(
                    state,
                    state.active_repo,
                    "reordering repository tabs",
                ));
            }
        }
    }
    effects
}

fn reorder(state: &mut AppState, source: RepoTabSource, before: Option<RepoId>) -> bool {
    let id = source.repo_id();
    if state.repos.len() < 2 || before == Some(id) {
        return false;
    }
    let mut groups = if state.repo_tab_mode == RepoTabMode::Grouped {
        state.repo_tab_groups()
    } else {
        Vec::new()
    };
    if groups.is_empty() || groups.len() == state.repos.len() {
        drop(groups);
        return matches!(source, RepoTabSource::Standalone(_))
            && move_before(&mut state.repos, id, before, |repo| repo.id);
    }

    let Some(group) = groups
        .iter_mut()
        .find(|group| group.members.iter().any(|repo| repo.id == id))
    else {
        return false;
    };
    let changed = match (source, group.members.len() > 1) {
        (RepoTabSource::Worktree(_), true) => {
            move_before(&mut group.members, id, before, |repo| repo.id)
        }
        (RepoTabSource::Standalone(_), false) | (RepoTabSource::Group(_), true) => {
            move_before(&mut groups, id, before, |group| group.members[0].id)
        }
        _ => false,
    };
    if !changed {
        return false;
    }
    let positions: FxHashMap<_, _> = groups
        .into_iter()
        .flat_map(|group| group.members)
        .enumerate()
        .map(|(index, repo)| (repo.id, index))
        .collect();
    for index in 0..state.repos.len() {
        loop {
            let target = positions[&state.repos[index].id];
            if target == index {
                break;
            }
            state.repos.swap(index, target);
        }
    }
    true
}

fn move_before<T>(
    items: &mut [T],
    from: RepoId,
    before: Option<RepoId>,
    id: impl Fn(&T) -> RepoId,
) -> bool {
    let Some(start) = items.iter().position(|item| id(item) == from) else {
        return false;
    };
    let end = match before {
        Some(target) => {
            let Some(index) = items.iter().position(|item| id(item) == target) else {
                return false;
            };
            index
        }
        None => items.len(),
    };
    if start + 1 == end || start == end {
        return false;
    }
    if start < end {
        items[start..end].rotate_left(1);
    } else {
        items[end..=start].rotate_right(1);
    }
    true
}
