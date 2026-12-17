use super::path_display;
use gitcomet_state::model::{AppState, RepoId, RepoState};
use gitcomet_state::store::repository_settings::RepositorySettingsTarget;
use gpui::{App, SharedString};
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub(super) fn custom_name(repo: &RepoState) -> Option<&str> {
    repo.shared_preferences
        .as_ref()?
        .preferences
        .custom_name
        .as_deref()
}

pub(super) fn tab_parts(
    repo: &RepoState,
    names: &RepositoryNames,
) -> (SharedString, Option<SharedString>) {
    let path = &repo.spec.workdir;
    let (name, linked) = if repo.shared_preferences.is_none()
        && let Some(target) = names.target(path)
    {
        (target.custom_name.as_deref(), target.linked)
    } else {
        (custom_name(repo), repo.is_linked_worktree)
    };
    match name {
        Some(name) => (
            name.to_owned().into(),
            linked.then(|| path_display::repo_path_name(path)),
        ),
        None => (path_display::repo_path_name(path), None),
    }
}

pub(super) fn display_name(repo: &RepoState) -> SharedString {
    label(
        &repo.spec.workdir,
        custom_name(repo),
        repo.is_linked_worktree,
    )
}

pub(crate) fn label(path: &Path, name: Option<&str>, linked: bool) -> SharedString {
    match name {
        Some(name) if linked => format!("{name} · {}", path_display::repo_path_name(path)).into(),
        Some(name) => name.to_owned().into(),
        None => path_display::repo_path_name(path),
    }
}

#[derive(Clone, Default)]
pub(crate) struct RepositoryNames {
    entries: Rc<FxHashMap<PathBuf, Option<RepositorySettingsTarget>>>,
    revision: u64,
    pub(crate) label_revision: u64,
    saves: u64,
}

impl gpui::Global for RepositoryNames {}

impl RepositoryNames {
    pub(crate) fn snapshot(cx: &App) -> Self {
        cx.try_global::<Self>().cloned().unwrap_or_default()
    }

    pub(crate) fn target(&self, path: &Path) -> Option<&RepositorySettingsTarget> {
        self.entries.get(path)?.as_ref()
    }

    pub(crate) fn custom_name(&self, path: &Path) -> Option<&str> {
        self.target(path)?.custom_name.as_deref()
    }

    pub(crate) fn alias(&self, path: &Path) -> Option<SharedString> {
        let target = self.target(path)?;
        let name = target.custom_name.as_deref()?;
        Some(label(path, Some(name), target.linked))
    }

    pub(crate) fn unavailable(&self, path: &Path) -> bool {
        matches!(self.entries.get(path), Some(None))
    }

    fn set(&mut self, path: PathBuf, target: Option<RepositorySettingsTarget>) {
        if self.entries.get(&path) == Some(&target) {
            return;
        }
        if self.custom_name(&path).is_some()
            || target
                .as_ref()
                .is_some_and(|target| target.custom_name.is_some())
        {
            self.label_revision += 1;
        }
        Rc::make_mut(&mut self.entries).insert(path, target);
        self.revision += 1;
    }

    fn publish(self, cx: &mut App) {
        if cx.try_global::<Self>().map_or(0, |names| names.revision) == self.revision {
            return;
        }
        #[cfg(target_os = "macos")]
        if cx
            .try_global::<Self>()
            .map_or(0, |names| names.label_revision)
            != self.label_revision
        {
            cx.defer(crate::app::refresh_macos_app_menus);
        }
        cx.set_global(self);
    }
}

pub(super) fn saved(target: &RepositorySettingsTarget, cx: &mut App) {
    let mut names = RepositoryNames::snapshot(cx);
    names.saves += 1;
    names.revision += 1;
    names.set(target.workdir.clone(), Some(target.clone()));
    for other in Rc::make_mut(&mut names.entries).values_mut().flatten() {
        if other.key == target.key && other.custom_name != target.custom_name {
            other.custom_name.clone_from(&target.custom_name);
            names.label_revision += 1;
            names.revision += 1;
        }
    }
    names.publish(cx);
    if let Some(paths) = cx.default_global::<Pending>().deferred.take() {
        request_unseen(paths.iter(), cx);
    }
}

