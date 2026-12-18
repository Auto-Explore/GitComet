use super::path_display;
use gitcomet_state::model::{
    AppState, RepoId, RepoLifetime, RepoState, RepoTabMode, RepositoryKey,
};
use gitcomet_state::msg::{Msg, RepoTabsMsg, RestoredTabLocation};
use gitcomet_state::store::AppStore;
use gitcomet_state::store::repository_settings::RepositorySettingsTarget;
use gpui::{App, SharedString};
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Weak};

const LOOKUP_BATCH_SIZE: usize = 16;

pub(super) fn custom_name(repo: &RepoState) -> Option<&str> {
    repo.shared_preferences
        .as_ref()?
        .preferences
        .custom_name
        .as_deref()
}

pub(super) fn tab_identity<'a>(
    repo: &'a RepoState,
    names: &'a RepositoryNames,
) -> (Option<&'a str>, bool) {
    if repo.shared_preferences.is_none()
        && let Some(target) = names.target(&repo.spec.workdir)
    {
        (target.custom_name.as_deref(), target.linked)
    } else {
        (custom_name(repo), repo.is_linked_worktree)
    }
}

#[derive(Default)]
pub(super) struct TabGroupLabel<'a> {
    primary: Option<&'a Path>,
    alias: Option<&'a str>,
}

impl<'a> TabGroupLabel<'a> {
    pub(super) fn include(&mut self, workdir: &'a Path, alias: Option<&'a str>, linked: bool) {
        self.alias = self.alias.or(alias);
        if !linked {
            self.primary = Some(workdir);
        }
    }

    pub(super) fn path(&self, common_dir: &'a Path) -> &'a Path {
        if let Some(primary) = self.primary {
            return primary;
        }
        if common_dir.ends_with(".git")
            && let Some(parent) = common_dir.parent()
        {
            return parent;
        }
        common_dir
    }

    pub(super) fn automatic_name(&self, common_dir: &'a Path) -> SharedString {
        self.alias.map_or_else(
            || path_display::repo_path_name(self.path(common_dir)),
            SharedString::new,
        )
    }
}

pub(super) fn tab_parts(
    repo: &RepoState,
    names: &RepositoryNames,
) -> (SharedString, Option<SharedString>) {
    let path = &repo.spec.workdir;
    let (name, linked) = tab_identity(repo, names);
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
    }

    fn update(cx: &mut App, change: impl FnOnce(&mut Self)) {
        let names = cx.default_global::<Self>();
        #[cfg(target_os = "macos")]
        let previous = names.label_revision;
        change(names);
        #[cfg(target_os = "macos")]
        if names.label_revision != previous {
            cx.defer(crate::app::refresh_macos_app_menus);
        }
    }

    fn apply(rows: Vec<(PathBuf, Option<RepositorySettingsTarget>)>, cx: &mut App) {
        if rows.is_empty() {
            return;
        }
        Self::update(cx, |names| {
            for (path, target) in rows {
                names.set(path, target);
            }
        });
    }
}

pub(super) fn saved(target: &RepositorySettingsTarget, cx: &mut App) {
    RepositoryNames::update(cx, |names| {
        names.saves += 1;
        names.set(target.workdir.clone(), Some(target.clone()));
        for other in Rc::make_mut(&mut names.entries).values_mut().flatten() {
            if other.key == target.key && other.custom_name != target.custom_name {
                other.custom_name.clone_from(&target.custom_name);
                names.label_revision += 1;
            }
        }
    });
    if let Some(paths) = cx.default_global::<Pending>().deferred.take() {
        request_unseen(paths.iter(), cx);
    }
}

pub(super) fn sync_open(state: &AppState, previous: &FxHashMap<RepoId, &RepoState>, cx: &mut App) {
    let names = cx.try_global::<RepositoryNames>();
    let mut changes = Vec::new();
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
        if names
            .and_then(|names| names.target(path))
            .is_some_and(|target| {
                target.key == snapshot.key
                    && target.linked == repo.is_linked_worktree
                    && target.custom_name == snapshot.preferences.custom_name
            })
        {
            continue;
        }
        changes.push((
            path.clone(),
            Some(RepositorySettingsTarget {
                key: snapshot.key.clone(),
                workdir: path.clone(),
                linked: repo.is_linked_worktree,
                custom_name: snapshot.preferences.custom_name.clone(),
            }),
        ));
    }
    RepositoryNames::apply(changes, cx);
}

struct Lookup {
    path: PathBuf,
    tab: Option<(Weak<AppStore>, RepoLifetime)>,
    read_branch: bool,
}

struct LookupResult {
    request: Lookup,
    target: Option<RepositorySettingsTarget>,
    branch: Option<String>,
}

