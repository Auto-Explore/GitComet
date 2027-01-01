use gitcomet_core::domain::UpstreamDivergence;

/// The filter is compared with a lowercased copy of each name, which the
/// matcher no longer makes: these are the answers that copy gave.
#[test]
fn branch_filters_match_like_a_lowercased_copy_of_the_name() {
    let names = [
        "",
        "a",
        "main",
        "Feature/JIRA-12-Add",
        "ÄÖ-päivitys",
        "x/y",
        "aab",
    ];
    let filters = [
        "", "a", "ab", "feature/", "jira-12", "ä", "Ä", "ö-p", "n/x", "origin/", "/", "zz",
    ];
    for name in names {
        for filter in filters {
            assert_eq!(
                matches_branch_filter(name, filter),
                name.to_ascii_lowercase().contains(filter),
                "{name:?} {filter:?}"
            );
            for remote in ["origin", "Up-Stream", ""] {
                assert_eq!(
                    matches_remote_branch_filter(remote, name, filter),
                    format!("{remote}/{name}")
                        .to_ascii_lowercase()
                        .contains(filter),
                    "{remote:?} {name:?} {filter:?}"
                );
            }
        }
    }
    // The query can sit across the remote's name and the branch's.
    assert!(matches_remote_branch_filter("Origin", "Main", "gin/ma"));
    assert!(!matches_branch_filter("main", "main2"));
}

#[test]
fn group_paths_at_remote_root_collects_all_directories_without_an_empty_key() {
    let paths = group_paths_at_or_below("", ["main", "feat/a", "feat/b/c", "fix/d"].into_iter());
    assert_eq!(
        paths,
        BTreeSet::from(["feat".into(), "feat/b".into(), "fix".into()])
    );
}

