use super::repository_names::{self, RepositoryNames};
use crate::view::worktree_checkouts::WorktreeHead;
use crate::view::{RepoGroupClose, RepoGroupCloseTab, path_display};
use gitcomet_core::domain::HeadTracking;
use gitcomet_state::model::{AppState, RepoId, RepoIncomingState, RepoState, RepoTabGroup};
use gitcomet_state::msg::RepoTabSource;
use gitcomet_state::session::Workspace;
use gpui::SharedString;
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::Path;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct GroupSpan {
    pub header: usize,
    pub last: usize,
    pub collapsed: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Slot {
    pub source: RepoTabSource,
    pub group: Option<GroupSpan>,
}

impl Slot {
    pub(super) fn checkout(self) -> Option<RepoId> {
        match self.source {
            RepoTabSource::Group(_) => None,
            RepoTabSource::Worktree(id) | RepoTabSource::Standalone(id) => Some(id),
        }
    }
}

pub(super) struct Header {
    pub key: Arc<Path>,
    pub name: SharedString,
    pub count: usize,
    pub collapsed: bool,
}

pub(super) enum Content<'a> {
    Header(Header),
    Checkout(&'a RepoState, (SharedString, Option<SharedString>)),
}

pub(super) struct Entry<'a> {
    pub slot: Slot,
    pub content: Content<'a>,
}

fn group_title(
    group: &RepoTabGroup<'_>,
    key: &Path,
    names: &RepositoryNames,
    workspace: Option<&Workspace>,
) -> SharedString {
    if let Some(name) = workspace.and_then(|ws| ws.tab_group_names.get(key)) {
        return SharedString::new(name.as_str());
    }
    let mut label = repository_names::TabGroupLabel::default();
    for repo in &group.members {
        let (name, linked) = repository_names::tab_identity(repo, names);
        label.include(&repo.spec.workdir, name, linked);
    }
    label.automatic_name(key)
}

fn branch_or_folder(
    repo: &RepoState,
    listed: Option<&gitcomet_core::domain::Worktree>,
) -> SharedString {
    let branch = listed
        .and_then(|tree| tree.branch.as_deref())
        .map(SharedString::new);
    let head = WorktreeHead::of(
        branch.as_ref(),
        listed.is_some_and(|tree| tree.detached),
        Some(repo),
    );
    if !repo.is_bare() {
        if let Some(branch) = head.branch() {
            return branch.clone();
        }
        if head == WorktreeHead::Unknown && !repo.is_backend_parked() {
            if !repo.incoming_is_stale()
                && let RepoIncomingState::Current(snapshot) = &repo.incoming
            {
                match &snapshot.tracking {
                    HeadTracking::Tracking { branch, .. } | HeadTracking::Untracked { branch } => {
                        return SharedString::new(branch.as_str());
                    }
                    HeadTracking::Detached => {
                        return path_display::repo_path_name(&repo.spec.workdir);
                    }
                }
            }
            if let Some(branch) = &repo.restored_tab_branch {
                return SharedString::new(branch.as_ref());
            }
        }
    }
    path_display::repo_path_name(&repo.spec.workdir)
}

fn worktrees_by_path<'a>(
    group: &RepoTabGroup<'a>,
) -> FxHashMap<&'a std::path::PathBuf, &'a gitcomet_core::domain::Worktree> {
    group
        .latest_worktrees()
        .map_or(&[][..], |(_, list)| list)
        .iter()
        .map(|tree| (&tree.path, tree))
        .collect()
}

pub(super) fn group_close(
    key: &Arc<Path>,
    state: &AppState,
    names: &RepositoryNames,
    workspace: Option<&Workspace>,
) -> Option<Arc<RepoGroupClose>> {
    let group = state
        .repo_tab_groups()
        .into_iter()
        .find(|group| group.common_dir() == Some(key.as_ref()))?;
    let name = group_title(&group, key, names, workspace);
    let listed = worktrees_by_path(&group);
    let tabs = group
        .members
        .into_iter()
        .map(|repo| {
            let label = branch_or_folder(repo, listed.get(&repo.spec.workdir).copied());
            RepoGroupCloseTab {
                id: repo.id,
                lifetime: repo.lifetime_id(),
                workdir: repo.spec.workdir.clone(),
                label,
            }
        })
        .collect();
    Some(Arc::new(RepoGroupClose {
        key: key.clone(),
        name,
        tabs,
    }))
}

