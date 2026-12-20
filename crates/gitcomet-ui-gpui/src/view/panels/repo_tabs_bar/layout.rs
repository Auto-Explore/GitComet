use super::repository_names::{self, RepositoryNames};
use crate::view::history_graph::LaneColorIx;
use crate::view::lane_colors::{BranchLaneColors, BranchLaneColorsCache, detached_head};
use crate::view::worktree_checkouts::WorktreeHead;
use crate::view::{RepoGroupClose, RepoGroupCloseTab, path_display};
use gitcomet_core::domain::{HeadTracking, Worktree};
use gitcomet_state::model::{AppState, RepoId, RepoState, RepoTabGroup, RepoTabNode};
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
    pub parent: Option<usize>,
    pub last: usize,
    pub group: Option<GroupSpan>,
}

impl Slot {
    pub(super) fn attachment(self) -> Option<(RepoId, RepoId)> {
        match self.source {
            RepoTabSource::Submodule { repo_id, parent_id } => Some((repo_id, parent_id)),
            _ => None,
        }
    }

    pub(super) fn checkout(self) -> Option<RepoId> {
        match self.source {
            RepoTabSource::Group(_) => None,
            source => Some(source.repo_id()),
        }
    }
}

pub(super) struct Header {
    pub key: Arc<Path>,
    pub name: SharedString,
    pub count: usize,
    pub collapsed: bool,
}

pub(super) struct Checkout<'a> {
    pub repo: &'a RepoState,
    pub parts: (SharedString, Option<SharedString>),
    pub sibling_lane: Option<LaneColorIx>,
}

pub(super) enum Content<'a> {
    Header(Header),
    Checkout(Checkout<'a>),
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
    for tree in &group.worktrees {
        let repo = tree.repo;
        let (name, linked) = repository_names::tab_identity(repo, names);
        label.include(&repo.spec.workdir, name, linked);
    }
    label.automatic_name(key)
}

fn checkout_branch(
    repo: &RepoState,
    listed: Option<&Worktree>,
    active: Option<RepoId>,
) -> Option<SharedString> {
    if repo.is_bare() {
        return None;
    }
    let tracking = super::RepoTabsBarView::repo_tab_tracking(repo);
    // A sweep can observe an external checkout before the retained HEAD or
    // the worktree list changes. Label the mark with the branch it describes.
    if Some(repo.id) != active
        && !repo.tracking_is_stale()
        && let Some(HeadTracking::Tracking { branch, .. }) = tracking
    {
        return Some(SharedString::new(branch.as_str()));
    }
    let branch = listed
        .and_then(|tree| tree.branch.as_deref())
        .map(SharedString::new);
    let head = WorktreeHead::of(
        branch.as_ref(),
        listed.is_some_and(|tree| tree.detached),
        Some(repo),
    );
    match head {
        WorktreeHead::Branch(branch) => return Some(branch),
        WorktreeHead::Detached => return None,
        WorktreeHead::Unknown if repo.is_backend_parked() => return None,
        WorktreeHead::Unknown => {}
    }
    // A failed fetch can make counts stale even when the initial sweep
    // supplied a restored tab's only local branch name.
    if let Some(tracking) = tracking
        && (!repo.tracking_is_stale() || repo.accepts_restored_tab_location())
    {
        return match tracking {
            HeadTracking::Tracking { branch, .. } | HeadTracking::Untracked { branch } => {
                Some(SharedString::new(branch.as_str()))
            }
            HeadTracking::Detached => None,
        };
    }
    repo.restored_tab_branch.as_deref().map(SharedString::new)
}

pub(super) fn worktree_palette(
    group: &RepoTabGroup<'_>,
    cache: &BranchLaneColorsCache,
) -> Arc<BranchLaneColors> {
    if let Some((source, _)) = group.latest_worktrees() {
        return cache.get(source);
    }
    let tabs = group
        .worktrees
        .iter()
        .map(|tree| tree.repo)
        .filter(|repo| !repo.is_bare() && !repo.is_backend_parked())
        .map(|repo| (checkout_branch(repo, None, None), detached_head(repo)));
    Arc::new(BranchLaneColors::for_open_worktrees(tabs))
}

fn grouped_checkout<'a>(
    repo: &'a RepoState,
    tree: Option<&Worktree>,
    active: Option<RepoId>,
    sibling_colors: Option<&BranchLaneColors>,
) -> Checkout<'a> {
    let branch = checkout_branch(repo, tree, active);
    let sibling_lane = sibling_colors
        .filter(|_| !repo.is_bare())
        .and_then(|colors| {
            if let Some(branch) = &branch {
                return Some(colors.branch(branch));
            }
            let open = (!repo.is_backend_parked()).then_some(repo);
            let detached = tree.filter(|tree| tree.detached || tree.branch.is_none());
            colors.listed_worktree(detached, open)
        });
    let name = branch.unwrap_or_else(|| path_display::repo_path_name(&repo.spec.workdir));
    Checkout {
        repo,
        parts: (name, None),
        sibling_lane,
    }
}

