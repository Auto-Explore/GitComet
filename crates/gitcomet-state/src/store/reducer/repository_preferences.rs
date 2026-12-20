use crate::model::{
    AppState, Loadable, RepoId, RepoState, RepositoryPreferenceUpdate,
    RepositoryPreferencesSnapshot,
};
use crate::msg::Effect;
use crate::msg::PersistenceEffect;

pub(super) fn update(
    state: &AppState,
    repo_id: RepoId,
    update: RepositoryPreferenceUpdate,
) -> Vec<Effect> {
    state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .and_then(|repo| update_effect(repo, update))
        .into_iter()
        .collect()
}

/// Persists and broadcasts `update`; a repository still opening has no record.
pub(super) fn update_effect(
    repo: &RepoState,
    update: RepositoryPreferenceUpdate,
) -> Option<Effect> {
    matches!(repo.open, Loadable::Ready(())).then(|| {
        Effect::Persistence(PersistenceEffect::UpdateRepositoryPreferences {
            repo_id: repo.id,
            key: repo.repository_key(),
            update,
        })
    })
}

pub(super) fn set_explorer_visibility(
    state: &mut AppState,
    repo_id: RepoId,
    hidden: Option<bool>,
    ignored: Option<bool>,
) -> Vec<Effect> {
    if state
        .repos
        .iter()
        .any(|repo| repo.id == repo_id && repo.shared_preferences.is_some())
    {
        update(
            state,
            repo_id,
            RepositoryPreferenceUpdate::ExplorerVisibility { hidden, ignored },
        )
    } else {
        let Some(repo) = state.repos.iter().find(|repo| repo.id == repo_id) else {
            return Vec::new();
        };
        let hidden = hidden.unwrap_or(repo.file_browser.show_hidden);
        let ignored = ignored.unwrap_or(repo.file_browser.show_ignored);
        apply_explorer_visibility(state, repo_id, hidden, ignored)
    }
}

fn apply_explorer_visibility(
    state: &mut AppState,
    repo_id: RepoId,
    hidden: bool,
    ignored: bool,
) -> Vec<Effect> {
    if let Some(repo) = state.repos.iter_mut().find(|r| r.id == repo_id) {
        repo.file_browser.show_hidden = hidden;
        repo.file_browser.show_ignored = ignored;
        if !ignored {
            repo.file_browser.pending_recursive_expansions.clear();
        }
        // Keyboard actions must not reach rows that just disappeared.
        if !hidden {
            let revealed = &repo.file_browser.revealed_paths;
            repo.file_browser.selection.retain(|path| {
                !crate::explorer::is_hidden_path(path)
                    || revealed.iter().any(|shown| shown.starts_with(path))
            });
        }
        repo.file_browser.stale = true;
        repo.file_browser.bump_rev();
        return vec![Effect::LoadFileBrowser {
            repo_id,
            source: repo.file_browser.source.clone(),
        }];
    }
    vec![]
}

/// An opening repository takes its shared preferences as they are now.
pub(super) fn adopt_on_open(repo: &mut RepoState, snapshot: RepositoryPreferencesSnapshot) {
    repo.history_state.history_scope = snapshot.preferences.history_mode;
    repo.file_browser.show_hidden = snapshot.preferences.show_hidden_files;
    repo.file_browser.show_ignored = snapshot.preferences.show_ignored_files;
    repo.shared_preferences = Some(snapshot);
    route_proxy(repo);
    repo.branch_sidebar_rev += 1;
}

/// Commands run in this worktree follow its repository's proxy rule. The
/// routing table is process-wide and keyed by folder: every window with the
/// repository open writes the same saved rule, and a closed tab's entry only
/// repeats that rule, so entries are never removed on close.
pub(super) fn route_proxy(repo: &RepoState) {
    let rule = repo
        .shared_preferences
        .as_ref()
        .and_then(|snapshot| snapshot.preferences.proxy.clone());
    gitcomet_core::git_network::set_repository_proxy(&repo.spec.workdir, rule);
}

pub(super) fn apply(state: &mut AppState, snapshot: RepositoryPreferencesSnapshot) -> Vec<Effect> {
    let mut effects = Vec::new();
    for ix in 0..state.repos.len() {
        if state.repos[ix].repository_key() != snapshot.key
            || state.repos[ix]
                .shared_preferences
                .as_ref()
                .is_some_and(|current| current.revision >= snapshot.revision)
        {
            continue;
        }
        let repo_id = state.repos[ix].id;
        let preferences = &snapshot.preferences;
        if state.repos[ix].file_browser.show_hidden != preferences.show_hidden_files
            || state.repos[ix].file_browser.show_ignored != preferences.show_ignored_files
        {
            effects.extend(apply_explorer_visibility(
                state,
                repo_id,
                preferences.show_hidden_files,
                preferences.show_ignored_files,
            ));
        }
        let repo = &mut state.repos[ix];
        let walk = repo.history_walk();
        repo.history_state.history_scope = preferences.history_mode;
        repo.shared_preferences = Some(snapshot.clone());
        route_proxy(repo);
        repo.branch_sidebar_rev += 1;
        if repo.history_walk() != walk {
            effects.extend(super::util::restart_history_walk(state, ix));
        }
    }
    effects
}