pub(super) fn project<'a>(
    state: &'a AppState,
    names: &RepositoryNames,
    workspace: Option<&Workspace>,
    collapsed: &mut FxHashSet<Arc<Path>>,
) -> Vec<Entry<'a>> {
    let groups = state.repo_tab_groups();
    if !collapsed.is_empty() {
        let keys: FxHashSet<_> = groups.iter().filter_map(RepoTabGroup::common_dir).collect();
        collapsed.retain(|key| keys.contains(key.as_ref()));
    }
    let mut entries = Vec::with_capacity(state.repos.len());
    for group in groups {
        let first = group.members[0];
        let Some(key) = group.common_dir() else {
            entries.push(Entry {
                slot: Slot {
                    source: RepoTabSource::Standalone(first.id),
                    group: None,
                },
                content: Content::Checkout(first, repository_names::tab_parts(first, names)),
            });
            continue;
        };
        let folded = collapsed.contains(key);
        let visible = |repo: &&RepoState| !folded || Some(repo.id) == state.active_repo;
        let count = group.members.len();
        let header = entries.len();
        let span = Some(GroupSpan {
            header,
            collapsed: folded,
            last: header
                + if folded {
                    group.members.iter().filter(|repo| visible(repo)).count()
                } else {
                    count
                },
        });
        entries.push(Entry {
            slot: Slot {
                source: RepoTabSource::Group(first.id),
                group: span,
            },
            content: Content::Header(Header {
                key: key.into(),
                name: group_title(&group, key, names, workspace),
                count,
                collapsed: folded,
            }),
        });
        let listed = worktrees_by_path(&group);
        for repo in group.members.into_iter().filter(visible) {
            let name = branch_or_folder(repo, listed.get(&repo.spec.workdir).copied());
            entries.push(Entry {
                slot: Slot {
                    source: RepoTabSource::Worktree(repo.id),
                    group: span,
                },
                content: Content::Checkout(repo, (name, None)),
            });
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_core::domain::{RepoSpec, Worktree};
    use gitcomet_state::model::{
        Loadable, RepoTabMode, RepositoryKey, RepositoryPreferencesSnapshot,
    };

    fn checkout(id: u64, folder: &str, branch: Option<&str>) -> RepoState {
        let path = Path::new("/work").join(folder);
        let mut repo = RepoState::new_opening(RepoId(id), RepoSpec { workdir: path });
        repo.common_dir = Some(Arc::from(Path::new("/work/project/.git")));
        repo.is_linked_worktree = folder != "project";
        repo.head_branch =
            branch.map_or(Loadable::NotLoaded, |branch| Loadable::Ready(branch.into()));
        repo
    }

    fn titles(state: &AppState) -> Vec<String> {
        project(
            state,
            &RepositoryNames::default(),
            None,
            &mut FxHashSet::default(),
        )
        .into_iter()
        .map(|entry| match entry.content {
            Content::Header(header) => format!("[{}]", header.name),
            Content::Checkout(_, (name, Some(folder))) => format!("{name}/{folder}"),
            Content::Checkout(_, (name, None)) => name.to_string(),
        })
        .collect()
    }

    #[test]
    fn grouped_children_use_the_sidebar_head_and_fall_back_to_the_folder() {
        let mut state = AppState::test_default();
        state.repos = vec![
            checkout(1, "project", Some("main")),
            checkout(2, "topic-tree", Some("feat/new")),
            checkout(3, "detached", Some("HEAD")),
            checkout(4, "pending", None),
            checkout(5, "unknown", None),
        ];
        state.repos[0].worktrees = Loadable::Ready(Arc::new(
            ["topic-tree", "detached", "pending"]
                .into_iter()
                .map(|folder| Worktree {
                    path: Path::new("/work").join(folder),
                    branch: Some("listed".into()),
                    head: None,
                    bare: false,
                    detached: false,
                    last_activity: None,
                    missing: false,
                })
                .collect(),
        ));
        assert_eq!(
            titles(&state),
            [
                "[project]",
                "main",
                "feat/new",
                "detached",
                "listed",
                "unknown"
            ]
        );
        state.repos[1].set_backend_parked_for_test(true);
        assert_eq!(titles(&state)[2], "listed");
        state.repos[3].restored_tab_branch = Some("old".into());
        assert_eq!(titles(&state)[4], "listed");
        state.repos[4].restored_tab_branch = Some("newly-restored".into());
        assert_eq!(titles(&state)[5], "newly-restored");
        state.repos[4].incoming =
            RepoIncomingState::Current(gitcomet_state::model::RepoIncomingSnapshot {
                tracking: HeadTracking::Untracked {
                    branch: "retained".into(),
                },
                checked_at: std::time::UNIX_EPOCH,
            });
        assert_eq!(titles(&state)[5], "retained");
        state.repos[4].set_backend_parked_for_test(true);
        assert_eq!(titles(&state)[5], "unknown");
        state.repo_tab_mode = RepoTabMode::Flat;
        assert_eq!(
            titles(&state),
            ["project", "topic-tree", "detached", "pending", "unknown"]
        );
    }

    #[test]
    fn workspace_name_overrides_only_the_matching_group_and_its_confirmation() {
        let mut state = AppState::test_default();
        let mut workspace = Workspace::new(Vec::new());
        let key = Path::new("/work/project/.git");
        workspace
            .tab_group_names
            .insert(key.into(), "Client".into());
        let mut repo = checkout(1, "project", Some("main"));
        let mut preferences = gitcomet_state::model::SharedRepositoryPreferences::default();
        preferences.custom_name = Some("Shared".into());
        repo.shared_preferences = Some(RepositoryPreferencesSnapshot {
            key: RepositoryKey::CommonDir(key.into()),
            revision: 1,
            preferences: Arc::new(preferences),
        });
        state.repos = vec![repo, checkout(2, "topic", Some("feature"))];
        let names = RepositoryNames::default();
        let mut collapsed = FxHashSet::default();
        let entries = project(&state, &names, Some(&workspace), &mut collapsed);
        assert!(matches!(&entries[0].content, Content::Header(header) if header.name == "Client"));
        let close = group_close(&Arc::from(key), &state, &names, Some(&workspace)).unwrap();
        assert_eq!(close.name, "Client");
        assert_eq!(close.tabs[1].label, "feature");
        assert_eq!(titles(&state), ["[Shared]", "main", "feature"]);
        state.repos.pop();
        let entries = project(&state, &names, Some(&workspace), &mut collapsed);
        assert!(
            matches!(&entries[0].content, Content::Checkout(_, (name, None)) if name == "Shared")
        );
    }

    #[test]
    fn linked_only_header_uses_the_common_repository_or_its_alias() {
        let mut state = AppState::test_default();
        state.repos = vec![checkout(1, "feature-tree", Some("feature"))];
        assert_eq!(titles(&state), ["feature-tree"]);
        state.repos.push(checkout(2, "other-tree", Some("other")));
        assert_eq!(titles(&state), ["[project]", "feature", "other"]);
        let mut preferences = gitcomet_state::model::SharedRepositoryPreferences::default();
        preferences.custom_name = Some("Comet".into());
        state.repos[1].shared_preferences = Some(RepositoryPreferencesSnapshot {
            key: RepositoryKey::CommonDir("/work/project/.git".into()),
            revision: 1,
            preferences: Arc::new(preferences),
        });
        assert_eq!(titles(&state), ["[Comet]", "feature", "other"]);
        state.repos.remove(0);
        assert_eq!(titles(&state), ["Comet/other-tree"]);
    }
}