#[test]
fn pinned_group_trees_preserve_identity_metadata_and_nested_collapse() {
    let mut repo = populated_repo();
    let branch = |name: &str| Branch {
        name: name.into(),
        target: commit_id("a"),
        // Divergence is only ever measured against an upstream.
        upstream: Some(gitcomet_core::domain::Upstream {
            remote: "team/origin".into(),
            branch: name.into(),
        }),
        divergence: Some(UpstreamDivergence {
            ahead: 3,
            behind: 2,
        }),
        publication: Default::default(),
        committed_at: None,
    };
    repo.branches = Loadable::Ready(Arc::new(vec![
        branch("main"),
        branch("feat/a"),
        branch("feat/nested/b"),
        branch("features/x"),
    ]));
    repo.head_branch = Loadable::Ready("feat/a".into());
    let remote = |remote: &str, name: &str| RemoteBranch {
        remote: remote.into(),
        name: name.into(),
        target: commit_id("b"),
    };
    repo.remote_branches = Loadable::Ready(Arc::new(vec![
        remote("team/origin", "feat/a"),
        remote("team/origin", "feat/nested/b"),
        remote("team", "origin/feat/wrong-remote"),
        remote("team/origin", "features/x"),
    ]));
    let local_key = local_group_storage_key("feat");
    let remote_key = remote_group_storage_key("team/origin", "feat");
    let pins = BTreeSet::from([
        local_key.clone(),
        remote_key.clone(),
        branch_pin_storage_key(BranchSection::Local, "main"),
        local_group_storage_key("gone"),
    ]);
    let rows = expanded_pinned_rows(&repo, &pins, &BTreeSet::new());
    assert!(
        rows.iter().any(|row| matches!(row,
            BranchSidebarRow::GroupHeader { label, depth: 0, count: 2, .. } if label == "team/origin/feat/"))
    );
    assert!(rows.iter().any(|row| matches!(row,
            BranchSidebarRow::Branch { name, depth: 1, is_head: true,
                divergence_ahead: Some(ahead), divergence_behind: Some(behind), .. }
                if name == "feat/a" && ahead.get() == 3 && behind.get() == 2)));
    assert!(rows.iter().any(|row| matches!(row,
            BranchSidebarRow::Branch { target, depth: 2, .. }
                if target == &BranchMenuTarget::remote("team/origin", "feat/nested/b"))));
    let names = |rows: &[BranchSidebarRow]| {
        rows.iter()
            .filter_map(|row| match row {
                BranchSidebarRow::Branch { name, .. } => Some(name.to_string()),
                _ => None,
            })
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(
        names(&rows),
        BTreeSet::from([
            "main".into(),
            "feat/a".into(),
            "feat/nested/b".into(),
            "team/origin/feat/a".into(),
            "team/origin/feat/nested/b".into(),
        ])
    );

    let nested_closed = BTreeSet::from([local_group_storage_key("feat/nested")]);
    let rows = expanded_pinned_rows(&repo, &pins, &nested_closed);
    assert!(!names(&rows).contains("feat/nested/b"));
    assert!(names(&rows).contains("team/origin/feat/nested/b"));
    let roots_closed = BTreeSet::from([local_key.clone(), remote_key.clone()]);
    let rows = expanded_pinned_rows(&repo, &pins, &roots_closed);
    assert_eq!(rows.len(), 3, "closed groups keep one root row each");
    let roots = pinned_root_rows(&repo, &pins, "");
    assert_eq!(roots.len(), 3, "members are not counted as individual pins");
    for (section, key) in roots.iter().filter_map(pinned_row_storage_key) {
        assert!(pins.contains(&key));
        assert!(pinned_branch_renders(&repo, &key, section, ""));
    }
    let filtered = pinned_root_rows(&repo, &pins, "nested/B");
    assert_eq!(filtered.len(), 2);
    assert!(
        filtered
            .iter()
            .all(|row| matches!(row, BranchSidebarRow::GroupHeader { count: 1, .. }))
    );
    assert!(pinned_root_rows(&repo, &pins, "absent").is_empty());
    assert_eq!(
        expanded_pinned_rows(&repo, &pins, &BTreeSet::new()).len(),
        9
    );
}

/// A group's descendants come from the member branch names, and the
/// trailing segment of each name is the branch, not a group.
#[test]
fn group_paths_collects_the_group_and_every_directory_under_it() {
    let names = ["feat/a", "feat/b/c", "feat/b/d/e", "main"];
    let paths = group_paths_at_or_below("feat", names.into_iter());

    let expected: BTreeSet<String> = ["feat", "feat/b", "feat/b/d"]
        .into_iter()
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(paths, expected);
}

/// `starts_with` on the bare prefix would sweep `features/` into `feat/`.
#[test]
fn group_paths_ignores_a_sibling_sharing_a_name_prefix() {
    let paths = group_paths_at_or_below("feat", ["features/x", "feat/a"].into_iter());
    assert_eq!(
        paths,
        ["feat".to_string()].into_iter().collect::<BTreeSet<_>>()
    );
}

/// The invoked group is always present, so its own row toggles even when
/// the branch list cannot be read.
#[test]
fn group_paths_always_includes_the_invoked_group() {
    let paths = group_paths_at_or_below("feat", std::iter::empty());
    assert!(paths.contains("feat"));
}

#[test]
fn set_collapse_state_drives_a_group_key_both_ways() {
    let mut items = BTreeSet::new();
    let key = local_group_storage_key("feat");

    set_collapse_state(&mut items, &key, true);
    assert!(is_collapsed(&items, &key));
    // Idempotent: setting the state it already has must not flip it.
    set_collapse_state(&mut items, &key, true);
    assert!(is_collapsed(&items, &key));

    set_collapse_state(&mut items, &key, false);
    assert!(!is_collapsed(&items, &key));
}

/// Sections that default to collapsed store the inverted `expanded:` key, so
/// a naive insert/remove would write the wrong one.
#[test]
fn set_collapse_state_respects_the_inverted_storage_of_default_collapsed_sections() {
    let mut items = BTreeSet::new();
    let key = submodules_section_storage_key();
    assert!(
        is_collapsed(&items, key),
        "precondition: collapsed by default"
    );

    set_collapse_state(&mut items, key, false);
    assert!(!is_collapsed(&items, key));

    set_collapse_state(&mut items, key, true);
    assert!(is_collapsed(&items, key));
}

#[test]
fn branch_pin_key_round_trips_both_sections() {
    for section in [BranchSection::Local, BranchSection::Remote] {
        let key = branch_pin_storage_key(section, "feat/a");
        assert_eq!(parse_branch_pin_key(&key), Some((section, "feat/a")));
    }
    // An unknown prefix is ignored rather than mis-rendered, so a stale key
    // from an older session cannot claim a section.
    assert_eq!(parse_branch_pin_key("garbage"), None);
}

fn annex_repo() -> RepoState {
    let mut repo = RepoState::new_opening(
        RepoId(7),
        RepoSpec {
            workdir: PathBuf::from("/tmp/annex"),
        },
    );
    let branch = |name: &str| Branch {
        name: name.to_string(),
        target: commit_id("aaaaaaaa"),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    };
    repo.branches = Loadable::Ready(Arc::new(vec![
        branch("main"),
        branch("git-annex"),
        branch("synced/main"),
    ]));
    repo.remote_branches = Loadable::Ready(Arc::new(vec![
        RemoteBranch {
            remote: "origin".to_string(),
            name: "main".to_string(),
            target: commit_id("aaaaaaaa"),
        },
        RemoteBranch {
            remote: "origin".to_string(),
            name: "git-annex".to_string(),
            target: commit_id("bbbbbbbb"),
        },
    ]));
    let mut support = gitcomet_core::large_files::LargeFileSupport::default();
    support.annex.uuid = Some("u-here".into());
    support.annex.has_annex_branch = true;
    support.annex.numcopies = Some(2);
    support.annex.repositories = vec![
        gitcomet_core::large_files::AnnexRepository {
            uuid: "00000000-0000-0000-0000-000000000001".into(),
            description: "web".into(),
            remote_name: None,
            special_type: None,
            special_name: None,
            trust: gitcomet_core::large_files::AnnexTrust::Semitrusted,
            here: false,
        },
        gitcomet_core::large_files::AnnexRepository {
            uuid: "u-here".into(),
            description: "laptop".into(),
            remote_name: None,
            special_type: None,
            special_name: None,
            trust: gitcomet_core::large_files::AnnexTrust::Semitrusted,
            here: true,
        },
        gitcomet_core::large_files::AnnexRepository {
            uuid: "u-backup".into(),
            description: String::new(),
            remote_name: Some("backup".into()),
            special_type: Some("directory".into()),
            special_name: None,
            trust: gitcomet_core::large_files::AnnexTrust::Untrusted,
            here: false,
        },
    ];
    repo.large_file_support = Loadable::Ready(Arc::new(support));
    repo
}

fn branch_labels(rows: &[BranchSidebarRow]) -> Vec<String> {
    rows.iter()
        .filter_map(|row| match row {
            BranchSidebarRow::Branch { name, .. } => Some(name.to_string()),
            _ => None,
        })
        .collect()
}

#[test]
fn annex_section_lists_repositories_without_builtin_remotes() {
    let repo = annex_repo();
    let rows = branch_sidebar_rows(&repo, &BTreeSet::new(), &BTreeSet::new(), "");
    let header = rows.iter().find_map(|row| match row {
        BranchSidebarRow::AnnexHeader { summary, .. } => Some(summary.clone()),
        _ => None,
    });
    assert_eq!(header, Some(Some("numcopies 2".into())));
    let items: Vec<(String, String, bool, bool)> = rows
        .iter()
        .filter_map(|row| match row {
            BranchSidebarRow::AnnexRepositoryItem {
                name,
                detail,
                here,
                untrusted,
                ..
            } => Some((name.to_string(), detail.to_string(), *here, *untrusted)),
            _ => None,
        })
        .collect();
    assert_eq!(
        items,
        [
            (
                "laptop".into(),
                "this clone · semitrusted".into(),
                true,
                false
            ),
            (
                "[backup]".into(),
                "directory · untrusted".into(),
                false,
                true
            ),
        ]
    );

    let rows_for =
        |repo: &RepoState| branch_sidebar_rows(repo, &BTreeSet::new(), &BTreeSet::new(), "");
    let mut uninitialized = annex_repo();
    if let Loadable::Ready(support) = &mut uninitialized.large_file_support {
        Arc::make_mut(support).annex.uuid = None;
    }
    let rows = branch_sidebar_rows(&uninitialized, &BTreeSet::new(), &BTreeSet::new(), "");
    assert!(rows.iter().any(|row| matches!(
        row,
        BranchSidebarRow::AnnexPlaceholder { can_init: true, .. }
    )));

    let is_restage_row = |row: &BranchSidebarRow| {
        matches!(
            row,
            BranchSidebarRow::AnnexPlaceholder {
                can_restage: true,
                ..
            }
        )
    };
    assert!(!rows_for(&annex_repo()).iter().any(is_restage_row));
    let mut stale = annex_repo();
    if let Loadable::Ready(support) = &mut stale.large_file_support {
        Arc::make_mut(support).annex.restage_pending = true;
    }
    let rows = rows_for(&stale);
    assert!(
        rows.iter().any(is_restage_row),
        "interrupted get offers a refresh"
    );
    assert!(
        rows.iter()
            .any(|row| matches!(row, BranchSidebarRow::AnnexRepositoryItem { .. })),
        "repositories stay listed below the refresh row"
    );
    let (fresh_source, _) = branch_sidebar_source_fingerprint(&annex_repo(), None);
    let (stale_source, _) = branch_sidebar_source_fingerprint(&stale, None);
    assert_ne!(fresh_source, stale_source, "cached rows must not be reused");

    let mut plain = annex_repo();
    plain.large_file_support = Loadable::Ready(Arc::new(Default::default()));
    let rows = branch_sidebar_rows(&plain, &BTreeSet::new(), &BTreeSet::new(), "");
    assert!(
        !rows
            .iter()
            .any(|row| matches!(row, BranchSidebarRow::AnnexHeader { .. }))
    );
}

#[test]
fn review_annex_sidebar_displays_raw_description_with_remote_decoration() {
    let mut repo = annex_repo();
    let Loadable::Ready(support) = &mut repo.large_file_support else {
        panic!("support")
    };
    Arc::make_mut(support).annex.repositories[2].description = "Archive".into();
    let rows = branch_sidebar_rows(&repo, &BTreeSet::new(), &BTreeSet::new(), "");
    assert!(rows.iter().any(|row| matches!(row, BranchSidebarRow::AnnexRepositoryItem { name, .. } if name.as_ref() == "Archive [backup]")));
}

#[test]
fn hidden_annex_refs_leave_branch_lists_and_change_the_cache_source() {
    let mut repo = annex_repo();
    let shown = branch_sidebar_rows(&repo, &BTreeSet::new(), &BTreeSet::new(), "");
    let (shown_source, cached) = branch_sidebar_source_fingerprint(&repo, None);
    assert!(branch_labels(&shown).iter().any(|name| name == "git-annex"));

    repo.annex_refs_hidden = true;
    let hidden = branch_sidebar_rows(&repo, &BTreeSet::new(), &BTreeSet::new(), "");
    let labels = branch_labels(&hidden);
    assert!(
        !labels
            .iter()
            .any(|name| name == "git-annex" || name.starts_with("synced")),
        "{labels:?}"
    );
    assert!(labels.iter().any(|name| name == "main"), "{labels:?}");
    assert!(!branch_sidebar_source_matches_cached(&repo, &cached));
    let (hidden_source, _) = branch_sidebar_source_fingerprint(&repo, Some(&cached));
    assert_eq!(
        hidden_source,
        branch_sidebar_source_fingerprint(&repo, None).0
    );
    assert_ne!(
        shown_source, hidden_source,
        "cached rows must not be reused"
    );
}

#[test]
fn annex_support_invalidates_both_sidebar_cache_reuse_paths() {
    let mut repo = annex_repo();
    repo.large_file_support = Loadable::NotLoaded;
    let (mut source, mut cached) = branch_sidebar_source_fingerprint(&repo, None);
    for support in [
        Loadable::Loading,
        annex_repo().large_file_support,
        {
            let mut support = match annex_repo().large_file_support {
                Loadable::Ready(support) => (*support).clone(),
                _ => unreachable!(),
            };
            support.annex.uuid = Some("changed-uuid".into());
            support.annex.restage_pending = true;
            Loadable::Ready(Arc::new(support))
        },
        Loadable::NotLoaded,
    ] {
        repo.large_file_support = support;
        repo.branch_sidebar_rev += 1;
        assert!(!branch_sidebar_source_matches_cached(&repo, &cached));
        let (next, parts) = branch_sidebar_source_fingerprint(&repo, Some(&cached));
        assert_ne!(source, next);
        assert_eq!(next, branch_sidebar_source_fingerprint(&repo, None).0);
        assert_eq!(parts.local_hash, cached.local_hash);
        assert_eq!(parts.remote_hash, cached.remote_hash);
        assert!(branch_sidebar_source_matches_cached(&repo, &parts));
        (source, cached) = (next, parts);
    }
}

#[test]
fn annex_support_revision_invalidates_an_in_place_update() {
    let mut repo = annex_repo();
    let (old, cached) = branch_sidebar_source_fingerprint(&repo, None);
    let Loadable::Ready(support) = &mut repo.large_file_support else {
        unreachable!()
    };
    Arc::make_mut(support).annex.restage_pending = true;
    repo.large_file_support_rev += 1;
    assert!(!branch_sidebar_source_matches_cached(&repo, &cached));
    let (updated, _) = branch_sidebar_source_fingerprint(&repo, Some(&cached));
    assert_ne!(old, updated);
    assert_eq!(updated, branch_sidebar_source_fingerprint(&repo, None).0);
}

#[test]
fn checked_out_annex_bookkeeping_branch_stays_visible() {
    for head in ["git-annex", "synced/main"] {
        let mut repo = annex_repo();
        repo.annex_refs_hidden = true;
        repo.head_branch = Loadable::Ready(head.into());
        let rows = branch_sidebar_rows(&repo, &BTreeSet::new(), &BTreeSet::new(), "");
        let labels = branch_labels(&rows);
        assert!(labels.iter().any(|name| name == head), "{head}: {labels:?}");
        let other = if head == "git-annex" {
            "synced/main"
        } else {
            "git-annex"
        };
        assert!(
            !labels.iter().any(|name| name == other),
            "{head}: {labels:?}"
        );
        assert!(!labels.iter().any(|name| name == "origin/git-annex"));
    }
}

#[test]
fn pinned_remote_branch_resolution_does_not_guess_a_slash_boundary() {
    let mut repo = populated_repo();
    let mut main = repo.current_local_branch().unwrap().clone();
    main.upstream = Some(Upstream {
        remote: "team/alice".to_owned(),
        branch: "main".to_owned(),
    });
    repo.branches = Loadable::Ready(Arc::new(vec![main]));
    let pin = branch_pin_storage_key(BranchSection::Remote, "team/alice/main");
    repo.remote_branches = Loadable::Ready(Arc::new(vec![RemoteBranch {
        remote: "team/alice".to_string(),
        name: "main".to_string(),
        target: commit_id("aaaaaaaa"),
    }]));

    assert!(pinned_branch_renders(
        &repo,
        &pin,
        BranchSection::Remote,
        ""
    ));

    let alice = BranchMenuTarget::remote("team/alice", "main");
    let full_name: SharedString = alice.display_name().into();
    assert_eq!(alice.row_label(&full_name, true), "team/alice / main");
    assert_eq!(alice.row_label(&full_name, false), "main");
    let pins = BTreeSet::from([pin.clone(), alice.key()]);
    assert_eq!(
        legacy_remote_pins(&repo, &pins).get(&alice.key()),
        Some(&pin)
    );
    assert_eq!(
        expanded_pinned_rows(&repo, &pins, &BTreeSet::new()).len(),
        1
    );
    repo.remote_branches = Loadable::Ready(Arc::new(vec![
        RemoteBranch {
            remote: "team/alice".to_string(),
            name: "main".to_string(),
            target: commit_id("aaaaaaaa"),
        },
        RemoteBranch {
            remote: "team".to_string(),
            name: "alice/main".to_string(),
            target: commit_id("bbbbbbbb"),
        },
    ]));
    assert!(
        !pinned_branch_renders(&repo, &pin, BranchSection::Remote, ""),
        "a legacy flat pin must not be attached to either ambiguous identity"
    );
    assert!(legacy_remote_pins(&repo, &pins).is_empty());
    let resolved = expanded_pinned_rows(&repo, &pins, &BTreeSet::new());
    assert!(matches!(resolved.as_slice(), [BranchSidebarRow::Branch {
        target, is_upstream: true, ..
    }] if target == &alice));
    let rows = branch_sidebar_rows(&repo, &BTreeSet::new(), &BTreeSet::new(), "");
    let upstreams = rows
        .iter()
        .filter_map(|row| match row {
            BranchSidebarRow::Branch {
                target,
                is_upstream: true,
                ..
            } => Some(target.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        upstreams,
        vec![BranchMenuTarget::remote("team/alice", "main")]
    );
}
use super::*;
use gitcomet_core::domain::{
    Branch, CommitId, FileStatus, FileStatusKind, Remote, RemoteBranch, RepoSpec, RepoStatus,
    StashEntry, Submodule, SubmoduleStatus, Upstream, Worktree,
};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

fn commit_id(id: &str) -> CommitId {
    CommitId(id.into())
}

fn populated_repo() -> RepoState {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    );
    repo.head_branch = Loadable::Ready("main".to_string());
    repo.head_branch_rev = 1;
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: "main".to_string(),
        target: commit_id("aaaaaaaa"),
        upstream: Some(Upstream {
            remote: "origin".to_string(),
            branch: "main".to_string(),
        }),
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    repo.branches_rev = 1;
    repo.remotes = Loadable::Ready(Arc::new(vec![Remote {
        name: "origin".to_string(),
        url: Some("https://example.com/origin.git".to_string()),
        default_branch: None,
    }]));
    repo.remotes_rev = 1;
    repo.remote_branches = Loadable::Ready(Arc::new(vec![RemoteBranch {
        remote: "origin".to_string(),
        name: "main".to_string(),
        target: commit_id("aaaaaaaa"),
    }]));
    repo.remote_branches_rev = 1;
    repo.worktrees = Loadable::Ready(Arc::new(vec![
        Worktree {
            bare: false,
            path: PathBuf::from("/tmp/repo"),
            head: Some(commit_id("aaaaaaaa")),
            branch: Some("main".to_string()),
            detached: false,
            last_activity: None,
            missing: false,
        },
        Worktree {
            bare: false,
            path: PathBuf::from("/tmp/repo-linked"),
            head: Some(commit_id("bbbbbbbb")),
            branch: Some("feature/topic".to_string()),
            detached: false,
            last_activity: None,
            missing: false,
        },
    ]));
    repo.worktrees_rev = 1;
    repo.submodules = Loadable::Ready(Arc::new(vec![Submodule {
        path: PathBuf::from("vendor/lib"),
        recorded_head: commit_id("cccccccc"),
        checked_out_head: Some(commit_id("cccccccc")),
        status: SubmoduleStatus::UpToDate,
        branch: None,
        url: None,
        nested: false,
        sync: None,
    }]));
    repo.submodules_rev = 1;
    repo.stashes = Loadable::Ready(Arc::new(vec![StashEntry {
        index: 0,
        id: commit_id("dddddddd"),
        message: "stash message".into(),
        created_at: None,
    }]));
    repo.stashes_rev = 1;
    repo
}

#[test]
fn pinned_branches_keep_their_tree_copies_without_extra_headers() {
    let repo = populated_repo();
    let pinned = BTreeSet::from([
        branch_pin_storage_key(BranchSection::Local, "main"),
        branch_pin_storage_key(BranchSection::Remote, "origin/main"),
    ]);
    let pins = expanded_pinned_rows(&repo, &pinned, &BTreeSet::new());
    assert_eq!(pins.len(), 2);
    let tree = expanded_sidebar_rows(
        &repo,
        &BTreeSet::new(),
        &Default::default(),
        "",
        &mut Default::default(),
    );
    for pin in pins {
        let BranchSidebarRow::Branch { target, .. } = pin else {
            panic!("expected a branch pin")
        };
        assert!(tree.iter().any(|row| matches!(row, BranchSidebarRow::Branch { target: candidate, .. } if *candidate == target)));
    }
}

#[test]
fn pins_for_missing_branches_produce_no_rows() {
    let repo = populated_repo();
    let pinned = BTreeSet::from([branch_pin_storage_key(
        BranchSection::Local,
        "branch-that-was-deleted",
    )]);
    assert!(expanded_pinned_rows(&repo, &pinned, &BTreeSet::new()).is_empty());
}

#[test]
fn branch_filter_matches_case_insensitively_and_force_expands_collapsed_sections() {
    let repo = populated_repo();
    let has_local_main = |rows: &[BranchSidebarRow]| {
        rows.iter().any(|row| {
            matches!(
                row,
                BranchSidebarRow::Branch {
                    name,
                    section: BranchSection::Local,
                    ..
                } if name.as_ref() == "main"
            )
        })
    };

    // A collapsed local section is force-expanded while filtering, and an
    // uppercase query still matches the lowercase branch name.
    let collapsed = BTreeSet::from([local_section_storage_key().to_string()]);
    let rows = branch_sidebar_rows(&repo, &collapsed, &BTreeSet::new(), "MAIN");
    assert!(
        has_local_main(&rows),
        "a matching filter should force-expand the collapsed local section and show the branch"
    );

    // A non-matching query hides the branch entirely.
    let rows = branch_sidebar_rows(&repo, &BTreeSet::new(), &BTreeSet::new(), "no-such-branch");
    assert!(
        !has_local_main(&rows),
        "a non-matching filter should hide the local branch"
    );
}

#[test]
fn local_commit_dates_update_the_cached_rows_and_pins() {
    let before_repo = populated_repo();
    let (before, parts) = branch_sidebar_source_fingerprint(&before_repo, None);
    let mut repo = before_repo.clone();
    let Loadable::Ready(branches) = &mut repo.branches else {
        unreachable!()
    };
    Arc::make_mut(branches)[0].committed_at = Some(1_700_000_000);
    repo.branches_rev += 1;
    let (after, _) = branch_sidebar_source_fingerprint(&repo, Some(&parts));
    assert_ne!(before, after);
    let pins = BTreeSet::from([branch_pin_storage_key(BranchSection::Local, "main")]);
    for rows in [
        branch_sidebar_rows(&repo, &BTreeSet::new(), &BTreeSet::new(), ""),
        pinned_root_rows(&repo, &pins, ""),
    ] {
        assert!(
            rows.iter()
                .any(|row| matches!(row, BranchSidebarRow::Branch {
            name, committed_at: Some(1_700_000_000), ..
        } if name.as_ref() == "main"))
        );
    }
}

#[test]
fn source_fingerprint_ignores_status_only_changes() {
    let mut repo = populated_repo();
    let (before_fingerprint, before_parts) = branch_sidebar_source_fingerprint(&repo, None);

    repo.status = Loadable::Ready(Arc::new(RepoStatus {
        staged: std::sync::Arc::new(vec![]),
        unstaged: std::sync::Arc::new(vec![FileStatus {
            path: PathBuf::from("src/lib.rs"),
            kind: FileStatusKind::Modified,
            conflict: None,
            submodule: None,
        }]),
    }));

    let (after_fingerprint, after_parts) =
        branch_sidebar_source_fingerprint(&repo, Some(&before_parts));

    assert_eq!(after_fingerprint, before_fingerprint);
    assert_eq!(after_parts, before_parts);
}

#[test]
fn source_fingerprint_reuses_unchanged_partitions_when_worktrees_change() {
    let mut repo = populated_repo();
    let (before_fingerprint, before_parts) = branch_sidebar_source_fingerprint(&repo, None);

    repo.worktrees = Loadable::Ready(Arc::new(vec![
        Worktree {
            bare: false,
            path: PathBuf::from("/tmp/repo"),
            head: Some(commit_id("aaaaaaaa")),
            branch: Some("main".to_string()),
            detached: false,
            last_activity: None,
            missing: false,
        },
        Worktree {
            bare: false,
            path: PathBuf::from("/tmp/repo-linked"),
            head: Some(commit_id("eeeeeeee")),
            branch: None,
            detached: true,
            last_activity: None,
            missing: false,
        },
    ]));
    repo.worktrees_rev = repo.worktrees_rev.wrapping_add(1);

    let (after_fingerprint, after_parts) =
        branch_sidebar_source_fingerprint(&repo, Some(&before_parts));

    assert_ne!(after_fingerprint, before_fingerprint);
    assert_eq!(after_parts.local_hash, before_parts.local_hash);
    assert_eq!(after_parts.remote_hash, before_parts.remote_hash);
    assert_ne!(after_parts.worktree_hash, before_parts.worktree_hash);
    assert_eq!(after_parts.submodule_hash, before_parts.submodule_hash);
    assert_eq!(after_parts.stash_hash, before_parts.stash_hash);
}

#[test]
fn source_fingerprint_reuses_branch_partition_hashes_when_revs_bump_without_snapshot_change() {
    let mut repo = populated_repo();
    let (before_fingerprint, before_parts) = branch_sidebar_source_fingerprint(&repo, None);

    repo.branches_rev = repo.branches_rev.wrapping_add(1);

    let (after_fingerprint, after_parts) =
        branch_sidebar_source_fingerprint(&repo, Some(&before_parts));

    assert_eq!(after_fingerprint, before_fingerprint);
    assert_ne!(after_parts.local_revs, before_parts.local_revs);
    assert_ne!(after_parts.remote_revs, before_parts.remote_revs);
    assert_eq!(after_parts.local_hash, before_parts.local_hash);
    assert_eq!(after_parts.remote_hash, before_parts.remote_hash);
    assert_eq!(after_parts.worktree_hash, before_parts.worktree_hash);
    assert_eq!(after_parts.submodule_hash, before_parts.submodule_hash);
    assert_eq!(after_parts.stash_hash, before_parts.stash_hash);
}

#[test]
fn remote_rows_dedup_upstream_branches_that_also_exist_as_remote_refs() {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    );
    repo.head_branch = Loadable::Ready("feature".to_string());
    repo.head_branch_rev = 1;
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: "feature".to_string(),
        target: commit_id("aaaaaaaa"),
        upstream: Some(Upstream {
            remote: "origin".to_string(),
            branch: "feature".to_string(),
        }),
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    repo.branches_rev = 1;
    repo.remotes = Loadable::Ready(Arc::new(vec![Remote {
        name: "origin".to_string(),
        url: Some("https://example.com/origin.git".to_string()),
        default_branch: None,
    }]));
    repo.remotes_rev = 1;
    repo.remote_branches = Loadable::Ready(Arc::new(vec![RemoteBranch {
        remote: "origin".to_string(),
        name: "feature".to_string(),
        target: commit_id("aaaaaaaa"),
    }]));
    repo.remote_branches_rev = 1;

    let rows = branch_sidebar_rows(&repo, &BTreeSet::new(), &BTreeSet::new(), "");
    let matches = rows
        .iter()
        .filter(|row| {
            matches!(
                row,
                BranchSidebarRow::Branch {
                    section: BranchSection::Remote,
                    name,
                    ..
                } if name.as_ref() == "origin/feature"
            )
        })
        .count();

    assert_eq!(matches, 1, "remote branch rows should be deduplicated");
}

#[test]
fn remote_rows_do_not_recreate_a_missing_upstream_tracking_ref() {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    );
    repo.head_branch = Loadable::Ready("main".to_string());
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: "fix/below_EOF_click".to_string(),
        target: commit_id("aaaaaaaa"),
        upstream: Some(Upstream {
            remote: "origin".to_string(),
            branch: "fix/below_EOF_click".to_string(),
        }),
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    repo.remotes = Loadable::Ready(Arc::new(vec![Remote {
        name: "origin".to_string(),
        url: Some("https://example.com/origin.git".to_string()),
        default_branch: None,
    }]));
    repo.remote_branches = Loadable::Ready(Arc::new(Vec::new()));

    let rows = branch_sidebar_rows(&repo, &BTreeSet::new(), &BTreeSet::new(), "");

    assert!(rows.iter().all(|row| {
        !matches!(
            row,
            BranchSidebarRow::Branch {
                section: BranchSection::Remote,
                name,
                ..
            } if name.as_ref() == "origin/fix/below_EOF_click"
        )
    }));
    assert!(rows.iter().any(|row| {
        matches!(
            row,
            BranchSidebarRow::Branch {
                section: BranchSection::Local,
                name,
                ..
            } if name.as_ref() == "fix/below_EOF_click"
        )
    }));
}