pub(super) fn sync_open(state: &AppState, previous: &FxHashMap<RepoId, &RepoState>, cx: &mut App) {
    let mut names = RepositoryNames::snapshot(cx);
    for repo in &state.repos {
        let Some(snapshot) = &repo.shared_preferences else {
            continue;
        };
        if previous.get(&repo.id).is_some_and(|prior| {
            prior
                .shared_preferences
                .as_ref()
                .is_some_and(|s| s.revision == snapshot.revision && s.key == snapshot.key)
                && prior.spec.workdir == repo.spec.workdir
                && prior.is_linked_worktree == repo.is_linked_worktree
        }) {
            continue;
        }
        let path = &repo.spec.workdir;
        if names.target(path).is_some_and(|target| {
            target.key == snapshot.key
                && target.linked == repo.is_linked_worktree
                && target.custom_name == snapshot.preferences.custom_name
        }) {
            continue;
        }
        names.set(
            path.clone(),
            Some(RepositorySettingsTarget {
                key: snapshot.key.clone(),
                workdir: path.clone(),
                linked: repo.is_linked_worktree,
                custom_name: snapshot.preferences.custom_name.clone(),
            }),
        );
    }
    names.publish(cx);
}

#[derive(Default)]
struct Pending {
    paths: std::collections::VecDeque<PathBuf>,
    requested: FxHashSet<PathBuf>,
    deferred: Option<FxHashSet<PathBuf>>,
}

impl gpui::Global for Pending {}

pub(crate) fn initialize(has_names: bool, cx: &mut App) {
    if !has_names {
        cx.default_global::<Pending>().deferred = Some(FxHashSet::default());
    }
}

pub(crate) fn refresh_names<'a>(paths: impl Iterator<Item = &'a PathBuf>, cx: &mut App) {
    if let Some(deferred) = &mut cx.default_global::<Pending>().deferred {
        deferred.extend(paths.cloned());
        return;
    }
    request(paths, cx);
}

pub(super) fn request_missing<'a>(paths: impl Iterator<Item = &'a PathBuf>, cx: &mut App) {
    let names = RepositoryNames::snapshot(cx);
    refresh_names(paths.filter(|path| !names.entries.contains_key(*path)), cx);
}

pub(super) fn request_unseen<'a>(paths: impl Iterator<Item = &'a PathBuf>, cx: &mut App) {
    let names = RepositoryNames::snapshot(cx);
    request(paths.filter(|path| !names.entries.contains_key(*path)), cx);
}

pub(crate) fn request<'a>(paths: impl Iterator<Item = &'a PathBuf>, cx: &mut App) {
    let Some(settings) = crate::app::repository_settings(cx) else {
        return;
    };
    let pending = cx.default_global::<Pending>();
    let running = !pending.requested.is_empty();
    for path in paths {
        if pending.requested.insert(path.clone()) {
            pending.paths.push_back(path.clone());
        }
    }
    if running || pending.paths.is_empty() {
        return;
    }
    cx.spawn(async move |cx| {
        let mut lookup = crate::ui_runtime::background_compute(move || settings.lookup()).await;
        loop {
            let (before, paths) = cx.update(|cx| {
                let pending = cx.default_global::<Pending>();
                let count = pending.paths.len().min(16);
                let paths = pending.paths.drain(..count).collect::<Vec<_>>();
                (RepositoryNames::snapshot(cx), paths)
            });
            if paths.is_empty() {
                break;
            }
            let (reader, rows) = crate::ui_runtime::background_compute(move || {
                let rows = paths
                    .into_iter()
                    .map(|path| {
                        let result = lookup.resolve(&path).ok();
                        (path, result)
                    })
                    .collect::<Vec<_>>();
                (lookup, rows)
            })
            .await;
            lookup = reader;
            let more = cx.update(move |cx| {
                let mut names = RepositoryNames::snapshot(cx);
                let pending = cx.default_global::<Pending>();
                if before.saves != names.saves {
                    pending.paths.extend(rows.into_iter().map(|(path, _)| path));
                    return true;
                }
                for (path, target) in rows {
                    pending.requested.remove(&path);
                    if names.entries.get(&path) == before.entries.get(&path) {
                        names.set(path, target);
                    }
                }
                let more = !pending.paths.is_empty();
                names.publish(cx);
                more
            });
            if !more {
                break;
            }
        }
    })
    .detach();
}
