use super::prepared::ReducerInputs;
use super::util::{EffectAccumulator, error_loadable};
use crate::model::{AppState, ConflictFileLoadMode, Loadable, RepoId, RepoState, ResolutionReload};
use crate::msg::Effect;
use gitcomet_core::conflict_session::{ConflictPayload, ConflictSession};
use gitcomet_core::domain::{DiffArea, DiffTarget, FileStatusKind};
use gitcomet_core::error::Error;
use std::path::{Path, PathBuf};

const CONFLICT_RELOAD_EFFECT_COUNT: usize = 1;

pub(super) fn conflict_file_loaded(
    inputs: &ReducerInputs,
    state: &mut AppState,
    repo_id: RepoId,
    request: crate::model::ConflictLoadRequestId,
    path: PathBuf,
    result: std::result::Result<Option<crate::model::ConflictFile>, Error>,
    conflict_session: Option<ConflictSession>,
) -> Vec<Effect> {
    if let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id)
        && repo_state.conflict_state.accepts_load(request, &path)
    {
        let reload = &repo_state.conflict_state.resolution_reload;
        let discarding = matches!(reload, Some(ResolutionReload::Pending(_)));
        let require_readable = discarding || matches!(reload, Some(ResolutionReload::Failed(_)));
        let result = if require_readable
            && let Ok(Some(file)) = &result
            && let Err(error) = &file.disk_version
        {
            Err(Error::new(gitcomet_core::error::ErrorKind::Backend(
                error.to_string(),
            )))
        } else {
            result
        };
        repo_state
            .conflict_state
            .finish_resolution_reload(result.as_ref().ok().and_then(Option::as_ref));
        // Ordinary loads can still use the independently provided stages after
        // a read error. A failed discard has nothing to go on with.
        let conflict_session =
            conflict_session.filter(|_| !require_readable || matches!(result, Ok(Some(_))));
        let session = conflict_session.or_else(|| match &result {
            Ok(Some(file)) => build_conflict_session(repo_state, file),
            _ => None,
        });
        let value = match result {
            Ok(v) => Loadable::Ready(v),
            Err(e) => error_loadable(inputs, repo_state, &e),
        };
        repo_state.set_conflict_file(value);
        repo_state.set_conflict_session(session);
        if discarding
            && matches!(
                repo_state.conflict_state.conflict_file,
                Loadable::Ready(Some(_))
            )
        {
            super::effects::clear_resolved_conflict_context(repo_state);
        }
    }
    Vec::new()
}

/// Build a `ConflictSession` from a loaded `ConflictFile` and the current repo status.
///
/// Looks up the `FileConflictKind` from the status entries. Full loads derive
/// text boundaries from immutable Git stages; CurrentOnly loads use a
/// provisional marker-backed session until those stages arrive.
fn build_conflict_session(
    repo_state: &crate::model::RepoState,
    file: &crate::model::ConflictFile,
) -> Option<ConflictSession> {
    // Look up the conflict kind from the repo's status entries.
    let conflict_kind = repo_state
        .worktree_status_entries()?
        .iter()
        .find(|e| e.path == file.path && e.kind == FileStatusKind::Conflicted)
        .and_then(|e| e.conflict)?;

    let base = ConflictPayload::from_stage_parts(file.base_bytes.clone(), file.base.clone());
    let ours = ConflictPayload::from_stage_parts(file.ours_bytes.clone(), file.ours.clone());
    let theirs = ConflictPayload::from_stage_parts(file.theirs_bytes.clone(), file.theirs.clone());

    let is_binary = base.is_binary() || ours.is_binary() || theirs.is_binary();
    let strategy = gitcomet_core::conflict_session::ConflictResolverStrategy::for_conflict(
        conflict_kind,
        is_binary,
    );

    if strategy == gitcomet_core::conflict_session::ConflictResolverStrategy::FullTextResolver
        && base.is_absent()
        && ours.is_absent()
        && theirs.is_absent()
    {
        // CurrentOnly intentionally omits the immutable stages. Build a
        // provisional session from the worktree markers so first-paint picks
        // have real regions; the Full upgrade replaces its inputs and retains
        // matching choices.
        file.current.as_ref().map(|current| {
            ConflictSession::from_merged_shared_text(
                file.path.to_path_buf(),
                conflict_kind,
                base,
                ours,
                theirs,
                current.clone(),
            )
        })
    } else if strategy
        == gitcomet_core::conflict_session::ConflictResolverStrategy::FullTextResolver
    {
        let current = file
            .current
            .as_ref()
            .map(|text| ConflictPayload::Text(text.clone()))
            .or_else(|| {
                file.current_bytes
                    .as_ref()
                    .map(|bytes| ConflictPayload::Binary(bytes.clone()))
            });
        Some(ConflictSession::from_stage_inputs_with_current(
            file.path.to_path_buf(),
            conflict_kind,
            base,
            ours,
            theirs,
            current,
        ))
    } else if let Some(current) = file.current.as_ref() {
        Some(ConflictSession::from_merged_shared_text(
            file.path.to_path_buf(),
            conflict_kind,
            base,
            ours,
            theirs,
            current.clone(),
        ))
    } else if let Some(current) = file.current_bytes.as_ref() {
        Some(ConflictSession::new_with_current(
            file.path.to_path_buf(),
            conflict_kind,
            base,
            ours,
            theirs,
            ConflictPayload::Binary(current.clone()),
        ))
    } else {
        Some(ConflictSession::new(
            file.path.to_path_buf(),
            conflict_kind,
            base,
            ours,
            theirs,
        ))
    }
}