#[test]
fn worktree_label_handles_branchless_and_detached_states() {
    assert_eq!(
        branch_sidebar_worktree_label(None, false, "/tmp/repo").as_ref(),
        "/tmp/repo"
    );
    assert_eq!(
        branch_sidebar_worktree_label(None, true, "/tmp/repo").as_ref(),
        "(detached)  /tmp/repo"
    );
}

#[test]
fn expanded_worktrees_show_loading_until_a_list_arrives() {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        gitcomet_core::domain::RepoSpec {
            workdir: "/repo".into(),
        },
    );
    for worktrees in [Loadable::NotLoaded, Loadable::Loading] {
        repo.worktrees = worktrees;
        let mut collapsed = BTreeSet::new();
        set_collapse_state(
            &mut collapsed,
            SidebarSection::Worktrees.storage_key(),
            false,
        );
        let rows = branch_sidebar_rows(&repo, &collapsed, &BTreeSet::new(), "");
        assert!(
            rows.iter().any(|row| matches!(row,
                BranchSidebarRow::WorktreePlaceholder { message } if message.as_ref() == "Loading"
            )),
            "an expanded section must explain why there are no rows"
        );
        set_collapse_state(
            &mut collapsed,
            SidebarSection::Worktrees.storage_key(),
            true,
        );
        let rows = branch_sidebar_rows(&repo, &collapsed, &BTreeSet::new(), "");
        assert!(
            !rows
                .iter()
                .any(|row| matches!(row, BranchSidebarRow::WorktreePlaceholder { .. }))
        );
    }
}

