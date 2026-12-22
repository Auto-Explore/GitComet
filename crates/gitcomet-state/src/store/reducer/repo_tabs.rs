use super::prepared::ReducerInputs;
use super::repo_management::persist_session_effect;
use crate::model::{AppState, Loadable, RepoId, RepoState, RepoTabMode, TabRead, TabSweep};
use crate::msg::{Effect, RepoTabRead, RepoTabSource, RepoTabTracking, RepoTabsMsg};
use gitcomet_core::error::ErrorKind;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;

pub(crate) type RepoTabEffects = SmallVec<[Effect; 1]>;

pub(super) fn attach_listed_submodule(repo: &mut RepoState, open: &[RepoState]) {
    if !repo.can_identify_checkout() {
        return;
    }
    let mut parents = Vec::new();
    for parent in open {
        if parent.is_backend_parked() || !parent.can_identify_checkout() {
            continue;
        }
        let workdir = &parent.spec.workdir;
        let Some(list) = parent.submodules.ready() else {
            continue;
        };
        let Ok(relative) = repo.spec.workdir.strip_prefix(workdir) else {
            continue;
        };
        let checked_out = list.iter().filter(|entry| entry.checked_out_head.is_some());
        if checked_out.clone().any(|entry| entry.path == relative) {
            parents.push(workdir.clone());
            parents.extend(
                checked_out
                    .filter(|entry| entry.path != relative && relative.starts_with(&entry.path))
                    .map(|entry| workdir.join(&entry.path)),
            );
        }
    }
    if !parents.is_empty() {
        parents.sort_unstable_by_key(|path| std::cmp::Reverse(path.components().count()));
        parents.dedup();
        repo.superprojects = parents.into();
    }
}

// Keep small batches for ordinary windows. Each reply scans the tab list
// and can copy a shared snapshot, so bound the number of replies per pass.
const MIN_BATCH_SIZE: usize = 16;
const MAX_BATCHES_PER_PASS: usize = 16;

/// Starts reading the queued tabs unless a batch is out; its reply goes on.
pub(super) fn start_sweep(state: &mut AppState) -> Option<Effect> {
    if state.tab_sweep != TabSweep::Idle {
        return None;
    }
    next_batch(state)
}

fn queue_recheck(state: &mut AppState) {
    let request = if state.tab_sweep == TabSweep::Idle {
        TabRead::Queued
    } else {
        state.tab_sweep = TabSweep::RunningThenAgain;
        TabRead::NextPass
    };
    for repo in &mut state.repos {
        if repo.tab_read != TabRead::Queued && !reads_own_tracking(repo, state.active_repo) {
            repo.tab_read = request;
        }
    }
}

fn next_batch(state: &mut AppState) -> Option<Effect> {
    let mut batch = take_batch(state);
    if batch.is_empty() && state.tab_sweep == TabSweep::RunningThenAgain {
        state.tab_sweep = TabSweep::Running;
        for repo in &mut state.repos {
            if repo.tab_read == TabRead::NextPass {
                repo.tab_read = TabRead::Queued;
            }
        }
        batch = take_batch(state);
    }
    if batch.is_empty() {
        state.tab_sweep = TabSweep::Idle;
        return None;
    }
    if state.tab_sweep == TabSweep::Idle {
        state.tab_sweep = TabSweep::Running;
    }
    Some(Effect::ReadRepoTabs(batch))
}

/// The selected tab reads its tracking through its handle once it is open,
/// and its open reads it too. One whose open failed has only the sweep.
pub(super) fn reads_own_tracking(repo: &RepoState, active: Option<RepoId>) -> bool {
    Some(repo.id) == active
        && !repo.backend_parked
        && matches!(repo.open, Loadable::Ready(()) | Loadable::Loading)
}

fn take_batch(state: &mut AppState) -> Vec<RepoTabRead> {
    let active = state.active_repo;
    let limit = state
        .repos
        .len()
        .div_ceil(MAX_BATCHES_PER_PASS)
        .max(MIN_BATCH_SIZE);
    let mut batch = Vec::new();
    for repo in &mut state.repos {
        if repo.tab_read != TabRead::Queued {
            continue;
        }
        if reads_own_tracking(repo, active) || repo.is_provisional_external_drop_open() {
            repo.tab_read = TabRead::Idle;
            continue;
        }
        if batch.len() == limit {
            break;
        }
        repo.tab_read = TabRead::Reading;
        batch.push(RepoTabRead {
            lifetime: repo.lifetime_id(),
            workdir: repo.spec.workdir.clone(),
            tracking_rev: repo.upstream_divergence_rev,
        });
    }
    batch
}