pub(super) fn load_conflict_file(
    state: &mut AppState,
    repo_id: RepoId,
    path: PathBuf,
    mode: ConflictFileLoadMode,
) -> Vec<Effect> {
    let Some(repo_state) = state.repos.iter_mut().find(|r| r.id == repo_id) else {
        return Vec::new();
    };
    let same_path = repo_state.conflict_state.conflict_file_path.as_ref() == Some(&path);
    let (mode, confirmed_reload) = match mode {
        ConflictFileLoadMode::ReloadFromDisk { lifetime, id } => {
            let retained_target = repo_state.conflict_state.conflict_file_path.is_none()
                && matches!(&repo_state.diff_state.diff_target,
                    Some(DiffTarget::WorkingTree { path: selected, area: DiffArea::Unstaged, worktree, .. })
                        if selected == &path && worktree.as_ref().is_none_or(|root| root == &repo_state.spec.workdir));
            if lifetime != repo_state.lifetime() || !(same_path || retained_target) {
                return Vec::new();
            }
            (ConflictFileLoadMode::Full, Some(id))
        }
        mode => (mode, None),
    };
    repo_state.set_conflict_file_path(Some(path.clone()));
    let request = repo_state.begin_conflict_load(mode, same_path);
    repo_state.conflict_state.resolution_reload = confirmed_reload.map(ResolutionReload::Pending);
    vec![Effect::LoadConflictFile {
        request,
        repo_id,
        path,
        mode,
    }]
}
pub(super) fn current_conflict_load_mode(repo_state: &RepoState) -> ConflictFileLoadMode {
    repo_state.conflict_state.conflict_file_load_mode
}

pub(super) fn start_current_conflict_target_reload(repo_state: &mut RepoState) -> Vec<Effect> {
    let mode = current_conflict_load_mode(repo_state);
    let mut effects = Vec::with_capacity(CONFLICT_RELOAD_EFFECT_COUNT);
    append_start_current_conflict_target_reload_with_mode(&mut effects, repo_state, mode);
    effects
}

pub(super) fn append_start_current_conflict_target_reload(
    effects: &mut impl EffectAccumulator,
    repo_state: &mut RepoState,
) {
    let mode = current_conflict_load_mode(repo_state);
    append_start_current_conflict_target_reload_with_mode(effects, repo_state, mode);
}

pub(super) fn start_conflict_target_reload(repo_state: &mut RepoState, path: &Path) -> Vec<Effect> {
    let mode = current_conflict_load_mode(repo_state);
    start_conflict_target_reload_with_mode(repo_state, path, mode)
}

pub(super) fn append_start_conflict_target_reload(
    effects: &mut impl EffectAccumulator,
    repo_state: &mut RepoState,
    path: &Path,
) {
    let mode = current_conflict_load_mode(repo_state);
    append_start_conflict_target_reload_with_mode(effects, repo_state, path, mode);
}

pub(super) fn start_conflict_target_reload_with_mode(
    repo_state: &mut RepoState,
    path: &Path,
    mode: ConflictFileLoadMode,
) -> Vec<Effect> {
    let mut effects = Vec::with_capacity(CONFLICT_RELOAD_EFFECT_COUNT);
    append_start_conflict_target_reload_with_mode(&mut effects, repo_state, path, mode);
    effects
}

fn append_start_current_conflict_target_reload_with_mode(
    effects: &mut impl EffectAccumulator,
    repo_state: &mut RepoState,
    mode: ConflictFileLoadMode,
) {
    debug_assert!(repo_state.conflict_state.conflict_file_path.is_some());
    let request = repo_state.begin_conflict_load(mode, true);
    effects.push_effect(Effect::LoadSelectedConflictFile {
        request,
        repo_id: repo_state.id,
        mode,
    });
}

fn append_start_conflict_target_reload_with_mode(
    effects: &mut impl EffectAccumulator,
    repo_state: &mut RepoState,
    path: &Path,
    mode: ConflictFileLoadMode,
) {
    if repo_state.conflict_state.conflict_file_path.as_deref() == Some(path) {
        append_start_current_conflict_target_reload_with_mode(effects, repo_state, mode);
        return;
    }

    repo_state.set_conflict_file_path(Some(path.to_path_buf()));
    let request = repo_state.begin_conflict_load(mode, false);
    effects.push_effect(Effect::LoadSelectedConflictFile {
        request,
        repo_id: repo_state.id,
        mode,
    });
}