#[test]
fn branch_tooltips_say_the_rows_marks_in_words() {
    use gitcomet_core::domain::{BranchPublication, Upstream};
    let theme = AppTheme::gitcomet_dark();
    let now = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let text = |name: &str, kind: TooltipBranch<'_>| {
        branch_sidebar_branch_tooltip(theme, name, kind, now)
            .plain_text()
            .to_string()
    };
    let origin_main = RemoteBranch {
        remote: "origin".into(),
        name: "main".into(),
        target: commit_id("fedcba9876543210"),
    };
    // A remote branch: its full name, date and commit, and its remote.
    assert_eq!(
        text(
            "origin/main",
            TooltipBranch::Remote {
                remote: Some(&origin_main),
                committed_at: Some(1_700_000_000 - 2 * 3_600),
                is_upstream: true,
            }
        ),
        "origin/main\n2 hours ago · fedcba9\nRemote origin\nUpstream of the current branch"
    );
    // Its date waits for ref metadata; the commit shows meanwhile.
    assert_eq!(
        text(
            "origin/main",
            TooltipBranch::Remote {
                remote: Some(&origin_main),
                committed_at: None,
                is_upstream: false,
            }
        ),
        "origin/main\nfedcba9\nRemote origin"
    );
    let tracked = Branch {
        name: "main".into(),
        target: commit_id("0123456789abcdef"),
        upstream: Some(Upstream {
            remote: "origin".into(),
            branch: "main".into(),
        }),
        divergence: Some(UpstreamDivergence {
            ahead: 2,
            behind: 1,
        }),
        publication: BranchPublication::NotMeasured,
        committed_at: Some(1_700_000_000 - 3 * 86_400),
    };
    // A checked-out branch carries its worktree's state, as the worktree's
    // own tooltip does.
    assert_eq!(
        text(
            "main",
            TooltipBranch::Local {
                branch: Some(&tracked),
                is_head: true,
                worktree: Some(TooltipWorktree {
                    path: std::path::Path::new("/work/repo"),
                    missing: true,
                    changes: Some((1, 2, 0)),
                }),
            }
        ),
        "main · current branch\n3 days ago · 0123456\nTracks origin/main\n2 commits to push\n\
         1 commit to pull\nChecked out in /work/repo\nThis directory is missing or is no longer a Git worktree.\n\
         Remove the worktree to clear it from Git.\n2 modified  1 added"
    );
    let never_pushed = Branch {
        name: "topic".into(),
        upstream: None,
        divergence: None,
        publication: BranchPublication::Unpushed { commits: 3 },
        committed_at: None,
        ..tracked.clone()
    };
    let local = |branch: &Branch| {
        text(
            &branch.name,
            TooltipBranch::Local {
                branch: Some(branch),
                is_head: false,
                worktree: None,
            },
        )
    };
    // An unreadable date still shows the commit.
    assert_eq!(
        local(&never_pushed),
        "topic\n0123456\nNo upstream\n3 commits only on this computer"
    );
    let gone = Branch {
        publication: BranchPublication::UpstreamGone(
            Upstream {
                remote: "origin".into(),
                branch: "topic".into(),
            }
            .into(),
        ),
        ..never_pushed
    };
    assert_eq!(
        local(&gone),
        "topic\n0123456\nIts remote branch was deleted"
    );
}