fn worktrees_by_path<'a>(
    group: &RepoTabGroup<'a>,
) -> FxHashMap<&'a std::path::PathBuf, &'a Worktree> {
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
    let roots: FxHashSet<_> = group.worktrees.iter().map(|tree| tree.repo.id).collect();
    let tabs = group
        .tabs()
        .map(|repo| {
            let label = if roots.contains(&repo.id) {
                grouped_checkout(
                    repo,
                    listed.get(&repo.spec.workdir).copied(),
                    state.active_repo,
                    None,
                )
                .parts
                .0
            } else {
                repository_names::tab_parts(repo, names).0
            };
            RepoGroupCloseTab {
                id: repo.id,
                lifetime: repo.lifetime_id(),
                is_submodule: repo.is_submodule(),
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

fn append_checkout<'a>(
    entries: &mut Vec<Entry<'a>>,
    node: &RepoTabNode<'a>,
    parent: Option<usize>,
    checkout: Checkout<'a>,
    names: &RepositoryNames,
    only_path_to: Option<RepoId>,
) {
    if only_path_to.is_some_and(|active| !node.contains(active)) {
        return;
    }
    let id = node.repo.id;
    let source = match parent.map(|ix| entries[ix].slot.source) {
        None => RepoTabSource::Standalone(id),
        Some(RepoTabSource::Group(_)) => RepoTabSource::Worktree(id),
        Some(source) => RepoTabSource::Submodule {
            repo_id: id,
            parent_id: source.repo_id(),
        },
    };
    let ix = entries.len();
    let sibling_lane = checkout.sibling_lane;
    entries.push(Entry {
        slot: Slot {
            source,
            parent,
            last: ix,
            group: None,
        },
        content: Content::Checkout(checkout),
    });
    for child in &node.children {
        append_checkout(
            entries,
            child,
            Some(ix),
            Checkout {
                repo: child.repo,
                parts: repository_names::tab_parts(child.repo, names),
                sibling_lane,
            },
            names,
            only_path_to,
        );
    }
    entries[ix].slot.last = entries.len() - 1;
}

pub(super) fn project<'a>(
    groups: &[RepoTabGroup<'a>],
    active: Option<RepoId>,
    names: &RepositoryNames,
    workspace: Option<&Workspace>,
    collapsed: &mut FxHashSet<Arc<Path>>,
    palette: Option<&BranchLaneColors>,
) -> Vec<Entry<'a>> {
    if !collapsed.is_empty() {
        let keys: FxHashSet<_> = groups.iter().filter_map(RepoTabGroup::common_dir).collect();
        collapsed.retain(|key| keys.contains(key.as_ref()));
    }
    let mut entries = Vec::with_capacity(groups.len());
    for group in groups {
        let first = &group.worktrees[0];
        if group.worktrees.len() == 1 && first.children.is_empty() {
            append_checkout(
                &mut entries,
                first,
                None,
                Checkout {
                    repo: first.repo,
                    parts: repository_names::tab_parts(first.repo, names),
                    sibling_lane: None,
                },
                names,
                None,
            );
            continue;
        }
        let folded = group
            .common_dir()
            .is_some_and(|key| collapsed.contains(key));
        let header = group.common_dir().map(|key| {
            let ix = entries.len();
            entries.push(Entry {
                slot: Slot {
                    source: RepoTabSource::Group(first.repo.id),
                    parent: None,
                    last: ix,
                    group: None,
                },
                content: Content::Header(Header {
                    key: key.into(),
                    name: group_title(group, key, names, workspace),
                    count: group.tabs().count(),
                    collapsed: folded,
                }),
            });
            ix
        });
        let selected =
            active.is_some_and(|id| group.worktrees.iter().any(|tree| tree.contains(id)));
        if !folded || selected {
            let colors = palette.filter(|_| selected);
            let listed = worktrees_by_path(group);
            for root in &group.worktrees {
                let repo = root.repo;
                let tree = listed.get(&repo.spec.workdir).copied();
                let mut checkout = grouped_checkout(repo, tree, active, colors);
                if header.is_none() {
                    checkout.parts = repository_names::tab_parts(repo, names);
                }
                append_checkout(
                    &mut entries,
                    root,
                    header,
                    checkout,
                    names,
                    active.filter(|_| folded),
                );
            }
        }
        if let Some(header) = header {
            let last = entries.len() - 1;
            entries[header].slot.last = last;
            let span = GroupSpan {
                header,
                last,
                collapsed: folded,
            };
            for entry in &mut entries[header..] {
                entry.slot.group = Some(span);
            }
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_core::domain::RepoSpec;
    use gitcomet_state::model::{
        Loadable, RepoTabMode, RepoTrackingSnapshot, RepoTrackingState, RepositoryKey,
        RepositoryPreferencesSnapshot,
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
            &state.repo_tab_groups(),
            state.active_repo,
            &RepositoryNames::default(),
            None,
            &mut FxHashSet::default(),
            None,
        )
        .into_iter()
        .map(|entry| match entry.content {
            Content::Header(header) => format!("[{}]", header.name),
            Content::Checkout(Checkout {
                parts: (name, Some(folder)),
                ..
            }) => format!("{name}/{folder}"),
            Content::Checkout(Checkout {
                parts: (name, None),
                ..
            }) => name.to_string(),
        })
        .collect()
    }

    #[test]
    fn inactive_checkout_uses_the_branch_of_its_current_tracking_mark() {
        use gitcomet_core::domain::{Upstream, UpstreamDivergence};
        let mut state = AppState::test_default();
        state.repos = vec![
            checkout(1, "project", Some("main")),
            checkout(2, "linked", Some("old")),
        ];
        state.active_repo = Some(state.repos[0].id);
        state.repos[1].tracking = RepoTrackingState::Current(RepoTrackingSnapshot {
            tracking: HeadTracking::Tracking {
                branch: "new".into(),
                upstream: Upstream {
                    remote: "origin".into(),
                    branch: "main".into(),
                },
                divergence: Some(UpstreamDivergence {
                    ahead: 1,
                    behind: 0,
                }),
            },
            checked_at: std::time::UNIX_EPOCH,
        });
        assert_eq!(titles(&state)[2], "new");
        state.active_repo = Some(state.repos[1].id);
        assert_eq!(
            titles(&state)[2],
            "old",
            "the selected tab has its own HEAD"
        );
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
                    locked: None,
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
        state.repos[4].tracking = RepoTrackingState::Current(RepoTrackingSnapshot {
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
    fn restored_checkout_keeps_its_local_branch_when_fetch_is_stale() {
        let mut repo = checkout(1, "linked", None);
        repo.open = Loadable::NotLoaded;
        repo.common_dir = None;
        repo.tracking = RepoTrackingState::Stale(RepoTrackingSnapshot {
            tracking: HeadTracking::Untracked {
                branch: "topic".into(),
            },
            checked_at: std::time::UNIX_EPOCH,
        });
        assert_eq!(checkout_branch(&repo, None, None).as_deref(), Some("topic"));
    }

    #[test]
    fn a_submodule_with_its_own_worktrees_has_consistent_labels_when_its_parent_is_closed() {
        let mut state = AppState::test_default();
        let mut repo = checkout(1, "project", Some("main"));
        repo.superprojects = ["/work".into()].into();
        state.repos = vec![repo, checkout(2, "other-tree", Some("topic"))];
        assert_eq!(titles(&state), ["[project]", "main", "topic"]);
        let name = RepositoryNames::default();
        let close = group_close(
            &Arc::from(Path::new("/work/project/.git")),
            &state,
            &name,
            None,
        )
        .unwrap();
        assert_eq!(close.tabs[0].label, "main");
        assert!(close.tabs[0].is_submodule);
        assert_eq!(close.tabs[1].label, "topic");
        assert!(!close.tabs[1].is_submodule);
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
        repo.shared_preferences = Some(RepositoryPreferencesSnapshot {
            key: RepositoryKey::CommonDir(key.into()),
            revision: 1,
            preferences: Arc::new(gitcomet_state::model::SharedRepositoryPreferences {
                custom_name: Some("Shared".into()),
                ..Default::default()
            }),
        });
        state.repos = vec![repo, checkout(2, "topic", Some("feature"))];
        let names = RepositoryNames::default();
        let mut collapsed = FxHashSet::default();
        let entries = project(
            &state.repo_tab_groups(),
            state.active_repo,
            &names,
            Some(&workspace),
            &mut collapsed,
            None,
        );
        assert!(matches!(&entries[0].content, Content::Header(header) if header.name == "Client"));
        let close = group_close(&Arc::from(key), &state, &names, Some(&workspace)).unwrap();
        assert_eq!(close.name, "Client");
        assert_eq!(close.tabs[1].label, "feature");
        assert_eq!(titles(&state), ["[Shared]", "main", "feature"]);
        state.repos.pop();
        let entries = project(
            &state.repo_tab_groups(),
            state.active_repo,
            &names,
            Some(&workspace),
            &mut collapsed,
            None,
        );
        assert!(
            matches!(&entries[0].content, Content::Checkout(Checkout { parts: (name, None), .. }) if name == "Shared")
        );
    }

    #[test]
    fn linked_only_header_uses_the_common_repository_or_its_alias() {
        let mut state = AppState::test_default();
        state.repos = vec![checkout(1, "feature-tree", Some("feature"))];
        assert_eq!(titles(&state), ["feature-tree"]);
        state.repos.push(checkout(2, "other-tree", Some("other")));
        assert_eq!(titles(&state), ["[project]", "feature", "other"]);
        state.repos[1].shared_preferences = Some(RepositoryPreferencesSnapshot {
            key: RepositoryKey::CommonDir("/work/project/.git".into()),
            revision: 1,
            preferences: Arc::new(gitcomet_state::model::SharedRepositoryPreferences {
                custom_name: Some("Comet".into()),
                ..Default::default()
            }),
        });
        assert_eq!(titles(&state), ["[Comet]", "feature", "other"]);
        state.repos.remove(0);
        assert_eq!(titles(&state), ["Comet/other-tree"]);
    }
}