/// Applies one batch of reads and hands out the next.
pub(super) fn tracked(
    inputs: &ReducerInputs,
    state: &mut AppState,
    batch: Vec<RepoTabTracking>,
) -> Vec<Effect> {
    let active = state.active_repo;
    let mut effects = Vec::new();
    let mut batch: FxHashMap<_, _> = batch
        .into_iter()
        .map(|tracked| (tracked.read.lifetime, tracked))
        .collect();
    for repo in &mut state.repos {
        // Only this batch was out, so a tab still marked is one whose read
        // was lost; a later request reads it again.
        match repo.tab_read {
            TabRead::Reading => repo.tab_read = TabRead::Idle,
            TabRead::NextPass => {}
            TabRead::Idle | TabRead::Queued => continue,
        }
        let Some(tracked) = batch.remove(&repo.lifetime_id()) else {
            continue;
        };
        if reads_own_tracking(repo, active)
            || tracked.read.workdir != repo.spec.workdir
            || tracked.read.tracking_rev != repo.upstream_divergence_rev
        {
            continue;
        }
        match tracked.snapshot {
            Ok(snapshot) => {
                let returned = repo.feedback.missing_on_disk;
                repo.refresh_read_failed = false;
                if repo.accepts_restored_tab_location() {
                    if repo.restored_tab_common_dir.as_deref()
                        != snapshot.location.common_dir.as_deref()
                    {
                        repo.restored_tab_common_dir = snapshot.location.common_dir.map(Into::into);
                    }
                    repo.is_linked_worktree = snapshot.location.linked;
                }
                super::effects::set_head_tracking(
                    repo,
                    snapshot.tracking,
                    inputs.now(),
                    super::effects::TrackingSource::Sweep,
                );
                // The selected tab's folder is back: open it as selecting it would.
                if returned && Some(repo.id) == active {
                    super::repo_management::append_open_repo_effect_if_not_loaded(
                        repo,
                        &mut effects,
                    );
                }
            }
            Err(error) if matches!(error.kind(), ErrorKind::Unsupported(_)) => {}
            Err(error) => {
                repo.tracking.mark_stale();
                if super::repo_management::is_missing_repo_error(&error) {
                    repo.set_missing_on_disk(true);
                } else {
                    repo.refresh_read_failed = true;
                }
            }
        }
    }
    effects.extend(next_batch(state));
    effects
}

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
                    if repo.accepts_restored_tab_location() && !repo.has_tracked_tab_location() {
                        repo.restored_tab_common_dir = location.common_dir;
                        repo.restored_tab_branch = location.branch;
                    }
                }
            }
        }
        RepoTabsMsg::Recheck => {
            queue_recheck(state);
            effects.extend(start_sweep(state));
        }
        RepoTabsMsg::Reorder {
            source,
            insert_before,
        } => {
            if reorder(state, source, insert_before) {
                state.bump_repo_tabs_rev();
                effects.push(persist_session_effect(
                    Vec::new(),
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

    let changed = match source {
        RepoTabSource::Submodule { parent_id, .. } => groups
            .iter_mut()
            .flat_map(|group| &mut group.worktrees)
            .find_map(|tree| tree.children_of_mut(parent_id))
            .is_some_and(|children| move_before(children, id, before, |child| child.repo.id)),
        RepoTabSource::Worktree(_) => groups
            .iter_mut()
            .find(|group| {
                group.worktrees.len() > 1 && group.worktrees.iter().any(|node| node.repo.id == id)
            })
            .is_some_and(|group| {
                move_before(&mut group.worktrees, id, before, |node| node.repo.id)
            }),
        RepoTabSource::Standalone(_) | RepoTabSource::Group(_) => {
            let grouped = matches!(source, RepoTabSource::Group(_));
            if !groups.iter().any(|group| {
                group.worktrees[0].repo.id == id && (group.worktrees.len() > 1) == grouped
            }) {
                return false;
            }
            move_before(&mut groups, id, before, |group| group.worktrees[0].repo.id)
        }
    };
    if !changed {
        return false;
    }
    let positions: FxHashMap<_, _> = groups
        .iter()
        .flat_map(|group| group.tabs())
        .enumerate()
        .map(|(index, repo)| (repo.id, index))
        .collect();
    drop(groups);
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