#[derive(Default)]
struct Pending {
    paths: std::collections::VecDeque<Lookup>,
    running: bool,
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

pub(super) fn lookup_restored_tabs(
    previous: Option<&AppState>,
    state: &AppState,
    store: &Arc<AppStore>,
    cx: &mut App,
) {
    let grouped =
        |state: &AppState| state.repo_tab_mode == RepoTabMode::Grouped && state.repos.len() > 1;
    let repos = state.repos.iter().filter(|repo| {
        repo.shared_preferences.is_none() && !repo.is_provisional_external_drop_open()
    });
    let group = grouped(state);
    request_missing(
        repos
            .clone()
            .filter(|repo| !group || !repo.accepts_restored_tab_location())
            .map(|repo| &repo.spec.workdir),
        cx,
    );
    if !group {
        return;
    }
    if !repos
        .clone()
        .any(|repo| repo.accepts_restored_tab_location())
    {
        return;
    }
    let previous: FxHashMap<_, _> = previous
        .filter(|state| grouped(state))
        .into_iter()
        .flat_map(restored_tabs)
        .map(|(repo, has_group)| (repo.lifetime_id(), (&repo.spec.workdir, has_group)))
        .collect();
    enqueue(
        restored_tabs(state).filter_map(|(repo, read_branch)| {
            let lifetime = repo.lifetime_id();
            if let Some((path, had_group)) = previous.get(&lifetime)
                && *path == &repo.spec.workdir
                && (!read_branch || *had_group)
            {
                return None;
            }
            Some(Lookup {
                path: repo.spec.workdir.clone(),
                tab: Some((Arc::downgrade(store), lifetime)),
                read_branch,
            })
        }),
        cx,
    );
}

fn restored_tabs(state: &AppState) -> impl Iterator<Item = (&RepoState, bool)> {
    state.repo_tab_groups().into_iter().flat_map(|group| {
        let grouped = group.members.len() > 1;
        group
            .members
            .into_iter()
            .filter(|repo| repo.accepts_restored_tab_location())
            .map(move |repo| (repo, grouped))
    })
}

pub(super) fn request_unseen<'a>(paths: impl Iterator<Item = &'a PathBuf>, cx: &mut App) {
    let names = RepositoryNames::snapshot(cx);
    request(paths.filter(|path| !names.entries.contains_key(*path)), cx);
}

pub(crate) fn request<'a>(paths: impl Iterator<Item = &'a PathBuf>, cx: &mut App) {
    enqueue(
        paths.map(|path| Lookup {
            path: path.clone(),
            tab: None,
            read_branch: false,
        }),
        cx,
    );
}

fn enqueue(requests: impl Iterator<Item = Lookup>, cx: &mut App) {
    let Some(settings) = crate::app::repository_settings(cx) else {
        return;
    };
    let pending = cx.default_global::<Pending>();
    for request in requests {
        if request.tab.is_some() || pending.requested.insert(request.path.clone()) {
            pending.paths.push_back(request);
        }
    }
    if pending.running || pending.paths.is_empty() {
        return;
    }
    pending.running = true;
    cx.spawn(async move |cx| {
        let mut lookup = crate::ui_runtime::background_compute(move || settings.lookup()).await;
        loop {
            let (before, paths) = cx.update(|cx| {
                let pending = cx.default_global::<Pending>();
                let count = pending.paths.len().min(LOOKUP_BATCH_SIZE);
                let paths = pending.paths.drain(..count).collect::<Vec<_>>();
                (RepositoryNames::snapshot(cx), paths)
            });
            if paths.is_empty() {
                break;
            }
            let (reader, rows) = crate::ui_runtime::background_compute(move || {
                let rows = paths
                    .into_iter()
                    .map(|request| {
                        let (target, branch) = if request.read_branch {
                            lookup.resolve_tab(&request.path).ok().unzip()
                        } else {
                            (lookup.resolve(&request.path).ok(), None)
                        };
                        LookupResult {
                            request,
                            target,
                            branch: branch.flatten(),
                        }
                    })
                    .collect::<Vec<_>>();
                (lookup, rows)
            })
            .await;
            lookup = reader;
            if !cx.update(move |cx| finish_batch(before, rows, cx)) {
                break;
            }
        }
    })
    .detach();
}

fn finish_batch(before: RepositoryNames, rows: Vec<LookupResult>, cx: &mut App) -> bool {
    let names = RepositoryNames::snapshot(cx);
    let pending = cx.default_global::<Pending>();
    if before.saves != names.saves {
        pending
            .paths
            .extend(rows.into_iter().map(|row| row.request));
        return true;
    }
    let mut updates = Vec::new();
    let mut windows: Vec<(Arc<AppStore>, Vec<RestoredTabLocation>)> = Vec::new();
    for LookupResult {
        request: Lookup { path, tab, .. },
        target,
        branch,
    } in rows
    {
        if let Some((store, lifetime)) = tab {
            let Some(store) = store.upgrade() else {
                continue;
            };
            let common_dir = match target.as_ref().map(|target| &target.key) {
                Some(RepositoryKey::CommonDir(dir)) => Some(Arc::from(dir.as_path())),
                Some(RepositoryKey::Worktree(_)) | None => None,
            };
            let location = RestoredTabLocation {
                lifetime,
                workdir: path.clone(),
                common_dir,
                branch: branch.map(Into::into),
            };
            if let Some((_, locations)) = windows
                .iter_mut()
                .find(|(other, _)| Arc::ptr_eq(&store, other))
            {
                locations.push(location);
            } else {
                windows.push((store, vec![location]));
            }
        } else {
            pending.requested.remove(&path);
        }
        let current = names.entries.get(&path);
        if current == before.entries.get(&path) && current != Some(&target) {
            updates.push((path, target));
        }
    }
    pending.running = !pending.paths.is_empty();
    let more = pending.running;
    drop((before, names));
    RepositoryNames::apply(updates, cx);
    for (store, locations) in windows {
        store.dispatch(Msg::RepoTabs(RepoTabsMsg::RestoredLocations(locations)));
    }
    more
}