#[test]
fn a_remote_hidden_from_history_marks_its_header_and_changes_the_cache_source() {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    );
    repo.remotes = Loadable::Ready(Arc::new(
        ["origin", "upstream"]
            .map(|name| Remote {
                name: name.into(),
                url: None,
                default_branch: None,
            })
            .to_vec(),
    ));
    let hidden_headers = |repo: &RepoState| {
        branch_sidebar_rows(repo, &BTreeSet::new(), &BTreeSet::new(), "")
            .into_iter()
            .filter_map(|row| match row {
                BranchSidebarRow::RemoteHeader {
                    name,
                    hidden_in_history,
                    ..
                } => Some((name.to_string(), hidden_in_history)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        hidden_headers(&repo),
        [
            ("origin".to_string(), false),
            ("upstream".to_string(), false)
        ]
    );
    let (shown_source, cached) = branch_sidebar_source_fingerprint(&repo, None);

    crate::view::test_support::hide_remotes_in_history(&mut repo, &["upstream"]);
    assert_eq!(
        hidden_headers(&repo),
        [
            ("origin".to_string(), false),
            ("upstream".to_string(), true)
        ]
    );
    assert!(!branch_sidebar_source_matches_cached(&repo, &cached));
    let (hidden_source, parts) = branch_sidebar_source_fingerprint(&repo, Some(&cached));
    assert_eq!(
        hidden_source,
        branch_sidebar_source_fingerprint(&repo, None).0
    );
    assert_ne!(
        shown_source, hidden_source,
        "cached rows must not be reused"
    );
    assert!(branch_sidebar_source_matches_cached(&repo, &parts));
}

fn tag_names(rows: &[BranchSidebarRow]) -> Vec<String> {
    rows.iter()
        .filter_map(|row| match row {
            BranchSidebarRow::TagItem { name, .. } => Some(name.to_string()),
            _ => None,
        })
        .collect()
}

fn tag_rows_for(tags: Loadable<Arc<Vec<gitcomet_core::domain::Tag>>>) -> Vec<BranchSidebarRow> {
    let mut repo = populated_repo();
    repo.tags = tags;
    expanded_sidebar_rows(
        &repo,
        &BTreeSet::new(),
        &Default::default(),
        "",
        &mut Default::default(),
    )
}

fn tag(name: &str) -> gitcomet_core::domain::Tag {
    gitcomet_core::domain::Tag {
        name: name.into(),
        target: commit_id("eeeeeeee"),
        created: None,
    }
}

#[test]
fn tag_rows_sort_versions_newest_first_without_overflow() {
    let long = format!("v{}", "9".repeat(60));
    let rows = tag_rows_for(Loadable::Ready(Arc::new(vec![
        tag("v1.9"),
        tag("v1.10"),
        tag("v01.9"),
        tag(&long),
        tag("v1"),
        tag("beta"),
        tag("nightly"),
    ])));
    let names = tag_names(&rows);
    assert_eq!(names[0], long);
    let pos = |n: &str| names.iter().position(|x| x == n).unwrap();
    assert!(pos("v1.10") < pos("v1.9"));
    assert!(pos("v1.9") < pos("v1"));
    // Names without a version run the same way, last in the alphabet first.
    assert!(pos("v1") < pos("nightly"));
    assert!(pos("nightly") < pos("beta"));
}

/// The tag order as first written, comparing two names run by run.
fn cmp_tag_names_newest_first(a: &str, b: &str) -> Ordering {
    fn runs(s: &str) -> impl Iterator<Item = &str> {
        let mut rest = s;
        std::iter::from_fn(move || {
            let first = rest.chars().next()?;
            let digit = first.is_ascii_digit();
            let end = rest
                .find(|c: char| c.is_ascii_digit() != digit)
                .unwrap_or(rest.len());
            let (run, tail) = rest.split_at(end);
            rest = tail;
            Some(run)
        })
    }
    let is_num = |s: &str| s.as_bytes()[0].is_ascii_digit();
    let mut left = runs(a);
    let mut right = runs(b);
    let ordering = loop {
        match (left.next(), right.next()) {
            (None, None) => break Ordering::Equal,
            (None, Some(_)) => break Ordering::Less,
            (Some(_), None) => break Ordering::Greater,
            (Some(l), Some(r)) => {
                let ordering = if is_num(l) && is_num(r) {
                    let (l, r) = (l.trim_start_matches('0'), r.trim_start_matches('0'));
                    l.len().cmp(&r.len()).then_with(|| l.cmp(r))
                } else {
                    l.cmp(r)
                };
                if ordering != Ordering::Equal {
                    break ordering;
                }
            }
        }
    };
    ordering.reverse()
}

#[test]
fn tag_rows_take_the_order_of_comparing_names_run_by_run() {
    // Digits with leading zeros, text below and above the digits, and a
    // character of several bytes.
    let alphabet = [
        "0", "0", "1", "2", "9", "10", "v", "a", ".", "-", "+", "!", "~", "é",
    ];
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut below = |limit: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize % limit
    };
    for _ in 0..200 {
        let tags: Vec<_> = (0..40)
            .map(|_| {
                let name: String = (0..1 + below(6))
                    .map(|_| alphabet[below(alphabet.len())])
                    .collect();
                tag(&name)
            })
            .collect();
        let mut expected: Vec<_> = tags.iter().map(|tag| tag.name.clone()).collect();
        expected.sort_by(|a, b| cmp_tag_names_newest_first(a, b));
        let rows = tag_rows_for(Loadable::Ready(Arc::new(tags)));
        assert_eq!(tag_names(&rows), expected);
    }
}

#[test]
fn tag_rows_come_after_the_stash_rows() {
    let rows = tag_rows_for(Loadable::Ready(Arc::new(vec![tag("v1")])));
    let stash = rows
        .iter()
        .position(|r| matches!(r, BranchSidebarRow::StashItem { .. }))
        .unwrap();
    let header = rows
        .iter()
        .position(|r| matches!(r, BranchSidebarRow::TagsHeader { .. }))
        .unwrap();
    let item = rows
        .iter()
        .position(|r| matches!(r, BranchSidebarRow::TagItem { .. }))
        .unwrap();
    assert!(stash < header && header < item);
    assert!(matches!(rows[header - 1], BranchSidebarRow::SectionSpacer));
}

#[test]
fn tag_placeholder_messages_follow_the_loadable_state() {
    let message = |tags| {
        tag_rows_for(tags)
            .into_iter()
            .find_map(|row| match row {
                BranchSidebarRow::TagPlaceholder { message } => Some(message.to_string()),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(message(Loadable::Loading), "Loading");
    assert_eq!(message(Loadable::NotLoaded), "Loading");
    assert_eq!(message(Loadable::Error("boom".into())), "boom");
}

/// A loaded section with nothing to list is its header alone: no card and
/// no line saying so. Adding to it is in the header's menu.
#[test]
fn loaded_sections_with_nothing_to_list_are_their_headers_alone() {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    );
    repo.worktrees = Loadable::Ready(Arc::new(Vec::new()));
    repo.branches = Loadable::Ready(Arc::new(Vec::new()));
    repo.remotes = Loadable::Ready(Arc::new(Vec::new()));
    repo.remote_branches = Loadable::Ready(Arc::new(Vec::new()));
    repo.submodules = Loadable::Ready(Arc::new(Vec::new()));
    repo.stashes = Loadable::Ready(Arc::new(Vec::new()));
    repo.tags = Loadable::Ready(Arc::new(Vec::new()));
    let sidebar = Default::default();
    let mut tag_rows = Default::default();
    let expanded = expanded_sidebar_rows(&repo, &BTreeSet::new(), &sidebar, "", &mut tag_rows);
    let flyout = flyout_sidebar_rows(&repo, &BTreeSet::new(), &sidebar, &mut tag_rows);
    for rows in [expanded, flyout] {
        let headers: Vec<Option<usize>> = rows
            .iter()
            .filter(|row| !matches!(row, BranchSidebarRow::SectionSpacer))
            .map(|row| match row {
                BranchSidebarRow::WorktreesHeader { count, .. }
                | BranchSidebarRow::SectionHeader { count, .. }
                | BranchSidebarRow::SubmodulesHeader { count, .. }
                | BranchSidebarRow::StashHeader { count, .. }
                | BranchSidebarRow::TagsHeader { count, .. } => *count,
                row => panic!("an empty section lists nothing, got {row:?}"),
            })
            .collect();
        assert_eq!(headers, [Some(0); 6], "every header, counting nothing");
    }
}

#[test]
fn tag_section_defaults_to_collapsed() {
    assert!(is_collapsed(&BTreeSet::new(), tags_section_storage_key()));
}

/// A local branch row carries the log chip's push and pull state: tracked
/// counts, a never-pushed branch's commits on no remote, and a deleted upstream.
#[test]
fn local_branch_rows_mark_unpushed_commits_and_deleted_upstreams() {
    use gitcomet_core::domain::{BranchPublication, Upstream};
    let mut repo = RepoState::new_opening(
        RepoId(8),
        RepoSpec {
            workdir: PathBuf::from("/tmp/sync"),
        },
    );
    let branch = |name: &str, upstream: bool, divergence, publication| Branch {
        name: name.to_string(),
        target: commit_id("aaaaaaaa"),
        upstream: upstream.then(|| Upstream {
            remote: "origin".into(),
            branch: name.into(),
        }),
        divergence,
        publication,
        committed_at: None,
    };
    repo.branches = Loadable::Ready(Arc::new(vec![
        branch(
            "tracked",
            true,
            Some(UpstreamDivergence {
                ahead: 2,
                behind: 1,
            }),
            BranchPublication::NotMeasured,
        ),
        branch(
            "never-pushed",
            false,
            None,
            BranchPublication::Unpushed { commits: 4 },
        ),
        branch(
            "pushed-once",
            false,
            None,
            BranchPublication::UpstreamGone(
                Upstream {
                    remote: "origin".into(),
                    branch: "pushed-once".into(),
                }
                .into(),
            ),
        ),
        branch(
            "settled",
            false,
            None,
            BranchPublication::Unpushed { commits: 0 },
        ),
        branch("unmeasured", false, None, BranchPublication::NotMeasured),
    ]));
    let rows = branch_sidebar_rows(&repo, &BTreeSet::new(), &BTreeSet::new(), "");
    let marks = |wanted: &str| {
        rows.iter()
            .find_map(|row| match row {
                BranchSidebarRow::Branch {
                    name,
                    divergence_ahead,
                    divergence_behind,
                    upstream,
                    ..
                } if name.as_ref() == wanted => Some((
                    divergence_ahead.map(|count| count.get()),
                    divergence_behind.map(|count| count.get()),
                    *upstream,
                )),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no row for {wanted}"))
    };
    use crate::view::branch_sidebar::SidebarUpstream;
    assert_eq!(
        marks("tracked"),
        (Some(2), Some(1), SidebarUpstream::Tracked)
    );
    // No upstream: a grey ahead count of commits on no remote, never a behind.
    assert_eq!(
        marks("never-pushed"),
        (Some(4), None, SidebarUpstream::Untracked)
    );
    assert_eq!(marks("pushed-once"), (None, None, SidebarUpstream::Gone));
    // Every commit is on a remote: the disconnected cloud, no count.
    assert_eq!(marks("settled"), (None, None, SidebarUpstream::Unlinked));
    // Nothing measured, as with no remote: no mark at all.
    assert_eq!(
        marks("unmeasured"),
        (None, None, SidebarUpstream::Untracked)
    );
}

/// A top-level header's section key, fold state and count.
fn section_header(row: &BranchSidebarRow) -> Option<(&str, bool, Option<usize>)> {
    match row {
        BranchSidebarRow::SectionHeader {
            collapsed,
            collapse_key,
            count,
            ..
        }
        | BranchSidebarRow::WorktreesHeader {
            collapsed,
            collapse_key,
            count,
            ..
        }
        | BranchSidebarRow::SubmodulesHeader {
            collapsed,
            collapse_key,
            count,
            ..
        }
        | BranchSidebarRow::StashHeader {
            collapsed,
            collapse_key,
            count,
            ..
        }
        | BranchSidebarRow::ShelfHeader {
            collapsed,
            collapse_key,
            count,
            ..
        }
        | BranchSidebarRow::TagsHeader {
            collapsed,
            collapse_key,
            count,
            ..
        } => Some((collapse_key.as_ref(), *collapsed, *count)),
        _ => None,
    }
}

/// A repository with several items in every section, branches in folders.
fn foldable_repo() -> RepoState {
    let mut repo = populated_repo();
    let mut branches = Vec::new();
    let mut remote_branches = Vec::new();
    for name in ["main", "feat/a", "feat/b", "fix/c"] {
        branches.push(Branch {
            name: name.into(),
            target: commit_id("aaaaaaaa"),
            upstream: None,
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        });
        remote_branches.push(RemoteBranch {
            remote: "origin".into(),
            name: name.into(),
            target: commit_id("aaaaaaaa"),
        });
    }
    remote_branches.pop();
    repo.branches = Loadable::Ready(Arc::new(branches));
    repo.remote_branches = Loadable::Ready(Arc::new(remote_branches));
    repo.tags = Loadable::Ready(Arc::new(vec![tag("v1"), tag("v2"), tag("v3")]));
    repo.shelf.entries = Loadable::Ready(Arc::new(vec![shelf_entry(2), shelf_entry(1)]));
    repo
}

const FOLDABLE_SECTIONS: [(&str, usize); 7] = [
    (WORKTREES_SECTION_KEY, 2),
    (LOCAL_SECTION_KEY, 4),
    (REMOTE_SECTION_KEY, 3),
    (SUBMODULES_SECTION_KEY, 1),
    (STASH_SECTION_KEY, 1),
    (SHELF_SECTION_KEY, 2),
    (TAGS_SECTION_KEY, 3),
];

/// A shelf entry with one modified file.
fn shelf_entry(n: u32) -> gitcomet_core::shelf::ShelfEntry {
    gitcomet_core::shelf::ShelfEntry {
        id: gitcomet_core::shelf::ShelfId::parse(&format!("shelf-{n}-000000000")).unwrap(),
        time: i64::from(n),
        branch: Some("main".to_owned()),
        base: commit_id(&"a".repeat(40)),
        name: format!("entry {n}"),
        files: vec![gitcomet_core::shelf::ShelfFile {
            status: gitcomet_core::shelf::ShelfFileStatus::Modified,
            patch: gitcomet_core::shelf::PatchName::numbered(0),
            path: "a.txt".into(),
            old_path: None,
        }],
    }
}

#[test]
fn a_shelf_change_invalidates_both_sidebar_cache_reuse_paths() {
    let mut repo = foldable_repo();
    repo.shelf.entries = Loadable::Loading;
    let (mut source, mut cached) = branch_sidebar_source_fingerprint(&repo, None);
    for entries in [
        Loadable::Ready(Arc::new(vec![shelf_entry(1)])),
        Loadable::Ready(Arc::new(vec![shelf_entry(2), shelf_entry(1)])),
        Loadable::Error("permission denied".into()),
        Loadable::Ready(Arc::default()),
    ] {
        repo.shelf.entries = entries;
        assert!(!branch_sidebar_source_matches_cached(&repo, &cached));
        let (next, parts) = branch_sidebar_source_fingerprint(&repo, Some(&cached));
        assert_ne!(source, next);
        assert_eq!(parts.stash_hash, cached.stash_hash);
        assert!(branch_sidebar_source_matches_cached(&repo, &parts));
        (source, cached) = (next, parts);
    }
}

#[test]
fn a_section_header_counts_its_items_not_its_rows() {
    let repo = foldable_repo();
    let rows = expanded_sidebar_rows(
        &repo,
        &BTreeSet::new(),
        &Default::default(),
        "",
        &mut Default::default(),
    );
    for (key, items) in FOLDABLE_SECTIONS {
        let (_, collapsed, count) = rows
            .iter()
            .filter_map(section_header)
            .find(|(candidate, ..)| *candidate == key)
            .unwrap_or_else(|| panic!("no header {key}"));
        assert!(!collapsed, "{key} is open by default");
        assert_eq!(count, Some(items), "{key}");
    }
    assert!(
        rows.iter()
            .any(|row| matches!(row, BranchSidebarRow::GroupHeader { .. })),
        "the fixture has folder rows, which the counts leave out"
    );

    // Nothing to count until the list is loaded.
    let mut unloaded = repo.clone();
    unloaded.stashes = Loadable::NotLoaded;
    unloaded.tags = Loadable::Loading;
    unloaded.branches = Loadable::Error("boom".into());
    let rows = expanded_sidebar_rows(
        &unloaded,
        &BTreeSet::new(),
        &Default::default(),
        "",
        &mut Default::default(),
    );
    for key in [STASH_SECTION_KEY, TAGS_SECTION_KEY, LOCAL_SECTION_KEY] {
        let (.., count) = rows
            .iter()
            .filter_map(section_header)
            .find(|(candidate, ..)| *candidate == key)
            .unwrap();
        assert_eq!(count, None, "{key}");
    }
}

#[test]
fn a_folded_section_leaves_only_its_header() {
    let repo = foldable_repo();
    let open = expanded_sidebar_rows(
        &repo,
        &BTreeSet::new(),
        &Default::default(),
        "",
        &mut Default::default(),
    );
    for (key, items) in FOLDABLE_SECTIONS {
        let folded = BTreeSet::from([section_fold_storage_key(key)]);
        let rows = expanded_sidebar_rows(
            &repo,
            &folded,
            &Default::default(),
            "",
            &mut Default::default(),
        );
        let header = rows
            .iter()
            .position(|row| section_header(row).is_some_and(|(candidate, ..)| candidate == key))
            .unwrap();
        assert_eq!(
            section_header(&rows[header]),
            Some((key, true, Some(items))),
            "the folded header still counts its items"
        );
        assert!(
            matches!(
                rows.get(header + 1),
                None | Some(BranchSidebarRow::SectionSpacer)
            ),
            "{key}: nothing follows the folded header but the next section's gap"
        );
        // Every other section is as it was.
        let open_header = open
            .iter()
            .position(|row| section_header(row).is_some_and(|(candidate, ..)| candidate == key))
            .unwrap();
        let open_len = open[open_header + 1..]
            .iter()
            .position(|row| matches!(row, BranchSidebarRow::SectionSpacer))
            .unwrap_or(open.len() - open_header - 1);
        assert!(open_len >= items, "{key}");
        assert_eq!(rows.len(), open.len() - open_len, "{key}");
        assert_eq!(rows[..header], open[..open_header], "{key}");
        assert_eq!(rows[header + 1..], open[open_header + 1 + open_len..]);
    }
}

#[test]
fn a_hidden_section_has_no_rows_at_all() {
    let repo = foldable_repo();
    let none = BTreeSet::new();
    let open = expanded_sidebar_rows(
        &repo,
        &none,
        &Default::default(),
        "",
        &mut Default::default(),
    );
    for (key, items) in FOLDABLE_SECTIONS {
        let hidden = BTreeSet::from([key.to_string()]);
        let rows = expanded_sidebar_rows(
            &repo,
            &none,
            &SidebarPreferences::hiding(hidden.clone()),
            "",
            &mut Default::default(),
        );
        assert!(
            !rows
                .iter()
                .any(|row| section_header(row).is_some_and(|(candidate, ..)| candidate == key)),
            "{key}: no header"
        );
        // Everything from the header to the next section's gap is gone.
        let header = open
            .iter()
            .position(|row| section_header(row).is_some_and(|(candidate, ..)| candidate == key))
            .unwrap();
        let len = 1 + open[header + 1..]
            .iter()
            .position(|row| matches!(row, BranchSidebarRow::SectionSpacer))
            .unwrap_or(open.len() - header - 1);
        assert!(len > items, "{key}");
        let mut expected = open.clone();
        expected.drain(header..header + len);
        assert_eq!(rows, expected, "{key}: the other sections are as they were");
        // The rail's flyout tree and a search leave it out too.
        assert_eq!(
            flyout_sidebar_rows(
                &repo,
                &none,
                &SidebarPreferences::hiding(hidden.clone()),
                &mut Default::default()
            ),
            rows,
            "{key}"
        );
        let searched = expanded_sidebar_rows(
            &repo,
            &none,
            &SidebarPreferences::hiding(hidden.clone()),
            "a",
            &mut Default::default(),
        );
        assert!(
            !searched
                .iter()
                .any(|row| section_header(row).is_some_and(|(candidate, ..)| candidate == key)),
            "{key}: a search does not bring it back"
        );
    }
    // With all of them hidden only gaps are left.
    let all: BTreeSet<String> = FOLDABLE_SECTIONS
        .iter()
        .map(|(key, _)| key.to_string())
        .collect();
    let rows = expanded_sidebar_rows(
        &repo,
        &none,
        &SidebarPreferences::hiding(all.clone()),
        "",
        &mut Default::default(),
    );
    assert!(
        rows.iter()
            .all(|row| matches!(row, BranchSidebarRow::SectionSpacer)),
        "{rows:?}"
    );
}

#[test]
fn hiding_local_branches_keeps_the_checked_out_branchs_upstream_mark() {
    let repo = populated_repo();
    let none = BTreeSet::new();
    let hidden = BTreeSet::from([LOCAL_SECTION_KEY.to_string()]);
    let rows = expanded_sidebar_rows(
        &repo,
        &none,
        &SidebarPreferences::hiding(hidden.clone()),
        "",
        &mut Default::default(),
    );
    assert!(
        rows.iter().any(|row| matches!(
            row,
            BranchSidebarRow::Branch {
                section: BranchSection::Remote,
                is_upstream: true,
                ..
            }
        )),
        "origin/main is still marked as the head's upstream"
    );
}

#[test]
fn the_flyout_tree_ignores_section_folds() {
    let repo = foldable_repo();
    let open = expanded_sidebar_rows(
        &repo,
        &BTreeSet::new(),
        &Default::default(),
        "",
        &mut Default::default(),
    );
    let folded: BTreeSet<String> = FOLDABLE_SECTIONS
        .iter()
        .map(|(key, _)| section_fold_storage_key(key))
        .collect();
    assert!(any_section_folded(&folded));
    assert!(!any_section_folded(&BTreeSet::from([
        "expanded:section:tags".to_string(),
        "group:local:feat".to_string(),
    ])));
    assert_eq!(
        flyout_sidebar_rows(&repo, &folded, &Default::default(), &mut Default::default()),
        open
    );
}

#[test]
fn unfolding_a_section_clears_its_fold_and_opens_the_rails_key() {
    // Stashes start closed on the rail, so opening them stores a key there.
    let mut items = BTreeSet::from([
        section_fold_storage_key(STASH_SECTION_KEY),
        section_fold_storage_key(TAGS_SECTION_KEY),
    ]);
    assert!(unfold_section(&mut items, STASH_SECTION_KEY));
    assert!(!is_section_folded(&items, STASH_SECTION_KEY));
    assert!(!is_collapsed(&items, STASH_SECTION_KEY));
    assert!(is_section_folded(&items, TAGS_SECTION_KEY), "others stay");
    assert!(!unfold_section(&mut items, STASH_SECTION_KEY), "idempotent");

    let mut items = BTreeSet::from([
        section_fold_storage_key(REMOTE_SECTION_KEY),
        REMOTE_SECTION_KEY.to_string(),
    ]);
    assert!(unfold_section(&mut items, REMOTE_SECTION_KEY));
    assert!(items.is_empty());
}

#[test]
fn sections_come_in_the_default_order_with_one_gap_after_each() {
    let none = BTreeSet::new();
    let rows = expanded_sidebar_rows(
        &foldable_repo(),
        &none,
        &Default::default(),
        "",
        &mut Default::default(),
    );
    let outline: Vec<Option<&str>> = rows
        .iter()
        .filter_map(|row| match row {
            BranchSidebarRow::SectionSpacer => Some(None),
            row => section_header(row).map(|(key, ..)| Some(key)),
        })
        .collect();
    // Without git-annex in use its section leaves no gap either.
    assert_eq!(
        outline,
        [
            Some(WORKTREES_SECTION_KEY),
            None,
            Some(LOCAL_SECTION_KEY),
            None,
            Some(REMOTE_SECTION_KEY),
            None,
            Some(SUBMODULES_SECTION_KEY),
            None,
            Some(STASH_SECTION_KEY),
            None,
            Some(SHELF_SECTION_KEY),
            None,
            Some(TAGS_SECTION_KEY),
            None,
        ]
    );
}

#[test]
fn sections_follow_the_users_order_each_with_its_gap() {
    let reversed: Vec<String> = SidebarSection::DEFAULT_ORDER
        .iter()
        .rev()
        .map(|section| section.storage_key().to_owned())
        .collect();
    let sidebar = SidebarPreferences {
        section_order: section_order::SectionOrder::from_keys(&reversed),
        ..Default::default()
    };
    let none = BTreeSet::new();
    let mut repo = annex_repo();
    // Every section shows, the Shelf too once it holds an entry.
    repo.shelf.entries = Loadable::Ready(Arc::new(vec![shelf_entry(1)]));
    let outline = |rows: &[BranchSidebarRow]| -> Vec<Option<String>> {
        rows.iter()
            .filter_map(|row| match row {
                BranchSidebarRow::SectionSpacer => Some(None),
                row => crate::view::sidebar_sticky::header_key(row)
                    .filter(|key| is_top_level_collapse_key(key))
                    .map(|key| Some(key.to_string())),
            })
            .collect()
    };
    let expected: Vec<Option<String>> = reversed
        .iter()
        .flat_map(|key| [Some(key.clone()), None])
        .collect();
    let rows = expanded_sidebar_rows(&repo, &none, &sidebar, "", &mut Default::default());
    assert_eq!(outline(&rows), expected);
    // The rail's flyout tree keeps the same order.
    let rows = flyout_sidebar_rows(&repo, &none, &sidebar, &mut Default::default());
    assert_eq!(outline(&rows), expected);
    // A hidden section leaves its place, and the others keep theirs.
    let sidebar = SidebarPreferences {
        hidden_sections: Arc::new(BTreeSet::from([STASH_SECTION_KEY.to_owned()])),
        ..sidebar
    };
    let rows = expanded_sidebar_rows(&repo, &none, &sidebar, "", &mut Default::default());
    let without_stashes: Vec<Option<String>> = reversed
        .iter()
        .filter(|key| *key != STASH_SECTION_KEY)
        .flat_map(|key| [Some(key.clone()), None])
        .collect();
    let shown = outline(&rows);
    assert_eq!(
        shown
            .iter()
            .filter(|entry| entry.is_some())
            .collect::<Vec<_>>(),
        without_stashes
            .iter()
            .filter(|entry| entry.is_some())
            .collect::<Vec<_>>()
    );
}
