use super::path_display;
use gitcomet_core::services::RepositoryLocation;
use gitcomet_state::model::{
    AppState, RepoId, RepoLifetime, RepoState, RepoTabMode, RepositoryKey,
};
use gitcomet_state::msg::{Msg, RepoTabLocation, RepoTabsMsg};
use gitcomet_state::store::AppStore;
use gitcomet_state::store::repository_settings::RepositorySettingsTarget;
use gpui::{App, SharedString};
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::{SmallVec, smallvec};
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
    superprojects: Rc<FxHashMap<PathBuf, Arc<[PathBuf]>>>,
    pub(crate) label_revision: u64,
    saves: u64,
}
gitcomet_ui_kit::observed_global_state!(RepositoryNames);

impl RepositoryNames {
    pub(crate) fn snapshot(cx: &App) -> Self {
        cx.try_read_global::<Self>().cloned().unwrap_or_default()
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

    pub(crate) fn is_submodule(&self, path: &Path) -> bool {
        !self.superprojects(path).is_empty()
    }

    pub(super) fn superprojects(&self, path: &Path) -> &[PathBuf] {
        self.superprojects.get(path).map_or(&[], Arc::as_ref)
    }

    fn set_superprojects(&mut self, changes: FxHashMap<PathBuf, Arc<[PathBuf]>>) {
        if changes.is_empty() {
            return;
        }
        let superprojects = Rc::make_mut(&mut self.superprojects);
        for (path, parents) in changes {
            if parents.is_empty() {
                superprojects.remove(&path);
            } else {
                superprojects.insert(path, parents);
            }
        }
        self.label_revision += 1;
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
        let relabelled = gitcomet_ui_kit::globals::update_default::<Self, _>(cx, |names| {
            let previous = names.label_revision;
            change(names);
            names.label_revision != previous
        });
        #[cfg(target_os = "macos")]
        if relabelled {
            cx.defer(crate::app::refresh_macos_app_menus);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = relabelled;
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
    if let Some(paths) = with_pending(cx, |pending| pending.deferred.take()) {
        request_unseen(paths.iter(), cx);
    }
}

pub(super) fn sync_open(state: &AppState, previous: &FxHashMap<RepoId, &RepoState>, cx: &mut App) {
    let names = cx.try_read_global::<RepositoryNames>();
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

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum LookupKind {
    Superprojects,
    Settings,
    Branch,
}

struct Lookup {
    path: PathBuf,
    tabs: SmallVec<[(Weak<AppStore>, RepoLifetime); 1]>,
    kind: LookupKind,
    location: Option<RepositoryLocation>,
}

struct LookupResult {
    request: Lookup,
    target: Option<RepositorySettingsTarget>,
    branch: Option<String>,
    superprojects: Option<Arc<[PathBuf]>>,
}

#[derive(Default)]
struct Pending {
    paths: std::collections::VecDeque<PathBuf>,
    running: bool,
    requested: FxHashMap<PathBuf, Lookup>,
    deferred: Option<FxHashSet<PathBuf>>,
}
gitcomet_ui_kit::global_state!(Pending);

impl Pending {
    fn push(&mut self, request: Lookup) {
        if let Some(queued) = self.requested.get_mut(&request.path) {
            queued.kind = queued.kind.max(request.kind);
            if request.location.is_some() {
                queued.location = request.location;
            }
            for (store, lifetime) in request.tabs {
                if !queued.tabs.iter().any(|(_, id)| *id == lifetime) {
                    queued.tabs.push((store, lifetime));
                }
            }
        } else {
            self.paths.push_back(request.path.clone());
            self.requested.insert(request.path.clone(), request);
        }
    }

    fn next_batch(&mut self) -> Vec<Lookup> {
        let count = self.paths.len().min(LOOKUP_BATCH_SIZE);
        self.paths
            .drain(..count)
            .map(|path| self.requested.remove(&path).unwrap())
            .collect()
    }
}

fn with_pending<R>(cx: &mut App, f: impl FnOnce(&mut Pending) -> R) -> R {
    gitcomet_ui_kit::globals::update_default::<Pending, _>(cx, |pending| f(pending))
}

pub(crate) fn initialize(has_names: bool, cx: &mut App) {
    if !has_names {
        with_pending(cx, |pending| pending.deferred = Some(FxHashSet::default()));
    }
}

fn name_lookup(path: &Path, pending: &mut Pending) -> LookupKind {
    match &mut pending.deferred {
        Some(deferred) => {
            deferred.insert(path.to_owned());
            LookupKind::Superprojects
        }
        None => LookupKind::Settings,
    }
}

pub(crate) fn refresh_names<'a>(paths: impl Iterator<Item = &'a PathBuf>, cx: &mut App) {
    let requests = with_pending(cx, |pending| {
        paths
            .map(|path| Lookup {
                path: path.clone(),
                tabs: SmallVec::new(),
                kind: name_lookup(path, pending),
                location: None,
            })
            .collect::<Vec<_>>()
    });
    enqueue(requests.into_iter(), cx);
}

fn restored_tabs(state: &AppState) -> FxHashMap<RepoLifetime, bool> {
    if state.repo_tab_mode != RepoTabMode::Grouped
        || state.repos.len() < 2
        || !state
            .repos
            .iter()
            .any(RepoState::accepts_restored_tab_location)
    {
        return FxHashMap::default();
    }
    state
        .repo_tab_groups()
        .iter()
        .flat_map(|group| {
            let grouped = group.worktrees.len() > 1 || !group.worktrees[0].children.is_empty();
            group
                .tabs()
                .filter(|repo| repo.accepts_restored_tab_location())
                .map(move |repo| (repo.lifetime_id(), grouped))
        })
        .collect()
}

pub(super) fn lookup_tabs(
    previous: Option<&AppState>,
    state: &AppState,
    store: &Arc<AppStore>,
    cx: &mut App,
) {
    let prior: FxHashMap<_, _> = previous
        .into_iter()
        .flat_map(|state| &state.repos)
        .map(|repo| (repo.lifetime_id(), repo))
        .collect();
    let changed = |repo: &RepoState| {
        prior.get(&repo.lifetime_id()).is_none_or(|old| {
            old.spec.workdir != repo.spec.workdir
                || old.can_identify_checkout() != repo.can_identify_checkout()
                || old.open_rev != repo.open_rev
                || old.awaiting_tab_location() != repo.awaiting_tab_location()
                || (repo.has_tracked_tab_location()
                    && (old.tab_common_dir() != repo.tab_common_dir()
                        || old.is_linked_worktree != repo.is_linked_worktree))
        })
    };
    let changed_parents: FxHashSet<_> = state
        .repos
        .iter()
        .filter(|repo| {
            changed(repo)
                || prior.get(&repo.lifetime_id()).is_some_and(|old| {
                    old.submodules_rev != repo.submodules_rev
                        || old.staged_status_rev != repo.staged_status_rev
                        || old.head_branch_rev != repo.head_branch_rev
                        || old.detached_head_commit != repo.detached_head_commit
                        || (old.branches_rev != repo.branches_rev
                            && old.head_commit_id() != repo.head_commit_id())
                })
        })
        .map(|repo| repo.spec.workdir.as_path())
        .collect();
    let restored = restored_tabs(state);
    let previously_restored = previous
        .filter(|_| !restored.is_empty())
        .map(restored_tabs)
        .unwrap_or_default();
    let names = RepositoryNames::snapshot(cx);
    let mut requests = Vec::new();
    with_pending(cx, |pending| {
        for repo in &state.repos {
            if repo.is_provisional_external_drop_open() {
                continue;
            }
            let lifetime = repo.lifetime_id();
            let path = &repo.spec.workdir;
            let restore = restored.get(&lifetime);
            if restore.is_some() && repo.awaiting_tab_location() {
                continue;
            }
            if !changed(repo)
                && !path
                    .ancestors()
                    .skip(1)
                    .any(|p| changed_parents.contains(p))
                && restore.is_none_or(|read_branch| {
                    previously_restored.get(&lifetime) == Some(read_branch)
                })
            {
                continue;
            }
            let kind = match restore {
                Some(true) => LookupKind::Branch,
                Some(false) => LookupKind::Settings,
                None if repo.shared_preferences.is_none() && !names.entries.contains_key(path) => {
                    name_lookup(path, pending)
                }
                None => LookupKind::Superprojects,
            };
            requests.push(Lookup {
                path: path.clone(),
                tabs: smallvec![(Arc::downgrade(store), lifetime)],
                kind,
                location: repo.has_tracked_tab_location().then(|| RepositoryLocation {
                    common_dir: repo.tab_common_dir().map(Path::to_owned),
                    linked: repo.is_linked_worktree,
                }),
            });
        }
    });
    enqueue(requests.into_iter(), cx);
}

pub(super) fn request_unseen<'a>(paths: impl Iterator<Item = &'a PathBuf>, cx: &mut App) {
    let names = RepositoryNames::snapshot(cx);
    request(paths.filter(|path| !names.entries.contains_key(*path)), cx);
}

pub(crate) fn request<'a>(paths: impl Iterator<Item = &'a PathBuf>, cx: &mut App) {
    enqueue(
        paths.map(|path| Lookup {
            path: path.clone(),
            tabs: SmallVec::new(),
            kind: LookupKind::Settings,
            location: None,
        }),
        cx,
    );
}

fn enqueue(requests: impl Iterator<Item = Lookup>, cx: &mut App) {
    let Some(settings) = crate::app::repository_settings(cx) else {
        return;
    };
    let start = with_pending(cx, |pending| {
        for request in requests {
            pending.push(request);
        }
        if pending.running || pending.paths.is_empty() {
            return false;
        }
        pending.running = true;
        true
    });
    if !start {
        return;
    }
    cx.spawn(async move |cx| {
        let mut lookup = crate::ui_runtime::background_compute(move || settings.lookup()).await;
        loop {
            let (before, paths) = cx.update(|cx| {
                let paths = with_pending(cx, Pending::next_batch);
                (RepositoryNames::snapshot(cx), paths)
            });
            if paths.is_empty() {
                break;
            }
            let (reader, rows) = crate::ui_runtime::background_compute(move || {
                let rows = paths
                    .into_iter()
                    .map(|mut request| {
                        let (target, branch) = match (request.kind, request.location.take()) {
                            (LookupKind::Superprojects, _) => (None, None),
                            (_, Some(location)) => {
                                (Some(lookup.target(&request.path, location)), None)
                            }
                            (LookupKind::Branch, None) => {
                                lookup.resolve_tab(&request.path).ok().unzip()
                            }
                            (LookupKind::Settings, None) => {
                                (lookup.resolve(&request.path).ok(), None)
                            }
                        };
                        let superprojects = lookup.superprojects(&request.path).ok().map(Arc::from);
                        LookupResult {
                            request,
                            target,
                            branch: branch.flatten(),
                            superprojects,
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
    let (updates, ancestry, windows, more) = with_pending(cx, |pending| {
        let mut updates = Vec::new();
        let mut ancestry = FxHashMap::default();
        let mut windows: Vec<(Arc<AppStore>, Vec<RepoTabLocation>)> = Vec::new();
        for LookupResult {
            request,
            target,
            branch,
            superprojects,
        } in rows
        {
            if before.saves != names.saves || pending.requested.contains_key(&request.path) {
                pending.push(request);
                continue;
            }
            let Lookup {
                path, tabs, kind, ..
            } = request;
            if let Some(parents) = &superprojects
                && names.superprojects(&path) != parents.as_ref()
            {
                ancestry.insert(path.clone(), Arc::clone(parents));
            }
            let branch = branch.map(Arc::<str>::from);
            for (store, lifetime) in tabs {
                let Some(store) = store.upgrade() else {
                    continue;
                };
                let common_dir = match target.as_ref().map(|target| &target.key) {
                    Some(RepositoryKey::CommonDir(dir)) => Some(Arc::from(dir.as_path())),
                    Some(RepositoryKey::Worktree(_)) | None => None,
                };
                let location = RepoTabLocation {
                    lifetime,
                    workdir: path.clone(),
                    superprojects: superprojects.clone(),
                    common_dir,
                    branch: branch.clone(),
                };
                if let Some((_, locations)) = windows
                    .iter_mut()
                    .find(|(other, _)| Arc::ptr_eq(&store, other))
                {
                    locations.push(location);
                } else {
                    windows.push((store, vec![location]));
                }
            }
            if kind == LookupKind::Superprojects {
                continue;
            }
            let current = names.entries.get(&path);
            if current == before.entries.get(&path) && current != Some(&target) {
                updates.push((path, target));
            }
        }
        pending.running = !pending.paths.is_empty();
        (updates, ancestry, windows, pending.running)
    });
    drop((before, names));
    // One write, so subscribers hear of the batch once.
    if !updates.is_empty() || !ancestry.is_empty() {
        RepositoryNames::update(cx, |names| {
            for (path, target) in updates {
                names.set(path, target);
            }
            names.set_superprojects(ancestry);
        });
    }
    for (store, locations) in windows {
        store.dispatch(Msg::RepoTabs(RepoTabsMsg::Locations(locations)));
    }
    more
}
